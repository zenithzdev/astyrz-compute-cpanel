//! Proxmox node registry and OS template catalogue.

use crate::error::StoreError;
use crate::models::*;
use sqlx::PgPool;
use uuid::Uuid;

pub const NODE_COLS: &str = "id, name, api_url, api_token_id, api_token_secret, tls_verify, \
     enabled, status, last_seen_at, pve_version, cpu_cores, memory_bytes, storage_bytes, \
     storage_used_bytes, created_at, updated_at";

pub async fn list(pool: &PgPool) -> Result<Vec<Node>, StoreError> {
    let sql = format!("select {NODE_COLS} from nodes order by name");
    Ok(sqlx::query_as::<_, Node>(&sql).fetch_all(pool).await?)
}

pub async fn list_enabled(pool: &PgPool) -> Result<Vec<Node>, StoreError> {
    let sql = format!("select {NODE_COLS} from nodes where enabled order by name");
    Ok(sqlx::query_as::<_, Node>(&sql).fetch_all(pool).await?)
}

pub async fn find_by_id(pool: &PgPool, id: Uuid) -> Result<Option<Node>, StoreError> {
    let sql = format!("select {NODE_COLS} from nodes where id = $1");
    Ok(sqlx::query_as::<_, Node>(&sql)
        .bind(id)
        .fetch_optional(pool)
        .await?)
}

pub async fn find_by_name(pool: &PgPool, name: &str) -> Result<Option<Node>, StoreError> {
    let sql = format!("select {NODE_COLS} from nodes where name = $1");
    Ok(sqlx::query_as::<_, Node>(&sql)
        .bind(name)
        .fetch_optional(pool)
        .await?)
}

pub struct NewNode<'a> {
    pub name: &'a str,
    pub api_url: &'a str,
    pub api_token_id: &'a str,
    pub api_token_secret_enc: &'a [u8],
    pub tls_verify: bool,
}

pub async fn create(pool: &PgPool, n: NewNode<'_>) -> Result<Node, StoreError> {
    let sql = format!(
        "insert into nodes (name, api_url, api_token_id, api_token_secret, tls_verify)
         values ($1, $2, $3, $4, $5) returning {NODE_COLS}"
    );
    sqlx::query_as::<_, Node>(&sql)
        .bind(n.name)
        .bind(n.api_url)
        .bind(n.api_token_id)
        .bind(n.api_token_secret_enc)
        .bind(n.tls_verify)
        .fetch_one(pool)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
                StoreError::Conflict("A node with that name already exists".into())
            }
            _ => e.into(),
        })
}

pub async fn update_credentials(
    pool: &PgPool,
    id: Uuid,
    api_url: Option<&str>,
    token_id: Option<&str>,
    token_secret_enc: Option<&[u8]>,
    tls_verify: Option<bool>,
    enabled: Option<bool>,
) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update nodes set api_url = coalesce($2, api_url),
                api_token_id = coalesce($3, api_token_id),
                api_token_secret = coalesce($4, api_token_secret),
                tls_verify = coalesce($5, tls_verify),
                enabled = coalesce($6, enabled),
                updated_at = now()
         where id = $1",
    )
    .bind(id)
    .bind(api_url)
    .bind(token_id)
    .bind(token_secret_enc)
    .bind(tls_verify)
    .bind(enabled)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn delete(pool: &PgPool, id: Uuid) -> Result<bool, StoreError> {
    // Restrict: a node with VMs cannot be removed. Caller gets a conflict, not a cascade.
    let r = sqlx::query("delete from nodes where id = $1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(db) if db.code().as_deref() == Some("23503") => {
                StoreError::Conflict("This node still has VMs assigned to it".into())
            }
            _ => e.into(),
        })?;
    Ok(r.rows_affected() > 0)
}

pub struct NodeHealth<'a> {
    pub status: &'a str,
    pub pve_version: Option<&'a str>,
    pub cpu_cores: Option<i32>,
    pub memory_bytes: Option<i64>,
    pub storage_bytes: Option<i64>,
    pub storage_used_bytes: Option<i64>,
}

pub async fn record_health(pool: &PgPool, id: Uuid, h: NodeHealth<'_>) -> Result<(), StoreError> {
    sqlx::query(
        "update nodes set status = $2,
                pve_version = coalesce($3, pve_version),
                cpu_cores = coalesce($4, cpu_cores),
                memory_bytes = coalesce($5, memory_bytes),
                storage_bytes = coalesce($6, storage_bytes),
                storage_used_bytes = coalesce($7, storage_used_bytes),
                last_seen_at = case when $2 = 'online' then now() else last_seen_at end
         where id = $1",
    )
    .bind(id)
    .bind(h.status)
    .bind(h.pve_version)
    .bind(h.cpu_cores)
    .bind(h.memory_bytes)
    .bind(h.storage_bytes)
    .bind(h.storage_used_bytes)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- OS templates

pub async fn list_templates(
    pool: &PgPool,
    active_only: bool,
) -> Result<Vec<OsTemplate>, StoreError> {
    Ok(sqlx::query_as::<_, OsTemplate>(
        "select id, slug, name, family, pve_vmid, node_id, requires_cloudinit, min_disk_gib,
                is_active, sort_order, notes, os_type, arch, version
         from os_templates where (not $1 or is_active) order by sort_order, name",
    )
    .bind(active_only)
    .fetch_all(pool)
    .await?)
}

pub async fn find_template(pool: &PgPool, slug: &str) -> Result<Option<OsTemplate>, StoreError> {
    Ok(sqlx::query_as::<_, OsTemplate>(
        "select id, slug, name, family, pve_vmid, node_id, requires_cloudinit, min_disk_gib,
                is_active, sort_order, notes, os_type, arch, version
         from os_templates where slug = $1 and is_active",
    )
    .bind(slug)
    .fetch_optional(pool)
    .await?)
}

pub async fn upsert_template(
    pool: &PgPool,
    slug: &str,
    name: &str,
    family: &str,
    pve_vmid: Option<i32>,
    node_id: Option<Uuid>,
    requires_cloudinit: bool,
    min_disk_gib: i32,
    is_active: bool,
    sort_order: i32,
    os_type: &str,
    arch: &str,
    version: Option<&str>,
    notes: Option<&str>,
) -> Result<OsTemplate, StoreError> {
    Ok(sqlx::query_as::<_, OsTemplate>(
        "insert into os_templates (slug, name, family, pve_vmid, node_id, requires_cloudinit,
                                   min_disk_gib, is_active, sort_order, os_type, arch, version, notes)
         values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)
         on conflict (slug) do update
            set name = excluded.name, family = excluded.family, pve_vmid = excluded.pve_vmid,
                node_id = excluded.node_id, requires_cloudinit = excluded.requires_cloudinit,
                min_disk_gib = excluded.min_disk_gib, is_active = excluded.is_active,
                sort_order = excluded.sort_order, os_type = excluded.os_type,
                arch = excluded.arch, version = excluded.version,
                notes = coalesce(excluded.notes, os_templates.notes)
         returning id, slug, name, family, pve_vmid, node_id, requires_cloudinit, min_disk_gib,
                   is_active, sort_order, notes, os_type, arch, version",
    )
    .bind(slug)
    .bind(name)
    .bind(family)
    .bind(pve_vmid)
    .bind(node_id)
    .bind(requires_cloudinit)
    .bind(min_disk_gib)
    .bind(is_active)
    .bind(sort_order)
    .bind(os_type)
    .bind(arch)
    .bind(version)
    .bind(notes)
    .fetch_one(pool)
    .await?)
}
