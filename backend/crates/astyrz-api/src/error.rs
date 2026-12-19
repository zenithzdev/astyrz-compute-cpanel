//! One error shape for the whole API.
//!
//! The client gets `{ "error": { "code", "message", "request_id", "details"? } }`. SQL text,
//! provider tokens and backtraces never cross this boundary — the real error is logged with
//! the request id, and the client is only given that id.

use astyrz_core::validation::ValidationError;
use astyrz_proxmox::ProviderError;
use astyrz_store::StoreError;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::json;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub details: Option<serde_json::Value>,
}

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: ErrorInner,
}

#[derive(Debug, Serialize)]
struct ErrorInner {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<serde_json::Value>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn unauthenticated() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "UNAUTHENTICATED",
            "Sign in to continue.",
        )
    }

    pub fn forbidden() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "You do not have access to that.",
        )
    }

    pub fn not_found() -> Self {
        // Deliberately indistinguishable from "exists but is not yours": a 404 for both
        // prevents an attacker from probing VM ids across tenants.
        Self::new(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "That resource could not be found.",
        )
    }

    pub fn validation(errors: Vec<ValidationError>) -> Self {
        let details = errors
            .iter()
            .map(|e| json!({ "field": e.field, "message": e.message }))
            .collect::<Vec<_>>();
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION",
            "Some fields need attention.",
        )
        .with_details(json!(details))
    }

    pub fn validation_one(field: &str, message: impl Into<String>) -> Self {
        Self::validation(vec![ValidationError::new(field, message)])
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "CONFLICT", message)
    }

    pub fn busy(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "OPERATION_IN_PROGRESS", message)
    }

    pub fn rate_limited(retry_after: u64) -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            "Too many requests. Try again shortly.",
        )
        .with_details(json!({ "retry_after_secs": retry_after }))
    }

    pub fn internal(context: &str, _err: impl std::fmt::Display) -> Self {
        // SQL error details and upstream bodies can contain credentials or user input.
        tracing::error!(context, "internal error");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL",
            "Something went wrong on our side.",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let retry = self
            .details
            .as_ref()
            .and_then(|d| d["retry_after_secs"].as_u64());
        let body = ErrorBody {
            error: ErrorInner {
                code: self.code,
                message: self.message,
                details: self.details,
            },
        };
        let mut res = (self.status, Json(body)).into_response();
        if let Some(seconds) = retry {
            res.headers_mut()
                .insert(axum::http::header::RETRY_AFTER, seconds.max(1).into());
        }
        res
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::NotFound { .. } => ApiError::not_found(),
            StoreError::RequestExists => ApiError::new(
                StatusCode::CONFLICT,
                "REQUEST_EXISTS",
                "A request of this kind is already waiting for review.",
            ),
            StoreError::PoolExhausted => ApiError::new(
                StatusCode::CONFLICT,
                "POOL_EXHAUSTED",
                "There are not enough free addresses in that range.",
            ),
            StoreError::Conflict(m) | StoreError::Busy(m) => {
                // Store conflict strings are deliberately authored as stable, user-facing
                // messages. Database/provider failures are handled by the arms below.
                ApiError::conflict(m)
            }
            StoreError::Quota(v) => {
                ApiError::new(StatusCode::PAYMENT_REQUIRED, v.code(), v.message())
            }
            StoreError::Decode(m) => ApiError::internal("store decode", m),
            other => {
                if other.is_active_operation_conflict() {
                    ApiError::busy("Another operation is already running on this VM.")
                } else {
                    ApiError::internal("store", other)
                }
            }
        }
    }
}

impl From<ProviderError> for ApiError {
    fn from(e: ProviderError) -> Self {
        if e.is_state_conflict() {
            return ApiError::conflict("The server is already in the requested state.");
        }
        let status = StatusCode::from_u16(e.http_status()).unwrap_or(StatusCode::BAD_GATEWAY);
        ApiError::new(status, e.code(), e.public_message())
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        ApiError::internal("sqlx", e)
    }
}

impl From<astyrz_discord::DiscordError> for ApiError {
    fn from(e: astyrz_discord::DiscordError) -> Self {
        use astyrz_discord::DiscordError as D;
        match e {
            D::NotConfigured => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "DISCORD_NOT_CONFIGURED",
                "Discord integration is not configured on this panel.",
            ),
            D::Conflict(_) => {
                ApiError::conflict("Discord operation conflicts with its current state.")
            }
            D::InvalidGrant | D::Unauthorized => ApiError::new(
                StatusCode::UNAUTHORIZED,
                "DISCORD_REAUTHORIZE",
                "Discord authorization is no longer valid. Reconnect your Discord account.",
            ),
            D::Forbidden(_) => ApiError::new(
                StatusCode::FORBIDDEN,
                "DISCORD_FORBIDDEN",
                "Discord denied the operation.",
            ),
            D::NotFound => ApiError::new(
                StatusCode::NOT_FOUND,
                "DISCORD_NOT_FOUND",
                "Discord could not find that guild, member or invite.",
            ),
            D::RateLimited { retry_after_ms, .. } => ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "DISCORD_RATE_LIMITED",
                "Discord is rate limiting this panel. Try again shortly.",
            )
            .with_details(json!({ "retry_after_secs": retry_after_ms.div_ceil(1000) })),
            D::Api { status, .. } => {
                tracing::warn!(status, "Discord API error");
                ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    "DISCORD_API_ERROR",
                    "Discord rejected the request.",
                )
            }
            D::Transport => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "DISCORD_UNAVAILABLE",
                "Discord could not be reached. Try again shortly.",
            ),
            D::Protocol(message) => {
                tracing::warn!(%message, "unexpected Discord response");
                ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    "DISCORD_PROTOCOL",
                    "Discord returned an unexpected response.",
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ApiError;
    use astyrz_proxmox::ProviderError;

    #[test]
    fn provider_details_never_cross_the_api_boundary() {
        let secret = "provider-response-with-sensitive-detail";
        let error = ApiError::from(ProviderError::Unsupported(secret.into()));
        assert!(!error.message.contains(secret));
        assert_eq!(
            error.message,
            "That operation is not supported on this node."
        );
    }

    #[test]
    fn provider_state_conflicts_use_a_generic_message() {
        let error = ApiError::from(ProviderError::Api {
            status: 400,
            message: "already running; token=do-not-return".into(),
        });
        assert_eq!(error.code, "CONFLICT");
        assert!(!error.message.contains("token"));
    }

    #[test]
    fn discord_upstream_messages_never_cross_the_api_boundary() {
        let error = ApiError::from(astyrz_discord::DiscordError::Api {
            status: 500,
            code: 42,
            message: "provider body with a secret".into(),
        });
        assert!(!error.message.contains("provider body"));
        assert!(!error.message.contains("secret"));
        assert_eq!(error.message, "Discord rejected the request.");
    }
}
