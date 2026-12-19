//! Small mail boundary. Reset mail is injected into the host MTA over loopback SMTP, so the
//! panel needs no SMTP credentials and no setgid sendmail helper. Delivery failures never
//! change the HTTP response, which keeps the reset endpoint from becoming an account oracle.

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn envelope_address(from: &str) -> String {
    if let Some((_, rest)) = from.split_once('<') {
        if let Some((addr, _)) = rest.split_once('>') {
            return addr.trim().to_string();
        }
    }
    from.trim().to_string()
}

async fn reply(reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> Result<String, String> {
    for _ in 0..64 {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| format!("smtp read: {e}"))?;
        if n == 0 {
            return Err("smtp closed the connection".into());
        }
        let last = line.trim_end().to_string();
        // 250-... means another line follows; 250 ... is the final line.
        if last.as_bytes().get(3) != Some(&b'-') {
            return Ok(last);
        }
    }
    Err("Too many SMTP response lines".into())
}

async fn expect(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    codes: &[&str],
) -> Result<String, String> {
    let line = reply(reader).await?;
    if codes.iter().any(|c| line.starts_with(c)) {
        Ok(line)
    } else {
        Err("SMTP command rejected".into())
    }
}

pub async fn send_password_reset(to: &str, link: &str) -> Result<(), String> {
    deliver(
        to,
        link,
        "Reset your password",
        "Use this link within 60 minutes. If you did not request a reset, ignore this message.",
        "Choose a new password",
    )
    .await
}

pub async fn send_verification(to: &str, link: &str) -> Result<(), String> {
    deliver(to, link, "Verify your email", "Confirm your email address within 24 hours. If you did not request this, ignore this message.", "Verify email address").await
}

async fn deliver(
    to: &str,
    link: &str,
    title: &str,
    description: &str,
    action: &str,
) -> Result<(), String> {
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        smtp(to, link, title, description, action),
    )
    .await
    .map_err(|_| "SMTP timeout".to_string())?
}

async fn smtp(
    to: &str,
    link: &str,
    title: &str,
    description: &str,
    action: &str,
) -> Result<(), String> {
    let from = std::env::var("ASTYRZ_MAIL_FROM")
        .unwrap_or_else(|_| "Astyrz Compute <noreply@astyrz.com>".to_string());
    let envelope = envelope_address(&from);
    if from.chars().any(char::is_control)
        || to.chars().any(char::is_control)
        || astyrz_core::validation::email(to).is_err()
        || astyrz_core::validation::email(&envelope).is_err()
    {
        return Err("Invalid mail address".into());
    }
    let host = std::env::var("ASTYRZ_SMTP_HOST").unwrap_or_else(|_| "127.0.0.1:25".into());
    let safe_link = html_escape(link);
    let body = format!(
        "To: {to}\r\nFrom: {from}\r\nSubject: Astyrz Compute - {title}\r\n\
MIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
<div style=\"font-family:Inter,system-ui,sans-serif;background:#0e0e10;color:#f7f7f8;padding:32px\">\
<div style=\"max-width:520px;margin:0 auto;background:#161618;border:1px solid #27272a;border-radius:12px;padding:28px\">\
<h1 style=\"margin:0 0 12px;font-size:24px\">{title}</h1>\r\n\
<p style=\"color:#a0a0a7;line-height:1.6\">{description}</p>\r\n\
<p style=\"margin:24px 0\"><a href=\"{safe_link}\" style=\"display:inline-block;background:#7e5ae2;color:#fff;text-decoration:none;padding:12px 18px;border-radius:8px;font-weight:600\">{action}</a></p>\r\n\
<p style=\"color:#7c7c84;font-size:12px;line-height:1.6\">If the button does not work, paste this address into your browser:<br><span style=\"color:#d4c5fc;word-break:break-all\">{safe_link}</span></p>\
</div></div>"
    );

    let stream = TcpStream::connect(&host)
        .await
        .map_err(|e| format!("smtp connect {host}: {e}"))?;
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);
    expect(&mut reader, &["220"]).await?;

    for cmd in [
        "EHLO astyrz.local\r\n".to_string(),
        format!("MAIL FROM:<{envelope}>\r\n"),
        format!("RCPT TO:<{to}>\r\n"),
        "DATA\r\n".to_string(),
    ] {
        w.write_all(cmd.as_bytes())
            .await
            .map_err(|e| format!("smtp write: {e}"))?;
        if cmd.starts_with("DATA") {
            expect(&mut reader, &["354"]).await?;
        } else if cmd.starts_with("EHLO") {
            expect(&mut reader, &["250"]).await?;
        } else {
            expect(&mut reader, &["250", "251"]).await?;
        }
    }

    // Dot-stuff body lines, then terminate the DATA block.
    let payload = body
        .split("\r\n")
        .map(|line| {
            if line.starts_with('.') {
                format!(".{line}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    w.write_all(payload.as_bytes())
        .await
        .map_err(|e| format!("smtp body: {e}"))?;
    w.write_all(b"\r\n.\r\n")
        .await
        .map_err(|e| format!("smtp end: {e}"))?;
    expect(&mut reader, &["250"]).await?;
    let _ = w.write_all(b"QUIT\r\n").await;
    Ok(())
}
