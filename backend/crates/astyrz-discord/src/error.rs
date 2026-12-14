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

    #[error("Discord denied the operation: {0}")]
    Forbidden(String),

    #[error("the Discord resource was not found")]
    NotFound,

    #[error("Discord rate limit hit")]
    RateLimited { retry_after_ms: u64, global: bool },

    #[error("Discord API error {status} ({code}): {message}")]
    Api {
        status: u16,
        code: i32,
        message: String,
    },

    #[error("unexpected Discord response: {0}")]
    Protocol(String),

    #[error("{0}")]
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

    /// Message stored alongside the code. Never contains a token.
    pub fn safe_message(&self) -> String {
        match self {
            DiscordError::Api {
                status, message, ..
            } => {
                format!("Discord API {status}: {}", truncate(message, 240))
            }
            other => truncate(&other.to_string(), 240),
        }
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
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
