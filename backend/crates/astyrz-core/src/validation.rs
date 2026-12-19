//! Input validation shared by every layer.
//!
//! Validation happens in the API (for a fast 400 with a field name) and again in the store
//! for anything that reaches SQL. Nothing here depends on a database or a clock.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValidationError {
    pub field: String,
    pub message: String,
}

impl ValidationError {
    pub fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for ValidationError {}

/// RFC 1123 hostname: labels of `[a-z0-9]` with inner hyphens, 1..=63 each, total <=253.
pub fn hostname(raw: &str) -> Result<String, ValidationError> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s.len() > 253 {
        return Err(ValidationError::new(
            "hostname",
            "Hostname must be 1-253 characters",
        ));
    }
    for label in s.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(ValidationError::new(
                "hostname",
                "Each hostname label must be 1-63 characters",
            ));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(ValidationError::new(
                "hostname",
                "Hostname labels may not start or end with a hyphen",
            ));
        }
        if !label
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(ValidationError::new(
                "hostname",
                "Hostname may only contain letters, digits and hyphens",
            ));
        }
    }
    Ok(s)
}

/// Deliberately simple: one `@`, a dot in the domain, no whitespace, <=254 bytes.
/// Real verification is the email round-trip, not a regex.
pub fn email(raw: &str) -> Result<String, ValidationError> {
    let s = raw.trim().to_ascii_lowercase();
    if s.len() > 254 || s.len() < 3 {
        return Err(ValidationError::new(
            "email",
            "That email address is not valid",
        ));
    }
    if s.chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';'))
    {
        return Err(ValidationError::new(
            "email",
            "That email address is not valid",
        ));
    }
    let parts: Vec<&str> = s.split('@').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
        return Err(ValidationError::new(
            "email",
            "That email address is not valid",
        ));
    }
    if !parts[1].contains('.') || parts[1].starts_with('.') || parts[1].ends_with('.') {
        return Err(ValidationError::new(
            "email",
            "That email address is not valid",
        ));
    }
    Ok(s)
}

/// Length >= 12 and at least three of the four character classes. A blocklist of the
/// handful of passwords that actually show up in credential dumps is applied too — this is
/// not a substitute for a breach check but it stops the obvious.
pub fn password(raw: &str) -> Result<(), ValidationError> {
    const WEAK: &[&str] = &[
        "password",
        "password1",
        "qwertyuiop",
        "letmein123",
        "123456789012",
        "administrator",
        "minecraft123",
        "iloveyou123",
    ];
    if raw.chars().count() < 12 {
        return Err(ValidationError::new(
            "password",
            "Use at least 12 characters",
        ));
    }
    if raw.chars().count() > 256 {
        return Err(ValidationError::new(
            "password",
            "That password is too long",
        ));
    }
    let lower = raw.chars().any(|c| c.is_ascii_lowercase());
    let upper = raw.chars().any(|c| c.is_ascii_uppercase());
    let digit = raw.chars().any(|c| c.is_ascii_digit());
    let other = raw.chars().any(|c| !c.is_ascii_alphanumeric());
    let classes = [lower, upper, digit, other].iter().filter(|b| **b).count();
    if classes < 3 {
        return Err(ValidationError::new(
            "password",
            "Mix upper case, lower case, digits and symbols (at least three kinds)",
        ));
    }
    let lowered = raw.to_ascii_lowercase();
    if WEAK.iter().any(|w| lowered.contains(w)) {
        return Err(ValidationError::new(
            "password",
            "That password is too common",
        ));
    }
    Ok(())
}

