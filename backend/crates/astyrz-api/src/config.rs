//! Process configuration. Everything comes from the environment; there are no defaults for
//! secrets, and the process refuses to start rather than inventing one.

use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    pub bind: SocketAddr,
    pub database_url: String,
    pub database_pool: u32,
    pub redis_url: Option<String>,
    pub public_url: String,
    pub cookie_secure: bool,
    pub session_ttl_hours: i64,
    pub secret_key_file: PathBuf,
    pub secret_key_b64: Option<String>,
    pub console_ticket_ttl_secs: i64,
    pub static_dir: Option<PathBuf>,
    pub behind_proxy: bool,
    pub allow_registration: bool,
    /// When non-empty, only these addresses (or their domains) may sign up. Entries are
    /// compared case-insensitively: `ops@example.com`, `@example.com` or `example.com`.
    pub email_allowlist: Vec<String>,
    /// Delete non-allowlisted accounts that own nothing. Off by default: an operator-created
    /// customer also owns nothing until they deploy, and deleting those silently would be a
    /// data-loss bug.
    pub purge_unlisted: bool,
    pub task_timeout_secs: u64,
    /// Requests per minute allowed per client address for the API in general.
    pub rate_limit_per_min: u32,
    /// Stricter budget for `/api/v1/auth/*` (sign-in, TOTP, password reset).
    pub rate_limit_auth_per_min: u32,
}

