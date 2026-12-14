//! Users, sessions, API tokens, SSH keys, login history, notifications.

use crate::error::StoreError;
use crate::models::*;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

pub const USER_COLS: &str = "id, email, email_verified_at, password_hash, role, status, \
     display_name, company, plan_id, totp_secret_enc, totp_enabled, failed_logins, \
     locked_until, last_login_at, timezone, created_at, updated_at";

pub async fn find_by_email(pool: &PgPool, email: &str) -> Result<Option<User>, StoreError> {
    let sql = format!("select {USER_COLS} from users where lower(email) = lower($1)");
    Ok(sqlx::query_as::<_, User>(&sql)
        .bind(email)
        .fetch_optional(pool)
        .await?)
}

pub async fn find_by_id(pool: &PgPool, id: Uuid) -> Result<Option<User>, StoreError> {
    let sql = format!("select {USER_COLS} from users where id = $1");
    Ok(sqlx::query_as::<_, User>(&sql)
        .bind(id)
        .fetch_optional(pool)
        .await?)
}

pub struct NewUser<'a> {
    pub email: &'a str,
    pub password_hash: &'a str,
    pub role: &'a str,
    pub display_name: Option<&'a str>,
    pub plan_id: Option<Uuid>,
}

pub async fn create(pool: &PgPool, u: NewUser<'_>) -> Result<User, StoreError> {
    let sql = format!(
        "insert into users (email, password_hash, role, display_name, plan_id)
         values (lower($1), $2, $3, $4, $5) returning {USER_COLS}"
    );
    sqlx::query_as::<_, User>(&sql)
        .bind(u.email)
        .bind(u.password_hash)
        .bind(u.role)
        .bind(u.display_name)
        .bind(u.plan_id)
        .fetch_one(pool)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
                StoreError::Conflict("An account with that email already exists".into())
            }
            _ => e.into(),
        })
}

pub async fn set_password(pool: &PgPool, user_id: Uuid, hash: &str) -> Result<(), StoreError> {
    sqlx::query("update users set password_hash = $2, updated_at = now() where id = $1")
        .bind(user_id)
        .bind(hash)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_status(pool: &PgPool, user_id: Uuid, status: &str) -> Result<(), StoreError> {
    sqlx::query("update users set status = $2, updated_at = now() where id = $1")
        .bind(user_id)
        .bind(status)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn mark_email_verified(pool: &PgPool, user_id: Uuid) -> Result<(), StoreError> {
    sqlx::query(
        "update users set email_verified_at = coalesce(email_verified_at, now()), updated_at = now()
         where id = $1",
    )
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn record_login_success(
    pool: &PgPool,
    user_id: Uuid,
    ip: Option<&str>,
    ua: Option<&str>,
) -> Result<(), StoreError> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "update users set last_login_at = now(), failed_logins = 0, locked_until = null
         where id = $1",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "insert into login_events (user_id, ip, user_agent, success, reason)
         values ($1, $2::inet, $3, true, null)",
    )
    .bind(user_id)
    .bind(ip)
    .bind(ua)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn record_login_failure(
    pool: &PgPool,
    email: &str,
    user_id: Option<Uuid>,
    ip: Option<&str>,
    ua: Option<&str>,
    reason: &str,
) -> Result<i32, StoreError> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "insert into login_events (user_id, email, ip, user_agent, success, reason)
         values ($1, $2, $3::inet, $4, false, $5)",
    )
    .bind(user_id)
    .bind(email)
    .bind(ip)
    .bind(ua)
    .bind(reason)
    .execute(&mut *tx)
    .await?;

    let mut failures = 0i32;
    if let Some(uid) = user_id {
        // Lock for 15 minutes after 8 consecutive failures.
        let row = sqlx::query(
            "update users set failed_logins = failed_logins + 1,
                   locked_until = case when failed_logins + 1 >= 8
                                       then now() + interval '15 minutes' else locked_until end
             where id = $1 returning failed_logins",
        )
        .bind(uid)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(r) = row {
            failures = sqlx::Row::try_get::<i32, _>(&r, "failed_logins").unwrap_or(0);
        }
    }
    tx.commit().await?;
    Ok(failures)
}

