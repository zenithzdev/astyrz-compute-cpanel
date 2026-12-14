//! The operation queue.
//!
//! Every mutating action becomes a row here **before** it touches the provider, so:
//!   * a double-click hits `operations_one_active_per_vm` and gets a 409 instead of two
//!     hypervisor tasks;
//!   * `idempotency_key` makes a retried HTTP request return the original operation;
//!   * the worker can recover anything left `running` by a crash (`recover_stale`).

use crate::error::StoreError;
use crate::models::*;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

pub const OP_COLS: &str = "id, kind, vm_id, node_id, customer_id, state, attempts, max_attempts, \
     idempotency_key, pve_upid, payload, result, error_code, error_message, created_at, \
     started_at, finished_at";

pub struct NewOperation<'a> {
    pub kind: &'a str,
    pub vm_id: Option<Uuid>,
    pub node_id: Option<Uuid>,
    pub customer_id: Option<Uuid>,
    pub actor_id: Option<Uuid>,
    pub idempotency_key: Option<&'a str>,
    pub payload: serde_json::Value,
    pub timeout_secs: i64,
}

/// Queues an operation. Returns `(row, created)`; `created == false` means an operation with
/// that idempotency key already existed and is returned unchanged.
pub async fn enqueue(
    pool: &PgPool,
    op: NewOperation<'_>,
) -> Result<(OperationRow, bool), StoreError> {
    if let Some(key) = op.idempotency_key {
        if let Some(existing) = sqlx::query_as::<_, OperationRow>(&format!(
            "select {OP_COLS} from operations where idempotency_key = $1"
        ))
        .bind(key)
        .fetch_optional(pool)
        .await?
        {
            return Ok((existing, false));
        }
    }

    let sql = format!(
        "insert into operations (kind, vm_id, node_id, customer_id, actor_id,
                                 idempotency_key, payload, timeout_at)
         values ($1,$2,$3,$4,$5,$6,$7, now() + make_interval(secs => $8))
         returning {OP_COLS}"
    );
    let row = sqlx::query_as::<_, OperationRow>(&sql)
        .bind(op.kind)
        .bind(op.vm_id)
        .bind(op.node_id)
        .bind(op.customer_id)
        .bind(op.actor_id)
        .bind(op.idempotency_key)
        .bind(&op.payload)
        .bind(op.timeout_secs as f64)
        .fetch_one(pool)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(db)
                if db
                    .constraint()
                    .is_some_and(|c| c == "operations_one_active_per_vm") =>
            {
                StoreError::Busy("Another operation on this VM".into())
            }
            sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
                StoreError::Conflict("Duplicate operation".into())
            }
            _ => e.into(),
        })?;
    Ok((row, true))
}

