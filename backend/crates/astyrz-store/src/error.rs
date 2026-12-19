//! Store error type. Never leaks SQL text or column names to a client — the API maps this
//! to a generic 500 and logs the real error with the request id.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),

    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),

    #[error("{entity} not found")]
    NotFound { entity: &'static str },

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("a matching request is pending")]
    RequestExists,

    #[error("address pool exhausted")]
    PoolExhausted,

    #[error("plan quota exceeded: {0:?}")]
    Quota(astyrz_core::quota::QuotaViolation),

    #[error("{0} is already in progress")]
    Busy(String),

    #[error("invalid data from database: {0}")]
    Decode(String),
}

impl StoreError {
    pub fn not_found(entity: &'static str) -> Self {
        StoreError::NotFound { entity }
    }

    /// True when the unique index on `operations_one_active_per_vm` rejected the insert,
    /// i.e. another operation is already running for that VM.
    pub fn is_active_operation_conflict(&self) -> bool {
        match self {
            StoreError::Sqlx(sqlx::Error::Database(db)) => db
                .constraint()
                .map(|c| c == "operations_one_active_per_vm")
                .unwrap_or(false),
            _ => false,
        }
    }
}