pub async fn list_login_events(
    pool: &PgPool,
    user_id: Uuid,
    limit: u32,
    offset: u64,
) -> Result<Vec<LoginEventRow>, StoreError> {
    Ok(sqlx::query_as::<_, LoginEventRow>(
        "select id, email, host(ip) as ip, user_agent, success, reason, created_at
         from login_events where user_id = $1
         order by created_at desc limit $2 offset $3",
    )
    .bind(user_id)
    .bind(i64::from(limit))
    .bind(offset as i64)
    .fetch_all(pool)
    .await?)
}

/// Users list for the admin console, with pagination and an optional search.
pub async fn list(
    pool: &PgPool,
    search: Option<&str>,
    limit: u32,
    offset: u64,
) -> Result<Vec<User>, StoreError> {
    let sql = format!(
        "select {USER_COLS} from users
         where ($1::text is null or email ilike '%' || $1 || '%'
                or coalesce(display_name,'') ilike '%' || $1 || '%')
         order by created_at desc limit $2 offset $3"
    );
    Ok(sqlx::query_as::<_, User>(&sql)
        .bind(search)
        .bind(i64::from(limit))
        .bind(offset as i64)
        .fetch_all(pool)
        .await?)
}

pub async fn count(pool: &PgPool, role: Option<&str>) -> Result<i64, StoreError> {
    let row = sqlx::query("select count(*) as n from users where ($1::text is null or role = $1)")
        .bind(role)
        .fetch_one(pool)
        .await?;
    Ok(sqlx::Row::try_get::<i64, _>(&row, "n")?)
}

// ---------------------------------------------------------------- sessions

pub async fn create_session(
    pool: &PgPool,
    user_id: Uuid,
    token_hash: &[u8],
    csrf_token: &str,
    ip: Option<&str>,
    user_agent: Option<&str>,
    ttl_hours: i64,
) -> Result<Uuid, StoreError> {
    let row = sqlx::query(
        "insert into sessions (user_id, token_hash, csrf_token, ip, user_agent, expires_at)
         values ($1, $2, $3, $4::inet, $5, now() + make_interval(hours => $6))
         returning id",
    )
    .bind(user_id)
    .bind(token_hash)
    .bind(csrf_token)
    .bind(ip)
    .bind(user_agent)
    .bind(ttl_hours as i32)
    .fetch_one(pool)
    .await?;
    Ok(sqlx::Row::try_get(&row, "id")?)
}

