//! Discord identity, OAuth authorization and Member Pull persistence.
//!
//! This module owns every SQL statement that touches the `discord_*` tables. Two invariants are
//! enforced here rather than in handlers:
//!
//! 1. A Discord account can be linked to exactly one Astyrz account. Both unique constraints are
//!    part of the schema; the lookups below turn a violation into a friendly `Conflict` instead
//!    of a raw database error.
//! 2. A recovery job can only add a user who has an active `guilds.join` authorization, an
//!    explicit link-time consent and a per-guild consent. The candidate snapshot is one SQL
//!    `insert … select`, so there is no window in which a revoked account slips into a job.

use crate::error::StoreError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

// ---------------------------------------------------------------- accounts

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DiscordAccount {
    pub id: Uuid,
    pub user_id: Uuid,
    pub discord_user_id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub discriminator: Option<String>,
    pub avatar_hash: Option<String>,
    pub email: Option<String>,
    pub email_verified: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub struct NewDiscordAccount<'a> {
    pub user_id: Uuid,
    pub discord_user_id: &'a str,
    pub username: &'a str,
    pub global_name: Option<&'a str>,
    pub discriminator: Option<&'a str>,
    pub avatar_hash: Option<&'a str>,
    pub email: Option<&'a str>,
    pub email_verified: bool,
}

