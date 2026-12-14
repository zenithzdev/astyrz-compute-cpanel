//! IP address management.
//!
//! Allocation is the only operation that can race, and it is the one that must never hand the
//! same address to two servers. It runs as one transaction:
//!   1. `select … where status = 'free' order by address limit 1 for update skip locked`
//!   2. mark it `assigned`, stamp the VM and customer, write history, mirror into `vm_ips`
//! Two workers doing this at the same time each take a *different* row (skip locked) or one waits,
//! so a second selection can never return an address the first already claimed.

use crate::error::StoreError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::net::IpAddr;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct IpPool {
    pub id: Uuid,
    pub name: String,
    pub cidr: String,
    pub family: i16,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub vlan: Option<i32>,
    pub is_public: bool,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub total: i64,
    pub free: i64,
    pub assigned: i64,
    pub reserved: i64,
    pub blocked: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct IpAddress {
    pub id: Uuid,
    pub pool_id: Uuid,
    pub address: String,
    pub prefix_len: i16,
    pub status: String,
    pub vm_id: Option<Uuid>,
    pub vm_name: Option<String>,
    pub customer_id: Option<Uuid>,
    pub customer_email: Option<String>,
    pub rdns: Option<String>,
    pub note: Option<String>,
    pub assigned_at: Option<DateTime<Utc>>,
}

pub const ADDRESS_SELECT: &str = "
    select a.id, a.pool_id, host(a.address) as address, a.prefix_len, a.status,
           a.vm_id, v.name as vm_name, a.customer_id, u.email as customer_email,
           a.rdns, a.note, a.assigned_at
    from ip_addresses a
    left join vms v on v.id = a.vm_id
    left join users u on u.id = a.customer_id";

/// Everything needed to compute a pool's usable range before it is inserted.
pub struct ParsedCidr {
    pub network: IpAddr,
    pub prefix: u8,
    pub family: i16,
}

pub fn parse_cidr(raw: &str) -> Result<ParsedCidr, String> {
    let (addr, len) = raw
        .split_once('/')
        .ok_or_else(|| "Use CIDR notation, for example 203.0.113.0/24".to_string())?;
    let network: IpAddr = addr
        .trim()
        .parse()
        .map_err(|_| "That is not a valid IP address".to_string())?;
    let prefix: u8 = len
        .trim()
        .parse()
        .map_err(|_| "That is not a valid prefix length".to_string())?;
    let family = if network.is_ipv4() { 4 } else { 6 };
    let max = if family == 4 { 32 } else { 128 };
    if prefix > max {
        return Err(format!("A /{prefix} is not valid for IPv{family}"));
    }
    // Reject a host address inside a network: 203.0.113.5/24 must be given as 203.0.113.0/24.
    let base = network_base(network, prefix)?;
    if base != network {
        return Err(format!(
            "That address is inside the network; use {base}/{prefix}"
        ));
    }
    Ok(ParsedCidr {
        network,
        prefix,
        family,
    })
}

fn network_base(addr: IpAddr, prefix: u8) -> Result<IpAddr, String> {
    match addr {
        IpAddr::V4(v4) => {
            let bits = u32::from(v4);
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            };
            Ok(IpAddr::V4((bits & mask).into()))
        }
        IpAddr::V6(v6) => {
            let bits = u128::from(v6);
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            };
            Ok(IpAddr::V6((bits & mask).into()))
        }
    }
}

/// The IPv4 addresses a pool actually offers.
///
/// Network and broadcast are excluded for /30 and larger; /31 and /32 are point-to-point and
/// host routes respectively, so every address in them is usable.
pub fn usable_ipv4(network: IpAddr, prefix: u8) -> Vec<(String, i16)> {
    let IpAddr::V4(v4) = network else {
        return Vec::new();
    };
    let base = u32::from(v4);
    if prefix >= 31 {
        let count: u32 = 1 << (32 - prefix);
        return (0..count)
            .map(|i| (IpAddr::V4((base + i).into()).to_string(), prefix as i16))
            .collect();
    }
    let count: u32 = 1u32 << (32 - prefix);
    (1..count - 1)
        .map(|i| (IpAddr::V4((base + i).into()).to_string(), prefix as i16))
        .collect()
}

