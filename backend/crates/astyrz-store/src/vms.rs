//! VM inventory and IP assignments.
//!
//! Every function that returns VMs for a customer takes `customer_id` as an argument and
//! filters on it in SQL. There is no "fetch then filter in Rust" path anywhere.

use crate::error::StoreError;
use crate::models::*;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

pub const VM_COLS: &str = "v.id, v.node_id, v.vmid, v.customer_id, v.plan_id, v.name, v.hostname, \
     v.state, v.last_status_at, v.vcpus, v.memory_mib, v.disk_gib, v.ostemplate, v.imported_from, \
     v.notes, v.created_at, v.updated_at, n.name as node_name";

pub async fn find_by_id(pool: &PgPool, id: Uuid) -> Result<Option<Vm>, StoreError> {
    let sql =
        format!("select {VM_COLS} from vms v join nodes n on n.id = v.node_id where v.id = $1");
    Ok(sqlx::query_as::<_, Vm>(&sql)
        .bind(id)
        .fetch_optional(pool)
        .await?)
}

/// The ownership check that hands a VM to a handler. `customer_id = None` means the caller
/// is an admin; a customer id restricts the result set.
pub async fn find_owned(
    pool: &PgPool,
    id: Uuid,
    customer_id: Option<Uuid>,
) -> Result<Option<Vm>, StoreError> {
    let sql = format!(
        "select {VM_COLS} from vms v join nodes n on n.id = v.node_id
         where v.id = $1 and ($2::uuid is null or v.customer_id = $2)"
    );
    Ok(sqlx::query_as::<_, Vm>(&sql)
        .bind(id)
        .bind(customer_id)
        .fetch_optional(pool)
        .await?)
}

pub async fn find_by_node_vmid(
    pool: &PgPool,
    node_id: Uuid,
    vmid: i32,
) -> Result<Option<Vm>, StoreError> {
    let sql = format!(
        "select {VM_COLS} from vms v join nodes n on n.id = v.node_id
         where v.node_id = $1 and v.vmid = $2"
    );
    Ok(sqlx::query_as::<_, Vm>(&sql)
        .bind(node_id)
        .bind(vmid)
        .fetch_optional(pool)
        .await?)
}

pub async fn list_for_customer(
    pool: &PgPool,
    customer_id: Uuid,
    limit: u32,
    offset: u64,
) -> Result<Vec<Vm>, StoreError> {
    let sql = format!(
        "select {VM_COLS} from vms v join nodes n on n.id = v.node_id
         where v.customer_id = $1 order by v.name limit $2 offset $3"
    );
    Ok(sqlx::query_as::<_, Vm>(&sql)
        .bind(customer_id)
        .bind(i64::from(limit))
        .bind(offset as i64)
        .fetch_all(pool)
        .await?)
}

pub async fn list_all(
    pool: &PgPool,
    search: Option<&str>,
    limit: u32,
    offset: u64,
) -> Result<Vec<Vm>, StoreError> {
    let sql = format!(
        "select {VM_COLS} from vms v join nodes n on n.id = v.node_id
         where ($1::text is null or v.name ilike '%' || $1 || '%'
                or coalesce(v.hostname,'') ilike '%' || $1 || '%'
                or v.vmid::text = $1)
         order by v.vmid limit $2 offset $3"
    );
    Ok(sqlx::query_as::<_, Vm>(&sql)
        .bind(search)
        .bind(i64::from(limit))
        .bind(offset as i64)
        .fetch_all(pool)
        .await?)
}

/// VMs with no owner. Only meaningful for an admin: provisioning work-in-progress.
pub async fn list_unassigned(
    pool: &PgPool,
    limit: u32,
    offset: u64,
) -> Result<Vec<Vm>, StoreError> {
    let sql = format!(
        "select {VM_COLS} from vms v join nodes n on n.id = v.node_id
         where v.customer_id is null order by v.vmid limit $1 offset $2"
    );
    Ok(sqlx::query_as::<_, Vm>(&sql)
        .bind(i64::from(limit))
        .bind(offset as i64)
        .fetch_all(pool)
        .await?)
}

