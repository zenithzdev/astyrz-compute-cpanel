//! Durable job queue.
//!
//! Claim, lease, finish and retry are each a single statement, so a worker that dies between
//! any two of them leaves a recoverable row rather than a stuck or duplicated one.

use crate::error::StoreError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Job {
    pub id: Uuid,
    pub kind: String,
    pub payload: Value,
    pub status: String,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_at: DateTime<Utc>,
    pub lease_owner: Option<String>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub result: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct JobSchedule {
    pub id: Uuid,
    pub kind: String,
    pub interval_seconds: i64,
    pub enabled: bool,
    pub last_enqueued_at: Option<DateTime<Utc>>,
}

pub struct NewJob<'a> {
    pub kind: &'a str,
    pub payload: Value,
    pub idempotency_key: Option<String>,
    pub run_at: Option<DateTime<Utc>>,
    pub max_attempts: Option<i32>,
    pub priority: Option<i32>,
    pub created_by: Option<Uuid>,
}

/// Returns `None` when an identical `idempotency_key` already exists.
pub async fn enqueue(pool: &PgPool, job: NewJob<'_>) -> Result<Option<Uuid>, StoreError> {
    let id: Option<Uuid> = sqlx::query_scalar(
        "insert into jobs (kind, payload, idempotency_key, run_at, max_attempts, priority, created_by)
         values ($1, $2, $3, coalesce($4, now()), coalesce($5, 5), coalesce($6, 100), $7)
         on conflict (idempotency_key) where idempotency_key is not null do nothing
         returning id",
    )
    .bind(job.kind)
    .bind(&job.payload)
    .bind(&job.idempotency_key)
    .bind(job.run_at)
    .bind(job.max_attempts)
    .bind(job.priority)
    .bind(job.created_by)
    .fetch_optional(pool)
    .await?;
    Ok(id)
}

/// Atomically takes one due job, or one whose previous lease has expired.
///
/// `skip locked` means concurrent workers never wait on each other and never see the same row.
pub async fn claim(
    pool: &PgPool,
    worker: &str,
    lease_seconds: i64,
) -> Result<Option<Job>, StoreError> {
    Ok(sqlx::query_as::<_, Job>(
        "update jobs set
             status = 'running',
             lease_owner = $1,
             lease_expires_at = now() + make_interval(secs => $2),
             attempts = attempts + 1,
             started_at = coalesce(started_at, now()),
             updated_at = now()
         where id = (
             select id from jobs
             where (status = 'pending' and run_at <= now())
                or (status = 'running' and lease_expires_at < now())
             order by priority, run_at
             limit 1
             for update skip locked
         )
         returning id, kind, payload, status, attempts, max_attempts, run_at,
                   lease_owner, lease_expires_at, last_error, result, created_at, finished_at",
    )
    .bind(worker)
    .bind(lease_seconds as f64)
    .fetch_optional(pool)
    .await?)
}

pub async fn succeed(
    pool: &PgPool,
    id: Uuid,
    worker: &str,
    result: Value,
) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update jobs set status = 'succeeded', finished_at = now(), updated_at = now(),
                result = $3, lease_owner = null, lease_expires_at = null, last_error = null
         where id = $1 and status = 'running' and lease_owner = $2 and lease_expires_at > now()",
    )
    .bind(id)
    .bind(worker)
    .bind(&result)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// Records a failure: reschedule with exponential backoff, or give up after `max_attempts`.
pub async fn fail(
    pool: &PgPool,
    id: Uuid,
    worker: &str,
    error: &str,
    base_delay_seconds: i64,
) -> Result<String, StoreError> {
    // 2^attempts with a cap, so a persistently broken job backs off instead of spinning.
    let outcome: Option<String> = sqlx::query_scalar(
        "update jobs set
             last_error = $3,
             status = case when attempts >= max_attempts then 'failed' else 'pending' end,
             run_at = case when attempts >= max_attempts then run_at
                            else now() + make_interval(secs => least($4::float8 * power(2::float8, least(attempts,12)), 3600)) end,
             finished_at = case when attempts >= max_attempts then now() else null end,
             lease_owner = null, lease_expires_at = null, updated_at = now()
         where id = $1 and status = 'running' and lease_owner = $2 and lease_expires_at > now()
         returning status",
    )
    .bind(id)
    .bind(worker)
    .bind(error)
    .bind(base_delay_seconds as f64)
    .fetch_optional(pool)
    .await?;
    Ok(outcome.unwrap_or_else(|| "unknown".to_string()))
}