/// IPv6 is allocated per /64 block, not per address: a /64 is what a customer actually gets.
pub fn ipv6_block(network: IpAddr, pool_prefix: u8, index: u64) -> Option<(String, i16)> {
    let IpAddr::V6(v6) = network else { return None };
    if pool_prefix > 64 {
        return None;
    }
    let bits = u128::from(v6);
    let block = bits + ((index as u128) << 64);
    Some((format!("{}/64", IpAddr::V6(block.into())), 64))
}

pub async fn create_pool(
    pool: &PgPool,
    name: &str,
    parsed: &ParsedCidr,
    gateway: Option<&str>,
    dns: &[String],
    vlan: Option<i32>,
    is_public: bool,
    notes: Option<&str>,
) -> Result<Uuid, StoreError> {
    let mut tx = pool.begin().await?;
    let cidr_text = format!("{}/{}", parsed.network, parsed.prefix);
    let id: Uuid = sqlx::query_scalar(
        "insert into ip_pools (name, cidr, family, gateway, dns, vlan, is_public, notes)
         values ($1, $2::cidr, $3, $4::inet, $5, $6, $7, $8) returning id",
    )
    .bind(name)
    .bind(&cidr_text)
    .bind(parsed.family)
    .bind(gateway)
    .bind(dns)
    .bind(vlan)
    .bind(is_public)
    .bind(notes)
    .fetch_one(&mut *tx)
    .await?;

    if parsed.family == 4 {
        let hosts = usable_ipv4(parsed.network, parsed.prefix);
        for chunk in hosts.chunks(500) {
            let addrs: Vec<String> = chunk.iter().map(|(a, _)| a.clone()).collect();
            let prefix: i16 = chunk[0].1;
            sqlx::query(
                "insert into ip_addresses (pool_id, address, prefix_len, status)
                 select $1, x::inet, $2, 'free' from unnest($3::text[]) as x",
            )
            .bind(id)
            .bind(prefix)
            .bind(&addrs)
            .execute(&mut *tx)
            .await?;
        }
    }
    // IPv6 rows are materialised lazily at allocation time from `ipv6_next`.
    tx.commit().await?;
    Ok(id)
}

