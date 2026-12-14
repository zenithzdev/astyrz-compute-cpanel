//! Audit trail for Discord operations.
//!
//! Writes go to the dedicated `discord_audit_logs` table rather than the generic `audit_logs`:
//! recovery produces one row per member result, and keeping that volume out of the general audit
//! query keeps the admin audit page fast. Every mutation route and every terminal member outcome
//! writes here.

use astyrz_store::discord as store;
use sqlx::PgPool;
use uuid::Uuid;

pub struct Event<'a> {
    pub actor_id: Option<Uuid>,
    pub actor_role: Option<&'a str>,
    pub action: &'a str,
    pub job_id: Option<Uuid>,
    pub discord_account_id: Option<Uuid>,
    pub guild_id: Option<&'a str>,
    pub discord_user_id: Option<&'a str>,
    pub ip: Option<&'a str>,
    pub metadata: serde_json::Value,
}

pub async fn record(pool: &PgPool, event: Event<'_>) -> Result<(), astyrz_store::StoreError> {
    store::audit(
        pool,
        store::DiscordAuditEntry {
            actor_id: event.actor_id,
            actor_role: event.actor_role,
            action: event.action,
            job_id: event.job_id,
            discord_account_id: event.discord_account_id,
            guild_id: event.guild_id,
            discord_user_id: event.discord_user_id,
            ip: event.ip,
            metadata: event.metadata,
        },
    )
    .await
}

/// Audit failures must never fail the user's request. The API logs and continues.
pub async fn best_effort(pool: &PgPool, event: Event<'_>) {
    if let Err(e) = record(pool, event).await {
        tracing::error!(error = %e, "could not write the Discord audit entry");
    }
}
