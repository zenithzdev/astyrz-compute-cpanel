//! Persistence for the per-server sections that need their own state: credentials metadata,
//! DNS, firewall rules, rescue mode and customer schedules.

use crate::error::StoreError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

// ---------------------------------------------------------------- credentials

#[derive(Debug, Clone, Serialize)]
pub struct CredentialMeta {
    pub username: String,
    pub known: bool,
    pub source: String,
    pub updated_at: DateTime<Utc>,
}

pub async fn credential_meta(
    pool: &PgPool,
    vm_id: Uuid,
) -> Result<Option<CredentialMeta>, StoreError> {
    let row: Option<(String, bool, String, DateTime<Utc>)> = sqlx::query_as(
        "select username, known, source, updated_at from vm_credentials where vm_id = $1",
    )
    .bind(vm_id)
    .fetch_optional(pool)
    .await?;
    Ok(
        row.map(|(username, known, source, updated_at)| CredentialMeta {
            username,
            known,
            source,
            updated_at,
        }),
    )
}

pub async fn credential_sealed(
    pool: &PgPool,
    vm: &crate::Vm,
) -> Result<Option<Vec<u8>>, StoreError> {
    Ok(
        sqlx::query_scalar("select c.password_enc from vm_credentials c join vms v on c.vm_id=v.id
              where v.id=$1 and v.customer_id is not distinct from $2 and c.known and not exists(
                select from operations o where o.vm_id=v.id and o.state in ('queued','running')
                and o.kind in ('vm.credential','vm.reinstall','snapshot.rollback','backup.restore'))")
            .bind(vm.id).bind(vm.customer_id)
            .fetch_optional(pool)
            .await?
            .flatten(),
    )
}

pub(crate) async fn set_credential<'a>(
    pool: impl sqlx::PgExecutor<'a>,
    vm_id: Uuid,
    username: &str,
    sealed: Option<&[u8]>,
    source: &str,
) -> Result<(), StoreError> {
    sqlx::query(
        "insert into vm_credentials (vm_id, username, password_enc, known, source, updated_at)
         values ($1, $2, $3, $4, $5, now())
         on conflict (vm_id) do update
            set username = excluded.username,
                password_enc = coalesce(excluded.password_enc, vm_credentials.password_enc),
                known = excluded.known or vm_credentials.known,
                source = excluded.source,
                updated_at = now()",
    )
    .bind(vm_id)
    .bind(username)
    .bind(sealed)
    .bind(sealed.is_some())
    .bind(source)
    .execute(pool)
    .await?;
    Ok(())
}