/// Resolves a session by token hash, joined with the user's current role and status so a
/// suspended account stops working on the very next request.
pub async fn find_session(
    pool: &PgPool,
    token_hash: &[u8],
) -> Result<Option<SessionRow>, StoreError> {
    Ok(sqlx::query_as::<_, SessionRow>(
        "select s.id, s.user_id, s.csrf_token, host(s.ip) as ip, s.user_agent,
                s.created_at, s.last_seen_at, s.expires_at,
                u.role as role, u.status as status
         from sessions s join users u on u.id = s.user_id
         where s.token_hash = $1 and s.revoked_at is null and s.expires_at > now()",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await?)
}

pub async fn touch_session(pool: &PgPool, session_id: Uuid) -> Result<(), StoreError> {
    sqlx::query("update sessions set last_seen_at = now() where id = $1")
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn revoke_session(
    pool: &PgPool,
    session_id: Uuid,
    user_id: Uuid,
) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update sessions set revoked_at = now()
         where id = $1 and user_id = $2 and revoked_at is null",
    )
    .bind(session_id)
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn revoke_all_sessions(
    pool: &PgPool,
    user_id: Uuid,
    except: Option<Uuid>,
) -> Result<u64, StoreError> {
    let r = sqlx::query(
        "update sessions set revoked_at = now()
         where user_id = $1 and revoked_at is null and ($2::uuid is null or id <> $2)",
    )
    .bind(user_id)
    .bind(except)
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}

pub async fn list_sessions(pool: &PgPool, user_id: Uuid) -> Result<Vec<SessionRow>, StoreError> {
    Ok(sqlx::query_as::<_, SessionRow>(
        "select s.id, s.user_id, s.csrf_token, host(s.ip) as ip, s.user_agent,
                s.created_at, s.last_seen_at, s.expires_at,
                u.role as role, u.status as status
         from sessions s join users u on u.id = s.user_id
         where s.user_id = $1 and s.revoked_at is null and s.expires_at > now()
         order by s.last_seen_at desc",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?)
}

pub async fn purge_expired_sessions(pool: &PgPool) -> Result<u64, StoreError> {
    let r = sqlx::query("delete from sessions where expires_at < now() - interval '7 days'")
        .execute(pool)
        .await?;
    Ok(r.rows_affected())
}

// ---------------------------------------------------------------- allowlist sweep

/// Customer accounts that have never been used: no VM, no invoice and no payment. The panel
/// uses this to remove junk sign-ups that predate the e-mail allowlist, without ever
/// touching an account that owns anything.
pub async fn unused_customers(pool: &PgPool) -> Result<Vec<(Uuid, String)>, StoreError> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "select u.id, lower(u.email) from users u
          where u.role = 'customer'
            and not exists (select 1 from vms v where v.customer_id = u.id)
            and not exists (select 1 from invoices i where i.customer_id = u.id)
            and not exists (select 1 from payments p where p.customer_id = u.id)",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Hard-deletes a customer account. Related rows go with it through `on delete cascade` or
/// are detached with `on delete set null`. Admins are never deleted by this helper.
pub async fn delete(pool: &PgPool, user_id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from users where id = $1 and role <> 'admin'")
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}
// ---------------------------------------------------------------- API tokens

pub async fn create_api_token(
    pool: &PgPool,
    user_id: Uuid,
    name: &str,
    prefix: &str,
    token_hash: &[u8],
    scopes: &[String],
    expires_at: Option<DateTime<Utc>>,
) -> Result<Uuid, StoreError> {
    let row = sqlx::query(
        "insert into api_tokens (user_id, name, prefix, token_hash, scopes, expires_at)
         values ($1, $2, $3, $4, $5, $6) returning id",
    )
    .bind(user_id)
    .bind(name)
    .bind(prefix)
    .bind(token_hash)
    .bind(scopes)
    .bind(expires_at)
    .fetch_one(pool)
    .await?;
    Ok(sqlx::Row::try_get(&row, "id")?)
}

pub async fn find_api_token(
    pool: &PgPool,
    token_hash: &[u8],
) -> Result<Option<ApiTokenRow>, StoreError> {
    Ok(sqlx::query_as::<_, ApiTokenRow>(
        "select t.id, t.user_id, t.name, t.prefix, t.scopes, t.created_at, t.expires_at,
                t.last_used_at, u.role as role, u.status as status
         from api_tokens t join users u on u.id = t.user_id
         where t.token_hash = $1 and t.revoked_at is null
           and (t.expires_at is null or t.expires_at > now())",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await?)
}

pub async fn touch_api_token(pool: &PgPool, id: Uuid) -> Result<(), StoreError> {
    sqlx::query("update api_tokens set last_used_at = now() where id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn list_api_tokens(pool: &PgPool, user_id: Uuid) -> Result<Vec<ApiTokenRow>, StoreError> {
    Ok(sqlx::query_as::<_, ApiTokenRow>(
        "select t.id, t.user_id, t.name, t.prefix, t.scopes, t.created_at, t.expires_at,
                t.last_used_at, u.role as role, u.status as status
         from api_tokens t join users u on u.id = t.user_id
         where t.user_id = $1 and t.revoked_at is null
         order by t.created_at desc",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?)
}

pub async fn revoke_api_token(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update api_tokens set revoked_at = now()
         where id = $1 and user_id = $2 and revoked_at is null",
    )
    .bind(id)
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

// ---------------------------------------------------------------- SSH keys

pub async fn add_ssh_key(
    pool: &PgPool,
    user_id: Uuid,
    name: &str,
    public_key: &str,
    fingerprint: &str,
) -> Result<SshKeyRow, StoreError> {
    Ok(sqlx::query_as::<_, SshKeyRow>(
        "insert into ssh_keys (user_id, name, public_key, fingerprint)
         values ($1, $2, $3, $4)
         returning id, user_id, name, public_key, fingerprint, created_at",
    )
    .bind(user_id)
    .bind(name)
    .bind(public_key)
    .bind(fingerprint)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            StoreError::Conflict("That key is already on your account".into())
        }
        _ => e.into(),
    })?)
}

pub async fn list_ssh_keys(pool: &PgPool, user_id: Uuid) -> Result<Vec<SshKeyRow>, StoreError> {
    Ok(sqlx::query_as::<_, SshKeyRow>(
        "select id, user_id, name, public_key, fingerprint, created_at
         from ssh_keys where user_id = $1 order by created_at desc",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?)
}

pub async fn delete_ssh_key(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from ssh_keys where id = $1 and user_id = $2")
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

// ---------------------------------------------------------------- verification tokens

pub async fn create_verification(
    pool: &PgPool,
    user_id: Uuid,
    kind: &str,
    token_hash: &[u8],
    ttl_minutes: i64,
) -> Result<(), StoreError> {
    // Invalidate previous unused tokens of the same kind so only the newest link works.
    sqlx::query(
        "update verification_tokens set used_at = now()
         where user_id = $1 and kind = $2 and used_at is null",
    )
    .bind(user_id)
    .bind(kind)
    .execute(pool)
    .await?;
    sqlx::query(
        "insert into verification_tokens (user_id, kind, token_hash, expires_at)
         values ($1, $2, $3, now() + make_interval(mins => $4))",
    )
    .bind(user_id)
    .bind(kind)
    .bind(token_hash)
    .bind(ttl_minutes as i32)
    .execute(pool)
    .await?;
    Ok(())
}

/// Consumes a token atomically. Returns the user id when the token was valid and unused.
pub async fn consume_verification(
    pool: &PgPool,
    kind: &str,
    token_hash: &[u8],
) -> Result<Option<Uuid>, StoreError> {
    let row = sqlx::query(
        "update verification_tokens set used_at = now()
         where token_hash = $1 and kind = $2 and used_at is null and expires_at > now()
         returning user_id",
    )
    .bind(token_hash)
    .bind(kind)
    .fetch_optional(pool)
    .await?;
    match row {
        Some(r) => Ok(Some(sqlx::Row::try_get::<Uuid, _>(&r, "user_id")?)),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------- 2FA

/// The newest TOTP step a successful login consumed, if any. Used to reject replay of the
/// same code inside its validity window (RFC 6238 section 5.2).
pub async fn totp_last_used_step(pool: &PgPool, user_id: Uuid) -> Result<Option<i64>, StoreError> {
    Ok(sqlx::query_scalar::<_, Option<i64>>(
        "select totp_last_used_step from users where id = $1",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?)
}

pub async fn set_totp_last_used_step(
    pool: &PgPool,
    user_id: Uuid,
    step: i64,
) -> Result<(), StoreError> {
    sqlx::query("update users set totp_last_used_step = $2 where id = $1")
        .bind(user_id)
        .bind(step)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_totp(
    pool: &PgPool,
    user_id: Uuid,
    secret: Option<&[u8]>,
    enabled: bool,
) -> Result<(), StoreError> {
    sqlx::query(
        "update users set totp_secret_enc = $2, totp_enabled = $3, updated_at = now() where id = $1",
    )
    .bind(user_id)
    .bind(secret)
    .bind(enabled)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_recovery_hashes(
    pool: &PgPool,
    user_id: Uuid,
    hashes: &[String],
) -> Result<(), StoreError> {
    sqlx::query("update users set totp_recovery_hashes = $2, updated_at = now() where id = $1")
        .bind(user_id)
        .bind(hashes)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn take_recovery_hash(pool: &PgPool, user_id: Uuid) -> Result<Vec<String>, StoreError> {
    let row = sqlx::query("select totp_recovery_hashes from users where id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    Ok(
        sqlx::Row::try_get::<Option<Vec<String>>, _>(&row, "totp_recovery_hashes")?
            .unwrap_or_default(),
    )
}

// ---------------------------------------------------------------- notifications

pub async fn list_notifications(
    pool: &PgPool,
    user_id: Uuid,
    limit: u32,
) -> Result<Vec<serde_json::Value>, StoreError> {
    let rows = sqlx::query(
        "select id, kind, title, body, read_at, created_at from notifications
         where user_id = $1 order by created_at desc limit $2",
    )
    .bind(user_id)
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?;
    use sqlx::Row;
    Ok(rows
        .into_iter()
        .map(|r| {
            serde_json::json!({
                "id": r.try_get::<Uuid, _>("id").ok(),
                "kind": r.try_get::<String, _>("kind").ok(),
                "title": r.try_get::<String, _>("title").ok(),
                "body": r.try_get::<String, _>("body").ok(),
                "read_at": r.try_get::<Option<DateTime<Utc>>, _>("read_at").ok().flatten(),
                "created_at": r.try_get::<DateTime<Utc>, _>("created_at").ok(),
            })
        })
        .collect())
}
