//! A very small PDF writer, just large enough to render an invoice.
//!
//! Written by hand instead of adding a dependency: the output is a single A4 page of Helvetica
//! text, which PDF 1.4 expresses directly. Everything is positioned in points and every string is
//! escaped, so a description containing `(` or `\` cannot corrupt the document.

use astyrz_store::billing::{BillingSettings, Invoice, InvoiceItem};

const PAGE_W: f32 = 595.0;
const PAGE_H: f32 = 842.0;
const MARGIN: f32 = 48.0;

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

/// Latin-1 only: the base-14 fonts cannot encode arbitrary Unicode without an embedded font.
/// Common typographic punctuation is transliterated rather than shown as a box.
fn ascii(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{2014}' | '\u{2013}' => '-',
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            '\u{2026}' => '.',
            '\u{00a0}' => ' ',
            c if (c as u32) < 256 => c,
            _ => '?',
        })
        .collect()
}

struct Canvas {
    ops: String,
}

impl Canvas {
    fn new() -> Self {
        Self { ops: String::new() }
    }

    fn text(&mut self, x: f32, y: f32, size: f32, bold: bool, value: &str) {
        let font = if bold { "F2" } else { "F1" };
        self.ops.push_str(&format!(
            "BT /{font} {size} Tf {x:.2} {y:.2} Td ({}) Tj ET\n",
            escape(&ascii(value))
        ));
    }

    /// Right-aligned text: width is estimated at 0.5 em per character, which is close enough for
    /// Helvetica digits and keeps the amount column visually aligned.
    fn text_right(&mut self, right: f32, y: f32, size: f32, bold: bool, value: &str) {
        let width = value.chars().count() as f32 * size * 0.5;
        self.text(right - width, y, size, bold, value);
    }

    fn line(&mut self, x1: f32, y: f32, x2: f32) {
        self.ops.push_str(&format!(
            "0.78 0.78 0.80 RG 0.6 w {x1:.2} {y:.2} m {x2:.2} {y:.2} l S\n"
        ));
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, gray: f32) {
        self.ops.push_str(&format!(
            "{gray:.2} {gray:.2} {gray:.2} rg {x:.2} {y:.2} {w:.2} {h:.2} re f\n"
        ));
    }
}

fn money(cents: i64, currency: &str) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let c = cents.abs();
    format!("{sign}{currency} {}.{:02}", c / 100, c % 100)
}

fn build_pdf(content: &str) -> Vec<u8> {
    let mut objects: Vec<String> = Vec::new();
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    objects.push("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into());
    objects.push(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W} {PAGE_H}] \
         /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >>"
    ));
    objects.push(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
    );
    objects.push(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>"
            .into(),
    );
    objects.push(format!(
        "<< /Length {} >>\nstream\n{}endstream",
        content.len(),
        content
    ));

    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{}\nendobj\n", i + 1, body));
    }
    let xref_at = out.len();
    out.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
    out.push_str("0000000000 65535 f \n");
    for off in &offsets {
        out.push_str(&format!("{off:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
        objects.len() + 1
    ));
    out.into_bytes()
}