/// Accept the secret only from the operation that still owns this VM. Neither the
/// result nor the public operation payload carries the sealed or plaintext password.
pub async fn finish_credential(
    pool: &PgPool,
    vm: &crate::Vm,
    op: Uuid,
    sealed: &[u8],
) -> Result<(), StoreError> {
    let mut tx = pool.begin().await?;
    crate::vms::lock_owner(&mut tx, vm).await?;
    let r=sqlx::query("update operations set state='succeeded',finished_at=now() where id=$1 and vm_id=$2
        and customer_id is not distinct from $3 and kind='vm.credential' and state in ('queued','running')
        and timeout_at>clock_timestamp()")
        .bind(op).bind(vm.id).bind(vm.customer_id).execute(&mut *tx).await?;
    if r.rows_affected() != 1 {
        return Err(StoreError::Conflict(
            "Credential update requires reconciliation.".into(),
        ));
    }
    set_credential(&mut *tx, vm.id, "root", Some(sealed), "manual").await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------- DNS

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct VmDns {
    pub nameservers: Vec<String>,
    pub search_domain: Option<String>,
    pub updated_at: DateTime<Utc>,
    pub applied_at: Option<DateTime<Utc>>,
    pub applied_error: Option<String>,
}

pub async fn dns_get(pool: &PgPool, vm_id: Uuid) -> Result<Option<VmDns>, StoreError> {
    Ok(sqlx::query_as::<_, VmDns>(
        "select nameservers, search_domain, updated_at, applied_at, applied_error
         from vm_dns where vm_id = $1",
    )
    .bind(vm_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn dns_set(
    pool: &PgPool,
    vm_id: Uuid,
    nameservers: &[String],
    search_domain: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query(
        "insert into vm_dns (vm_id, nameservers, search_domain, updated_at)
         values ($1, $2, $3, now())
         on conflict (vm_id) do update
            set nameservers = excluded.nameservers,
                search_domain = excluded.search_domain,
                updated_at = now()",
    )
    .bind(vm_id)
    .bind(nameservers)
    .bind(search_domain)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn dns_mark_applied(
    pool: &PgPool,
    vm_id: Uuid,
    error: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query(
        "update vm_dns set applied_at = case when $2::text is null then now() else applied_at end,
                applied_error = $2 where vm_id = $1",
    )
    .bind(vm_id)
    .bind(error)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- firewall

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FirewallRule {
    pub id: Uuid,
    pub pve_pos: Option<i32>,
    pub direction: String,
    pub action: String,
    pub proto: String,
    pub source: Option<String>,
    pub dest: Option<String>,
    pub dport: Option<String>,
    pub sport: Option<String>,
    pub comment: Option<String>,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
}

pub async fn firewall_list(pool: &PgPool, vm_id: Uuid) -> Result<Vec<FirewallRule>, StoreError> {
    Ok(sqlx::query_as::<_, FirewallRule>(
        "select id, pve_pos, direction, action, proto, source, dest, dport, sport, comment,
                enabled, created_at
         from firewall_rules where vm_id = $1 order by created_at",
    )
    .bind(vm_id)
    .fetch_all(pool)
    .await?)
}

pub struct NewFirewallRule<'a> {
    pub vm_id: Uuid,
    pub direction: &'a str,
    pub action: &'a str,
    pub proto: &'a str,
    pub source: Option<&'a str>,
    pub dest: Option<&'a str>,
    pub dport: Option<&'a str>,
    pub sport: Option<&'a str>,
    pub comment: Option<&'a str>,
    pub created_by: Option<Uuid>,
    pub pve_pos: Option<i32>,
}

pub async fn firewall_add(
    pool: &PgPool,
    r: NewFirewallRule<'_>,
) -> Result<FirewallRule, StoreError> {
    Ok(sqlx::query_as::<_, FirewallRule>(
        "insert into firewall_rules
            (vm_id, direction, action, proto, source, dest, dport, sport, comment, created_by, pve_pos)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         returning id, pve_pos, direction, action, proto, source, dest, dport, sport, comment,
                   enabled, created_at",
    )
    .bind(r.vm_id)
    .bind(r.direction)
    .bind(r.action)
    .bind(r.proto)
    .bind(r.source)
    .bind(r.dest)
    .bind(r.dport)
    .bind(r.sport)
    .bind(r.comment)
    .bind(r.created_by)
    .bind(r.pve_pos)
    .fetch_one(pool)
    .await?)
}

/// Returns `Some(pve_pos)` when the row existed; the position is `None` for rules the node
/// never numbered (for example ones recorded while the node API was unreachable).
pub async fn firewall_delete(
    pool: &PgPool,
    vm_id: Uuid,
    id: Uuid,
) -> Result<Option<Option<i32>>, StoreError> {
    let row: Option<(Option<i32>,)> =
        sqlx::query_as("delete from firewall_rules where id = $1 and vm_id = $2 returning pve_pos")
            .bind(id)
            .bind(vm_id)
            .fetch_optional(pool)
            .await?;
    Ok(row.map(|(pos,)| pos))
}

// ---------------------------------------------------------------- allowed ISOs

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AllowedIso {
    pub id: Uuid,
    pub node_name: String,
    pub storage: String,
    pub volid: String,
    pub label: Option<String>,
    pub enabled: bool,
}

pub async fn isos_for_node(pool: &PgPool, node_name: &str) -> Result<Vec<AllowedIso>, StoreError> {
    Ok(sqlx::query_as::<_, AllowedIso>(
        "select id, node_name, storage, volid, label, enabled from allowed_isos
         where node_name = $1 and enabled order by label, volid",
    )
    .bind(node_name)
    .fetch_all(pool)
    .await?)
}

pub async fn iso_allow(
    pool: &PgPool,
    node_name: &str,
    storage: &str,
    volid: &str,
    label: Option<&str>,
) -> Result<AllowedIso, StoreError> {
    Ok(sqlx::query_as::<_, AllowedIso>(
        "insert into allowed_isos (node_name, storage, volid, label)
         values ($1, $2, $3, $4)
         on conflict (volid) do update set enabled = true, label = excluded.label
         returning id, node_name, storage, volid, label, enabled",
    )
    .bind(node_name)
    .bind(storage)
    .bind(volid)
    .bind(label)
    .fetch_one(pool)
    .await?)
}

pub async fn iso_is_allowed(pool: &PgPool, node: &str, volid: &str) -> Result<bool, StoreError> {
    let found: Option<bool> = sqlx::query_scalar(
        "select enabled from allowed_isos where volid = $1 and node_name=$2 and enabled limit 1",
    )
    .bind(volid)
    .bind(node)
    .fetch_optional(pool)
    .await?;
    Ok(found.unwrap_or(false))
}

// ---------------------------------------------------------------- rescue

#[derive(Debug, Clone, Serialize)]
pub struct RescueState {
    pub active: bool,
    pub iso_volid: Option<String>,
    pub enabled_at: Option<DateTime<Utc>>,
}

pub async fn rescue_get(pool: &PgPool, vm_id: Uuid) -> Result<RescueState, StoreError> {
    let row: Option<(bool, Option<String>, Option<DateTime<Utc>>)> =
        sqlx::query_as("select active, iso_volid, enabled_at from vm_rescue where vm_id = $1")
            .bind(vm_id)
            .fetch_optional(pool)
            .await?;
    Ok(match row {
        Some((active, iso_volid, enabled_at)) => RescueState {
            active,
            iso_volid,
            enabled_at,
        },
        None => RescueState {
            active: false,
            iso_volid: None,
            enabled_at: None,
        },
    })
}

pub async fn rescue_set(
    pool: &PgPool,
    vm_id: Uuid,
    active: bool,
    iso_volid: Option<&str>,
    sealed: Option<&[u8]>,
) -> Result<(), StoreError> {
    sqlx::query(
        "insert into vm_rescue (vm_id, active, iso_volid, password_enc, enabled_at, disabled_at)
         values ($1, $2, $3, $4, now(), null)
         on conflict (vm_id) do update
            set active = excluded.active,
                iso_volid = excluded.iso_volid,
                password_enc = coalesce(excluded.password_enc, vm_rescue.password_enc),
                enabled_at = case when excluded.active then now() else vm_rescue.enabled_at end,
                disabled_at = case when excluded.active then null else now() end",
    )
    .bind(vm_id)
    .bind(active)
    .bind(iso_volid)
    .bind(sealed)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn rescue_sealed(pool: &PgPool, vm_id: Uuid) -> Result<Option<Vec<u8>>, StoreError> {
    Ok(
        sqlx::query_scalar("select password_enc from vm_rescue where vm_id = $1")
            .bind(vm_id)
            .fetch_optional(pool)
            .await?
            .flatten(),
    )
}

// ---------------------------------------------------------------- schedules

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct VmSchedule {
    pub id: Uuid,
    pub vm_id: Uuid,
    pub kind: String,
    pub time_of_day: Option<String>,
    pub weekday: Option<i16>,
    pub timezone: String,
    pub enabled: bool,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_status: Option<String>,
    pub created_at: DateTime<Utc>,
}

pub async fn schedules_list(pool: &PgPool, vm_id: Uuid) -> Result<Vec<VmSchedule>, StoreError> {
    Ok(sqlx::query_as::<_, VmSchedule>(
        "select id, vm_id, kind, time_of_day, weekday, timezone, enabled, last_run_at,
                last_status, created_at
         from vm_schedules where vm_id = $1 order by created_at",
    )
    .bind(vm_id)
    .fetch_all(pool)
    .await?)
}

pub async fn schedule_create(
    pool: &PgPool,
    vm: &crate::Vm,
    kind: &str,
    time_of_day: &str,
    weekday: Option<i16>,
    timezone: &str,
    created_by: Option<Uuid>,
) -> Result<VmSchedule, StoreError> {
    let mut tx = pool.begin().await?;
    crate::vms::lock_owner(&mut tx, vm).await?;
    if sqlx::query_scalar::<_, i64>("select count(*) from vm_schedules where vm_id=$1")
        .bind(vm.id)
        .fetch_one(&mut *tx)
        .await?
        >= 8
    {
        return Err(StoreError::Conflict(
            "The server already has 8 schedules.".into(),
        ));
    }
    let row = sqlx::query_as::<_, VmSchedule>(
        "insert into vm_schedules (vm_id, kind, time_of_day, weekday, timezone, created_by)
         values ($1, $2, $3, $4, $5, $6)
         returning id, vm_id, kind, time_of_day, weekday, timezone, enabled, last_run_at,
                   last_status, created_at",
    )
    .bind(vm.id)
    .bind(kind)
    .bind(time_of_day)
    .bind(weekday)
    .bind(timezone)
    .bind(created_by)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn schedule_toggle(
    pool: &PgPool,
    vm: &crate::Vm,
    id: Uuid,
    enabled: bool,
    actor: Uuid,
) -> Result<bool, StoreError> {
    let mut tx = pool.begin().await?;
    crate::vms::lock_owner(&mut tx, vm).await?;
    let r = sqlx::query(
        "update vm_schedules set enabled=$3,created_by=case when $3 then $4 else created_by end
        where id=$1 and vm_id=$2",
    )
    .bind(id)
    .bind(vm.id)
    .bind(enabled)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(r.rows_affected() > 0)
}

pub async fn schedule_delete(pool: &PgPool, vm: &crate::Vm, id: Uuid) -> Result<bool, StoreError> {
    let mut tx = pool.begin().await?;
    crate::vms::lock_owner(&mut tx, vm).await?;
    let r = sqlx::query("delete from vm_schedules where id = $1 and vm_id = $2")
        .bind(id)
        .bind(vm.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(r.rows_affected() > 0)
}
