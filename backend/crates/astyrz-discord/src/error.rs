//! Discord errors.
//!
//! The variants are the only thing the pull engine needs to branch on. Token material is never
//! included in an error, and the `Display` implementations are safe to log.

use thiserror::Error;

#[derive(Debug, Error, Clone)]
pub enum DiscordError {
    #[error("Discord integration is not configured")]
    NotConfigured,

    #[error("Discord transport error")]
    Transport,

    #[error("the Discord access token is no longer valid")]
    Unauthorized,

    #[error("the Discord authorization was revoked or expired")]
    InvalidGrant,

    #[error("Discord denied the operation")]
    Forbidden(String),

    #[error("the Discord resource was not found")]
    NotFound,

    #[error("Discord rate limit hit")]
    RateLimited { retry_after_ms: u64, global: bool },

    #[error("Discord API rejected the request")]
    Api {
        status: u16,
        code: i32,
        message: String,
    },

    #[error("unexpected Discord response")]
    Protocol(String),

    #[error("Discord operation conflict")]
    Conflict(String),
}

impl DiscordError {
    pub fn retry_after(&self) -> Option<std::time::Duration> {
        match self {
            DiscordError::RateLimited { retry_after_ms, .. } => {
                Some(std::time::Duration::from_millis(*retry_after_ms))
            }
            _ => None,
        }
    }

    /// A rate limit, a transport failure and a 5xx are worth retrying with backoff. Everything
    /// else is a durable answer from Discord.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            DiscordError::RateLimited { .. }
                | DiscordError::Transport
                | DiscordError::Api {
                    status: 500..=599,
                    ..
                }
        )
    }

    /// Short, stable code persisted in `discord_recovery_results.error_code`.
    pub fn code(&self) -> &'static str {
        match self {
            DiscordError::NotConfigured => "discord_not_configured",
            DiscordError::Transport => "transport_error",
            DiscordError::Unauthorized => "unauthorized",
            DiscordError::InvalidGrant => "invalid_grant",
            DiscordError::Forbidden(_) => "forbidden",
            DiscordError::NotFound => "not_found",
            DiscordError::RateLimited { .. } => "rate_limited",
            DiscordError::Api { .. } => "discord_api_error",
            DiscordError::Protocol(_) => "protocol_error",
            DiscordError::Conflict(_) => "conflict",
        }
    }

    /// Stable message stored alongside the code. Upstream response bodies are deliberately not
    /// persisted: they may contain request details, provider implementation text or user data.
    pub fn safe_message(&self) -> String {
        match self {
            DiscordError::NotConfigured => "Discord integration is not configured.".into(),
            DiscordError::Transport => "Discord could not be reached.".into(),
            DiscordError::Unauthorized | DiscordError::InvalidGrant => {
                "Discord authorization is no longer valid.".into()
            }
            DiscordError::Forbidden(_) => "Discord denied the operation.".into(),
            DiscordError::NotFound => "The Discord resource was not found.".into(),
            DiscordError::RateLimited { .. } => "Discord rate limited the operation.".into(),
            DiscordError::Api { .. } => "Discord rejected the request.".into(),
            DiscordError::Protocol(_) => "Discord returned an unexpected response.".into(),
            DiscordError::Conflict(_) => {
                "The Discord operation conflicts with current state.".into()
            }
        }
    }
}

impl From<reqwest::Error> for DiscordError {
    fn from(_: reqwest::Error) -> Self {
        DiscordError::Transport
    }
}

impl From<sqlx::Error> for DiscordError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "discord persistence error");
        DiscordError::Protocol("persistence error".into())
    }
}

impl From<astyrz_store::StoreError> for DiscordError {
    fn from(e: astyrz_store::StoreError) -> Self {
        match e {
            astyrz_store::StoreError::NotFound { .. } => DiscordError::NotFound,
            astyrz_store::StoreError::Conflict(message) => DiscordError::Conflict(message),
            astyrz_store::StoreError::Busy(message) => DiscordError::Conflict(message),
            other => {
                tracing::error!(error = %other, "discord persistence error");
                DiscordError::Protocol("persistence error".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DiscordError;

    #[test]
    fn upstream_details_are_redacted_from_display_and_persistence() {
        let secret = "discord-provider-body-with-secret";
        let error = DiscordError::Api {
            status: 500,
            code: 7,
            message: secret.into(),
        };
        assert!(!error.to_string().contains(secret));
        assert!(!error.safe_message().contains(secret));
        assert_eq!(error.safe_message(), "Discord rejected the request.");
    }
}