pub async fn find_by_id(pool: &PgPool, id: Uuid) -> Result<Option<OperationRow>, StoreError> {
    Ok(sqlx::query_as::<_, OperationRow>(&format!(
        "select {OP_COLS} from operations where id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

/// Operation lookup constrained to a tenant, for customer-facing endpoints.
pub async fn find_owned(
    pool: &PgPool,
    id: Uuid,
    customer_id: Option<Uuid>,
) -> Result<Option<OperationRow>, StoreError> {
    Ok(sqlx::query_as::<_, OperationRow>(&format!(
        "select {OP_COLS} from operations
         where id = $1 and ($2::uuid is null or customer_id = $2)"
    ))
    .bind(id)
    .bind(customer_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list_for_vm(
    pool: &PgPool,
    vm_id: Uuid,
    limit: u32,
    offset: u64,
) -> Result<Vec<OperationRow>, StoreError> {
    Ok(sqlx::query_as::<_, OperationRow>(&format!(
        "select {OP_COLS} from operations where vm_id = $1
         order by created_at desc limit $2 offset $3"
    ))
    .bind(vm_id)
    .bind(i64::from(limit))
    .bind(offset as i64)
    .fetch_all(pool)
    .await?)
}

pub async fn list_recent(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    limit: u32,
) -> Result<Vec<OperationRow>, StoreError> {
    Ok(sqlx::query_as::<_, OperationRow>(&format!(
        "select {OP_COLS} from operations
         where ($1::uuid is null or customer_id = $1)
         order by created_at desc limit $2"
    ))
    .bind(customer_id)
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?)
}

/// Worker claim: takes the oldest due operation atomically.
pub async fn claim_next(
    pool: &PgPool,
    kinds: &[String],
) -> Result<Option<OperationRow>, StoreError> {
    let sql = format!(
        "update operations set state = 'running', attempts = attempts + 1, started_at = now()
         where id = (
             select id from operations
              where state = 'queued' and next_attempt_at <= now()
                and ($1::text[] is null or kind = any($1))
              order by next_attempt_at
              for update skip locked
              limit 1
         )
         returning {OP_COLS}"
    );
    let kinds_opt: Option<&[String]> = if kinds.is_empty() { None } else { Some(kinds) };
    Ok(sqlx::query_as::<_, OperationRow>(&sql)
        .bind(kinds_opt)
        .fetch_optional(pool)
        .await?)
}

/// Merges keys into an operation's payload (used to link a backup row after enqueue).
pub async fn merge_payload(
    pool: &PgPool,
    id: Uuid,
    patch: &serde_json::Value,
) -> Result<(), StoreError> {
    sqlx::query(
        "update operations set payload = payload || $2 where id = $1",
    )
    .bind(id)
    .bind(patch)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn attach_upid(pool: &PgPool, id: Uuid, upid: &str) -> Result<(), StoreError> {
    sqlx::query("update operations set pve_upid = $2 where id = $1")
        .bind(id)
        .bind(upid)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn succeed(
    pool: &PgPool,
    id: Uuid,
    result: Option<serde_json::Value>,
) -> Result<(), StoreError> {
    sqlx::query(
        "update operations set state = 'succeeded', finished_at = now(), result = $2,
                error_code = null, error_message = null
         where id = $1",
    )
    .bind(id)
    .bind(result)
    .execute(pool)
    .await?;
    Ok(())
}

/// Failure handling with bounded retries. `retryable` decides whether it goes back to the
/// queue or is terminal.
pub async fn fail(
    pool: &PgPool,
    id: Uuid,
    code: &str,
    message: &str,
    retryable: bool,
) -> Result<&'static str, StoreError> {
    let row = sqlx::query(
        "update operations
            set attempts = attempts,
                state = case when $4 and attempts < max_attempts then 'queued' else 'failed' end,
                next_attempt_at = case when $4 and attempts < max_attempts
                                       then now() + make_interval(secs => (attempts * attempts * 5)::int)
                                       else next_attempt_at end,
                error_code = $2,
                error_message = $3,
                finished_at = case when $4 and attempts < max_attempts then null else now() end
          where id = $1
          returning state",
    )
    .bind(id)
    .bind(code)
    .bind(message)
    .bind(retryable)
    .fetch_one(pool)
    .await?;
    Ok(
        sqlx::Row::try_get::<String, _>(&row, "state").map(|s| match s.as_str() {
            "queued" => "queued",
            "failed" => "failed",
            _ => "failed",
        })?,
    )
}

/// Called on boot: anything left `running` by a crash is requeued (or failed if it has no
/// attempts left). Prevents permanently stuck VMs after a restart.
pub async fn recover_stale(pool: &PgPool, older_than_secs: i64) -> Result<u64, StoreError> {
    let r = sqlx::query(
        "update operations
            set state = case when attempts < max_attempts then 'queued' else 'failed' end,
                next_attempt_at = now(),
                finished_at = case when attempts < max_attempts then null else now() end,
                error_code = coalesce(error_code, 'INTERRUPTED'),
                error_message = coalesce(error_message, 'The control plane restarted mid-operation')
          where state = 'running' and started_at < now() - make_interval(secs => $1)",
    )
    .bind(older_than_secs as f64)
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}

/// Times out operations the provider never answered for.
pub async fn expire_timed_out(pool: &PgPool) -> Result<u64, StoreError> {
    let r = sqlx::query(
        "update operations set state = 'failed', finished_at = now(),
                error_code = 'TIMEOUT', error_message = 'The hypervisor did not answer in time'
         where state in ('queued','running') and timeout_at is not null and timeout_at < now()",
    )
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}

pub async fn count_active_for_vm(pool: &PgPool, vm_id: Uuid) -> Result<i64, StoreError> {
    let row = sqlx::query(
        "select count(*) as n from operations where vm_id = $1 and state in ('queued','running')",
    )
    .bind(vm_id)
    .fetch_one(pool)
    .await?;
    Ok(sqlx::Row::try_get::<i64, _>(&row, "n")?)
}

pub async fn since(
    pool: &PgPool,
    after: DateTime<Utc>,
    limit: u32,
) -> Result<Vec<OperationRow>, StoreError> {
    Ok(sqlx::query_as::<_, OperationRow>(&format!(
        "select {OP_COLS} from operations where created_at > $1 order by created_at limit $2"
    ))
    .bind(after)
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?)
}