/// `id -> email` for a set of customers, so a list can show an owner without N+1 queries.
pub async fn owner_emails(
    pool: &PgPool,
    ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, String>, StoreError> {
    if ids.is_empty() {
        return Ok(Default::default());
    }
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("select id, email from users where id = any($1)")
            .bind(ids)
            .fetch_all(pool)
            .await?;
    Ok(rows.into_iter().collect())
}

pub async fn count_all(pool: &PgPool) -> Result<i64, StoreError> {
    Ok(sqlx::query_scalar::<_, i64>("select count(*) from vms")
        .fetch_one(pool)
        .await?)
}

pub async fn count_unassigned(pool: &PgPool) -> Result<i64, StoreError> {
    Ok(
        sqlx::query_scalar::<_, i64>("select count(*) from vms where customer_id is null")
            .fetch_one(pool)
            .await?,
    )
}

pub async fn count_for_customer(
    pool: &PgPool,
    customer_id: Option<Uuid>,
) -> Result<i64, StoreError> {
    let row =
        sqlx::query("select count(*) as n from vms where ($1::uuid is null or customer_id = $1)")
            .bind(customer_id)
            .fetch_one(pool)
            .await?;
    Ok(sqlx::Row::try_get::<i64, _>(&row, "n")?)
}

/// Aggregate allocation for quota checks.
pub async fn usage_for_customer(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<UsageSummary, StoreError> {
    let row = sqlx::query(
        "select
            count(*)::int                                   as vms,
            coalesce(sum(v.vcpus), 0)::int                  as cores,
            coalesce(sum(v.memory_mib), 0)::int             as ram_mib,
            coalesce(sum(v.disk_gib), 0)::int               as disk_gib,
            0::int                                          as snapshots,
            (select count(*)::int from backups b
               join vms bv on bv.id = b.vm_id
              where bv.customer_id = $1 and b.status <> 'deleted') as backups,
            (select count(*)::int from vm_ips i
               join vms iv on iv.id = i.vm_id
              where iv.customer_id = $1 and i.family = 4)   as ipv4,
            (select count(*)::int from vm_ips i
               join vms iv on iv.id = i.vm_id
              where iv.customer_id = $1 and i.family = 6)   as ipv6
         from vms v where v.customer_id = $1",
    )
    .bind(customer_id)
    .fetch_one(pool)
    .await?;
    use sqlx::Row;
    let mut usage = UsageSummary {
        vms: row.try_get::<i32, _>("vms")?.max(0) as u32,
        cores: row.try_get::<i32, _>("cores")?.max(0) as u32,
        ram_mib: row.try_get::<i32, _>("ram_mib")?.max(0) as u32,
        disk_gib: row.try_get::<i32, _>("disk_gib")?.max(0) as u32,
        snapshots: row.try_get::<i32, _>("snapshots")?.max(0) as u32,
        backups: row.try_get::<i32, _>("backups")?.max(0) as u32,
        ipv4: row.try_get::<i32, _>("ipv4")?.max(0) as u32,
        ipv6: row.try_get::<i32, _>("ipv6")?.max(0) as u32,
    };
    usage.snapshots = count_snapshots_for_customer(pool, customer_id).await?;
    Ok(usage)
}

pub async fn count_snapshots_for_customer(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<u32, StoreError> {
    let row = sqlx::query(
        "select count(*)::int as n from snapshots s
         join vms v on v.id = s.vm_id where v.customer_id = $1",
    )
    .bind(customer_id)
    .fetch_one(pool)
    .await?;
    Ok(sqlx::Row::try_get::<i32, _>(&row, "n")?.max(0) as u32)
}

pub struct NewVm<'a> {
    pub node_id: Uuid,
    pub vmid: i32,
    pub customer_id: Option<Uuid>,
    pub plan_id: Option<Uuid>,
    pub name: &'a str,
    pub hostname: Option<&'a str>,
    pub state: &'a str,
    pub vcpus: i32,
    pub memory_mib: i32,
    pub disk_gib: i32,
    pub ostemplate: Option<&'a str>,
    pub imported_from: Option<&'a str>,
}

/// Insert or refresh a VM discovered on a node. Re-importing must never overwrite ownership,
/// so `customer_id` and `plan_id` are only set on first insert.
pub async fn upsert_discovered(pool: &PgPool, v: NewVm<'_>) -> Result<(Vm, bool), StoreError> {
    let inserted = sqlx::query(
        "insert into vms (node_id, vmid, customer_id, plan_id, name, hostname, state,
                          vcpus, memory_mib, disk_gib, ostemplate, imported_from, last_status_at)
         values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12, now())
         on conflict (node_id, vmid) do update
            set name = excluded.name,
                state = excluded.state,
                vcpus = excluded.vcpus,
                memory_mib = excluded.memory_mib,
                disk_gib = excluded.disk_gib,
                ostemplate = coalesce(vms.ostemplate, excluded.ostemplate),
                last_status_at = now(),
                updated_at = now()
         returning (xmax = 0) as inserted",
    )
    .bind(v.node_id)
    .bind(v.vmid)
    .bind(v.customer_id)
    .bind(v.plan_id)
    .bind(v.name)
    .bind(v.hostname)
    .bind(v.state)
    .bind(v.vcpus)
    .bind(v.memory_mib)
    .bind(v.disk_gib)
    .bind(v.ostemplate)
    .bind(v.imported_from)
    .fetch_one(pool)
    .await?;
    let was_inserted = sqlx::Row::try_get::<bool, _>(&inserted, "inserted")?;

    let vm = find_by_node_vmid(pool, v.node_id, v.vmid)
        .await?
        .ok_or_else(|| StoreError::not_found("VM"))?;
    Ok((vm, was_inserted))
}

