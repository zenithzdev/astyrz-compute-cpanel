//! Provider error type.
//!
//! Distinguishes "the customer asked for something impossible" from "the hypervisor is
//! broken", because the first is a 4xx and the second must page someone.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("hypervisor authentication failed")]
    Unauthorized,

    #[error("not found: {0}")]
    NotFound(String),

    #[error("the hypervisor rejected the request: {status} {message}")]
    Api { status: u16, message: String },

    #[error("could not reach the hypervisor: {0}")]
    Transport(String),

    #[error("the hypervisor did not answer within {0:?}")]
    Timeout(std::time::Duration),

    #[error("unexpected response from the hypervisor: {0}")]
    Decode(String),

    #[error("the VM is locked by another task ({0})")]
    Locked(String),

    #[error("the operation is not supported on this node: {0}")]
    Unsupported(String),
}

impl ProviderError {
    /// Safe to retry without changing the outcome (network blip, 5xx, timeout).
    pub fn is_retryable(&self) -> bool {
        match self {
            ProviderError::Transport(_) | ProviderError::Timeout(_) => true,
            ProviderError::Api { status, .. } => *status >= 500 || *status == 429,
            _ => false,
        }
    }

    /// The VM already is in the requested state; not an error the user should see.
    pub fn is_state_conflict(&self) -> bool {
        match self {
            ProviderError::Api { status, message } => {
                *status == 400
                    && (message.contains("already running")
                        || message.contains("not running")
                        || message.contains("already stopped"))
            }
            _ => false,
        }
    }

    /// HTTP status the API should return for this provider failure.
    pub fn http_status(&self) -> u16 {
        match self {
            ProviderError::NotFound(_) => 404,
            ProviderError::Unauthorized => 502,
            ProviderError::Locked(_) => 409,
            ProviderError::Unsupported(_) => 400,
            ProviderError::Api { status, .. } if *status == 403 => 403,
            ProviderError::Api { status, .. } if *status == 400 => 400,
            _ => 502,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            ProviderError::Unauthorized => "PROVIDER_AUTH",
            ProviderError::NotFound(_) => "PROVIDER_NOT_FOUND",
            ProviderError::Api { .. } => "PROVIDER_REJECTED",
            ProviderError::Transport(_) => "PROVIDER_UNREACHABLE",
            ProviderError::Timeout(_) => "PROVIDER_TIMEOUT",
            ProviderError::Decode(_) => "PROVIDER_BAD_RESPONSE",
            ProviderError::Locked(_) => "VM_LOCKED",
            ProviderError::Unsupported(_) => "UNSUPPORTED",
        }
    }
}
