//! Persistence layer for Astyrz Compute.
//!
//! Shared database access and migration entry points. Some routes also use the pool
//! directly; enforce ownership both in SQL and in the API tenant guard.

pub mod allowlist;
pub mod backups;
pub mod billing;
pub mod discord;
pub mod error;
pub mod ipam;
pub mod jobs;
pub mod models;
pub mod nodes;
pub mod operations;
pub mod platform;
pub mod tickets;
pub mod users;
pub mod vms;
pub mod vps_sections;

pub use error::StoreError;
pub use models::*;

use sqlx::postgres::{PgPoolOptions, PgRow};
use sqlx::{PgPool, Postgres, Transaction};

/// Pool + migration entry point.
#[derive(Clone)]
pub struct Db {
    pool: PgPool,
}

impl Db {
    /// Test fixtures may reset tables. Validate the actual database, never its DSN
    /// (a username, hostname, or password could contain the word "test").
    pub async fn assert_test_database(&self) -> Result<(), StoreError> {
        let name: String = sqlx::query_scalar("select current_database()")
            .fetch_one(&self.pool)
            .await?;
        if !name.ends_with("_test")
            || std::env::var("ASTYRZ_DISPOSABLE_TEST_DB").as_deref() != Ok("1")
        {
            return Err(StoreError::Conflict("Integration tests require a disposable *_test database and ASTYRZ_DISPOSABLE_TEST_DB=1".into()));
        }
        Ok(())
    }

    pub async fn connect(url: &str, max_connections: u32) -> Result<Self, StoreError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .min_connections(1)
            .acquire_timeout(std::time::Duration::from_secs(10))
            .connect(url)
            .await?;
        Ok(Self { pool })
    }

    /// Runs `migrations/` in order. Idempotent; safe to call on every boot.
    pub async fn migrate(&self) -> Result<(), StoreError> {
        sqlx::migrate!("../../migrations").run(&self.pool).await?;
        Ok(())
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn ping(&self) -> Result<(), StoreError> {
        sqlx::query("select 1").execute(&self.pool).await?;
        Ok(())
    }

    pub async fn begin(&self) -> Result<Transaction<'static, Postgres>, StoreError> {
        Ok(self.pool.begin().await?)
    }
}

/// Rows that can be built from a dynamic query without compile-time SQL checking.
/// (The workspace has no live database at build time, so `query_as!` is not usable.)
pub trait FromPgRow: Sized {
    fn from_row(row: &PgRow) -> Result<Self, StoreError>;
}