/// Cancels a job. A running worker's next finish call affects zero rows, so its result is dropped.
pub async fn cancel(pool: &PgPool, id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update jobs set status = 'cancelled', finished_at = now(), updated_at = now(),
                lease_owner = null, lease_expires_at = null
         where id = $1 and status in ('pending', 'running')",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// After a cancel, a worker's success/fail call is refused; this tells it to stop quietly.
pub async fn still_leased(pool: &PgPool, id: Uuid, worker: &str) -> Result<bool, StoreError> {
    let ok: Option<bool> = sqlx::query_scalar(
        "select true from jobs where id = $1 and status = 'running' and lease_owner = $2 and lease_expires_at > now()",
    )
    .bind(id)
    .bind(worker)
    .fetch_optional(pool)
    .await?;
    Ok(ok.unwrap_or(false))
}

pub async fn extend_lease(
    pool: &PgPool,
    id: Uuid,
    worker: &str,
    seconds: i64,
) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update jobs set lease_expires_at = now() + make_interval(secs => $3), updated_at = now()
         where id = $1 and status = 'running' and lease_owner = $2 and lease_expires_at > now()",
    )
    .bind(id)
    .bind(worker)
    .bind(seconds as f64)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn record_run(
    pool: &PgPool,
    job_id: Uuid,
    attempt: i32,
    worker: &str,
    outcome: &str,
    error: Option<&str>,
    duration_ms: i64,
) -> Result<(), StoreError> {
    sqlx::query(
        "insert into job_runs (job_id, attempt, worker, outcome, error, duration_ms, finished_at)
         values ($1, $2, $3, $4, $5, $6, now())",
    )
    .bind(job_id)
    .bind(attempt)
    .bind(worker)
    .bind(outcome)
    .bind(error)
    .bind(duration_ms)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list(
    pool: &PgPool,
    status: Option<&str>,
    kind: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<Job>, StoreError> {
    Ok(sqlx::query_as::<_, Job>(
        "select id, kind, payload, status, attempts, max_attempts, run_at, lease_owner,
                lease_expires_at, last_error, result, created_at, finished_at
         from jobs
         where ($1::text is null or status = $1) and ($2::text is null or kind = $2)
         order by created_at desc limit $3 offset $4",
    )
    .bind(status)
    .bind(kind)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?)
}

pub async fn find(pool: &PgPool, id: Uuid) -> Result<Option<Job>, StoreError> {
    Ok(sqlx::query_as::<_, Job>(
        "select id, kind, payload, status, attempts, max_attempts, run_at, lease_owner,
                lease_expires_at, last_error, result, created_at, finished_at
         from jobs where id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn runs(pool: &PgPool, job_id: Uuid) -> Result<Vec<Value>, StoreError> {
    let rows: Vec<(
        i32,
        Option<String>,
        String,
        Option<String>,
        Option<i32>,
        DateTime<Utc>,
    )> = sqlx::query_as(
        "select attempt, worker, outcome, error, duration_ms, started_at
             from job_runs where job_id = $1 order by started_at desc limit 50",
    )
    .bind(job_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(attempt, worker, outcome, error, ms, at)| {
            serde_json::json!({
                "attempt": attempt, "worker": worker, "outcome": outcome,
                "error": error, "duration_ms": ms, "started_at": at
            })
        })
        .collect())
}

pub async fn summary(pool: &PgPool) -> Result<Value, StoreError> {
    let row: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "select
             count(*) filter (where status = 'pending'),
             count(*) filter (where status = 'running'),
             count(*) filter (where status = 'failed'),
             count(*) filter (where status = 'succeeded'),
             count(*) filter (where status = 'running' and lease_expires_at < now())
         from jobs",
    )
    .fetch_one(pool)
    .await?;
    let next: Option<DateTime<Utc>> =
        sqlx::query_scalar("select min(run_at) from jobs where status = 'pending'")
            .fetch_one(pool)
            .await?;
    Ok(serde_json::json!({
        "pending": row.0, "running": row.1, "failed": row.2, "succeeded": row.3,
        "stale": row.4, "next_run_at": next
    }))
}

/// Never advance a schedule without also durably queuing its work.
pub async fn enqueue_due(pool: &PgPool) -> Result<u64, StoreError> {
    let r = sqlx::query(
        "with due as (
        update job_schedules set last_enqueued_at=now()
        where enabled and interval_seconds>0 and (last_enqueued_at is null
            or last_enqueued_at<now()-make_interval(secs=>interval_seconds))
        returning kind, payload, interval_seconds)
        insert into jobs(kind,payload,idempotency_key,max_attempts,priority)
        select kind,payload || jsonb_build_object('scheduled',true),
            kind || ':' || floor(extract(epoch from now())/interval_seconds)::bigint,3,200 from due
        on conflict (idempotency_key) where idempotency_key is not null do nothing",
    )
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}

/// Recurring VM actions are opt-in. Only dispatch in the selected wall-clock
/// minute; never catch up a missed shutdown after an outage. The local date key
/// also prevents duplicate execution when daylight saving time ends.
pub async fn enqueue_vm_due(pool: &PgPool, power: bool, backup: bool) -> Result<u64, StoreError> {
    if !power && !backup {
        return Ok(0);
    }
    let r=sqlx::query("with due as (
        select s.id,s.vm_id,s.created_by,s.kind,v.customer_id,v.node_id,
               (now() at time zone z.name)::date as local_day
        from vm_schedules s join vms v on v.id=s.vm_id
          join users u on u.id=s.created_by and u.status='active' and (u.role='admin' or u.id=v.customer_id)
          join pg_timezone_names z on z.name=s.timezone
        where s.enabled and (case when s.kind='backup' then $2 else $1 end)
          and s.time_of_day=to_char(now() at time zone z.name,'HH24:MI')
          and (s.weekday is null or s.weekday=extract(dow from now() at time zone z.name))
          and (s.last_run_at is null or (s.last_run_at at time zone z.name)::date < (now() at time zone z.name)::date)
          and s.created_at<date_trunc('minute',now())
        order by s.id limit 100 for update of s skip locked),
        queued as (insert into jobs(kind,payload,idempotency_key,created_by,max_attempts,priority)
          select case when kind='backup' then 'backup.scheduled' else 'vm.scheduled_power' end,
              jsonb_build_object('vm_id',vm_id,'action',kind,'customer_id',customer_id,'node_id',node_id,
                   'schedule_id',id,'due_at',now()),
              'vm-schedule:'||id||':'||local_day,created_by,3,100 from due
          on conflict (idempotency_key) where idempotency_key is not null do nothing returning payload)
        update vm_schedules s set last_run_at=now(),last_status='queued'
          from queued q where s.id=(q.payload->>'schedule_id')::uuid")
        .bind(power).bind(backup).execute(pool).await?;
    Ok(r.rows_affected())
}

/// Recheck owner, creator and policy at dispatch, including retries after a crash.
pub async fn schedule_authorized(pool: &PgPool, job: Uuid) -> Result<bool, StoreError> {
    Ok(sqlx::query_scalar(
        "select exists(select from jobs j
        join users u on u.id=j.created_by and u.status='active'
        join vms v on v.id=(j.payload->>'vm_id')::uuid
        left join vm_schedules s on s.id=(j.payload->>'schedule_id')::uuid and s.vm_id=v.id
        where j.id=$1 and j.status='running' and j.lease_expires_at>now()
         and (u.role='admin' or u.id=v.customer_id)
         and coalesce((j.payload->>'due_at')::timestamptz,j.run_at)>now()-interval '5 minutes'
         and j.payload->'customer_id'=coalesce(to_jsonb(v.customer_id),'null'::jsonb)
         and j.payload->'node_id'=to_jsonb(v.node_id)
         and (case when j.payload ? 'schedule_id' then
            s.enabled and s.created_by=u.id and s.kind=j.payload->>'action'
            and s.last_run_at=(j.payload->>'due_at')::timestamptz
            and s.last_run_at>now()-interval '5 minutes'
         else u.role='admin' end))",
    )
    .bind(job)
    .fetch_one(pool)
    .await?)
}

pub async fn record_dispatch(pool: &PgPool, job: Uuid, status: &str) -> Result<(), StoreError> {
    sqlx::query("update vm_schedules s set last_status=$2 from jobs j where j.id=$1
        and s.id=(j.payload->>'schedule_id')::uuid and s.last_run_at=(j.payload->>'due_at')::timestamptz")
        .bind(job).bind(status).execute(pool).await?;
    Ok(())
}

pub async fn schedules(pool: &PgPool) -> Result<Vec<Value>, StoreError> {
    let rows: Vec<(Uuid, String, i32, bool, Option<DateTime<Utc>>)> = sqlx::query_as(
        "select id, kind, interval_seconds, enabled, last_enqueued_at from job_schedules order by kind",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, kind, secs, enabled, last)| {
            serde_json::json!({
                "id": id, "kind": kind, "interval_seconds": secs,
                "enabled": enabled, "last_enqueued_at": last
            })
        })
        .collect())
}

