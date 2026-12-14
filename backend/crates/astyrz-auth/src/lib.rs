//! Authentication and secret handling for Astyrz Compute.
//!
//! Scope: password hashing, opaque session/token generation and hashing, TOTP (RFC 6238),
//! recovery codes, AEAD encryption for provider credentials at rest, and a Redis-backed
//! rate limiter. Nothing here performs I/O against Postgres; the API composes these pieces.

pub mod crypto;
pub mod password;
pub mod ratelimit;
pub mod token;
pub mod totp;

pub use crypto::SecretBox;
pub use password::{hash_password, verify_password, PasswordVerify};
pub use ratelimit::{RateLimitDecision, RateLimiter};
pub use token::{
    generate_api_token, generate_token, hash_token, sign_console_ticket, sign_console_ticket_with,
    verify_console_ticket, verify_console_ticket_with,
    ApiTokenParts,
};
pub use totp::{Totp, TotpSetup};
