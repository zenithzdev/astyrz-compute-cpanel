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

pub enum PasswordProof<'a> {
    Current {
        hash: &'a str,
        keep: Option<Uuid>,
        revoke_others: bool,
    },
    Reset(&'a [u8]),
    CustomerAdmin,
    BootstrapAdmin,
}

/// Always lock the account before its reset links and sessions. A concurrent login
/// must either observe the new hash, or be included in this revocation.
pub async fn replace_password(
    pool: &PgPool,
    user_id: Uuid,
    new_hash: &str,
    proof: PasswordProof<'_>,
) -> Result<Option<u64>, StoreError> {
    let mut tx = pool.begin().await?;
    let Some((role, old_hash)) = sqlx::query_as::<_, (String, String)>(
        "select role, password_hash from users where id=$1 for update",
    )
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    let (revoke, keep, promote) = match proof {
        PasswordProof::Current {
            hash,
            keep,
            revoke_others,
        } if hash == old_hash => (revoke_others, keep, false),
        PasswordProof::Reset(token) => {
            let valid = sqlx::query("update verification_tokens set used_at=now() where user_id=$1
                and kind='password_reset' and token_hash=$2 and used_at is null and expires_at>now()")
                .bind(user_id).bind(token).execute(&mut *tx).await?;
            if valid.rows_affected() != 1 {
                return Ok(None);
            }
            (true, None, false)
        }
        PasswordProof::CustomerAdmin if role == "customer" => (true, None, false),
        PasswordProof::BootstrapAdmin => (true, None, true),
        _ => return Ok(None),
    };
    sqlx::query(
        "update users set password_hash=$2, failed_logins=0, locked_until=null,
        role=case when $3 then 'admin' else role end, updated_at=now() where id=$1",
    )
    .bind(user_id)
    .bind(new_hash)
    .bind(promote)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "update verification_tokens set used_at=now() where user_id=$1
        and kind='password_reset' and used_at is null",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    let mut revoked = 0;
    if revoke {
        revoked = sqlx::query(
            "update sessions set revoked_at=now() where user_id=$1
            and revoked_at is null and id is distinct from $2",
        )
        .bind(user_id)
        .bind(keep)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if keep.is_none() {
            sqlx::query(
                "update api_tokens set revoked_at=now() where user_id=$1 and revoked_at is null",
            )
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(Some(revoked))
}

pub async fn set_status(pool: &PgPool, user_id: Uuid, status: &str) -> Result<u64, StoreError> {
    let mut tx = pool.begin().await?;
    let changed = sqlx::query(
        "update users set status = $2, updated_at = now() where id = $1 and role='customer'",
    )
    .bind(user_id)
    .bind(status)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(StoreError::Conflict("Account cannot be changed.".into()));
    }
    let mut revoked = 0;
    if status != "active" {
        revoked = sqlx::query(
            "update sessions set revoked_at=now() where user_id=$1 and revoked_at is null",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        sqlx::query(
            "update api_tokens set revoked_at=now() where user_id=$1 and revoked_at is null",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(revoked)
}

pub struct Login<'a> {
    pub user: &'a User,
    pub step: Option<i64>,
    pub recovery_hash: Option<&'a str>,
    pub upgraded_hash: Option<&'a str>,
    pub token_hash: &'a [u8],
    pub csrf: &'a str,
    pub ip: Option<&'a str>,
    pub ua: Option<&'a str>,
    pub ttl_hours: i32,
}

/// Compare and consume the factor in the same transaction as session creation.
/// PostgreSQL rechecks the predicate after waiting for another writer.
pub async fn finish_login(pool: &PgPool, login: Login<'_>) -> Result<Option<Uuid>, StoreError> {
    let mut tx = pool.begin().await?;
    let user_id = login.user.id;
    let changed = sqlx::query(
        "update users set last_login_at=now(), failed_logins=0, locked_until=null,
             password_hash=coalesce($6,password_hash),
             totp_last_used_step=coalesce($4,totp_last_used_step),
             totp_recovery_hashes=case when $5::text is null then totp_recovery_hashes
                                  else array_remove(totp_recovery_hashes,$5) end
         where id=$1 and status='active' and password_hash=$2 and (locked_until is null or locked_until<=now())
           and totp_enabled=$3 and (not totp_enabled or (totp_secret_enc=$7 and (
              ($4::bigint is not null and (totp_last_used_step is null or totp_last_used_step<$4))
              or ($5 is not null and $5=any(totp_recovery_hashes)))))",
    )
    .bind(user_id)
    .bind(&login.user.password_hash).bind(login.user.totp_enabled)
    .bind(login.step).bind(login.recovery_hash).bind(login.upgraded_hash)
    .bind(login.user.totp_secret_enc.as_deref())
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() != 1 {
        return Ok(None);
    }
    let session_id = sqlx::query_scalar(
        "insert into sessions (user_id, token_hash, csrf_token, ip, user_agent, expires_at)
        values ($1,$2,$3,$4::inet,$5,now()+make_interval(hours=>$6)) returning id",
    )
    .bind(user_id)
    .bind(login.token_hash)
    .bind(login.csrf)
    .bind(login.ip)
    .bind(login.ua)
    .bind(login.ttl_hours)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "insert into login_events (user_id, ip, user_agent, success, reason)
         values ($1, $2::inet, $3, true, null)",
    )
    .bind(user_id)
    .bind(login.ip)
    .bind(login.ua)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(session_id))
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

/// Customer-management pages must not include staff accounts. Keep the role predicate in SQL so
/// pagination and the total count describe the same account population.
pub async fn list_by_role(
    pool: &PgPool,
    role: &str,
    search: Option<&str>,
    limit: u32,
    offset: u64,
) -> Result<Vec<User>, StoreError> {
    let sql = format!(
        "select {USER_COLS} from users
         where role = $1
           and ($2::text is null or email ilike '%' || $2 || '%'
                or coalesce(display_name,'') ilike '%' || $2 || '%')
         order by created_at desc limit $3 offset $4"
    );
    Ok(sqlx::query_as::<_, User>(&sql)
        .bind(role)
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
    sqlx::query(
        "update sessions set last_seen_at = now() where id = $1 and revoked_at is null
                 and last_seen_at < now() - interval '1 minute'",
    )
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

/// Candidates only. Recheck usage under the account lock before removing a stale sign-up.
pub async fn unused_customers(pool: &PgPool) -> Result<Vec<(Uuid, String)>, StoreError> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "select u.id, lower(u.email) from users u
          where u.role = 'customer' and u.email_verified_at is null and u.last_login_at is null
            and u.created_at < now()-interval '7 days'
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
pub async fn delete_unused(
    pool: &PgPool,
    user_id: Uuid,
    expected_email: &str,
) -> Result<bool, StoreError> {
    // List results can be stale. Serialize with new foreign-key references
    // and recheck ownership after acquiring the account lock.
    let mut tx = pool.begin().await?;
    if sqlx::query("select id from users where id=$1 and email=$2 and role='customer' for update")
        .bind(user_id)
        .bind(expected_email)
        .fetch_optional(&mut *tx)
        .await?
        .is_none()
    {
        return Ok(false);
    }
    let r = sqlx::query(
        "delete from users where id=$1 and role='customer' and email_verified_at is null
        and last_login_at is null and created_at<now()-interval '7 days'
        and not totp_enabled and plan_id is null
        and not exists(select from vms where customer_id=$1)
        and not exists(select from invoices where customer_id=$1)
        and not exists(select from payments where customer_id=$1)
        and not exists(select from tickets where customer_id=$1)
        and not exists(select from ip_requests where customer_id=$1)
        and not exists(select from ip_addresses where customer_id=$1)
        and not exists(select from service_requests where customer_id=$1)
        and not exists(select from discord_accounts where user_id=$1)
        and not exists(select from ssh_keys where user_id=$1)
        and not exists(select from api_tokens where user_id=$1)
        and not exists(select from sessions where user_id=$1)
        and not exists(select from jobs where created_by=$1)
        and not exists(select from operations where actor_id=$1 or customer_id=$1
          or payload->>'target_owner'=$1::uuid::text)",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(r.rows_affected() > 0)
}
// ---------------------------------------------------------------- API tokens

pub async fn create_api_token(
    pool: &PgPool,
    session: &SessionRow,
    name: &str,
    prefix: &str,
    token_hash: &[u8],
    scopes: &[String],
    expires_at: Option<DateTime<Utc>>,
) -> Result<Option<Uuid>, StoreError> {
    // Serialize with suspension and password reset, always user before session.
    let mut tx = pool.begin().await?;
    let active = sqlx::query("select id from users where id=$1 and status='active' for update")
        .bind(session.user_id)
        .fetch_optional(&mut *tx)
        .await?;
    if active.is_none() {
        return Ok(None);
    }
    let id = sqlx::query_scalar(
        "insert into api_tokens (user_id, name, prefix, token_hash, scopes, expires_at)
         select $1,$2,$3,$4,$5,$6 from sessions where id=$7 and user_id=$1
         and revoked_at is null and expires_at>clock_timestamp() for update returning id",
    )
    .bind(session.user_id)
    .bind(name)
    .bind(prefix)
    .bind(token_hash)
    .bind(scopes)
    .bind(expires_at)
    .bind(session.id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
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
    sqlx::query(
        "update api_tokens set last_used_at = now() where id = $1 and revoked_at is null
                 and (last_used_at is null or last_used_at < now() - interval '1 minute')",
    )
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
    sqlx::query_as::<_, SshKeyRow>(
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
    })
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
    let mut tx = pool.begin().await?;
    sqlx::query("select id from users where id=$1 for update")
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "update verification_tokens set used_at = now()
         where user_id = $1 and kind = $2 and used_at is null",
    )
    .bind(user_id)
    .bind(kind)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "insert into verification_tokens (user_id, kind, token_hash, expires_at)
         values ($1, $2, $3, now() + make_interval(mins => $4))",
    )
    .bind(user_id)
    .bind(kind)
    .bind(token_hash)
    .bind(ttl_minutes as i32)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Lock the user before the token (like create_verification) and commit both
/// changes together. A failed update must not burn a working verification link.
pub async fn verify_email(pool: &PgPool, token_hash: &[u8]) -> Result<Option<Uuid>, StoreError> {
    let mut tx = pool.begin().await?;
    let Some(id) = sqlx::query_scalar::<_, Uuid>(
        "select u.id from users u join verification_tokens t
        on t.user_id=u.id where t.token_hash=$1 and t.kind='email_verify'
        and t.used_at is null and t.expires_at>now() for update of u",
    )
    .bind(token_hash)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    let changed = sqlx::query("update verification_tokens set used_at=now() where token_hash=$1
        and user_id=$2 and kind='email_verify' and used_at is null and expires_at>clock_timestamp()")
        .bind(token_hash).bind(id).execute(&mut *tx).await?;
    if changed.rows_affected() != 1 {
        return Ok(None);
    }
    sqlx::query("update users set email_verified_at=coalesce(email_verified_at,now()),updated_at=now() where id=$1")
        .bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Some(id))
}

// ---------------------------------------------------------------- 2FA

pub async fn stage_totp(
    pool: &PgPool,
    user: &User,
    sealed: &[u8],
    hashes: &[String],
) -> Result<bool, StoreError> {
    Ok(sqlx::query(
        "update users set totp_secret_enc=$2, totp_recovery_hashes=$3,
        totp_last_used_step=null, updated_at=now() where id=$1 and not totp_enabled
        and password_hash=$4 and status='active'",
    )
    .bind(user.id)
    .bind(sealed)
    .bind(hashes)
    .bind(&user.password_hash)
    .execute(pool)
    .await?
    .rows_affected()
        == 1)
}

pub async fn activate_totp(
    pool: &PgPool,
    user: &User,
    hashes: &[String],
    step: i64,
) -> Result<bool, StoreError> {
    Ok(sqlx::query(
        "update users set totp_enabled=true, totp_last_used_step=$4, updated_at=now()
        where id=$1 and not totp_enabled and totp_secret_enc=$2 and totp_recovery_hashes=$3
        and password_hash=$5 and status='active'",
    )
    .bind(user.id)
    .bind(user.totp_secret_enc.as_deref())
    .bind(hashes)
    .bind(step)
    .bind(&user.password_hash)
    .execute(pool)
    .await?
    .rows_affected()
        == 1)
}

pub async fn disable_totp(pool: &PgPool, user: &User) -> Result<bool, StoreError> {
    Ok(sqlx::query(
        "update users set totp_enabled=false, totp_secret_enc=null, totp_last_used_step=null,
        totp_recovery_hashes=null, updated_at=now() where id=$1 and password_hash=$2
        and totp_secret_enc=$3 and totp_enabled and status='active'",
    )
    .bind(user.id)
    .bind(&user.password_hash)
    .bind(user.totp_secret_enc.as_deref())
    .execute(pool)
    .await?
    .rows_affected()
        == 1)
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
