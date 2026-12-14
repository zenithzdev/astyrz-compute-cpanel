//! Argon2id password hashing.
//!
//! Parameters are the OWASP baseline for Argon2id (m=19456 KiB, t=2, p=1). The hash string
//! carries its own parameters, so raising them later does not invalidate existing hashes —
//! `needs_rehash` tells the caller when to upgrade on next successful login.

use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Algorithm, Argon2, Params, Version,
};
use rand::rngs::OsRng;

const MEMORY_KIB: u32 = 19_456;
const ITERATIONS: u32 = 2;
const PARALLELISM: u32 = 1;

fn hasher() -> Argon2<'static> {
    let params = Params::new(MEMORY_KIB, ITERATIONS, PARALLELISM, None)
        .expect("static Argon2 parameters are valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

pub fn hash_password(plain: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    hasher()
        .hash_password(plain.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("password hashing failed: {e}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordVerify {
    Ok,
    Wrong,
    /// Stored hash is malformed — treat as a failure, but log it separately.
    Malformed,
}

pub fn verify_password(plain: &str, stored: &str) -> PasswordVerify {
    let parsed = match PasswordHash::new(stored) {
        Ok(p) => p,
        Err(_) => return PasswordVerify::Malformed,
    };
    match hasher().verify_password(plain.as_bytes(), &parsed) {
        Ok(()) => PasswordVerify::Ok,
        Err(_) => PasswordVerify::Wrong,
    }
}

/// True when the stored hash uses weaker parameters than the current policy.
pub fn needs_rehash(stored: &str) -> bool {
    match PasswordHash::new(stored) {
        Ok(p) => {
            p.algorithm.as_str() != "argon2id"
                || i64::from(p.params.get_decimal("m").unwrap_or(0)) < i64::from(MEMORY_KIB)
                || i64::from(p.params.get_decimal("t").unwrap_or(0)) < i64::from(ITERATIONS)
        }
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let h = hash_password("correct horse battery staple").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert_eq!(
            verify_password("correct horse battery staple", &h),
            PasswordVerify::Ok
        );
        assert_eq!(verify_password("wrong", &h), PasswordVerify::Wrong);
    }

    #[test]
    fn hashes_are_salted() {
        let a = hash_password("same password").unwrap();
        let b = hash_password("same password").unwrap();
        assert_ne!(a, b);
        assert_eq!(verify_password("same password", &a), PasswordVerify::Ok);
        assert_eq!(verify_password("same password", &b), PasswordVerify::Ok);
    }

    #[test]
    fn malformed_hash_is_not_an_error_path() {
        assert_eq!(
            verify_password("x", "not-a-hash"),
            PasswordVerify::Malformed
        );
        assert_eq!(verify_password("x", ""), PasswordVerify::Malformed);
    }

    #[test]
    fn current_hashes_do_not_need_rehash() {
        let h = hash_password("whatever").unwrap();
        assert!(!needs_rehash(&h));
        assert!(needs_rehash("not-a-hash"));
    }

    #[test]
    fn the_live_param_set_is_at_least_owasp_baseline() {
        assert!(MEMORY_KIB >= 19_456);
        assert!(ITERATIONS >= 2);
    }
}