pub async fn list_pools(pool: &PgPool) -> Result<Vec<IpPool>, StoreError> {
    Ok(sqlx::query_as::<_, IpPool>(
        "select p.id, p.name, host(p.cidr) as cidr, p.family, host(p.gateway) as gateway,
                p.dns, p.vlan, p.is_public, p.notes, p.created_at,
                count(a.id) as total,
                count(a.id) filter (where a.status = 'free') as free,
                count(a.id) filter (where a.status = 'assigned') as assigned,
                count(a.id) filter (where a.status = 'reserved') as reserved,
                count(a.id) filter (where a.status = 'blocked') as blocked
         from ip_pools p left join ip_addresses a on a.pool_id = p.id
         group by p.id order by p.name",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn pool(pool: &PgPool, id: Uuid) -> Result<Option<IpPool>, StoreError> {
    Ok(sqlx::query_as::<_, IpPool>(
        "select p.id, p.name, host(p.cidr) as cidr, p.family, host(p.gateway) as gateway,
                p.dns, p.vlan, p.is_public, p.notes, p.created_at,
                count(a.id) as total,
                count(a.id) filter (where a.status = 'free') as free,
                count(a.id) filter (where a.status = 'assigned') as assigned,
                count(a.id) filter (where a.status = 'reserved') as reserved,
                count(a.id) filter (where a.status = 'blocked') as blocked
         from ip_pools p left join ip_addresses a on a.pool_id = p.id
         where p.id = $1 group by p.id",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list_addresses(
    pool: &PgPool,
    pool_id: Uuid,
    status: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<IpAddress>, StoreError> {
    let sql = format!(
        "{ADDRESS_SELECT} where a.pool_id = $1 and ($2::text is null or a.status = $2)
         order by a.address limit $3 offset $4"
    );
    Ok(sqlx::query_as::<_, IpAddress>(&sql)
        .bind(pool_id)
        .bind(status)
        .bind(limit)
        .bind(offset)
        .fetch_all(pool)
        .await?)
}

pub async fn list_for_customer(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<Vec<IpAddress>, StoreError> {
    Ok(sqlx::query_as::<_, IpAddress>(&format!(
        "{ADDRESS_SELECT} where a.customer_id = $1 order by a.address"
    ))
    .bind(customer_id)
    .fetch_all(pool)
    .await?)
}

pub async fn find_address(pool: &PgPool, id: Uuid) -> Result<Option<IpAddress>, StoreError> {
    Ok(
        sqlx::query_as::<_, IpAddress>(&format!("{ADDRESS_SELECT} where a.id = $1"))
            .bind(id)
            .fetch_optional(pool)
            .await?,
    )
}

async fn history(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    address_id: Uuid,
    vm_id: Option<Uuid>,
    customer_id: Option<Uuid>,
    action: &str,
    actor: Option<Uuid>,
    note: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query(
        "insert into ip_assignments (address_id, vm_id, customer_id, action, actor_id, note)
         values ($1, $2, $3, $4, $5, $6)",
    )
    .bind(address_id)
    .bind(vm_id)
    .bind(customer_id)
    .bind(action)
    .bind(actor)
    .bind(note)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Debug)]
pub enum AllocError {
    /// No free address left in any pool that fits.
    Exhausted,
    Store(String),
}

/// Claims one address for a VM. Concurrency-safe by construction (see module docs).
pub async fn allocate_for_vm(
    pool: &PgPool,
    vm_id: Uuid,
    customer_id: Uuid,
    pool_id: Option<Uuid>,
    family: Option<i16>,
    actor: Option<Uuid>,
    note: Option<&str>,
) -> Result<IpAddress, AllocError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| AllocError::Store(e.to_string()))?;

    // IPv6 pools hand out /64 blocks from a counter rather than from enumerated rows.
    if let Some(fam) = family {
        if fam == 6 {
            let row: Option<(Uuid, String, i32, Option<String>, i64)> = sqlx::query_as(
                "update ip_pools p
                 set ipv6_next = p.ipv6_next + 1
                 where p.family = 6 and ($1::uuid is null or p.id = $1)
                   and p.id = (select id from ip_pools where family = 6
                               and ($1::uuid is null or id = $1) order by name limit 1)
                 returning p.id, host(p.cidr), masklen(p.cidr)::int, host(p.gateway), p.ipv6_next - 1",
            )
            .bind(pool_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| AllocError::Store(e.to_string()))?;

            if let Some((pid, cidr_host, prefix, gw, index)) = row {
                let net: IpAddr = cidr_host.parse().map_err(|_| AllocError::Exhausted)?;
                let (block, len) =
                    ipv6_block(net, prefix as u8, index as u64).ok_or(AllocError::Exhausted)?;
                let addr_id: Uuid = sqlx::query_scalar(
                    "insert into ip_addresses
                        (pool_id, address, prefix_len, status, vm_id, customer_id, assigned_at, note)
                     values ($1, $2::inet, $3, 'assigned', $4, $5, now(), $6) returning id",
                )
                .bind(pid)
                .bind(&block)
                .bind(len)
                .bind(vm_id)
                .bind(customer_id)
                .bind(note)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| AllocError::Store(e.to_string()))?;
                history(
                    &mut tx,
                    addr_id,
                    Some(vm_id),
                    Some(customer_id),
                    "assign",
                    actor,
                    note,
                )
                .await
                .map_err(|e| AllocError::Store(e.to_string()))?;
                tx.commit()
                    .await
                    .map_err(|e| AllocError::Store(e.to_string()))?;
                return find_address(pool, addr_id)
                    .await
                    .map_err(|e| AllocError::Store(e.to_string()))?
                    .ok_or(AllocError::Exhausted);
            }
        }
    }

    // IPv4: take the lowest free address, skipping rows another transaction has locked.
    let row: Option<(Uuid, Uuid, String, i16, Option<String>)> = sqlx::query_as(
        "select a.id, a.pool_id, host(a.address), a.prefix_len, host(p.gateway)
         from ip_addresses a join ip_pools p on p.id = a.pool_id
         where a.status = 'free' and p.family = 4
           and ($1::uuid is null or a.pool_id = $1)
         order by a.address
         limit 1
         for update of a skip locked",
    )
    .bind(pool_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| AllocError::Store(e.to_string()))?;

    let Some((addr_id, _pid, address, prefix_len, gateway)) = row else {
        return Err(AllocError::Exhausted);
    };

    sqlx::query(
        "update ip_addresses
         set status = 'assigned', vm_id = $2, customer_id = $3, assigned_at = now(),
             note = coalesce($4, note)
         where id = $1",
    )
    .bind(addr_id)
    .bind(vm_id)
    .bind(customer_id)
    .bind(note)
    .execute(&mut *tx)
    .await
    .map_err(|e| AllocError::Store(e.to_string()))?;

    // Mirror into the per-VM view the network tab renders.
    let already: i64 = sqlx::query_scalar("select count(*) from vm_ips where vm_id = $1")
        .bind(vm_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| AllocError::Store(e.to_string()))?;
    sqlx::query(
        "insert into vm_ips (vm_id, address, prefix_len, family, is_primary, gateway)
         values ($1, $2::inet, $3, 4, $4, $5::inet)
         on conflict do nothing",
    )
    .bind(vm_id)
    .bind(&address)
    .bind(prefix_len)
    .bind(already == 0)
    .bind(gateway)
    .execute(&mut *tx)
    .await
    .map_err(|e| AllocError::Store(e.to_string()))?;

    history(
        &mut tx,
        addr_id,
        Some(vm_id),
        Some(customer_id),
        "assign",
        actor,
        note,
    )
    .await
    .map_err(|e| AllocError::Store(e.to_string()))?;

    tx.commit()
        .await
        .map_err(|e| AllocError::Store(e.to_string()))?;
    find_address(pool, addr_id)
        .await
        .map_err(|e| AllocError::Store(e.to_string()))?
        .ok_or(AllocError::Exhausted)
}

pub async fn release(
    pool: &PgPool,
    address_id: Uuid,
    actor: Option<Uuid>,
) -> Result<Option<IpAddress>, StoreError> {
    let mut tx = pool.begin().await?;
    let row: Option<(Option<Uuid>, Option<Uuid>, String)> = sqlx::query_as(
        "select vm_id, customer_id, host(address) from ip_addresses where id = $1 for update",
    )
    .bind(address_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((vm_id, customer_id, address)) = row else {
        return Ok(None);
    };

    sqlx::query(
        "update ip_addresses
         set status = 'free', vm_id = null, customer_id = null, assigned_at = null, rdns = null
         where id = $1",
    )
    .bind(address_id)
    .execute(&mut *tx)
    .await?;

    if let Some(vm) = vm_id {
        sqlx::query("delete from vm_ips where vm_id = $1 and host(address) = $2")
            .bind(vm)
            .bind(&address)
            .execute(&mut *tx)
            .await?;
        // Keep exactly one primary address if the released one was primary.
        sqlx::query(
            "update vm_ips set is_primary = true
             where id = (select id from vm_ips where vm_id = $1 order by address limit 1)
               and not exists (select 1 from vm_ips where vm_id = $1 and is_primary)",
        )
        .bind(vm)
        .execute(&mut *tx)
        .await?;
    }

    history(
        &mut tx,
        address_id,
        vm_id,
        customer_id,
        "release",
        actor,
        None,
    )
    .await?;
    tx.commit().await?;
    find_address(pool, address_id).await
}

pub async fn set_status(
    pool: &PgPool,
    address_id: Uuid,
    status: &str,
    note: Option<&str>,
    actor: Option<Uuid>,
) -> Result<Option<IpAddress>, StoreError> {
    let mut tx = pool.begin().await?;
    let action = match status {
        "reserved" => "reserve",
        "blocked" => "block",
        _ => "unblock",
    };
    let updated: Option<Uuid> = sqlx::query_scalar(
        "update ip_addresses
         set status = $2, note = coalesce($3, note),
             vm_id = case when $2 = 'assigned' then vm_id else null end,
             customer_id = case when $2 = 'assigned' then customer_id else null end
         where id = $1 and status <> 'assigned'
         returning id",
    )
    .bind(address_id)
    .bind(status)
    .bind(note)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(id) = updated else {
        return Ok(None);
    };
    history(&mut tx, id, None, None, action, actor, note).await?;
    tx.commit().await?;
    find_address(pool, id).await
}

pub async fn set_rdns(
    pool: &PgPool,
    address_id: Uuid,
    rdns: Option<&str>,
) -> Result<Option<IpAddress>, StoreError> {
    sqlx::query("update ip_addresses set rdns = $2 where id = $1")
        .bind(address_id)
        .bind(rdns)
        .execute(pool)
        .await?;
    find_address(pool, address_id).await
}

pub async fn history_for(
    pool: &PgPool,
    address_id: Uuid,
) -> Result<Vec<serde_json::Value>, StoreError> {
    let rows: Vec<(
        i64,
        Option<Uuid>,
        Option<Uuid>,
        String,
        Option<String>,
        chrono::DateTime<Utc>,
        Option<String>,
    )> = sqlx::query_as(
        "select h.id, h.vm_id, h.customer_id, h.action, u.email, h.created_at, h.note
             from ip_assignments h left join users u on u.id = h.actor_id
             where h.address_id = $1 order by h.created_at desc limit 50",
    )
    .bind(address_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, vm, cust, action, actor, at, note)| {
            serde_json::json!({
                "id": id, "vm_id": vm, "customer_id": cust, "action": action,
                "actor": actor, "at": at, "note": note
            })
        })
        .collect())
}

// ---------------------------------------------------------------- requests

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct IpRequest {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub customer_email: Option<String>,
    pub server_id: Uuid,
    pub server_name: Option<String>,
    pub count: i32,
    pub reason: Option<String>,
    pub status: String,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

pub async fn create_request(
    pool: &PgPool,
    customer_id: Uuid,
    server_id: Uuid,
    count: i32,
    reason: Option<&str>,
) -> Result<IpRequest, StoreError> {
    Ok(sqlx::query_as::<_, IpRequest>(
        "with ins as (
            insert into ip_requests (customer_id, server_id, count, reason)
            values ($1, $2, $3, $4) returning *
         )
         select ins.id, ins.customer_id, u.email as customer_email, ins.server_id, v.name as server_name,
                ins.count, ins.reason, ins.status, ins.note, ins.created_at, ins.decided_at
         from ins join users u on u.id = ins.customer_id join vms v on v.id = ins.server_id",
    )
    .bind(customer_id)
    .bind(server_id)
    .bind(count)
    .bind(reason)
    .fetch_one(pool)
    .await?)
}

pub async fn list_requests(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    status: Option<&str>,
) -> Result<Vec<IpRequest>, StoreError> {
    Ok(sqlx::query_as::<_, IpRequest>(
        "select r.id, r.customer_id, u.email as customer_email, r.server_id, v.name as server_name,
                r.count, r.reason, r.status, r.note, r.created_at, r.decided_at
         from ip_requests r join users u on u.id = r.customer_id join vms v on v.id = r.server_id
         where ($1::uuid is null or r.customer_id = $1) and ($2::text is null or r.status = $2)
         order by r.created_at desc limit 200",
    )
    .bind(customer_id)
    .bind(status)
    .fetch_all(pool)
    .await?)
}

pub async fn decide_request(
    pool: &PgPool,
    id: Uuid,
    status: &str,
    note: Option<&str>,
    decided_by: Uuid,
) -> Result<Option<IpRequest>, StoreError> {
    let updated: Option<Uuid> = sqlx::query_scalar(
        "update ip_requests set status = $2, note = coalesce($3, note), decided_at = now(),
                decided_by = $4
         where id = $1 and status = 'pending' returning id",
    )
    .bind(id)
    .bind(status)
    .bind(note)
    .bind(decided_by)
    .fetch_optional(pool)
    .await?;
    let Some(id) = updated else { return Ok(None) };
    let rows = list_requests(pool, None, None).await?;
    Ok(rows.into_iter().find(|r| r.id == id))
}

pub async fn summary(pool: &PgPool) -> Result<serde_json::Value, StoreError> {
    let row: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "select count(*),
                count(*) filter (where status = 'free'),
                count(*) filter (where status = 'assigned'),
                count(*) filter (where status = 'reserved'),
                count(*) filter (where status = 'blocked')
         from ip_addresses",
    )
    .fetch_one(pool)
    .await?;
    let pending: i64 =
        sqlx::query_scalar("select count(*) from ip_requests where status = 'pending'")
            .fetch_one(pool)
            .await?;
    Ok(serde_json::json!({
        "total": row.0, "free": row.1, "assigned": row.2, "reserved": row.3, "blocked": row.4,
        "pending_requests": pending
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cidr_parsing_rejects_host_bits() {
        assert!(parse_cidr("203.0.113.0/24").is_ok());
        assert!(
            parse_cidr("203.0.113.7/24").is_err(),
            "host inside network must be refused"
        );
        assert!(parse_cidr("203.0.113.0/33").is_err());
        assert!(parse_cidr("nonsense").is_err());
    }

    #[test]
    fn usable_ipv4_excludes_network_and_broadcast() {
        let net: IpAddr = "203.0.113.0".parse().unwrap();
        let hosts = usable_ipv4(net, 24);
        assert_eq!(hosts.len(), 254);
        assert_eq!(hosts.first().unwrap().0, "203.0.113.1");
        assert_eq!(hosts.last().unwrap().0, "203.0.113.254");
    }

    #[test]
    fn small_prefixes_are_point_to_point() {
        let net: IpAddr = "10.9.9.0".parse().unwrap();
        assert_eq!(usable_ipv4(net, 31).len(), 2);
        assert_eq!(usable_ipv4(net, 32).len(), 1);
    }

    #[test]
    fn ipv6_blocks_step_by_64() {
        let net: IpAddr = "2001:db8::".parse().unwrap();
        assert_eq!(ipv6_block(net, 48, 0).unwrap().0, "2001:db8::/64");
        assert_eq!(ipv6_block(net, 48, 1).unwrap().0, "2001:db8:0:1::/64");
        assert!(ipv6_block(net, 96, 0).is_none());
    }
}

// ---------------------------------------------------------------- legacy-path sync
//
// The per-VM IP routes (`/vms/{id}/ips/...`) predate IPAM and still own the `vm_ips` table.
// These helpers keep the allocation ledger honest when those routes are used, so an address
// released from a server is not left "assigned" in the pool forever.

/// Marks the pool row for `address` free if that exact address is assigned to `vm_id`.
pub async fn free_for_vm_address(
    pool: &PgPool,
    vm_id: Uuid,
    address: &str,
) -> Result<bool, StoreError> {
    let mut tx = pool.begin().await?;
    let row: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "select id, customer_id from ip_addresses
         where host(address) = $1 and vm_id = $2 and status = 'assigned' for update",
    )
    .bind(address)
    .bind(vm_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, customer_id)) = row else {
        tx.commit().await?;
        return Ok(false);
    };
    sqlx::query(
        "update ip_addresses set status = 'free', vm_id = null, customer_id = null,
                assigned_at = null, rdns = null where id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    history(
        &mut tx,
        id,
        Some(vm_id),
        customer_id,
        "release",
        None,
        Some("released from server"),
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// Mirrors a reverse-DNS value set through the per-VM route onto the pool row.
pub async fn sync_rdns_for_vm(
    pool: &PgPool,
    vm_id: Uuid,
    address: &str,
    rdns: &str,
) -> Result<(), StoreError> {
    sqlx::query(
        "update ip_addresses set rdns = $3
         where host(address) = $1 and vm_id = $2 and status = 'assigned'",
    )
    .bind(address)
    .bind(vm_id)
    .bind(rdns)
    .execute(pool)
    .await?;
    Ok(())
}

/// Returns every address assigned to a VM to its pool, and clears the VM's address list.
pub async fn release_all_for_vm(pool: &PgPool, vm_id: Uuid) -> Result<u64, StoreError> {
    let mut tx = pool.begin().await?;
    let rows: Vec<(Uuid, Option<Uuid>, String)> = sqlx::query_as(
        "select id, customer_id, host(address) from ip_addresses
         where vm_id = $1 and status = 'assigned' for update",
    )
    .bind(vm_id)
    .fetch_all(&mut *tx)
    .await?;
    for (id, customer_id, _addr) in &rows {
        sqlx::query(
            "update ip_addresses set status = 'free', vm_id = null, customer_id = null,
                    assigned_at = null, rdns = null where id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        history(
            &mut tx,
            *id,
            Some(vm_id),
            *customer_id,
            "release",
            None,
            Some("deployment cleanup"),
        )
        .await?;
    }
    sqlx::query("delete from vm_ips where vm_id = $1")
        .bind(vm_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(rows.len() as u64)
}