pub fn invoice_pdf(
    cfg: &BillingSettings,
    invoice: &Invoice,
    items: &[InvoiceItem],
    customer_email: &str,
) -> Vec<u8> {
    let mut c = Canvas::new();
    let right = PAGE_W - MARGIN;
    let mut y = PAGE_H - MARGIN;

    c.text(MARGIN, y, 16.0, true, &cfg.company_name);
    y -= 14.0;
    if let Some(addr) = &cfg.company_address {
        for line in addr.lines().take(4) {
            c.text(MARGIN, y, 8.5, false, line);
            y -= 11.0;
        }
    }
    if let Some(tax_id) = &cfg.company_tax_id {
        c.text(MARGIN, y, 8.5, false, &format!("Tax ID: {tax_id}"));
    }

    c.text_right(right, PAGE_H - MARGIN, 22.0, true, "INVOICE");
    c.text_right(right, PAGE_H - MARGIN - 20.0, 10.0, false, &invoice.number);
    let status = match invoice.status.as_str() {
        "paid" => "PAID",
        "void" => "VOID",
        _ if invoice.due_at < chrono::Utc::now() => "OVERDUE",
        _ => "DUE",
    };
    c.text_right(right, PAGE_H - MARGIN - 34.0, 9.0, true, status);

    let mut yb = PAGE_H - MARGIN - 92.0;
    c.text(MARGIN, yb, 8.0, true, "BILLED TO");
    yb -= 12.0;
    c.text(MARGIN, yb, 10.0, false, customer_email);
    yb -= 22.0;
    c.text(
        MARGIN,
        yb,
        8.0,
        false,
        &format!("Issued {}", invoice.issued_at.format("%Y-%m-%d")),
    );
    c.text(
        MARGIN + 150.0,
        yb,
        8.0,
        false,
        &format!("Due {}", invoice.due_at.format("%Y-%m-%d")),
    );
    if let Some(paid) = invoice.paid_at {
        c.text(
            MARGIN + 300.0,
            yb,
            8.0,
            false,
            &format!("Paid {}", paid.format("%Y-%m-%d")),
        );
    }

    // table header
    let mut ty = yb - 30.0;
    c.rect(MARGIN, ty - 5.0, right - MARGIN, 18.0, 0.94);
    c.text(MARGIN + 6.0, ty, 8.0, true, "DESCRIPTION");
    c.text_right(MARGIN + 360.0, ty, 8.0, true, "QTY");
    c.text_right(MARGIN + 445.0, ty, 8.0, true, "UNIT");
    c.text_right(right - 6.0, ty, 8.0, true, "AMOUNT");
    ty -= 22.0;

    for item in items {
        let desc: String = item.description.chars().take(64).collect();
        c.text(MARGIN + 6.0, ty, 9.0, false, &desc);
        c.text_right(MARGIN + 360.0, ty, 9.0, false, &item.quantity.to_string());
        c.text_right(
            MARGIN + 445.0,
            ty,
            9.0,
            false,
            &money(item.unit_price_cents, &invoice.currency),
        );
        c.text_right(
            right - 6.0,
            ty,
            9.0,
            false,
            &money(item.amount_cents, &invoice.currency),
        );
        if let (Some(a), Some(b)) = (item.period_start, item.period_end) {
            c.text(
                MARGIN + 6.0,
                ty - 10.0,
                7.5,
                false,
                &format!("{} to {}", a.format("%Y-%m-%d"), b.format("%Y-%m-%d")),
            );
            ty -= 10.0;
        }
        ty -= 20.0;
        if ty < 220.0 {
            break;
        }
    }

    c.line(MARGIN, ty + 6.0, right);
    ty -= 8.0;

    let mut total_row = |label: &str, value: i64, bold: bool, y: &mut f32, c: &mut Canvas| {
        c.text_right(MARGIN + 445.0, *y, 9.0, bold, label);
        c.text_right(right - 6.0, *y, 9.0, bold, &money(value, &invoice.currency));
        *y -= 16.0;
    };
    total_row("Subtotal", invoice.subtotal_cents, false, &mut ty, &mut c);
    if invoice.tax_cents != 0 {
        total_row(
            &format!(
                "{} ({} %)",
                cfg.tax_label,
                invoice.tax_rate_bp as f64 / 100.0
            ),
            invoice.tax_cents,
            false,
            &mut ty,
            &mut c,
        );
    }
    total_row("Total", invoice.total_cents, true, &mut ty, &mut c);

    let note = format!(
        "Payment due by {}. Reference the invoice number with your transfer.",
        invoice.due_at.format("%Y-%m-%d")
    );
    c.text(MARGIN, 120.0, 8.0, false, &note);
    if let Some(extra) = &invoice.notes {
        c.text(
            MARGIN,
            108.0,
            8.0,
            false,
            &extra.chars().take(120).collect::<String>(),
        );
    }
    c.text(
        MARGIN,
        60.0,
        7.5,
        false,
        &format!("{} - {}", cfg.company_name, invoice.number),
    );

    build_pdf(&c.ops)
}