pub async fn find_account_by_user(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Option<DiscordAccount>, StoreError> {
    Ok(sqlx::query_as::<_, DiscordAccount>(
        "select id, user_id, discord_user_id, username, global_name, discriminator,
                avatar_hash, email, email_verified, created_at, updated_at
         from discord_accounts where user_id = $1",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn find_account_by_discord_id(
    pool: &PgPool,
    discord_user_id: &str,
) -> Result<Option<DiscordAccount>, StoreError> {
    Ok(sqlx::query_as::<_, DiscordAccount>(
        "select id, user_id, discord_user_id, username, global_name, discriminator,
                avatar_hash, email, email_verified, created_at, updated_at
         from discord_accounts where discord_user_id = $1",
    )
    .bind(discord_user_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn find_account_by_id(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<DiscordAccount>, StoreError> {
    Ok(sqlx::query_as::<_, DiscordAccount>(
        "select id, user_id, discord_user_id, username, global_name, discriminator,
                avatar_hash, email, email_verified, created_at, updated_at
         from discord_accounts where id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

/// Links (or refreshes the profile of) a Discord account.
///
/// Refuses both cross-account duplicate links and silently replacing the Discord account already
/// attached to this Astyrz account. The caller must disconnect first to switch accounts, which
/// keeps the audit trail unambiguous.
pub async fn link_account(
    pool: &PgPool,
    new: NewDiscordAccount<'_>,
) -> Result<DiscordAccount, StoreError> {
    if let Some(existing) = find_account_by_discord_id(pool, new.discord_user_id).await? {
        if existing.user_id != new.user_id {
            return Err(StoreError::Conflict(
                "This Discord account is already linked to another Astyrz account.".into(),
            ));
        }
    }

    if let Some(existing) = find_account_by_user(pool, new.user_id).await? {
        if existing.discord_user_id != new.discord_user_id {
            return Err(StoreError::Conflict(
                "This Astyrz account is already linked to a different Discord account. Disconnect it first."
                    .into(),
            ));
        }
        return Ok(sqlx::query_as::<_, DiscordAccount>(
            "update discord_accounts set
                 username = $2, global_name = $3, discriminator = $4, avatar_hash = $5,
                 email = $6, email_verified = $7, updated_at = now()
             where id = $1
             returning id, user_id, discord_user_id, username, global_name, discriminator,
                       avatar_hash, email, email_verified, created_at, updated_at",
        )
        .bind(existing.id)
        .bind(new.username)
        .bind(new.global_name)
        .bind(new.discriminator)
        .bind(new.avatar_hash)
        .bind(new.email)
        .bind(new.email_verified)
        .fetch_one(pool)
        .await?);
    }

    let result = sqlx::query_as::<_, DiscordAccount>(
        "insert into discord_accounts
             (user_id, discord_user_id, username, global_name, discriminator, avatar_hash,
              email, email_verified)
         values ($1, $2, $3, $4, $5, $6, $7, $8)
         returning id, user_id, discord_user_id, username, global_name, discriminator,
                   avatar_hash, email, email_verified, created_at, updated_at",
    )
    .bind(new.user_id)
    .bind(new.discord_user_id)
    .bind(new.username)
    .bind(new.global_name)
    .bind(new.discriminator)
    .bind(new.avatar_hash)
    .bind(new.email)
    .bind(new.email_verified)
    .fetch_one(pool)
    .await;

    match result {
        Ok(account) => Ok(account),
        Err(sqlx::Error::Database(db)) if db.is_unique_violation() => Err(StoreError::Conflict(
            "That Discord account is already linked.".into(),
        )),
        Err(e) => Err(e.into()),
    }
}

pub async fn delete_account(pool: &PgPool, account_id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from discord_accounts where id = $1")
        .bind(account_id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

// ---------------------------------------------------------------- oauth state

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OAuthState {
    pub id: Uuid,
    pub user_id: Uuid,
    pub pkce_verifier_enc: Vec<u8>,
    pub return_path: String,
    pub consent_granted: bool,
}

pub struct NewOAuthState<'a> {
    pub user_id: Uuid,
    pub state_hash: &'a [u8],
    pub pkce_verifier_enc: &'a [u8],
    pub return_path: &'a str,
    pub consent_granted: bool,
}

pub async fn create_oauth_state(pool: &PgPool, new: NewOAuthState<'_>) -> Result<Uuid, StoreError> {
    // A user with a dozen abandoned tabs should not accumulate verifiers forever.
    sqlx::query(
        "delete from discord_oauth_states
         where user_id = $1 and (consumed_at is not null or expires_at < now() - interval '1 hour')",
    )
    .bind(new.user_id)
    .execute(pool)
    .await?;

    let (id,): (Uuid,) = sqlx::query_as(
        "insert into discord_oauth_states
             (user_id, state_hash, pkce_verifier_enc, return_path, consent_granted, expires_at)
         values ($1, $2, $3, $4, $5, now() + interval '10 minutes')
         returning id",
    )
    .bind(new.user_id)
    .bind(new.state_hash)
    .bind(new.pkce_verifier_enc)
    .bind(new.return_path)
    .bind(new.consent_granted)
    .fetch_one(pool)
    .await?;
    Ok(id)
}

/// Single-use: the `consumed_at is null` guard means a replayed callback updates zero rows.
pub async fn take_oauth_state(
    pool: &PgPool,
    state_hash: &[u8],
) -> Result<Option<OAuthState>, StoreError> {
    Ok(sqlx::query_as::<_, OAuthState>(
        "update discord_oauth_states set consumed_at = now()
         where state_hash = $1 and consumed_at is null and expires_at > now()
         returning id, user_id, pkce_verifier_enc, return_path, consent_granted",
    )
    .bind(state_hash)
    .fetch_optional(pool)
    .await?)
}

// ---------------------------------------------------------------- authorization

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DiscordAuthorization {
    pub id: Uuid,
    pub discord_account_id: Uuid,
    pub scopes: Vec<String>,
    pub token_type: String,
    pub access_token_enc: Vec<u8>,
    pub refresh_token_enc: Option<Vec<u8>>,
    pub access_expires_at: DateTime<Utc>,
    pub refresh_expires_at: Option<DateTime<Utc>>,
    pub guilds_join: bool,
    pub consented_at: Option<DateTime<Utc>>,
    pub last_refreshed_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoke_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub struct NewAuthorization<'a> {
    pub access_token_enc: &'a [u8],
    pub refresh_token_enc: Option<&'a [u8]>,
    pub access_expires_at: DateTime<Utc>,
    pub refresh_expires_at: Option<DateTime<Utc>>,
    pub scopes: &'a [String],
    pub token_type: &'a str,
    pub guilds_join: bool,
    pub consented: bool,
}

pub async fn find_authorization(
    pool: &PgPool,
    account_id: Uuid,
) -> Result<Option<DiscordAuthorization>, StoreError> {
    Ok(sqlx::query_as::<_, DiscordAuthorization>(
        "select id, discord_account_id, scopes, token_type, access_token_enc, refresh_token_enc,
                access_expires_at, refresh_expires_at, guilds_join, consented_at,
                last_refreshed_at, revoked_at, revoke_reason, created_at, updated_at
         from discord_authorizations where discord_account_id = $1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn upsert_authorization(
    pool: &PgPool,
    account_id: Uuid,
    new: NewAuthorization<'_>,
) -> Result<DiscordAuthorization, StoreError> {
    Ok(sqlx::query_as::<_, DiscordAuthorization>(
        "insert into discord_authorizations
             (discord_account_id, scopes, token_type, access_token_enc, refresh_token_enc,
              access_expires_at, refresh_expires_at, guilds_join, consented_at)
         values ($1, $2, $3, $4, $5, $6, $7, $8,
                 case when $9 then now() else null end)
         on conflict (discord_account_id) do update set
             scopes = excluded.scopes,
             token_type = excluded.token_type,
             access_token_enc = excluded.access_token_enc,
             refresh_token_enc = coalesce(excluded.refresh_token_enc, discord_authorizations.refresh_token_enc),
             access_expires_at = excluded.access_expires_at,
             refresh_expires_at = coalesce(excluded.refresh_expires_at, discord_authorizations.refresh_expires_at),
             guilds_join = excluded.guilds_join,
             consented_at = case
                 when excluded.guilds_join and discord_authorizations.consented_at is not null
                     then discord_authorizations.consented_at
                 else excluded.consented_at end,
             revoked_at = null,
             revoke_reason = null,
             updated_at = now()
         returning id, discord_account_id, scopes, token_type, access_token_enc, refresh_token_enc,
                   access_expires_at, refresh_expires_at, guilds_join, consented_at,
                   last_refreshed_at, revoked_at, revoke_reason, created_at, updated_at",
    )
    .bind(account_id)
    .bind(new.scopes)
    .bind(new.token_type)
    .bind(new.access_token_enc)
    .bind(new.refresh_token_enc)
    .bind(new.access_expires_at)
    .bind(new.refresh_expires_at)
    .bind(new.guilds_join)
    .bind(new.consented)
    .fetch_one(pool)
    .await?)
}

pub struct RefreshedTokens<'a> {
    pub access_token_enc: &'a [u8],
    pub refresh_token_enc: Option<&'a [u8]>,
    pub access_expires_at: DateTime<Utc>,
    pub refresh_expires_at: Option<DateTime<Utc>>,
}

pub async fn update_tokens(
    pool: &PgPool,
    account_id: Uuid,
    t: RefreshedTokens<'_>,
) -> Result<(), StoreError> {
    sqlx::query(
        "update discord_authorizations set
             access_token_enc = $2,
             refresh_token_enc = coalesce($3, refresh_token_enc),
             access_expires_at = $4,
             refresh_expires_at = coalesce($5, refresh_expires_at),
             last_refreshed_at = now(),
             updated_at = now()
         where discord_account_id = $1",
    )
    .bind(account_id)
    .bind(t.access_token_enc)
    .bind(t.refresh_token_enc)
    .bind(t.access_expires_at)
    .bind(t.refresh_expires_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn mark_revoked(pool: &PgPool, account_id: Uuid, reason: &str) -> Result<(), StoreError> {
    sqlx::query(
        "update discord_authorizations set
             revoked_at = coalesce(revoked_at, now()), revoke_reason = $2, updated_at = now()
         where discord_account_id = $1",
    )
    .bind(account_id)
    .bind(reason)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- destinations / consent

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DiscordDestination {
    pub guild_id: String,
    pub name: String,
    pub invite_channel_id: Option<String>,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub async fn upsert_destination(
    pool: &PgPool,
    guild_id: &str,
    name: &str,
    invite_channel_id: Option<&str>,
    created_by: Option<Uuid>,
) -> Result<DiscordDestination, StoreError> {
    Ok(sqlx::query_as::<_, DiscordDestination>(
        "insert into discord_destinations (guild_id, name, invite_channel_id, created_by)
         values ($1, $2, $3, $4)
         on conflict (guild_id) do update set
             name = excluded.name,
             invite_channel_id = coalesce(excluded.invite_channel_id, discord_destinations.invite_channel_id),
             updated_at = now()
         returning guild_id, name, invite_channel_id, enabled, created_at, updated_at",
    )
    .bind(guild_id)
    .bind(name)
    .bind(invite_channel_id)
    .bind(created_by)
    .fetch_one(pool)
    .await?)
}

pub async fn list_destinations(pool: &PgPool) -> Result<Vec<DiscordDestination>, StoreError> {
    Ok(sqlx::query_as::<_, DiscordDestination>(
        "select guild_id, name, invite_channel_id, enabled, created_at, updated_at
         from discord_destinations order by name",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn find_destination(
    pool: &PgPool,
    guild_id: &str,
) -> Result<Option<DiscordDestination>, StoreError> {
    Ok(sqlx::query_as::<_, DiscordDestination>(
        "select guild_id, name, invite_channel_id, enabled, created_at, updated_at
         from discord_destinations where guild_id = $1",
    )
    .bind(guild_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn delete_destination(pool: &PgPool, guild_id: &str) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from discord_destinations where guild_id = $1")
        .bind(guild_id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn set_destination_enabled(
    pool: &PgPool,
    guild_id: &str,
    enabled: bool,
) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update discord_destinations set enabled = $2, updated_at = now() where guild_id = $1",
    )
    .bind(guild_id)
    .bind(enabled)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn count_jobs_for_guild(pool: &PgPool, guild_id: &str) -> Result<i64, StoreError> {
    let (count,): (i64,) =
        sqlx::query_as("select count(*) from discord_recovery_jobs where guild_id = $1")
            .bind(guild_id)
            .fetch_one(pool)
            .await?;
    Ok(count)
}

pub async fn set_consent(
    pool: &PgPool,
    account_id: Uuid,
    guild_id: &str,
    consent: bool,
) -> Result<(), StoreError> {
    if consent {
        sqlx::query(
            "insert into discord_guild_consents (discord_account_id, guild_id)
             values ($1, $2)
             on conflict (discord_account_id, guild_id) do update set
                 consented_at = now(), revoked_at = null",
        )
        .bind(account_id)
        .bind(guild_id)
        .execute(pool)
        .await?;
    } else {
        sqlx::query(
            "update discord_guild_consents set revoked_at = now()
             where discord_account_id = $1 and guild_id = $2 and revoked_at is null",
        )
        .bind(account_id)
        .bind(guild_id)
        .execute(pool)
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct GuildConsent {
    pub guild_id: String,
    pub consented_at: DateTime<Utc>,
}

pub async fn list_consents(
    pool: &PgPool,
    account_id: Uuid,
) -> Result<Vec<GuildConsent>, StoreError> {
    Ok(sqlx::query_as::<_, GuildConsent>(
        "select guild_id, consented_at from discord_guild_consents
         where discord_account_id = $1 and revoked_at is null order by consented_at desc",
    )
    .bind(account_id)
    .fetch_all(pool)
    .await?)
}

// ---------------------------------------------------------------- jobs

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct RecoveryJob {
    pub id: Uuid,
    pub guild_id: String,
    pub status: String,
    pub created_by: Option<Uuid>,
    pub batch_size: i32,
    pub total: i32,
    pub processed: i32,
    pub succeeded: i32,
    pub already_present: i32,
    pub failed: i32,
    pub skipped: i32,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub paused_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

const JOB_COLS: &str = "id, guild_id, status, created_by, batch_size, total, processed,
    succeeded, already_present, failed, skipped, last_error, created_at, started_at,
    finished_at, paused_at, updated_at";

/// Creates a job and freezes its candidate set.
///
/// The `insert … select` statements are the authorization boundary for the whole operation:
/// only accounts with an unrevoked `guilds.join` authorization, link-time consent and an active
/// per-guild consent become `pending`. Everything else is recorded as `skipped` with an explicit
/// reason so an administrator can see *why* a linked user will not be pulled.
pub async fn create_job(
    pool: &PgPool,
    guild_id: &str,
    created_by: Option<Uuid>,
    batch_size: i32,
) -> Result<RecoveryJob, StoreError> {
    let mut tx = pool.begin().await?;

    let destination = sqlx::query_as::<_, DiscordDestination>(
        "select guild_id, name, invite_channel_id, enabled, created_at, updated_at
         from discord_destinations where guild_id = $1 for update",
    )
    .bind(guild_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(destination) = destination else {
        return Err(StoreError::not_found("destination guild"));
    };
    if !destination.enabled {
        return Err(StoreError::Conflict(
            "That destination guild is disabled.".into(),
        ));
    }

    let active: Option<(Uuid,)> = sqlx::query_as(
        "select id from discord_recovery_jobs
         where guild_id = $1 and status in ('running','paused') limit 1",
    )
    .bind(guild_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((id,)) = active {
        return Err(StoreError::Busy(format!(
            "a recovery job is already active ({id})"
        )));
    }

    let (job_id,): (Uuid,) = sqlx::query_as(
        "insert into discord_recovery_jobs (guild_id, created_by, batch_size)
         values ($1, $2, $3) returning id",
    )
    .bind(guild_id)
    .bind(created_by)
    .bind(batch_size.clamp(1, 25))
    .fetch_one(&mut *tx)
    .await?;

    // 1. Fully eligible: live authorization + link-time consent + per-guild consent.
    sqlx::query(
        "insert into discord_recovery_results
             (job_id, discord_account_id, discord_user_id, username, status)
         select $1, a.id, a.discord_user_id, a.username, 'pending'
         from discord_accounts a
         join discord_authorizations z on z.discord_account_id = a.id
         join discord_guild_consents c
              on c.discord_account_id = a.id and c.guild_id = $2 and c.revoked_at is null
         where z.revoked_at is null
           and z.guilds_join
           and z.consented_at is not null
         on conflict (job_id, discord_user_id) do nothing",
    )
    .bind(job_id)
    .bind(guild_id)
    .execute(&mut *tx)
    .await?;

    // 2. Linked, but the authorization was revoked by the user or by Discord.
    sqlx::query(
        "insert into discord_recovery_results
             (job_id, discord_account_id, discord_user_id, username, status, error_code,
              error_message, processed_at)
         select $1, a.id, a.discord_user_id, a.username, 'skipped', 'authorization_revoked',
                'The user revoked Discord authorization.', now()
         from discord_accounts a
         join discord_authorizations z on z.discord_account_id = a.id
         where z.revoked_at is not null
         on conflict (job_id, discord_user_id) do nothing",
    )
    .bind(job_id)
    .execute(&mut *tx)
    .await?;

    // 3. Linked and authorized, but no consent for this specific destination.
    sqlx::query(
        "insert into discord_recovery_results
             (job_id, discord_account_id, discord_user_id, username, status, error_code,
              error_message, processed_at)
         select $1, a.id, a.discord_user_id, a.username, 'skipped', 'consent_required',
                'The user has not consented to join this guild.', now()
         from discord_accounts a
         join discord_authorizations z on z.discord_account_id = a.id
         where z.revoked_at is null
           and z.guilds_join
           and z.consented_at is not null
           and not exists (
               select 1 from discord_guild_consents c
               where c.discord_account_id = a.id and c.guild_id = $2 and c.revoked_at is null)
         on conflict (job_id, discord_user_id) do nothing",
    )
    .bind(job_id)
    .bind(guild_id)
    .execute(&mut *tx)
    .await?;

    // 4. Linked, but never granted (or later lost) the guild-join capability.
    sqlx::query(
        "insert into discord_recovery_results
             (job_id, discord_account_id, discord_user_id, username, status, error_code,
              error_message, processed_at)
         select $1, a.id, a.discord_user_id, a.username, 'skipped', 'authorization_missing',
                'The user has not authorized Astyrz to add them to servers.', now()
         from discord_accounts a
         left join discord_authorizations z on z.discord_account_id = a.id
         where z.id is null or not z.guilds_join or z.consented_at is null
         on conflict (job_id, discord_user_id) do nothing",
    )
    .bind(job_id)
    .execute(&mut *tx)
    .await?;

    let (total, skipped): (i64, i64) = sqlx::query_as(
        "select count(*), count(*) filter (where status = 'skipped')
         from discord_recovery_results where job_id = $1",
    )
    .bind(job_id)
    .fetch_one(&mut *tx)
    .await?;

    let job = sqlx::query_as::<_, RecoveryJob>(&format!(
        "update discord_recovery_jobs
         set total = $2, skipped = $3, started_at = now(), updated_at = now()
         where id = $1 returning {JOB_COLS}"
    ))
    .bind(job_id)
    .bind(total as i32)
    .bind(skipped as i32)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(job)
}

pub async fn get_job(pool: &PgPool, id: Uuid) -> Result<Option<RecoveryJob>, StoreError> {
    Ok(sqlx::query_as::<_, RecoveryJob>(&format!(
        "select {JOB_COLS} from discord_recovery_jobs where id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn active_job(pool: &PgPool, guild_id: &str) -> Result<Option<RecoveryJob>, StoreError> {
    Ok(sqlx::query_as::<_, RecoveryJob>(&format!(
        "select {JOB_COLS} from discord_recovery_jobs
         where guild_id = $1 and status in ('running','paused') order by created_at desc limit 1"
    ))
    .bind(guild_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn latest_job(
    pool: &PgPool,
    guild_id: Option<&str>,
) -> Result<Option<RecoveryJob>, StoreError> {
    Ok(sqlx::query_as::<_, RecoveryJob>(&format!(
        "select {JOB_COLS} from discord_recovery_jobs
         where ($1::text is null or guild_id = $1)
         order by created_at desc limit 1"
    ))
    .bind(guild_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list_jobs(pool: &PgPool, limit: i64) -> Result<Vec<RecoveryJob>, StoreError> {
    Ok(sqlx::query_as::<_, RecoveryJob>(&format!(
        "select {JOB_COLS} from discord_recovery_jobs
         order by created_at desc limit $1"
    ))
    .bind(limit.clamp(1, 100))
    .fetch_all(pool)
    .await?)
}

/// Idempotent pause / resume / cancel. Returns the current row in every case.
pub async fn transition(
    pool: &PgPool,
    id: Uuid,
    action: &str,
) -> Result<Option<RecoveryJob>, StoreError> {
    let mut tx = pool.begin().await?;
    let current = sqlx::query_as::<_, RecoveryJob>(&format!(
        "select {JOB_COLS} from discord_recovery_jobs where id = $1 for update"
    ))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(current) = current else {
        return Ok(None);
    };

    match action {
        "pause" if current.status == "running" => {
            sqlx::query(
                "update discord_recovery_jobs set status = 'paused', paused_at = now(),
                        updated_at = now() where id = $1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        "resume" if current.status == "paused" => {
            sqlx::query(
                "update discord_recovery_jobs set status = 'running', paused_at = null,
                        updated_at = now() where id = $1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        "cancel" if matches!(current.status.as_str(), "running" | "paused") => {
            sqlx::query(
                "update discord_recovery_jobs set status = 'cancelled', finished_at = now(),
                        updated_at = now() where id = $1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            // Anything claimed but not finished becomes a durable, explained skip.
            let cancelled = sqlx::query(
                "update discord_recovery_results
                 set status = 'skipped', error_code = 'cancelled',
                     error_message = 'The recovery job was cancelled.', processed_at = now()
                 where job_id = $1 and status in ('pending','processing')",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            sqlx::query(
                "update discord_recovery_jobs
                 set skipped = skipped + $2, processed = processed + $2, updated_at = now()
                 where id = $1",
            )
            .bind(id)
            .bind(cancelled as i32)
            .execute(&mut *tx)
            .await?;
        }
        _ => {}
    }

    let job = sqlx::query_as::<_, RecoveryJob>(&format!(
        "select {JOB_COLS} from discord_recovery_jobs where id = $1"
    ))
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(job))
}

pub async fn set_job_error(pool: &PgPool, id: Uuid, message: &str) -> Result<(), StoreError> {
    sqlx::query(
        "update discord_recovery_jobs set last_error = $2, updated_at = now() where id = $1",
    )
    .bind(id)
    .bind(message)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- results

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct RecoveryResult {
    pub id: Uuid,
    pub job_id: Uuid,
    pub discord_account_id: Option<Uuid>,
    pub discord_user_id: String,
    pub username: Option<String>,
    pub status: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub attempts: i32,
    pub next_attempt_at: DateTime<Utc>,
    pub processed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

const RESULT_COLS: &str = "id, job_id, discord_account_id, discord_user_id, username, status,
    error_code, error_message, attempts, next_attempt_at, processed_at, created_at";

pub async fn due_results(
    pool: &PgPool,
    job_id: Uuid,
    limit: i64,
) -> Result<Vec<RecoveryResult>, StoreError> {
    Ok(sqlx::query_as::<_, RecoveryResult>(&format!(
        "select {RESULT_COLS} from discord_recovery_results
         where job_id = $1 and status = 'pending' and next_attempt_at <= now()
         order by created_at limit $2"
    ))
    .bind(job_id)
    .bind(limit.clamp(1, 50))
    .fetch_all(pool)
    .await?)
}

/// Jobs that are allowed to make progress right now.
pub async fn running_jobs(pool: &PgPool, limit: i64) -> Result<Vec<RecoveryJob>, StoreError> {
    Ok(sqlx::query_as::<_, RecoveryJob>(&format!(
        "select {JOB_COLS} from discord_recovery_jobs
         where status = 'running' order by created_at limit $1"
    ))
    .bind(limit.clamp(1, 20))
    .fetch_all(pool)
    .await?)
}

/// Claims one result. `pending` is required in the WHERE clause, so two API instances racing on
/// the same tick cannot both add the same member.
pub async fn claim_result(pool: &PgPool, id: Uuid) -> Result<Option<RecoveryResult>, StoreError> {
    Ok(sqlx::query_as::<_, RecoveryResult>(&format!(
        "update discord_recovery_results
         set status = 'processing', attempts = attempts + 1
         where id = $1 and status = 'pending'
         returning {RESULT_COLS}"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultOutcome {
    Joined,
    AlreadyPresent,
    Failed,
    Skipped,
    Revoked,
    Expired,
    Retry,
}

pub struct FinishResult<'a> {
    pub outcome: ResultOutcome,
    pub error_code: Option<&'a str>,
    pub error_message: Option<&'a str>,
    /// Set for `Retry`; the result returns to `pending` until this instant.
    pub next_attempt_at: Option<DateTime<Utc>>,
}

/// Finishes one result and updates the job counters in the same transaction. `processed` only
/// counts terminal outcomes; a retry stays pending and does not move the progress bar backwards.
pub async fn finish_result(
    pool: &PgPool,
    id: Uuid,
    finish: FinishResult<'_>,
) -> Result<(), StoreError> {
    let mut tx = pool.begin().await?;
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "select job_id, status from discord_recovery_results where id = $1 for update",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((job_id, current_status)) = row else {
        return Ok(());
    };
    // Already terminal: finishing twice is a no-op (idempotent retry of the whole tick).
    if !matches!(current_status.as_str(), "processing" | "pending") {
        tx.commit().await?;
        return Ok(());
    }

    match finish.outcome {
        ResultOutcome::Retry => {
            sqlx::query(
                "update discord_recovery_results
                 set status = 'pending', error_code = $2, error_message = $3,
                     next_attempt_at = coalesce($4, now() + interval '30 seconds'),
                     processed_at = null
                 where id = $1",
            )
            .bind(id)
            .bind(finish.error_code)
            .bind(finish.error_message)
            .bind(finish.next_attempt_at)
            .execute(&mut *tx)
            .await?;
        }
        _ => {
            let (status, column) = match finish.outcome {
                ResultOutcome::Joined => ("joined", "succeeded"),
                ResultOutcome::AlreadyPresent => ("already_present", "already_present"),
                ResultOutcome::Failed => ("failed", "failed"),
                ResultOutcome::Skipped => ("skipped", "skipped"),
                ResultOutcome::Revoked => ("revoked", "skipped"),
                ResultOutcome::Expired => ("expired", "skipped"),
                ResultOutcome::Retry => unreachable!(),
            };
            sqlx::query(
                "update discord_recovery_results
                 set status = $2, error_code = $3, error_message = $4,
                     processed_at = now(), next_attempt_at = now()
                 where id = $1",
            )
            .bind(id)
            .bind(status)
            .bind(finish.error_code)
            .bind(finish.error_message)
            .execute(&mut *tx)
            .await?;
            sqlx::query(&format!(
                "update discord_recovery_jobs
                 set processed = processed + 1, {column} = {column} + 1, updated_at = now()
                 where id = $1"
            ))
            .bind(job_id)
            .execute(&mut *tx)
            .await?;
        }
    }

    tx.commit().await?;
    Ok(())
}

/// Marks a running job complete once no result is pending or in flight.
pub async fn complete_if_done(pool: &PgPool, job_id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update discord_recovery_jobs set status = 'completed', finished_at = now(),
                updated_at = now()
         where id = $1 and status = 'running'
           and not exists (
               select 1 from discord_recovery_results
               where job_id = $1 and status in ('pending','processing'))",
    )
    .bind(job_id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// Called once at boot. A crash leaves at most a handful of rows in `processing`; they go back
/// to `pending` so the job resumes instead of silently stalling.
pub async fn recover_interrupted(pool: &PgPool) -> Result<(u64, u64), StoreError> {
    let results = sqlx::query(
        "update discord_recovery_results set status = 'pending'
         where status = 'processing'",
    )
    .execute(pool)
    .await?
    .rows_affected();

    // Running jobs with no work left lost their final state transition to the crash.
    let jobs = sqlx::query(
        "update discord_recovery_jobs set status = 'completed', finished_at = now(),
                updated_at = now()
         where status = 'running' and not exists (
             select 1 from discord_recovery_results
             where job_id = discord_recovery_jobs.id and status in ('pending','processing'))",
    )
    .execute(pool)
    .await?
    .rows_affected();

    Ok((results, jobs))
}

// ---------------------------------------------------------------- reporting

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct JobResultRow {
    pub id: Uuid,
    pub discord_user_id: String,
    pub username: Option<String>,
    pub status: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub attempts: i32,
    pub processed_at: Option<DateTime<Utc>>,
    pub user_email: Option<String>,
    pub avatar_hash: Option<String>,
}

pub async fn job_results(
    pool: &PgPool,
    job_id: Uuid,
    status: Option<&str>,
    q: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<JobResultRow>, StoreError> {
    Ok(sqlx::query_as::<_, JobResultRow>(
        "select r.id, r.discord_user_id, r.username, r.status, r.error_code, r.error_message,
                r.attempts, r.processed_at, u.email as user_email, a.avatar_hash
         from discord_recovery_results r
         left join discord_accounts a on a.id = r.discord_account_id
         left join users u on u.id = a.user_id
         where r.job_id = $1
           and ($2::text is null or r.status = $2)
           and ($3::text is null
                or r.discord_user_id ilike '%' || $3 || '%'
                or r.username ilike '%' || $3 || '%'
                or u.email ilike '%' || $3 || '%')
         order by r.created_at
         limit $4 offset $5",
    )
    .bind(job_id)
    .bind(status)
    .bind(q)
    .bind(limit.clamp(1, 500))
    .bind(offset.max(0))
    .fetch_all(pool)
    .await?)
}

pub async fn job_results_count(
    pool: &PgPool,
    job_id: Uuid,
    status: Option<&str>,
    q: Option<&str>,
) -> Result<i64, StoreError> {
    let (count,): (i64,) = sqlx::query_as(
        "select count(*)
         from discord_recovery_results r
         left join discord_accounts a on a.id = r.discord_account_id
         left join users u on u.id = a.user_id
         where r.job_id = $1
           and ($2::text is null or r.status = $2)
           and ($3::text is null
                or r.discord_user_id ilike '%' || $3 || '%'
                or r.username ilike '%' || $3 || '%'
                or u.email ilike '%' || $3 || '%')",
    )
    .bind(job_id)
    .bind(status)
    .bind(q)
    .fetch_one(pool)
    .await?;
    Ok(count)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ReportRow {
    pub discord_user_id: String,
    pub username: Option<String>,
    pub user_email: Option<String>,
    pub status: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub attempts: i32,
    pub processed_at: Option<DateTime<Utc>>,
}

pub async fn report_rows(pool: &PgPool, job_id: Uuid) -> Result<Vec<ReportRow>, StoreError> {
    Ok(sqlx::query_as::<_, ReportRow>(
        "select r.discord_user_id, r.username, u.email as user_email, r.status,
                r.error_code, r.error_message, r.attempts, r.processed_at
         from discord_recovery_results r
         left join discord_accounts a on a.id = r.discord_account_id
         left join users u on u.id = a.user_id
         where r.job_id = $1 order by r.created_at",
    )
    .bind(job_id)
    .fetch_all(pool)
    .await?)
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccountFilter {
    pub q: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AccountAdminRow {
    pub account_id: Uuid,
    pub user_id: Uuid,
    pub user_email: String,
    pub discord_user_id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar_hash: Option<String>,
    pub email: Option<String>,
    pub email_verified: bool,
    pub linked_at: DateTime<Utc>,
    pub scopes: Vec<String>,
    pub guilds_join: bool,
    pub consented_at: Option<DateTime<Utc>>,
    pub access_expires_at: Option<DateTime<Utc>>,
    pub refresh_expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub consent_count: i64,
    pub membership_status: Option<String>,
}

pub async fn list_accounts(
    pool: &PgPool,
    filter: AccountFilter,
    limit: i64,
    offset: i64,
) -> Result<Vec<AccountAdminRow>, StoreError> {
    let status = filter.status.as_deref().filter(|s| !s.is_empty());
    let q = filter.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    Ok(sqlx::query_as::<_, AccountAdminRow>(
        "select a.id as account_id, a.user_id, u.email as user_email, a.discord_user_id,
                a.username, a.global_name, a.avatar_hash, a.email, a.email_verified,
                a.created_at as linked_at,
                coalesce(z.scopes, '{}'::text[]) as scopes,
                coalesce(z.guilds_join, false) as guilds_join,
                z.consented_at, z.access_expires_at, z.refresh_expires_at, z.revoked_at,
                (select count(*) from discord_guild_consents c
                 where c.discord_account_id = a.id and c.revoked_at is null) as consent_count,
                (select m.status from discord_memberships m
                 where m.discord_account_id = a.id
                 order by m.last_checked_at desc nulls last limit 1) as membership_status
         from discord_accounts a
         join users u on u.id = a.user_id
         left join discord_authorizations z on z.discord_account_id = a.id
         where ($1::text is null
                or a.discord_user_id ilike '%' || $1 || '%'
                or a.username ilike '%' || $1 || '%'
                or a.global_name ilike '%' || $1 || '%'
                or u.email ilike '%' || $1 || '%')
           and ($2::text is null
                or ($2 = 'eligible' and z.revoked_at is null and z.guilds_join
                    and z.consented_at is not null)
                or ($2 = 'revoked' and z.revoked_at is not null)
                or ($2 = 'expired' and z.revoked_at is null
                    and z.refresh_expires_at is not null and z.refresh_expires_at < now())
                or ($2 = 'not_authorized' and (z.id is null or not z.guilds_join)))
         order by a.created_at desc limit $3 offset $4",
    )
    .bind(q)
    .bind(status)
    .bind(limit.clamp(1, 500))
    .bind(offset.max(0))
    .fetch_all(pool)
    .await?)
}

pub async fn list_accounts_count(pool: &PgPool, filter: AccountFilter) -> Result<i64, StoreError> {
    let status = filter.status.as_deref().filter(|s| !s.is_empty());
    let q = filter.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (count,): (i64,) = sqlx::query_as(
        "select count(*)
         from discord_accounts a
         join users u on u.id = a.user_id
         left join discord_authorizations z on z.discord_account_id = a.id
         where ($1::text is null
                or a.discord_user_id ilike '%' || $1 || '%'
                or a.username ilike '%' || $1 || '%'
                or a.global_name ilike '%' || $1 || '%'
                or u.email ilike '%' || $1 || '%')
           and ($2::text is null
                or ($2 = 'eligible' and z.revoked_at is null and z.guilds_join
                    and z.consented_at is not null)
                or ($2 = 'revoked' and z.revoked_at is not null)
                or ($2 = 'expired' and z.revoked_at is null
                    and z.refresh_expires_at is not null and z.refresh_expires_at < now())
                or ($2 = 'not_authorized' and (z.id is null or not z.guilds_join)))",
    )
    .bind(q)
    .bind(status)
    .fetch_one(pool)
    .await?;
    Ok(count)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DestinationConsentCount {
    pub guild_id: String,
    pub consented: i64,
}

pub async fn consent_counts(pool: &PgPool) -> Result<Vec<DestinationConsentCount>, StoreError> {
    Ok(sqlx::query_as::<_, DestinationConsentCount>(
        "select d.guild_id,
                (select count(*) from discord_guild_consents c
                 where c.guild_id = d.guild_id and c.revoked_at is null) as consented
         from discord_destinations d order by d.name",
    )
    .fetch_all(pool)
    .await?)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CheckCandidate {
    pub account_id: Uuid,
    pub discord_user_id: String,
    pub username: String,
}

/// Accounts whose `guilds.join` authorization is still live, used by the admin membership check.
pub async fn check_candidates(
    pool: &PgPool,
    limit: i64,
) -> Result<Vec<CheckCandidate>, StoreError> {
    Ok(sqlx::query_as::<_, CheckCandidate>(
        "select a.id as account_id, a.discord_user_id, a.username
         from discord_accounts a
         join discord_authorizations z on z.discord_account_id = a.id
         where z.revoked_at is null and z.guilds_join and z.consented_at is not null
         order by a.username limit $1",
    )
    .bind(limit.clamp(1, 500))
    .fetch_all(pool)
    .await?)
}

// ---------------------------------------------------------------- statistics

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct GlobalStats {
    pub total_accounts: i64,
    pub eligible: i64,
    pub revoked: i64,
    pub expired: i64,
    pub not_authorized: i64,
    pub consented_accounts: i64,
    pub memberships_joined: i64,
    pub memberships_present: i64,
}

pub async fn global_stats(pool: &PgPool) -> Result<GlobalStats, StoreError> {
    Ok(sqlx::query_as::<_, GlobalStats>(
        "select
             count(*) as total_accounts,
             count(*) filter (where z.revoked_at is null and z.guilds_join
                              and z.consented_at is not null) as eligible,
             count(*) filter (where z.revoked_at is not null) as revoked,
             count(*) filter (where z.revoked_at is null
                              and z.refresh_expires_at is not null
                              and z.refresh_expires_at < now()) as expired,
             count(*) filter (where z.id is null or not z.guilds_join) as not_authorized,
             count(*) filter (where exists (
                 select 1 from discord_guild_consents c
                 where c.discord_account_id = a.id and c.revoked_at is null))
                 as consented_accounts,
             (select count(*) from discord_memberships where status = 'joined')
                 as memberships_joined,
             (select count(*) from discord_memberships where status in ('joined','present'))
                 as memberships_present
         from discord_accounts a
         left join discord_authorizations z on z.discord_account_id = a.id",
    )
    .fetch_one(pool)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ResultCounts {
    pub pending: i64,
    pub processing: i64,
    pub joined: i64,
    pub already_present: i64,
    pub failed: i64,
    pub skipped: i64,
    pub revoked: i64,
    pub expired: i64,
}

pub async fn result_counts(pool: &PgPool, job_id: Uuid) -> Result<ResultCounts, StoreError> {
    Ok(sqlx::query_as::<_, ResultCounts>(
        "select
             count(*) filter (where status = 'pending') as pending,
             count(*) filter (where status = 'processing') as processing,
             count(*) filter (where status = 'joined') as joined,
             count(*) filter (where status = 'already_present') as already_present,
             count(*) filter (where status = 'failed') as failed,
             count(*) filter (where status = 'skipped') as skipped,
             count(*) filter (where status = 'revoked') as revoked,
             count(*) filter (where status = 'expired') as expired
         from discord_recovery_results where job_id = $1",
    )
    .bind(job_id)
    .fetch_one(pool)
    .await?)
}

// ---------------------------------------------------------------- memberships

pub async fn record_membership(
    pool: &PgPool,
    account_id: Uuid,
    guild_id: &str,
    status: &str,
    error: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query(
        "insert into discord_memberships
             (discord_account_id, guild_id, status, joined_at, last_checked_at, last_error)
         values ($1, $2, $3,
                 case when $3 in ('joined','present') then now() else null end,
                 now(), $4)
         on conflict (discord_account_id, guild_id) do update set
             status = excluded.status,
             joined_at = coalesce(discord_memberships.joined_at, excluded.joined_at),
             last_checked_at = now(),
             last_error = excluded.last_error",
    )
    .bind(account_id)
    .bind(guild_id)
    .bind(status)
    .bind(error)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- audit

pub struct DiscordAuditEntry<'a> {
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

pub async fn audit(pool: &PgPool, e: DiscordAuditEntry<'_>) -> Result<(), StoreError> {
    sqlx::query(
        "insert into discord_audit_logs
             (actor_id, actor_role, action, job_id, discord_account_id, guild_id,
              discord_user_id, ip, metadata)
         values ($1,$2,$3,$4,$5,$6,$7,$8::inet,$9)",
    )
    .bind(e.actor_id)
    .bind(e.actor_role)
    .bind(e.action)
    .bind(e.job_id)
    .bind(e.discord_account_id)
    .bind(e.guild_id)
    .bind(e.discord_user_id)
    .bind(e.ip)
    .bind(e.metadata)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DiscordAuditRow {
    pub id: i64,
    pub actor_id: Option<Uuid>,
    pub actor_role: Option<String>,
    pub action: String,
    pub job_id: Option<Uuid>,
    pub discord_account_id: Option<Uuid>,
    pub guild_id: Option<String>,
    pub discord_user_id: Option<String>,
    pub ip: Option<String>,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

pub async fn list_audit(
    pool: &PgPool,
    job_id: Option<Uuid>,
    limit: i64,
) -> Result<Vec<DiscordAuditRow>, StoreError> {
    Ok(sqlx::query_as::<_, DiscordAuditRow>(
        "select id, actor_id, actor_role, action, job_id, discord_account_id, guild_id,
                discord_user_id, host(ip) as ip, metadata, created_at
         from discord_audit_logs
         where ($1::uuid is null or job_id = $1)
         order by created_at desc limit $2",
    )
    .bind(job_id)
    .bind(limit.clamp(1, 500))
    .fetch_all(pool)
    .await?)
}