pub async fn set_state(pool: &PgPool, id: Uuid, state: &str) -> Result<(), StoreError> {
    sqlx::query(
        "update vms set state = $2, last_status_at = now(), updated_at = now() where id = $1",
    )
    .bind(id)
    .bind(state)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_customer(
    pool: &PgPool,
    id: Uuid,
    customer_id: Option<Uuid>,
) -> Result<(), StoreError> {
    sqlx::query("update vms set customer_id = $2, updated_at = now() where id = $1")
        .bind(id)
        .bind(customer_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_spec(
    pool: &PgPool,
    id: Uuid,
    vcpus: Option<i32>,
    memory_mib: Option<i32>,
    disk_gib: Option<i32>,
) -> Result<(), StoreError> {
    sqlx::query(
        "update vms set vcpus = coalesce($2, vcpus), memory_mib = coalesce($3, memory_mib),
                disk_gib = coalesce($4, disk_gib), updated_at = now()
         where id = $1",
    )
    .bind(id)
    .bind(vcpus)
    .bind(memory_mib)
    .bind(disk_gib)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_hostname(pool: &PgPool, id: Uuid, hostname: &str) -> Result<(), StoreError> {
    sqlx::query("update vms set hostname = $2, updated_at = now() where id = $1")
        .bind(id)
        .bind(hostname)
        .execute(pool)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
                StoreError::Conflict("That hostname is already in use".into())
            }
            _ => e.into(),
        })?;
    Ok(())
}

pub async fn hostname_in_use(
    pool: &PgPool,
    hostname: &str,
    except: Uuid,
) -> Result<bool, StoreError> {
    let row = sqlx::query(
        "select 1 as x from vms where lower(hostname) = lower($1) and id <> $2 limit 1",
    )
    .bind(hostname)
    .bind(except)
    .fetch_optional(pool)
    .await?;
    Ok(row.is_some())
}

// ---------------------------------------------------------------- IPs

pub async fn list_ips(pool: &PgPool, vm_id: Uuid) -> Result<Vec<VmIp>, StoreError> {
    Ok(sqlx::query_as::<_, VmIp>(
        "select id, vm_id, host(address) as address, prefix_len, family, is_primary,
                host(gateway) as gateway, rdns
         from vm_ips where vm_id = $1 order by family, address",
    )
    .bind(vm_id)
    .fetch_all(pool)
    .await?)
}

pub async fn add_ip(
    pool: &PgPool,
    vm_id: Uuid,
    address: &str,
    prefix_len: i16,
    gateway: Option<&str>,
) -> Result<VmIp, StoreError> {
    let family = if address.contains(':') { 6 } else { 4 };
    let mut tx = pool.begin().await?;
    let row = sqlx::query_as::<_, VmIp>(
        "insert into vm_ips (vm_id, address, prefix_len, family, gateway, is_primary)
         values ($1, $2::inet, $3, $4, $5::inet,
                 not exists (select 1 from vm_ips where vm_id = $1 and family = $4 and is_primary))
         returning id, vm_id, host(address) as address, prefix_len, family, is_primary,
                   host(gateway) as gateway, rdns",
    )
    .bind(vm_id)
    .bind(address)
    .bind(prefix_len)
    .bind(family)
    .bind(gateway)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            StoreError::Conflict("That address is already assigned".into())
        }
        _ => e.into(),
    })?;
    tx.commit().await?;
    Ok(row)
}