/// OpenSSH public key: `<type> <base64> [comment]`, type from the supported set.
pub fn ssh_public_key(raw: &str) -> Result<String, ValidationError> {
    const TYPES: &[&str] = &[
        "ssh-ed25519",
        "ssh-rsa",
        "ecdsa-sha2-nistp256",
        "ecdsa-sha2-nistp384",
        "ecdsa-sha2-nistp521",
        "sk-ssh-ed25519@openssh.com",
    ];
    let line = raw.trim();
    if line.len() > 9216 || line.chars().any(|c| c.is_control() && c != '\t') {
        return Err(ValidationError::new(
            "public_key",
            "Provide exactly one key",
        ));
    }
    let mut it = line.split_whitespace();
    let ty = it.next().unwrap_or("");
    let body = it.next().unwrap_or("");
    if !TYPES.contains(&ty) {
        return Err(ValidationError::new(
            "public_key",
            "Unsupported key type (use ed25519, rsa or ecdsa)",
        ));
    }
    if body.len() < 32 || body.len() > 8192 {
        return Err(ValidationError::new(
            "public_key",
            "That key looks malformed",
        ));
    }
    if !body
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=')
    {
        return Err(ValidationError::new(
            "public_key",
            "That key is not valid base64",
        ));
    }
    Ok(line.to_string())
}

/// Pagination bounds. Defaults are fixed here so every list endpoint agrees.
pub const DEFAULT_PAGE_LIMIT: u32 = 25;
pub const MAX_PAGE_LIMIT: u32 = 100;

pub fn pagination(limit: Option<u32>, offset: Option<u64>) -> (u32, u64) {
    let limit = limit.unwrap_or(DEFAULT_PAGE_LIMIT).clamp(1, MAX_PAGE_LIMIT);
    (limit, offset.unwrap_or(0).min(i64::MAX as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostnames() {
        assert_eq!(hostname("MC-Node-01").unwrap(), "mc-node-01");
        assert!(hostname("riverflow-epyc-64.astyrz.com").is_ok());
        assert!(hostname("-bad").is_err());
        assert!(hostname("bad-").is_err());
        assert!(hostname("bad..name").is_err());
        assert!(hostname("bad name").is_err());
        assert!(hostname("").is_err());
        assert!(hostname(&"a".repeat(64)).is_err());
        assert!(hostname(&format!("{}.{}", "a".repeat(63), "b".repeat(63))).is_ok());
    }

    #[test]
    fn emails() {
        assert_eq!(email(" User@Example.COM ").unwrap(), "user@example.com");
        assert!(email("no-at-sign").is_err());
        assert!(email("a@b").is_err());
        assert!(email("a@@b.com").is_err());
        assert!(email("a b@c.com").is_err());
        assert!(email("a@.com").is_err());
    }

    #[test]
    fn passwords() {
        assert!(password("Correct-Horse-9").is_ok());
        assert!(password("short1A!").is_err()); // too short
        assert!(password("alllowercaseletters").is_err()); // one class
        assert!(password("Password123!").is_err()); // contains the blocklisted word
        assert!(password("MyPassword1234!").is_err()); // contains blocklisted "password"
        assert!(password("Aa1!Bb2@Cc3#").is_ok());
    }

    #[test]
    fn ssh_keys() {
        let k = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIH0dQ2v7Yl9pQk8lWz0nL8mVQ0Yxq3hKq7oP1s2T3u4V user@host";
        assert!(ssh_public_key(k).is_ok());
        assert!(ssh_public_key("ssh-ed25519 notbase64!!!! ").is_err());
        assert!(ssh_public_key("ssh-foo AAAAC3NzaC1lZDI1NTE5AAAAIH0dQ2v7Yl9pQk8l").is_err());
        assert!(ssh_public_key(&format!("{k}\n{k}")).is_err());
    }

    #[test]
    fn pagination_is_clamped() {
        assert_eq!(pagination(None, None), (DEFAULT_PAGE_LIMIT, 0));
        assert_eq!(pagination(Some(0), Some(5)), (1, 5));
        assert_eq!(pagination(Some(1_000), None), (MAX_PAGE_LIMIT, 0));
        assert_eq!(pagination(Some(50), Some(100)), (50, 100));
    }
}
