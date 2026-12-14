//! Per-server IP allowlist.
//!
//! Entries are applied inside the guest (an nftables allow set, plus fail2ban `ignoreip` and
//! `unbanip` when fail2ban is installed) and to the node's own fail2ban, so a customer who
//! mistypes a password can never end up locked out of their server or the panel.

use sqlx::PgPool;
use uuid::Uuid;

use crate::error::StoreError;
use crate::models::AllowlistEntry;

pub async fn list(pool: &PgPool, vm_id: Uuid) -> Result<Vec<AllowlistEntry>, StoreError> {
    Ok(sqlx::query_as::<_, AllowlistEntry>(
        "select id, vm_id, cidr::text as cidr, note, created_at
         from vm_allowlist where vm_id = $1 order by created_at",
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
    Ok(sqlx::query_as::<_, AllowlistEntry>(
        "insert into vm_allowlist (vm_id, cidr, note, created_by) values ($1, $2, $3, $4)
         on conflict (vm_id, cidr) do update set note = coalesce(excluded.note, vm_allowlist.note)
         returning id, vm_id, cidr::text as cidr, note, created_at",
    )
    .bind(vm_id)
    .bind(cidr)
    .bind(note)
    .bind(created_by)
    .fetch_one(pool)
    .await?)
}

pub async fn remove(pool: &PgPool, vm_id: Uuid, id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from vm_allowlist where vm_id = $1 and id = $2")
        .bind(vm_id)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

/// Every allowlisted network on the platform, used to build the node-level fail2ban ignore list.
pub async fn all_on_node(pool: &PgPool, node_id: Uuid) -> Result<Vec<String>, StoreError> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "select a.cidr::text from vm_allowlist a join vms v on v.id = a.vm_id
         where v.node_id = $1",
    )
    .bind(node_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}