fn switch(value: Option<String>, default: bool) -> bool {
    match value {
        Some(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        None => default,
    }
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());

        let database_url = get("DATABASE_URL")
            .ok_or_else(|| "DATABASE_URL is required (postgres://user:pass@host/db)".to_string())?;

        let bind: SocketAddr = get("ASTYRZ_BIND")
            .unwrap_or_else(|| "127.0.0.1:8443".to_string())
            .parse()
            .map_err(|e| format!("ASTYRZ_BIND is not a valid socket address: {e}"))?;

        let public_url = get("ASTYRZ_PUBLIC_URL").unwrap_or_else(|| {
            if bind.ip().is_loopback() {
                format!("http://{bind}")
            } else {
                format!("https://{bind}")
            }
        });

        let public = url::Url::parse(&public_url).map_err(|_| "Invalid ASTYRZ_PUBLIC_URL")?;
        if !matches!(public.scheme(), "http" | "https")
            || !public.username().is_empty()
            || public.password().is_some()
            || public.query().is_some()
            || public.fragment().is_some()
        {
            return Err(
                "ASTYRZ_PUBLIC_URL must be an HTTP(S) URL without credentials, query or fragment"
                    .into(),
            );
        }
        let cookie_secure = match get("ASTYRZ_COOKIE_SECURE").as_deref() {
            Some("0") | Some("false") => false,
            Some("1") | Some("true") => true,
            _ => public_url.starts_with("https://"),
        };

        Ok(Self {
            bind,
            database_url,
            database_pool: get("ASTYRZ_DB_POOL")
                .and_then(|v| v.parse().ok())
                .unwrap_or(16),
            redis_url: get("REDIS_URL"),
            public_url,
            cookie_secure,
            session_ttl_hours: get("ASTYRZ_SESSION_TTL_HOURS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(12 * 7)
                .clamp(1, 24 * 365),
            secret_key_file: get("ASTYRZ_KEY_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/etc/astyrz/panel.key")),
            secret_key_b64: get("ASTYRZ_SECRET_KEY"),
            console_ticket_ttl_secs: get("ASTYRZ_CONSOLE_TTL")
                .and_then(|v| v.parse().ok())
                .unwrap_or(60)
                .clamp(1, 300),
            static_dir: get("ASTYRZ_STATIC_DIR").map(PathBuf::from),
            behind_proxy: switch(get("ASTYRZ_BEHIND_PROXY"), false),
            allow_registration: switch(get("ASTYRZ_ALLOW_REGISTRATION"), true),
            purge_unlisted: switch(get("ASTYRZ_PURGE_UNLISTED"), false),
            email_allowlist: get("ASTYRZ_EMAIL_ALLOWLIST")
                .map(|v| {
                    v.split(',')
                        .map(|e| e.trim().trim_start_matches('@').to_ascii_lowercase())
                        .filter(|e| !e.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            task_timeout_secs: get("ASTYRZ_TASK_TIMEOUT")
                .and_then(|v| v.parse().ok())
                .unwrap_or(1800),
            rate_limit_per_min: get("ASTYRZ_RATE_LIMIT_PER_MIN")
                .and_then(|v| v.parse().ok())
                .unwrap_or(600),
            rate_limit_auth_per_min: get("ASTYRZ_RATE_LIMIT_AUTH_PER_MIN")
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
        })
    }

    /// Loads the 32-byte key from env, or from the key file, creating it on first run.
    pub fn secret_key(&self) -> Result<[u8; 32], String> {
        if let Some(raw) = &self.secret_key_b64 {
            let b = astyrz_auth::SecretBox::from_env_value(raw)
                .map_err(|e| format!("ASTYRZ_SECRET_KEY is invalid: {e}"))?;
            // Re-parse to extract bytes: SecretBox deliberately does not expose the key.
            let _ = b;
            return decode_key(raw);
        }
        match std::fs::read_to_string(&self.secret_key_file) {
            Ok(raw) => return decode_key(raw.trim()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Cannot read panel key: {e}")),
        }
        // First run: generate and persist with 0600.
        let mut key = [0u8; 32];
        use rand::RngCore;
        rand::rngs::OsRng.fill_bytes(&mut key);
        if let Some(parent) = self.secret_key_file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let encoded = hex::encode(key);
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&self.secret_key_file)
            .map_err(|e| format!("Cannot create panel key: {e}"))?;
        file.write_all(encoded.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|e| format!("Cannot persist panel key: {e}"))?;
        Ok(key)
    }
}

fn decode_key(raw: &str) -> Result<[u8; 32], String> {
    use base64::Engine;
    let trimmed = raw.trim();
    let bytes = if trimmed.len() == 64 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        hex::decode(trimmed).map_err(|e| e.to_string())?
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(trimmed)
            .map_err(|_| "the secret key is neither hex nor base64".to_string())?
    };
    if bytes.len() != 32 {
        return Err(format!(
            "the secret key must be 32 bytes, got {}",
            bytes.len()
        ));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_decoding_accepts_hex_and_base64() {
        let raw = [9u8; 32];
        assert_eq!(decode_key(&hex::encode(raw)).unwrap(), raw);

        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
        assert_eq!(decode_key(&b64).unwrap(), raw);
    }

    #[test]
    fn key_decoding_rejects_short_and_junk() {
        assert!(decode_key("abcd").is_err());
        assert!(decode_key(&"zz".repeat(32)).is_err());
    }
    fn cfg(list: &[&str]) -> Config {
        Config {
            bind: "127.0.0.1:0".parse().unwrap(),
            database_url: String::new(),
            database_pool: 1,
            redis_url: None,
            public_url: "http://localhost".into(),
            cookie_secure: false,
            session_ttl_hours: 1,
            secret_key_file: "k".into(),
            secret_key_b64: None,
            console_ticket_ttl_secs: 60,
            static_dir: None,
            behind_proxy: false,
            allow_registration: true,
            email_allowlist: list.iter().map(|s| s.to_ascii_lowercase()).collect(),
            purge_unlisted: false,
            task_timeout_secs: 60,
            rate_limit_per_min: 600,
            rate_limit_auth_per_min: 30,
        }
    }

    #[test]
    fn destructive_flags_require_explicit_opt_in() {
        for value in ["false", "0", "no", "typo"] {
            assert!(!switch(Some(value.into()), false));
        }
        assert!(!switch(None, false));
        assert!(switch(Some("true".into()), false));
    }

    #[test]
    fn empty_allowlist_allows_everyone() {
        assert!(cfg(&[]).email_allowed("anyone@example.com"));
    }

    #[test]
    fn exact_addresses_and_domains_are_matched_case_insensitively() {
        let c = cfg(&["ops@example.com", "astyrz.com"]);
        assert!(c.email_allowed("OPS@Example.com"));
        assert!(c.email_allowed("someone@astyrz.com"));
        assert!(!c.email_allowed("ops@example.org"));
        assert!(!c.email_allowed("evil@example.com"));
    }
}

impl Config {
    /// True when sign-up is open to this address. An empty allowlist means "anyone".
    pub fn email_allowed(&self, email: &str) -> bool {
        if self.email_allowlist.is_empty() {
            return true;
        }
        let addr = email.trim().to_ascii_lowercase();
        let domain = addr.rsplit('@').next().unwrap_or("");
        self.email_allowlist.iter().any(|entry| {
            if entry.contains('@') {
                entry == &addr
            } else {
                // A bare domain (or "@domain") allows everybody at that domain.
                entry == domain
            }
        })
    }
}
