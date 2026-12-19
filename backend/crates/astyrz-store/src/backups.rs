//! Backups and backup schedules.
//!
//! A backup row is only ever created from a real Proxmox `vzdump` task; there is no code
//! path that marks a backup `ok` without a provider result. Snapshots live in
//! `vms::record_snapshot` and are deliberately a separate concept — a ZFS snapshot is not a
//! backup (same disk, same host, same failure domain) and the UI says so.

use crate::error::StoreError;
use crate::models::*;
use sqlx::PgPool;
use uuid::Uuid;

pub async fn create(
    pool: &PgPool,
    vm_id: Uuid,
    storage: &str,
    kind: &str,
    operation_id: Option<Uuid>,
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<BackupRow, StoreError> {
    Ok(sqlx::query_as::<_, BackupRow>(
        "insert into backups (vm_id, storage, kind, operation_id, status, expires_at)
         values ($1, $2, $3, $4, 'queued', $5)
         returning id, vm_id, storage, volid, size_bytes, status, kind, operation_id,
                   error_message, created_at, completed_at, expires_at",
    )
    .bind(vm_id)
    .bind(storage)
    .bind(kind)
    .bind(operation_id)
    .bind(expires_at)
    .fetch_one(pool)
    .await?)
}

pub async fn find_by_id(pool: &PgPool, id: Uuid) -> Result<Option<BackupRow>, StoreError> {
    Ok(sqlx::query_as::<_, BackupRow>(
        "select id, vm_id, storage, volid, size_bytes, status, kind, operation_id,
                error_message, created_at, completed_at, expires_at
         from backups where id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list_for_vm(
    pool: &PgPool,
    vm_id: Uuid,
    limit: u32,
) -> Result<Vec<BackupRow>, StoreError> {
    Ok(sqlx::query_as::<_, BackupRow>(
        "select id, vm_id, storage, volid, size_bytes, status, kind, operation_id,
                error_message, created_at, completed_at, expires_at
         from backups where vm_id = $1 and status <> 'deleted'
         order by created_at desc limit $2",
    )
    .bind(vm_id)
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?)
}

pub async fn mark_running(pool: &PgPool, id: Uuid) -> Result<(), StoreError> {
    sqlx::query("update backups set status = 'running' where id = $1 and status='queued'")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn mark_ok(
    pool: &PgPool,
    id: Uuid,
    volid: Option<&str>,
    size_bytes: Option<i64>,
) -> Result<(), StoreError> {
    sqlx::query(
        "update backups set status = 'ok', volid = coalesce($2, volid),
                size_bytes = coalesce($3, size_bytes), completed_at = now()
         where id = $1 and status in ('queued','running')",
    )
    .bind(id)
    .bind(volid)
    .bind(size_bytes)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn mark_failed(pool: &PgPool, id: Uuid, message: &str) -> Result<(), StoreError> {
    sqlx::query(
        "update backups set status = 'failed', error_message = $2, completed_at = now()
         where id = $1 and status in ('queued','running')",
    )
    .bind(id)
    .bind(message)
    .execute(pool)
    .await?;
    Ok(())
}

/// A backup whose task concluded must never stay 'running': rows whose operation failed
/// inherit that failure, and rows older than the task timeout are marked failed too.
/// Returns how many rows were reconciled (for the boot log).
pub async fn reconcile_stuck(pool: &PgPool, older_than_secs: i64) -> Result<u64, StoreError> {
    let failed = sqlx::query(
        "update backups b set status = 'failed',
                error_message = coalesce(o.error_message, 'the backup task failed'),
                completed_at = now()
         from operations o
         where b.operation_id = o.id and b.status = 'running'
           and o.state in ('failed', 'cancelled')",
    )
    .execute(pool)
    .await?
    .rows_affected();
    let timed_out = sqlx::query(
        "update backups set status = 'failed',
                error_message = 'the backup task exceeded its time limit',
                completed_at = now()
         where status = 'running' and created_at < now() - make_interval(secs => $1)
           and operation_id is null",
    )
    .bind(older_than_secs as f64)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(failed + timed_out)
}

pub async fn mark_deleted(pool: &PgPool, vm: &Vm, id: Uuid) -> Result<(), StoreError> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "select id from vms where id=$1 and customer_id is not distinct from $2 for update",
    )
    .bind(vm.id)
    .bind(vm.customer_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| StoreError::not_found("VM"))?;
    if crate::operations::active_in_tx(&mut tx, vm.id).await? {
        return Err(StoreError::Busy("A server operation".into()));
    }
    let r=sqlx::query("update backups set status='deleted' where id=$1 and vm_id=$2 and status in ('ok','failed','deleted')")
        .bind(id).bind(vm.id).execute(&mut *tx).await?;
    if r.rows_affected() != 1 {
        return Err(StoreError::Conflict(
            "Backup is not ready for deletion.".into(),
        ));
    }
    tx.commit().await?;
    Ok(())
}

/// Enforces a retention policy: returns the backups that should be pruned for a VM.
pub async fn expired_for_vm(pool: &PgPool, vm_id: Uuid) -> Result<Vec<BackupRow>, StoreError> {
    Ok(sqlx::query_as::<_, BackupRow>(
        "select id, vm_id, storage, volid, size_bytes, status, kind, operation_id,
                error_message, created_at, completed_at, expires_at
         from backups
         where vm_id = $1 and status = 'ok' and expires_at is not null and expires_at < now()",
    )
    .bind(vm_id)
    .fetch_all(pool)
    .await?)
}

// ---------------------------------------------------------------- schedules

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ScheduleRow {
    pub id: Uuid,
    pub vm_id: Uuid,
    pub storage: String,
    pub interval_hours: i32,
    pub retention_days: i32,
    pub enabled: bool,
    pub last_run_at: Option<chrono::DateTime<chrono::Utc>>,
    pub next_run_at: chrono::DateTime<chrono::Utc>,
}

pub async fn upsert_schedule(
    pool: &PgPool,
    vm_id: Uuid,
    storage: &str,
    interval_hours: i32,
    retention_days: i32,
    enabled: bool,
) -> Result<ScheduleRow, StoreError> {
    Ok(sqlx::query_as::<_, ScheduleRow>(
        "insert into backup_schedules (vm_id, storage, interval_hours, retention_days, enabled,
                                      next_run_at)
         values ($1, $2, $3, $4, $5, now() + make_interval(hours => $3))
         on conflict (vm_id) do update
            set storage = excluded.storage,
                interval_hours = excluded.interval_hours,
                retention_days = excluded.retention_days,
                enabled = excluded.enabled,
                next_run_at = now() + make_interval(hours => excluded.interval_hours)
         returning id, vm_id, storage, interval_hours, retention_days, enabled, last_run_at, next_run_at",
    )
    .bind(vm_id)
    .bind(storage)
    .bind(interval_hours)
    .bind(retention_days)
    .bind(enabled)
    .fetch_one(pool)
    .await?)
}

pub async fn get_schedule(pool: &PgPool, vm_id: Uuid) -> Result<Option<ScheduleRow>, StoreError> {
    Ok(sqlx::query_as::<_, ScheduleRow>(
        "select id, vm_id, storage, interval_hours, retention_days, enabled, last_run_at, next_run_at
         from backup_schedules where vm_id = $1",
    )
    .bind(vm_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn delete_schedule(pool: &PgPool, vm_id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from backup_schedules where vm_id = $1")
        .bind(vm_id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

/// Claims due schedules for the worker (one row at a time keeps it fair across VMs).
pub async fn due_schedules(pool: &PgPool, limit: i64) -> Result<Vec<ScheduleRow>, StoreError> {
    Ok(sqlx::query_as::<_, ScheduleRow>(
        "select id, vm_id, storage, interval_hours, retention_days, enabled, last_run_at, next_run_at
         from backup_schedules
         where enabled and next_run_at <= now()
         order by next_run_at limit $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

pub async fn advance_schedule(pool: &PgPool, id: Uuid) -> Result<(), StoreError> {
    sqlx::query(
        "update backup_schedules
            set last_run_at = now(),
                next_run_at = now() + make_interval(hours => interval_hours)
          where id = $1",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}
