//! TOTP (RFC 6238) with SHA-1, 6 digits, 30 s step, ±1 step skew.
//!
//! Implemented directly rather than pulled from a crate so it can be checked against the
//! RFC test vectors in `tests` — a second factor that is subtly wrong is worse than none.

use hmac::{Hmac, Mac};
use rand::RngCore;
use sha1::Sha1;
use subtle::ConstantTimeEq;

pub const DIGITS: u32 = 6;
pub const STEP_SECONDS: u64 = 30;
/// RFC 4226 recommended secret length.
pub const SECRET_BYTES: usize = 20;

#[derive(Debug, Clone)]
pub struct Totp {
    secret: Vec<u8>,
    skew: u32,
}

#[derive(Debug, Clone)]
pub struct TotpSetup {
    /// Base32 secret for manual entry / QR generation.
    pub secret_base32: String,
    /// `otpauth://` URL the frontend renders as a QR code.
    pub otpauth_url: String,
    pub recovery_codes: Vec<String>,
}

impl Totp {
    pub fn new(secret: Vec<u8>) -> Self {
        Self { secret, skew: 1 }
    }

    pub fn from_base32(s: &str) -> Option<Self> {
        let cleaned: String = s
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect::<String>()
            .to_ascii_uppercase();
        let secret = base32_decode(&cleaned)?;
        if secret.len() < 10 {
            return None;
        }
        Some(Self { secret, skew: 1 })
    }

    /// 6-digit code for a given unix time.
    pub fn code_at(&self, unix_seconds: u64) -> String {
        let counter = unix_seconds / STEP_SECONDS;
        let hash = self.hotp(counter);
        let offset = (hash[19] & 0x0f) as usize;
        let bin = ((u32::from(hash[offset]) & 0x7f) << 24)
            | (u32::from(hash[offset + 1]) << 16)
            | (u32::from(hash[offset + 2]) << 8)
            | u32::from(hash[offset + 3]);
        format!("{:06}", bin % 1_000_000)
    }

    pub fn now(&self) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.code_at(now)
    }

    /// Accepts the current step and `skew` steps either side (clock drift).
    pub fn verify(&self, code: &str) -> bool {
        self.verify_step(code).is_some()
    }

    /// Like [`Self::verify`], but returns the matched time step so the caller can record it
    /// and reject a later reuse of the same code (RFC 6238 section 5.2).
    pub fn verify_step(&self, code: &str) -> Option<i64> {
        let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        if code.len() != DIGITS as usize {
            return None;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.verify_step_at(code.as_str(), now)
    }

    pub fn verify_at(&self, code: &str, unix_seconds: u64) -> bool {
        self.verify_step_at(code, unix_seconds).is_some()
    }

    pub fn verify_step_at(&self, code: &str, unix_seconds: u64) -> Option<i64> {
        for delta in 0..=self.skew {
            for sign in [1i64, -1] {
                let step = unix_seconds as i64 / STEP_SECONDS as i64 + sign * i64::from(delta);
                if step < 0 {
                    continue;
                }
                let candidate = self.code_at(step as u64 * STEP_SECONDS);
                let same: bool = candidate.as_bytes().ct_eq(code.as_bytes()).into();
                if same {
                    return Some(step);
                }
            }
        }
        None
    }

    fn hotp(&self, counter: u64) -> [u8; 20] {
        let mut mac = Hmac::<Sha1>::new_from_slice(&self.secret).expect("hmac accepts any key");
        mac.update(&counter.to_be_bytes());
        let out = mac.finalize().into_bytes();
        let mut hash = [0u8; 20];
        hash.copy_from_slice(&out[..20]);
        hash
    }

    pub fn secret(&self) -> &[u8] {
        &self.secret
    }
}

pub fn generate_setup(account: &str, issuer: &str) -> TotpSetup {
    let mut secret = vec![0u8; SECRET_BYTES];
    rand::rngs::OsRng.fill_bytes(&mut secret);
    let secret_base32 = base32_encode(&secret);
    let otpauth_url = format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm=SHA1&digits={}&period={}",
        urlencode(issuer),
        urlencode(account),
        secret_base32,
        urlencode(issuer),
        DIGITS,
        STEP_SECONDS
    );
    TotpSetup {
        secret_base32,
        otpauth_url,
        recovery_codes: generate_recovery_codes(10),
    }
}

pub fn generate_recovery_codes(n: usize) -> Vec<String> {
    (0..n)
        .map(|_| {
            let mut b = [0u8; 5];
            rand::rngs::OsRng.fill_bytes(&mut b);
            let h = hex::encode(b);
            format!("{}-{}", &h[..5], &h[5..])
        })
        .collect()
}

