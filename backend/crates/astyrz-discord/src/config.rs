//! Discord integration configuration.
//!
//! Configuration is optional: a panel that has never been given Discord credentials still boots
//! and simply reports `DISCORD_NOT_CONFIGURED` on the Discord routes. If *some* credentials are
//! present, all of them are required: a half-configured OAuth client is a deployment mistake that
//! should fail at boot, not the first time a customer clicks "Verify with Discord".

use std::time::Duration;

use crate::error::DiscordError;

#[derive(Clone)]
pub struct DiscordConfig {
    pub client_id: String,
    pub client_secret: String,
    pub bot_token: String,
    pub redirect_uri: String,
    pub api_base: String,
    pub oauth_base: String,
    pub batch_size: i64,
    pub max_attempts: i32,
    pub http_timeout: Duration,
}

impl std::fmt::Debug for DiscordConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordConfig")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("bot_token", &"<redacted>")
            .field("redirect_uri", &self.redirect_uri)
            .field("api_base", &self.api_base)
            .field("batch_size", &self.batch_size)
            .field("max_attempts", &self.max_attempts)
            .finish_non_exhaustive()
    }
}

impl DiscordConfig {
    pub fn from_env() -> Result<Option<Self>, String> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let get = |key: &str| {
            lookup(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };

        let client_id = get("DISCORD_CLIENT_ID");
        let client_secret = get("DISCORD_CLIENT_SECRET");
        let bot_token = get("DISCORD_BOT_TOKEN");

        if client_id.is_none() && client_secret.is_none() && bot_token.is_none() {
            return Ok(None);
        }

        let client_id = client_id
            .ok_or_else(|| "DISCORD_CLIENT_ID is required for Discord integration".to_string())?;
        let client_secret = client_secret.ok_or_else(|| {
            "DISCORD_CLIENT_SECRET is required for Discord integration".to_string()
        })?;
        let bot_token = bot_token
            .ok_or_else(|| "DISCORD_BOT_TOKEN is required for Discord integration".to_string())?;

        if !client_id.chars().all(|c| c.is_ascii_digit()) {
            return Err("DISCORD_CLIENT_ID must be the numeric application id".into());
        }

        let public_url = get("ASTYRZ_PUBLIC_URL").unwrap_or_else(|| "http://127.0.0.1:8443".into());
        let redirect_uri = get("DISCORD_REDIRECT_URI").unwrap_or_else(|| {
            format!(
                "{}/api/v1/discord/oauth/callback",
                public_url.trim_end_matches('/')
            )
        });

        let parsed = url::Url::parse(&redirect_uri)
            .map_err(|_| "DISCORD_REDIRECT_URI must be an absolute http(s) URL".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("DISCORD_REDIRECT_URI must be http or https".into());
        }

        let api_base = get("DISCORD_API_BASE")
            .unwrap_or_else(|| "https://discord.com/api/v10".into())
            .trim_end_matches('/')
            .to_string();
        let oauth_base = get("DISCORD_OAUTH_BASE")
            .unwrap_or_else(|| "https://discord.com".into())
            .trim_end_matches('/')
            .to_string();

        let batch_size = get("ASTYRZ_DISCORD_BATCH")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(5)
            .clamp(1, 25);
        let max_attempts = get("ASTYRZ_DISCORD_MAX_ATTEMPTS")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(5)
            .clamp(1, 10);
        let timeout_secs = get("ASTYRZ_DISCORD_TIMEOUT")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(15)
            .clamp(5, 60);

        Ok(Some(Self {
            client_id,
            client_secret,
            bot_token,
            redirect_uri,
            api_base,
            oauth_base,
            batch_size,
            max_attempts,
            http_timeout: Duration::from_secs(timeout_secs),
        }))
    }

    pub fn api(&self, path: &str) -> String {
        format!("{}{}", self.api_base, path)
    }

    pub fn oauth(&self, path: &str) -> String {
        format!("{}{}", self.oauth_base, path)
    }

    pub fn require(&self) -> Result<&Self, DiscordError> {
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn absent_configuration_is_not_an_error() {
        assert!(DiscordConfig::from_lookup(lookup(&[])).unwrap().is_none());
    }

    #[test]
    fn partial_configuration_fails_fast() {
        let err = DiscordConfig::from_lookup(lookup(&[("DISCORD_CLIENT_ID", "123")])).unwrap_err();
        assert!(err.contains("DISCORD_CLIENT_SECRET"));
    }

    #[test]
    fn redirect_defaults_to_the_api_callback_and_must_be_absolute() {
        let cfg = DiscordConfig::from_lookup(lookup(&[
            ("DISCORD_CLIENT_ID", "123456789012345678"),
            ("DISCORD_CLIENT_SECRET", "secret"),
            ("DISCORD_BOT_TOKEN", "bot"),
            ("ASTYRZ_PUBLIC_URL", "https://panel.example.com/"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            cfg.redirect_uri,
            "https://panel.example.com/api/v1/discord/oauth/callback"
        );

        assert!(DiscordConfig::from_lookup(lookup(&[
            ("DISCORD_CLIENT_ID", "123456789012345678"),
            ("DISCORD_CLIENT_SECRET", "secret"),
            ("DISCORD_BOT_TOKEN", "bot"),
            ("DISCORD_REDIRECT_URI", "not-a-url"),
        ]))
        .is_err());
    }

    #[test]
    fn debug_redacts_credentials() {
        let cfg = DiscordConfig::from_lookup(lookup(&[
            ("DISCORD_CLIENT_ID", "123456789012345678"),
            ("DISCORD_CLIENT_SECRET", "super-secret"),
            ("DISCORD_BOT_TOKEN", "bot-secret"),
        ]))
        .unwrap()
        .unwrap();
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("super-secret"));
        assert!(!rendered.contains("bot-secret"));
    }

    #[test]
    fn numeric_client_id_is_required() {
        let err = DiscordConfig::from_lookup(lookup(&[
            ("DISCORD_CLIENT_ID", "abc"),
            ("DISCORD_CLIENT_SECRET", "s"),
            ("DISCORD_BOT_TOKEN", "b"),
        ]))
        .unwrap_err();
        assert!(err.contains("numeric"));
    }
}
