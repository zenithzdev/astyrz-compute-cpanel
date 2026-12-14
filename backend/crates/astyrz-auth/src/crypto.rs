//! AEAD encryption for secrets at rest (Proxmox API token secrets, TOTP secrets).
//!
//! AES-256-GCM with a random 96-bit nonce prefixed to the ciphertext. The key comes from the
//! environment (`ASTYRZ_SECRET_KEY`, base64 or hex, 32 bytes) and never leaves this module —
//! no API response may contain a decrypted node credential.

use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{AeadCore, Aes256Gcm, Nonce};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct SecretBox {
    cipher: Aes256Gcm,
}

impl std::fmt::Debug for SecretBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print key material, not even a fingerprint.
        f.write_str("SecretBox(<redacted>)")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("the secret key must be 32 bytes (got {0})")]
    BadKeyLength(usize),
    #[error("the secret key is not valid base64 or hex")]
    BadKeyEncoding,
    #[error("decryption failed (wrong key or tampered ciphertext)")]
    Decrypt,
    #[error("ciphertext is too short to contain a nonce")]
    TooShort,
}

impl SecretBox {
    /// 32 raw bytes.
    pub fn from_key_bytes(key: &[u8]) -> Result<Self, CryptoError> {
        if key.len() != 32 {
            return Err(CryptoError::BadKeyLength(key.len()));
        }
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| CryptoError::BadKeyEncoding)?;
        Ok(Self { cipher })
    }

    /// Accepts 64 hex chars or base64 (44/43 chars) — whichever the operator pasted.
    pub fn from_env_value(raw: &str) -> Result<Self, CryptoError> {
        let raw = raw.trim();
        use base64::Engine;
        let bytes = if raw.len() == 64 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
            hex::decode(raw).map_err(|_| CryptoError::BadKeyEncoding)?
        } else {
            base64::engine::general_purpose::STANDARD
                .decode(raw)
                .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(raw))
                .map_err(|_| CryptoError::BadKeyEncoding)?
        };
        Self::from_key_bytes(&bytes)
    }

    /// Returns `nonce || ciphertext`.
    pub fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ct = self
            .cipher
            .encrypt(&nonce, plaintext)
            .map_err(|_| CryptoError::Decrypt)?;
        let mut out = Vec::with_capacity(12 + ct.len());
        out.extend_from_slice(nonce.as_slice());
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// Plaintext is zeroized on drop.
    pub fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        if sealed.len() < 13 {
            return Err(CryptoError::TooShort);
        }
        let (nonce_bytes, ct) = sealed.split_at(12);
        let nonce = Nonce::from_slice(nonce_bytes);
        let pt = self
            .cipher
            .decrypt(nonce, ct)
            .map_err(|_| CryptoError::Decrypt)?;
        Ok(Zeroizing::new(pt))
    }

    pub fn open_string(&self, sealed: &[u8]) -> Result<Zeroizing<String>, CryptoError> {
        let bytes = self.open(sealed)?;
        let s = String::from_utf8(bytes.to_vec()).map_err(|_| CryptoError::Decrypt)?;
        Ok(Zeroizing::new(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SecretBox {
        SecretBox::from_key_bytes(&[42u8; 32]).unwrap()
    }

    #[test]
    fn round_trip() {
        let b = key();
        let secret = b"root@pam!astyrz=9f0c1d2e-aaaa-bbbb-cccc-0123456789ab";
        let sealed = b.seal(secret).unwrap();
        assert_ne!(
            &sealed[12..],
            secret.as_slice(),
            "ciphertext must not equal plaintext"
        );
        assert_eq!(b.open(&sealed).unwrap().as_slice(), secret);
        assert_eq!(
            b.open_string(&sealed).unwrap().as_str(),
            std::str::from_utf8(secret).unwrap()
        );
    }

    #[test]
    fn nonces_are_unique_per_seal() {
        let b = key();
        let a1 = b.seal(b"same").unwrap();
        let a2 = b.seal(b"same").unwrap();
        assert_ne!(a1[..12], a2[..12]);
        assert_ne!(a1, a2);
    }

    #[test]
    fn wrong_key_fails() {
        let sealed = key().seal(b"secret").unwrap();
        let other = SecretBox::from_key_bytes(&[43u8; 32]).unwrap();
        assert!(matches!(other.open(&sealed), Err(CryptoError::Decrypt)));
    }

    #[test]
    fn tampering_fails() {
        let b = key();
        let mut sealed = b.seal(b"secret").unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 0x01;
        assert!(matches!(b.open(&sealed), Err(CryptoError::Decrypt)));

        // Flipping a nonce byte must also fail (GCM authenticates the nonce via the tag).
        let mut sealed2 = b.seal(b"secret").unwrap();
        sealed2[0] ^= 0x01;
        assert!(matches!(b.open(&sealed2), Err(CryptoError::Decrypt)));
    }

    #[test]
    fn short_ciphertext_is_rejected_not_panicking() {
        let b = key();
        assert!(matches!(b.open(b""), Err(CryptoError::TooShort)));
        assert!(matches!(b.open(&[0u8; 12]), Err(CryptoError::TooShort)));
    }

    #[test]
    fn key_parsing_accepts_hex_and_base64_and_rejects_junk() {
        let hex_key = "aa".repeat(32);
        assert!(SecretBox::from_env_value(&hex_key).is_ok());

        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
        assert!(SecretBox::from_env_value(&b64).is_ok());

        assert!(matches!(
            SecretBox::from_env_value("too-short"),
            Err(CryptoError::BadKeyEncoding) | Err(CryptoError::BadKeyLength(_))
        ));
        // 64 chars but not hex -> tries base64, which fails on the non-base64 chars.
        assert!(SecretBox::from_env_value(&"z".repeat(64)).is_err());
    }

    #[test]
    fn debug_never_leaks_the_key() {
        let s = format!("{:?}", key());
        assert_eq!(s, "SecretBox(<redacted>)");
    }
}
