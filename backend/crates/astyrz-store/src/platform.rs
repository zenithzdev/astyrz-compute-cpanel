//! Plans, announcements and the audit trail.

use crate::error::StoreError;
use crate::models::*;
use sqlx::PgPool;
use uuid::Uuid;

// ---------------------------------------------------------------- plans

pub async fn list_plans(pool: &PgPool, active_only: bool) -> Result<Vec<Plan>, StoreError> {
    Ok(sqlx::query_as::<_, Plan>(
        "select id, slug, name, cpu_cores, ram_mib, disk_gib, bandwidth_mbps, ipv4_count,
                ipv6_count, max_vms, snapshot_limit, backup_limit, price_cents, currency, is_active
         from plans where (not $1 or is_active) order by price_cents, name",
    )
    .bind(active_only)
    .fetch_all(pool)
    .await?)
}

pub async fn find_plan(pool: &PgPool, id: Uuid) -> Result<Option<Plan>, StoreError> {
    Ok(sqlx::query_as::<_, Plan>(
        "select id, slug, name, cpu_cores, ram_mib, disk_gib, bandwidth_mbps, ipv4_count,
                ipv6_count, max_vms, snapshot_limit, backup_limit, price_cents, currency, is_active
         from plans where id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn plan_for_user<'a>(
    pool: impl sqlx::PgExecutor<'a>,
    user_id: Uuid,
) -> Result<Option<Plan>, StoreError> {
    Ok(sqlx::query_as::<_, Plan>(
        "select p.id, p.slug, p.name, p.cpu_cores, p.ram_mib, p.disk_gib, p.bandwidth_mbps,
                p.ipv4_count, p.ipv6_count, p.max_vms, p.snapshot_limit, p.backup_limit,
                p.price_cents, p.currency, p.is_active
         from plans p join users u on u.plan_id = p.id where u.id = $1",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?)
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_plan(
    pool: &PgPool,
    slug: &str,
    name: &str,
    cpu_cores: Option<i32>,
    ram_mib: Option<i32>,
    disk_gib: Option<i32>,
    bandwidth_mbps: Option<i32>,
    ipv4_count: Option<i32>,
    ipv6_count: Option<i32>,
    max_vms: Option<i32>,
    snapshot_limit: Option<i32>,
    backup_limit: Option<i32>,
    price_cents: i32,
    is_active: bool,
) -> Result<Plan, StoreError> {
    Ok(sqlx::query_as::<_, Plan>(
        "insert into plans (slug, name, cpu_cores, ram_mib, disk_gib, bandwidth_mbps, ipv4_count,
                           ipv6_count, max_vms, snapshot_limit, backup_limit, price_cents, is_active)
         values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)
         on conflict (slug) do update
            set name = excluded.name, cpu_cores = excluded.cpu_cores, ram_mib = excluded.ram_mib,
                disk_gib = excluded.disk_gib, bandwidth_mbps = excluded.bandwidth_mbps,
                ipv4_count = excluded.ipv4_count, ipv6_count = excluded.ipv6_count,
                max_vms = excluded.max_vms, snapshot_limit = excluded.snapshot_limit,
                backup_limit = excluded.backup_limit, price_cents = excluded.price_cents,
                is_active = excluded.is_active
         returning id, slug, name, cpu_cores, ram_mib, disk_gib, bandwidth_mbps, ipv4_count,
                   ipv6_count, max_vms, snapshot_limit, backup_limit, price_cents, currency, is_active",
    )
    .bind(slug)
    .bind(name)
    .bind(cpu_cores)
    .bind(ram_mib)
    .bind(disk_gib)
    .bind(bandwidth_mbps)
    .bind(ipv4_count)
    .bind(ipv6_count)
    .bind(max_vms)
    .bind(snapshot_limit)
    .bind(backup_limit)
    .bind(price_cents)
    .bind(is_active)
    .fetch_one(pool)
    .await?)
}

pub async fn assign_plan(
    pool: &PgPool,
    user_id: Uuid,
    plan_id: Option<Uuid>,
) -> Result<(), StoreError> {
    sqlx::query("update users set plan_id = $2, updated_at = now() where id = $1")
        .bind(user_id)
        .bind(plan_id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------- announcements

pub async fn list_active_announcements(
    pool: &PgPool,
    limit: u32,
) -> Result<Vec<Announcement>, StoreError> {
    Ok(sqlx::query_as::<_, Announcement>(
        "select id, title, body, level, published_at, expires_at from announcements
         where active and (expires_at is null or expires_at > now())
         order by published_at desc limit $1",
    )
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?)
}

pub async fn create_announcement(
    pool: &PgPool,
    title: &str,
    body: &str,
    level: &str,
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<Announcement, StoreError> {
    Ok(sqlx::query_as::<_, Announcement>(
        "insert into announcements (title, body, level, expires_at)
         values ($1,$2,$3,$4) returning id, title, body, level, published_at, expires_at",
    )
    .bind(title)
    .bind(body)
    .bind(level)
    .bind(expires_at)
    .fetch_one(pool)
    .await?)
}

pub async fn delete_announcement(pool: &PgPool, id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("update announcements set active = false where id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

// ---------------------------------------------------------------- audit

pub struct AuditEntry<'a> {
    pub actor_id: Option<Uuid>,
    pub actor_role: Option<&'a str>,
    pub action: &'a str,
    pub target_type: Option<&'a str>,
    pub target_id: Option<String>,
    pub ip: Option<&'a str>,
    pub request_id: Option<&'a str>,
    pub metadata: serde_json::Value,
}

pub async fn audit(pool: &PgPool, e: AuditEntry<'_>) -> Result<(), StoreError> {
    sqlx::query(
        "insert into audit_logs (actor_id, actor_role, action, target_type, target_id, ip,
                                 request_id, metadata)
         values ($1,$2,$3,$4,$5,$6::inet,$7,$8)",
    )
    .bind(e.actor_id)
    .bind(e.actor_role)
    .bind(e.action)
    .bind(e.target_type)
    .bind(e.target_id)
    .bind(e.ip)
    .bind(e.request_id)
    .bind(e.metadata)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_audit(
    pool: &PgPool,
    actor: Option<Uuid>,
    action_prefix: Option<&str>,
    limit: u32,
    offset: u64,
) -> Result<Vec<AuditRow>, StoreError> {
    Ok(sqlx::query_as::<_, AuditRow>(
        "select id, actor_id, actor_role, action, target_type, target_id, host(ip) as ip,
                request_id, metadata, created_at
         from audit_logs
         where ($1::uuid is null or actor_id = $1)
           and ($2::text is null or action like $2 || '%')
         order by created_at desc limit $3 offset $4",
    )
    .bind(actor)
    .bind(action_prefix)
    .bind(i64::from(limit))
    .bind(offset as i64)
    .fetch_all(pool)
    .await?)
}
