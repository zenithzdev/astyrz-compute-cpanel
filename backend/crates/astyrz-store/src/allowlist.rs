//! Per-server IP allowlist.
//!
//! Entries are guest policy. They never authorize changes to host or panel access.

use sqlx::PgPool;
use uuid::Uuid;

use crate::error::StoreError;
use crate::models::AllowlistEntry;

pub async fn list(pool: &PgPool, vm_id: Uuid) -> Result<Vec<AllowlistEntry>, StoreError> {
    Ok(sqlx::query_as::<_, AllowlistEntry>(
        "select id, vm_id, cidr::text as cidr, note, created_at
         from vm_allowlist where vm_id = $1 order by created_at, id",
    )
    .bind(vm_id)
    .fetch_all(pool)
    .await?)
}

pub async fn add(
    pool: &PgPool,
    vm_id: Uuid,
    cidr: &str,
    note: Option<&str>,
    created_by: Option<Uuid>,
) -> Result<AllowlistEntry, StoreError> {
    let mut tx = pool.begin().await?;
    sqlx::query("select id from vms where id=$1 for update")
        .bind(vm_id)
        .fetch_one(&mut *tx)
        .await?;
    if sqlx::query_scalar::<_, i64>("select count(*) from vm_allowlist where vm_id=$1 and cidr<>$2")
        .bind(vm_id)
        .bind(cidr)
        .fetch_one(&mut *tx)
        .await?
        >= 128
    {
        return Err(StoreError::Conflict(
            "Remove an existing guest allowlist entry before adding more.".into(),
        ));
    }
    let entry = sqlx::query_as::<_, AllowlistEntry>(
        "insert into vm_allowlist (vm_id, cidr, note, created_by) values ($1, $2, $3, $4)
         on conflict (vm_id, cidr) do update set note = coalesce(excluded.note, vm_allowlist.note)
         returning id, vm_id, cidr::text as cidr, note, created_at",
    )
    .bind(vm_id)
    .bind(cidr)
    .bind(note)
    .bind(created_by)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(entry)
}

pub async fn remove(pool: &PgPool, vm_id: Uuid, id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from vm_allowlist where vm_id = $1 and id = $2")
        .bind(vm_id)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}