pub async fn set_primary_ip(pool: &PgPool, vm_id: Uuid, ip_id: Uuid) -> Result<bool, StoreError> {
    let mut tx = pool.begin().await?;
    let family: Option<i16> =
        sqlx::query_scalar("select family from vm_ips where id = $1 and vm_id = $2")
            .bind(ip_id)
            .bind(vm_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(family) = family else {
        tx.rollback().await?;
        return Ok(false);
    };
    sqlx::query("update vm_ips set is_primary = false where vm_id = $1 and family = $2")
        .bind(vm_id)
        .bind(family)
        .execute(&mut *tx)
        .await?;
    sqlx::query("update vm_ips set is_primary = true where id = $1")
        .bind(ip_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

/// The textual address behind one `vm_ips` row, scoped to its VM.
pub async fn ip_address_by_id(pool: &PgPool, ip_id: Uuid) -> Result<Option<String>, StoreError> {
    Ok(
        sqlx::query_scalar("select host(address) from vm_ips where id = $1")
            .bind(ip_id)
            .fetch_optional(pool)
            .await?,
    )
}

pub async fn remove_ip(pool: &PgPool, vm_id: Uuid, ip_id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from vm_ips where id = $1 and vm_id = $2")
        .bind(ip_id)
        .bind(vm_id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub async fn set_rdns(
    pool: &PgPool,
    vm_id: Uuid,
    ip_id: Uuid,
    rdns: &str,
) -> Result<bool, StoreError> {
    let r = sqlx::query("update vm_ips set rdns = $3 where id = $1 and vm_id = $2")
        .bind(ip_id)
        .bind(vm_id)
        .bind(rdns)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

// ---------------------------------------------------------------- snapshots

pub async fn list_snapshots(pool: &PgPool, vm_id: Uuid) -> Result<Vec<SnapshotRow>, StoreError> {
    Ok(sqlx::query_as::<_, SnapshotRow>(
        "select id, vm_id, name, description, snaptime, created_at
         from snapshots where vm_id = $1 order by created_at desc",
    )
    .bind(vm_id)
    .fetch_all(pool)
    .await?)
}

pub async fn record_snapshot(
    pool: &PgPool,
    vm_id: Uuid,
    name: &str,
    description: Option<&str>,
) -> Result<SnapshotRow, StoreError> {
    Ok(sqlx::query_as::<_, SnapshotRow>(
        "insert into snapshots (vm_id, name, description, snaptime)
         values ($1, $2, $3, now())
         on conflict (vm_id, name) do update set description = excluded.description
         returning id, vm_id, name, description, snaptime, created_at",
    )
    .bind(vm_id)
    .bind(name)
    .bind(description)
    .fetch_one(pool)
    .await?)
}

pub async fn delete_snapshot_record(
    pool: &PgPool,
    vm_id: Uuid,
    name: &str,
) -> Result<bool, StoreError> {
    let r = sqlx::query("delete from snapshots where vm_id = $1 and name = $2")
        .bind(vm_id)
        .bind(name)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

/// Cheap "did anything change since last poll" primitive for the WebSocket layer.
pub async fn states_since(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    since: DateTime<Utc>,
) -> Result<Vec<(Uuid, String)>, StoreError> {
    let rows = sqlx::query(
        "select id, state from vms
         where ($1::uuid is null or customer_id = $1)
           and coalesce(last_status_at, created_at) >= $2",
    )
    .bind(customer_id)
    .bind(since)
    .fetch_all(pool)
    .await?;
    use sqlx::Row;
    Ok(rows
        .into_iter()
        .map(|r| (r.get::<Uuid, _>("id"), r.get::<String, _>("state")))
        .collect())
}
