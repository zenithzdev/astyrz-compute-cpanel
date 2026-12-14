//! Opaque tokens.
//!
//! Session cookies, API tokens and verification links are all "a random string that the
//! server exchanges for a row". Only the SHA-256 of the string is stored, so a database leak
//! does not yield usable sessions. Comparing hashes is constant-time.

use rand::RngCore;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// 32 bytes of OS randomness, base64url without padding = 43 chars.
pub fn generate_token() -> String {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let mut buf = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

/// SHA-256 of the presented token. Used as the lookup key; never store the token itself.
pub fn hash_token(token: &str) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    h.finalize().to_vec()
}

/// Constant-time comparison for hashes (e.g. CSRF double-submit checks).
pub fn hashes_equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.ct_eq(b).into()
}

/// API token presentation: `ast_<prefix>_<secret>`. The prefix lets the UI show which token
/// is which without ever storing a recoverable secret.
pub struct ApiTokenParts {
    pub prefix: String,
    pub secret: String,
}

impl ApiTokenParts {
    /// The full string to show the user exactly once.
    pub fn render(&self) -> String {
        format!("ast_{}_{}", self.prefix, self.secret)
    }
    pub fn parse(full: &str) -> Option<(String, String)> {
        let rest = full.strip_prefix("ast_")?;
        let (prefix, secret) = rest.split_once('_')?;
        if prefix.len() < 6 || secret.len() < 20 {
            return None;
        }
        Some((prefix.to_string(), secret.to_string()))
    }
}

pub fn generate_api_token() -> ApiTokenParts {
    let mut p = [0u8; 6];
    let mut s = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut p);
    rand::rngs::OsRng.fill_bytes(&mut s);
    ApiTokenParts {
        prefix: hex::encode(p),
        secret: generate_token(),
    }
}

/// Stateless, signed console ticket (HMAC-SHA256 over `vm_id|user_id|expiry`).
/// Short-lived by construction; verified without a database round trip.
pub fn sign_console_ticket(
    secret: &[u8; 32],
    vm_id: &str,
    user_id: &str,
    expires_unix: i64,
) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("hmac accepts any key length");
    mac.update(format!("{vm_id}|{user_id}|{expires_unix}").as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    format!("{expires_unix}.{sig}")
}