pub async fn set_schedule_enabled(
    pool: &PgPool,
    id: Uuid,
    enabled: bool,
) -> Result<bool, StoreError> {
    let r = sqlx::query("update job_schedules set enabled = $2 where id = $1")
        .bind(id)
        .bind(enabled)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn notify(
    pool: &PgPool,
    user_id: Uuid,
    kind: &str,
    title: &str,
    body: Option<&str>,
    link: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query(
        "insert into notifications (user_id, kind, title, body, link) values ($1, $2, $3, $4, $5)",
    )
    .bind(user_id)
    .bind(kind)
    .bind(title)
    .bind(body)
    .bind(link)
    .execute(pool)
    .await?;
    Ok(())
}

/// True when this (user, kind, link) notification was already sent since `since_hours` ago,
/// so a rerunning schedule does not spam the same warning every hour.
pub async fn notified_recently(
    pool: &PgPool,
    user_id: Uuid,
    kind: &str,
    link: &str,
    since_hours: i64,
) -> Result<bool, StoreError> {
    let exists: Option<bool> = sqlx::query_scalar(
        "select true from notifications
         where user_id = $1 and kind = $2 and coalesce(link, '') = $3
           and created_at > now() - make_interval(hours => $4)
         limit 1",
    )
    .bind(user_id)
    .bind(kind)
    .bind(link)
    .bind(since_hours as f64)
    .fetch_optional(pool)
    .await?;
    Ok(exists.unwrap_or(false))
}

pub async fn notifications_for(
    pool: &PgPool,
    user_id: Uuid,
    limit: i64,
) -> Result<Vec<Value>, StoreError> {
    let rows: Vec<(
        Uuid,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<DateTime<Utc>>,
        DateTime<Utc>,
    )> = sqlx::query_as(
        "select id, kind, title, body, link, read_at, created_at
             from notifications where user_id = $1 order by created_at desc limit $2",
    )
    .bind(user_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, kind, title, body, link, read_at, at)| {
            serde_json::json!({
                "id": id, "kind": kind, "title": title, "body": body,
                "link": link, "read_at": read_at, "created_at": at
            })
        })
        .collect())
}

pub async fn mark_read(pool: &PgPool, user_id: Uuid, id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("update notifications set read_at = now() where id = $1 and user_id = $2 and read_at is null")
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}
