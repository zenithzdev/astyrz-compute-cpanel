//! Provider error type.
//!
//! Distinguishes "the customer asked for something impossible" from "the hypervisor is
//! broken", because the first is a 4xx and the second must page someone.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("hypervisor authentication failed")]
    Unauthorized,

    #[error("The requested resource was not found on the hypervisor.")]
    NotFound(String),

    #[error("The hypervisor rejected the request (HTTP {status}).")]
    Api { status: u16, message: String },

    #[error("Could not reach the hypervisor.")]
    Transport(String),

    #[error("the hypervisor did not answer within {0:?}")]
    Timeout(std::time::Duration),

    #[error("Unexpected response from the hypervisor.")]
    Decode(String),

    #[error("The VM is locked by another task.")]
    Locked(String),

    #[error("the operation is not supported on this node")]
    Unsupported(String),
}

impl ProviderError {
    /// Message safe to return to an operator or store in an operation result.
    ///
    /// Provider response bodies and parsing details can contain guest names, request data or
    /// implementation details. Keep those values available to the provider for classification,
    /// but never let them cross the API boundary.
    pub fn public_message(&self) -> &'static str {
        match self {
            ProviderError::Unauthorized => "The panel could not authenticate with the hypervisor.",
            ProviderError::NotFound(_) => "The requested resource was not found on the hypervisor.",
            ProviderError::Api { status, .. } if *status == 403 => {
                "The hypervisor denied this request."
            }
            ProviderError::Api { .. } => "The hypervisor rejected the request.",
            ProviderError::Transport(_) => "The hypervisor could not be reached.",
            ProviderError::Timeout(_) => "The hypervisor did not respond in time.",
            ProviderError::Decode(_) => "The hypervisor returned an invalid response.",
            ProviderError::Locked(_) => "The server is locked by another task.",
            ProviderError::Unsupported(_) => "That operation is not supported on this node.",
        }
    }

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

#[cfg(test)]
mod tests {
    use super::ProviderError;

    #[test]
    fn unsupported_details_are_not_in_display_or_public_message() {
        let secret = "provider detail with token";
        let error = ProviderError::Unsupported(secret.into());
        assert!(!error.to_string().contains(secret));
        assert!(!error.public_message().contains(secret));
    }
}