pub fn verify_console_ticket(
    secret: &[u8; 32],
    vm_id: &str,
    user_id: &str,
    ticket: &str,
    now_unix: i64,
) -> bool {
    use hmac::{Hmac, Mac};
    let Some((ts, sig)) = ticket.split_once('.') else {
        return false;
    };
    let Ok(expires) = ts.parse::<i64>() else {
        return false;
    };
    if expires < now_unix {
        return false;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("hmac accepts any key length");
    mac.update(format!("{vm_id}|{user_id}|{expires}").as_bytes());
    let expected = hex::encode(mac.finalize().into_bytes());
    hashes_equal(sig.as_bytes(), expected.as_bytes())
}

/// Console ticket that also carries the upstream Proxmox session (WebSocket path + VNC
/// protocol password) as an opaque base64url payload. The payload is covered by the HMAC,
/// so it cannot be swapped for another VM's session, and it still expires on its own.
pub fn sign_console_ticket_with(
    secret: &[u8; 32],
    vm_id: &str,
    user_id: &str,
    expires_unix: i64,
    payload: &[u8],
) -> String {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use hmac::{Hmac, Mac};
    let body = URL_SAFE_NO_PAD.encode(payload);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("hmac accepts any key length");
    mac.update(format!("{vm_id}|{user_id}|{expires_unix}|{body}").as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    format!("{expires_unix}.{body}.{sig}")
}

/// Verifies the ticket and returns its payload. `None` means: expired, tampered with, or
/// issued for a different VM or user.
pub fn verify_console_ticket_with(
    secret: &[u8; 32],
    vm_id: &str,
    user_id: &str,
    ticket: &str,
    now_unix: i64,
) -> Option<Vec<u8>> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use hmac::{Hmac, Mac};
    let mut parts = ticket.splitn(3, '.');
    let ts = parts.next()?;
    let body = parts.next()?;
    let sig = parts.next()?;
    let expires = ts.parse::<i64>().ok()?;
    if expires < now_unix {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("hmac accepts any key length");
    mac.update(format!("{vm_id}|{user_id}|{expires}|{body}").as_bytes());
    let expected = hex::encode(mac.finalize().into_bytes());
    if !hashes_equal(sig.as_bytes(), expected.as_bytes()) {
        return None;
    }
    URL_SAFE_NO_PAD.decode(body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_unique_and_long() {
        let a = generate_token();
        let b = generate_token();
        assert_ne!(a, b);
        assert!(a.len() >= 40);
    }

    #[test]
    fn hashing_is_stable_and_not_reversible() {
        let t = generate_token();
        assert_eq!(hash_token(&t), hash_token(&t));
        assert_ne!(hash_token(&t), t.as_bytes().to_vec());
        assert_eq!(hash_token(&t).len(), 32);
    }

    #[test]
    fn constant_time_compare() {
        assert!(hashes_equal(b"abc", b"abc"));
        assert!(!hashes_equal(b"abc", b"abd"));
        assert!(!hashes_equal(b"abc", b"abcd"));
    }

    #[test]
    fn api_token_round_trip() {
        let parts = generate_api_token();
        let rendered = parts.render();
        assert!(rendered.starts_with("ast_"));
        let (prefix, secret) = ApiTokenParts::parse(&rendered).expect("parses");
        assert_eq!(prefix, parts.prefix);
        assert_eq!(secret, parts.secret);
    }

    #[test]
    fn api_token_parsing_rejects_junk() {
        assert!(ApiTokenParts::parse("nope").is_none());
        assert!(ApiTokenParts::parse("ast_short_x").is_none());
        assert!(ApiTokenParts::parse("ast_abcdef_").is_none());
    }

    #[test]
    fn console_ticket_expires_and_is_bound_to_the_vm() {
        let key = [7u8; 32];
        let now = 1_700_000_000;
        let t = sign_console_ticket(&key, "vm-a", "user-1", now + 60);
        assert!(verify_console_ticket(&key, "vm-a", "user-1", &t, now));
        // Wrong VM: rejected even though the signature is well formed.
        assert!(!verify_console_ticket(&key, "vm-b", "user-1", &t, now));
        // Wrong user: rejected.
        assert!(!verify_console_ticket(&key, "vm-a", "user-2", &t, now));
        // Expired.
        assert!(!verify_console_ticket(&key, "vm-a", "user-1", &t, now + 61));
        // Different key.
        let other = [9u8; 32];
        assert!(!verify_console_ticket(&other, "vm-a", "user-1", &t, now));
    }

    #[test]
    fn console_ticket_tamper_is_rejected() {
        let key = [3u8; 32];
        let now = 1_700_000_000;
        let t = sign_console_ticket(&key, "vm-a", "user-1", now + 60);
        let mut tampered = t.clone();
        tampered.pop();
        tampered.push(if t.ends_with('a') { 'b' } else { 'a' });
        assert!(!verify_console_ticket(
            &key, "vm-a", "user-1", &tampered, now
        ));
    }
}

/// A high-entropy password that satisfies the panel's policy classes, for generated credentials.
///
/// Uses the OS CSPRNG and guarantees at least one character from each class, so the result never
/// bounces off our own validator.
pub fn generate_password(len: usize) -> String {
    const LOWER: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const DIGIT: &[u8] = b"23456789";
    const SYMBOL: &[u8] = b"!@#%^&*-_=+?";
    let len = len.max(12);
    let mut rng = rand::rngs::OsRng;
    let mut buf = vec![0u8; len];
    rng.fill_bytes(&mut buf);
    let mut out: Vec<u8> = Vec::with_capacity(len);
    let classes: [&[u8]; 4] = [LOWER, UPPER, DIGIT, SYMBOL];
    for (i, b) in buf.iter().enumerate().take(len) {
        let class = classes[i % 4];
        out.push(class[*b as usize % class.len()]);
    }
    // Shuffle so the class order is not predictable.
    for i in (1..out.len()).rev() {
        let mut j = [0u8; 8];
        rng.fill_bytes(&mut j);
        let k = (u64::from_le_bytes(j) as usize) % (i + 1);
        out.swap(i, k);
    }
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod password_tests {
    use super::*;

    #[test]
    fn generated_passwords_are_strong_and_unique() {
        let a = generate_password(20);
        let b = generate_password(20);
        assert_eq!(a.len(), 20);
        assert_ne!(a, b);
        assert!(a.chars().any(|c| c.is_ascii_uppercase()));
        assert!(a.chars().any(|c| c.is_ascii_lowercase()));
        assert!(a.chars().any(|c| c.is_ascii_digit()));
        assert!(a.chars().any(|c| !c.is_ascii_alphanumeric()));
    }
    #[test]
    fn console_payload_ticket_roundtrips_and_rejects_tampering() {
        let secret = [7u8; 32];
        let t = sign_console_ticket_with(&secret, "vm-1", "user-1", 2_000, b"{\"a\":1}");
        assert_eq!(
            verify_console_ticket_with(&secret, "vm-1", "user-1", &t, 1_900).as_deref(),
            Some(&b"{\"a\":1}"[..])
        );
        // Expired.
        assert!(verify_console_ticket_with(&secret, "vm-1", "user-1", &t, 2_100).is_none());
        // Wrong VM or user.
        assert!(verify_console_ticket_with(&secret, "vm-2", "user-1", &t, 1_900).is_none());
        assert!(verify_console_ticket_with(&secret, "vm-1", "user-2", &t, 1_900).is_none());
        // Payload swapped, signature kept.
        let mut parts = t.splitn(3, '.');
        let forged = format!(
            "{}.{}.{}",
            parts.next().unwrap(),
            "eyJhIjoyfQ",
            parts.next().unwrap()
        );
        assert!(verify_console_ticket_with(&secret, "vm-1", "user-1", &forged, 1_900).is_none());
    }

}