fn urlencode(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            ' ' => "%20".to_string(),
            other => format!("%{:02X}", other as u32 & 0xff),
        })
        .collect()
}

const B32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for &b in data {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            let idx = ((buffer >> (bits - 5)) & 0x1f) as usize;
            out.push(B32[idx] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        let idx = ((buffer << (5 - bits)) & 0x1f) as usize;
        out.push(B32[idx] as char);
    }
    out
}

pub fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for c in s.chars() {
        let v = B32.iter().position(|&x| x as char == c)? as u32;
        buffer = (buffer << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push(((buffer >> (bits - 8)) & 0xff) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6238 Appendix B vectors use the ASCII secret "12345678901234567890".
    fn rfc_totp() -> Totp {
        Totp::new(b"12345678901234567890".to_vec())
    }

    #[test]
    fn rfc6238_sha1_vectors() {
        // The RFC lists 8-digit values; the first 6 of the truncated value are what we emit
        // after the same modulo, so compare against the published 6-digit prefixes.
        let t = rfc_totp();
        assert_eq!(t.code_at(59), "287082"); // T=59  -> 94287082
        assert_eq!(t.code_at(1_111_111_109), "081804"); // -> 07081804
        assert_eq!(t.code_at(1_111_111_111), "050471"); // -> 14050471
        assert_eq!(t.code_at(1_234_567_890), "005924"); // -> 89005924
        assert_eq!(t.code_at(2_000_000_000), "279037"); // -> 69279037
    }

    #[test]
    fn verify_accepts_current_and_neighbouring_steps_only() {
        let t = rfc_totp();
        let code = t.code_at(1_700_000_000);
        assert!(t.verify_at(&code, 1_700_000_000));
        assert!(t.verify_at(&code, 1_700_000_030)); // +1 step
        assert!(t.verify_at(&code, 1_699_999_970)); // -1 step
        assert!(!t.verify_at(&code, 1_700_000_300)); // +10 steps
        assert!(!t.verify_at("000000", 1_700_000_000));
        assert!(!t.verify_at("12345", 1_700_000_000)); // wrong length
        assert!(!t.verify_at("abcdef", 1_700_000_000)); // non numeric
    }

    #[test]
    fn verify_step_returns_the_matched_step_for_replay_checks() {
        let t = rfc_totp();
        let code = t.code_at(1_700_000_000);
        let own_step = 1_700_000_000 / 30;
        assert_eq!(t.verify_step_at(&code, 1_700_000_000), Some(own_step));
        // Within the ±1-step skew the code still matches, and the reported step is the
        // step the code was generated for — so a replay records the same step again.
        assert_eq!(t.verify_step_at(&code, 1_700_000_030), Some(own_step));
        assert_eq!(t.verify_step_at(&code, 1_699_999_970), Some(own_step));
        assert_eq!(t.verify_step_at(&code, 1_700_000_300), None);
        assert_eq!(t.verify_step_at("abcdef", 1_700_000_000), None);
    }

    #[test]
    fn base32_round_trip() {
        for secret in [
            b"12345678901234567890".to_vec(),
            vec![0u8; 20],
            vec![255u8; 20],
            (0u8..=19).collect::<Vec<_>>(),
        ] {
            let enc = base32_encode(&secret);
            let dec = base32_decode(&enc).expect("decodes");
            assert_eq!(dec, secret, "round trip failed for {enc}");
        }
    }

    #[test]
    fn setup_is_usable_and_url_is_well_formed() {
        let s = generate_setup("ops@astyrz.com", "Astyrz Compute");
        assert_eq!(s.secret_base32.len(), 32); // 20 bytes -> 32 base32 chars
        assert!(s
            .otpauth_url
            .starts_with("otpauth://totp/Astyrz%20Compute:ops%40astyrz.com?"));
        assert!(s.otpauth_url.contains("issuer=Astyrz%20Compute"));
        assert_eq!(s.recovery_codes.len(), 10);
        let t = Totp::from_base32(&s.secret_base32).expect("secret parses");
        assert!(t.verify(&t.now()));
    }

    #[test]
    fn from_base32_rejects_short_secrets() {
        assert!(Totp::from_base32("").is_none());
        assert!(Totp::from_base32("JBSWY3DP").is_none()); // 5 bytes
        assert!(Totp::from_base32("!!!notbase32!!!").is_none());
    }

    #[test]
    fn recovery_codes_are_unique() {
        let codes = generate_recovery_codes(50);
        let mut sorted = codes.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 50);
        assert!(codes.iter().all(|c| c.len() == 11 && c.contains('-')));
    }
}
