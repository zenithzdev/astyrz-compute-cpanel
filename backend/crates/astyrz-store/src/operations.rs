//! The operation queue.
//!
//! Every mutating action becomes a row here **before** it touches the provider, so:
//!   * a double-click hits `operations_one_active_per_vm` and gets a 409 instead of two
//!     hypervisor tasks;
//!   * `idempotency_key` makes a retried HTTP request return the original operation;
//!   * the worker can recover anything left `running` by a crash (`recover_stale`).

use crate::error::StoreError;
use crate::models::*;
use astyrz_core::quota::{self, QuotaRequest, Usage};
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

/// Check committed inventory and outstanding reservations in a single snapshot.
/// The owner lock serializes admissions on *different* servers of the same plan.
/// No connection or row lock is held during a provider request.
async fn reserve_capacity(
    db: &mut sqlx::PgConnection,
    op: &NewOperation<'_>,
) -> Result<(), StoreError> {
    if !matches!(
        op.kind,
        "vm.resize" | "vm.clone" | "snapshot.create" | "backup.create"
    ) {
        return Ok(());
    }
    let vm = op.vm_id.ok_or_else(|| StoreError::not_found("VM"))?;
    let owner = if op.kind == "vm.clone" {
        let dest = op.payload["new_vmid"]
            .as_i64()
            .ok_or_else(|| StoreError::Decode("missing clone target".into()))?;
        // Different sources on the same node can have observed the same free VMID.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended($1,0))")
            .bind(format!("clone:{:?}:{dest}", op.node_id))
            .execute(&mut *db)
            .await?;
        if sqlx::query_scalar::<_, bool>(
            "select exists(select from vms where node_id=$1 and vmid=$2)
            or exists(select from operations where node_id=$1 and kind='vm.clone'
                and state in ('queued','running') and payload->>'new_vmid'=$3)",
        )
        .bind(op.node_id)
        .bind(dest)
        .bind(dest.to_string())
        .fetch_one(&mut *db)
        .await?
        {
            return Err(StoreError::Busy("Clone destination".into()));
        }
        serde_json::from_value::<Option<Uuid>>(op.payload["target_owner"].clone())
            .map_err(|_| StoreError::Decode("invalid clone owner".into()))?
    } else {
        op.customer_id
    };
    let Some(owner) = owner else { return Ok(()) };
    let active =
        sqlx::query("select id from users where id=$1 and status='active' for no key update")
            .bind(owner)
            .fetch_optional(&mut *db)
            .await?;
    if active.is_none() {
        return Err(StoreError::Conflict(
            "The target account is unavailable.".into(),
        ));
    }
    let Some(plan) = crate::platform::plan_for_user(&mut *db, owner).await? else {
        return Ok(());
    };
    let limits = plan.limits();
    let mut usage = Usage::default();
    let mut req = QuotaRequest::default();
    match op.kind {
        "snapshot.create" => {
            usage.snapshots = sqlx::query_scalar::<_,i64>("select
                (select count(*) from snapshots s join vms v on v.id=s.vm_id where v.customer_id=$1) +
                (select count(*) from operations where kind='snapshot.create' and customer_id=$1
                  and state in ('queued','running'))")
                .bind(owner).fetch_one(&mut *db).await?.try_into().unwrap_or(u32::MAX);
            req.snapshots = 1;
        }
        "backup.create" => {
            // The backup row is created in this same admission transaction.
            usage.backups = sqlx::query_scalar::<_,i64>("select count(*) from backups b
                join vms v on v.id=b.vm_id where v.customer_id=$1 and b.status in ('queued','running','ok')")
                .bind(owner).fetch_one(&mut *db).await?.try_into().unwrap_or(u32::MAX);
            req.backups = 1;
        }
        _ => {
            let (count,cores,ram,disk) = sqlx::query_as::<_,(i64,i64,i64,i64)>(
                "with allocated as (
                  select greatest(v.vcpus,(o.payload->>'vcpus')::int) cpu,
                         greatest(v.memory_mib,(o.payload->>'memory_mib')::int) ram,
                         greatest(v.disk_gib,(o.payload->>'disk_gib')::int) disk
                  from vms v left join operations o on v.id=o.vm_id and o.kind='vm.resize'
                    and o.state in ('queued','running') where v.customer_id=$1
                  union all
                  select v.vcpus,v.memory_mib,v.disk_gib from vms v join operations o on o.vm_id=v.id
                    where o.kind='vm.clone' and o.state in ('queued','running')
                      and o.payload->>'target_owner'=$1::uuid::text)
                 select count(*),coalesce(sum(cpu),0),coalesce(sum(ram),0),coalesce(sum(disk),0) from allocated")
                .bind(owner).fetch_one(&mut *db).await?;
            let cap = |n: i64| n.max(0).try_into().unwrap_or(u32::MAX);
            usage.vms = cap(count);
            usage.cores = cap(cores);
            usage.ram_mib = cap(ram);
            usage.disk_gib = cap(disk);
            let (c, m, d) = sqlx::query_as::<_, (i32, i32, i32)>(
                "select vcpus,memory_mib,disk_gib from vms where id=$1",
            )
            .bind(vm)
            .fetch_one(&mut *db)
            .await?;
            if op.kind == "vm.clone" {
                req.vms = 1;
                req.cores = cap(c.into());
                req.ram_mib = cap(m.into());
                req.disk_gib = cap(d.into());
            } else {
                let delta = |k: &str, n: i32| {
                    cap(op.payload[k].as_i64().unwrap_or_default() - i64::from(n))
                };
                req.cores = delta("vcpus", c);
                req.ram_mib = delta("memory_mib", m);
                req.disk_gib = delta("disk_gib", d);
            }
        }
    }
    if let Some(violation) = quota::check(limits, usage, req).into_iter().next() {
        return Err(StoreError::Quota(violation));
    }
    Ok(())
}

/// Queues an operation. Returns `(row, created)`; `created == false` means an operation with
/// that idempotency key already existed and is returned unchanged.
pub async fn enqueue(
    pool: &PgPool,
    op: NewOperation<'_>,
) -> Result<(OperationRow, bool), StoreError> {
    let mut tx = pool.begin().await?;
    // Serialize with transfers and revalidate the owner read by the HTTP handler.
    if let Some(vm_id) = op.vm_id {
        let row = sqlx::query(
            "select id from vms where id=$1 and customer_id is not distinct from $2
             and ($3::uuid is null or node_id=$3) for update",
        )
        .bind(vm_id)
        .bind(op.customer_id)
        .bind(op.node_id)
        .fetch_optional(&mut *tx)
        .await?;
        if row.is_none() {
            return Err(StoreError::not_found("VM"));
        }
    }
    if let Some(key) = op.idempotency_key {
        if let Some(existing) = sqlx::query_as::<_, OperationRow>(&format!(
            "select {OP_COLS} from operations where idempotency_key = $1
             and actor_id is not distinct from $2 and customer_id is not distinct from $3
             and vm_id is not distinct from $4 and kind=$5
             and (payload - 'step' - 'ip' - 'backup_id') = ($6::jsonb - 'step' - 'ip' - 'backup_id')"
        ))
        .bind(key)
        .bind(op.actor_id).bind(op.customer_id).bind(op.vm_id).bind(op.kind).bind(&op.payload)
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok((existing, false));
        }
    }

    reserve_capacity(&mut tx, &op).await?;
    if op.kind == "backup.restore"
        && !sqlx::query_scalar::<_, bool>(
            "select exists(select from backups
        where vm_id=$1 and id::text=$2 and volid=$3 and status='ok')",
        )
        .bind(op.vm_id)
        .bind(op.payload["backup_id"].as_str())
        .bind(op.payload["volid"].as_str())
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(StoreError::Conflict(
            "Backup is not available for restore.".into(),
        ));
    }
    let sql = format!(
        "insert into operations (kind, vm_id, node_id, customer_id, actor_id,
                                 idempotency_key, payload, timeout_at)
         values ($1,$2,$3,$4,$5,$6,$7, now() + make_interval(secs => $8))
         returning {OP_COLS}"
    );
    let mut row = sqlx::query_as::<_, OperationRow>(&sql)
        .bind(op.kind)
        .bind(op.vm_id)
        .bind(op.node_id)
        .bind(op.customer_id)
        .bind(op.actor_id)
        .bind(op.idempotency_key)
        .bind(&op.payload)
        .bind(op.timeout_secs as f64)
        .fetch_one(&mut *tx)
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
    if op.kind == "backup.create" {
        let id = sqlx::query_scalar::<_,Uuid>(
            "insert into backups(vm_id,storage,kind,operation_id,status) values ($1,$2,$3,$4,'queued') returning id")
            .bind(op.vm_id).bind(op.payload["storage"].as_str())
            .bind(if op.actor_id.is_some() {"manual"} else {"scheduled"}).bind(row.id)
            .fetch_one(&mut *tx).await?;
        row.payload["backup_id"] = serde_json::json!(id);
        sqlx::query("update operations set payload=$2 where id=$1")
            .bind(row.id)
            .bind(&row.payload)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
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
    owner: Option<Uuid>,
    limit: u32,
    offset: u64,
) -> Result<Vec<OperationRow>, StoreError> {
    Ok(sqlx::query_as::<_, OperationRow>(&format!(
        "select {OP_COLS} from operations where vm_id = $1
         and ($4::uuid is null or customer_id=$4)
         order by created_at desc, id desc limit $2 offset $3"
    ))
    .bind(vm_id)
    .bind(i64::from(limit))
    .bind(offset as i64)
    .bind(owner)
    .fetch_all(pool)
    .await?)
}

pub async fn list_recent(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    limit: u32,
    offset: u64,
) -> Result<Vec<OperationRow>, StoreError> {
    Ok(sqlx::query_as::<_, OperationRow>(&format!(
        "select {OP_COLS} from operations
         where ($1::uuid is null or customer_id = $1)
         order by created_at desc, id desc limit $2 offset $3"
    ))
    .bind(customer_id)
    .bind(i64::from(limit))
    .bind(offset as i64)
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

/// Do not start another destructive step if the queue lost its reservation.
pub async fn checkpoint_reinstall(pool: &PgPool, id: Uuid, step: i64) -> Result<bool, StoreError> {
    let mut tx = pool.begin().await?;
    let vm=sqlx::query_scalar::<_,Uuid>("update operations o
        set payload=o.payload||jsonb_build_object('step',$2::bigint)
        from vms v,users u where o.id=$1 and o.vm_id=v.id and o.actor_id=u.id and o.node_id=v.node_id
          and o.kind='vm.reinstall' and o.state='running' and o.attempts=1 and o.timeout_at>clock_timestamp()
          and o.customer_id is not distinct from v.customer_id and u.status='active'
          and (u.role='admin' or u.id=v.customer_id)
        returning o.vm_id").bind(id).bind(step).fetch_optional(&mut *tx).await?;
    let Some(vm) = vm else { return Ok(false) };
    if step == 1 {
        sqlx::query("update vm_credentials set known=false,updated_at=now() where vm_id=$1")
            .bind(vm)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Publish the guest identity and its credential only if this is still the
/// authorized worker's first attempt. Never put a secret in operation JSON.
pub async fn finish_reinstall(
    pool: &PgPool,
    vm: &Vm,
    id: Uuid,
    result: serde_json::Value,
    sealed: Option<&[u8]>,
) -> Result<(), StoreError> {
    let mut tx = pool.begin().await?;
    crate::vms::lock_owner(&mut tx, vm).await?;
    let template = result["template"]
        .as_str()
        .ok_or_else(|| StoreError::Decode("missing template".into()))?;
    let username = result["username"]
        .as_str()
        .ok_or_else(|| StoreError::Decode("missing guest username".into()))?;
    let done = sqlx::query(
        "update operations o set state='succeeded',finished_at=now(),result=$3,
            error_code=null,error_message=null
         from users u where o.id=$1 and o.vm_id=$2 and o.node_id=$4
            and o.customer_id is not distinct from $5 and o.kind='vm.reinstall'
            and o.state='running' and o.attempts=1 and o.timeout_at>clock_timestamp()
            and o.payload->>'step'='6' and o.payload->>'template'=$6
            and o.actor_id=u.id and u.status='active' and (u.role='admin' or u.id=$5)",
    )
    .bind(id)
    .bind(vm.id)
    .bind(&result)
    .bind(vm.node_id)
    .bind(vm.customer_id)
    .bind(template)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() != 1 {
        return Err(StoreError::Conflict(
            "Reinstall requires reconciliation.".into(),
        ));
    }
    sqlx::query("update vms set ostemplate=$2,state='running',last_status_at=now(),updated_at=now() where id=$1")
        .bind(vm.id).bind(template).execute(&mut *tx).await?;
    if let Some(secret) = sealed {
        crate::vps_sections::set_credential(&mut *tx, vm.id, username, Some(secret), "reinstall")
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn attach_upid(pool: &PgPool, id: Uuid, upid: &str) -> Result<(), StoreError> {
    let r = sqlx::query(
        "update operations set pve_upid=$2, state='running', started_at=coalesce(started_at,now())
        where id=$1 and state in ('queued','running') and (pve_upid is null or pve_upid=$2)",
    )
    .bind(id)
    .bind(upid)
    .execute(pool)
    .await?;
    if r.rows_affected() != 1 {
        return Err(StoreError::Conflict(
            "The operation changed; reconcile its task on the node.".into(),
        ));
    }
    Ok(())
}

pub async fn succeed(
    pool: &PgPool,
    id: Uuid,
    result: Option<serde_json::Value>,
) -> Result<(), StoreError> {
    let mut tx = pool.begin().await?;
    // Publish the terminal state and its inventory effects in a single commit.
    // Concurrent followers or an expired lease must never apply a late result.
    let Some((kind, vm, payload)) = sqlx::query_as::<_, (String, Option<Uuid>, serde_json::Value)>(
        "update operations set state = 'succeeded', finished_at = now(), result = $2,
                error_code = null, error_message = null
         where id = $1 and state in ('queued','running') and kind <> 'vm.reinstall'
           and (timeout_at is null or timeout_at>clock_timestamp()) returning kind,vm_id,payload",
    )
    .bind(id)
    .bind(&result)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Err(StoreError::Conflict(
            "Operation is no longer active.".into(),
        ));
    };
    if let Some(vm) = vm {
        match kind.as_str() {
            "vm.migrate" => {
                let changed=sqlx::query("update vms v set node_id=n.id,updated_at=now(),last_status_at=null
                    from nodes n where v.id=$1 and n.name=$2 and ($3::text is null or n.id::text=$3)")
                    .bind(vm).bind(payload["target"].as_str()).bind(payload["target_node_id"].as_str())
                    .execute(&mut *tx).await?;
                if changed.rows_affected() != 1 {
                    return Err(StoreError::Conflict(
                        "Migration destination requires reconciliation.".into(),
                    ));
                }
            }
            "vm.resize" => {
                let spec = |key: &str| payload[key].as_i64().and_then(|v| i32::try_from(v).ok());
                crate::vms::set_spec(
                    &mut *tx,
                    vm,
                    spec("vcpus"),
                    spec("memory_mib"),
                    spec("disk_gib"),
                )
                .await?;
            }
            "snapshot.create" | "snapshot.delete" => {
                let name = payload["name"]
                    .as_str()
                    .ok_or_else(|| StoreError::Decode("missing snapshot name".into()))?;
                if kind == "snapshot.create" {
                    crate::vms::record_snapshot(
                        &mut *tx,
                        vm,
                        name,
                        payload["description"].as_str(),
                    )
                    .await?;
                } else {
                    crate::vms::delete_snapshot_record(&mut *tx, vm, name).await?;
                }
            }
            "backup.create" => {
                let archive = result
                    .as_ref()
                    .and_then(|v| v["volid"].as_str())
                    .ok_or_else(|| StoreError::Decode("missing archive".into()))?;
                let size = result.as_ref().and_then(|v| v["size_bytes"].as_i64());
                let done=sqlx::query("update backups set status='ok',volid=$3,size_bytes=$4,completed_at=now(),error_message=null
                    where operation_id=$1 and vm_id=$2 and status in ('queued','running')")
                    .bind(id).bind(vm).bind(archive).bind(size).execute(&mut *tx).await?;
                if done.rows_affected() != 1 {
                    return Err(StoreError::Conflict("Backup record unavailable.".into()));
                }
            }
            "vm.clone" => {
                // Never overwrite an existing VM or reassign a conflicting import.
                let inserted=sqlx::query("insert into vms(node_id,vmid,customer_id,name,vcpus,memory_mib,disk_gib,ostemplate,imported_from)
                    select node_id,($2::jsonb->>'new_vmid')::int,($2->>'target_owner')::uuid,$2->>'name',
                       vcpus,memory_mib,disk_gib,ostemplate,'clone' from vms where id=$1
                    on conflict (node_id,vmid) do nothing")
                    .bind(vm).bind(&payload).execute(&mut *tx).await?;
                if inserted.rows_affected() != 1 {
                    return Err(StoreError::Conflict(
                        "Clone destination requires reconciliation.".into(),
                    ));
                }
            }
            "snapshot.rollback" | "backup.restore" => {
                // A restored image may have different login details.
                sqlx::query(
                    "update vm_credentials set known=false,updated_at=now() where vm_id=$1",
                )
                .bind(vm)
                .execute(&mut *tx)
                .await?;
            }
            _ => {}
        }
    }
    tx.commit().await?;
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
    let mut tx = pool.begin().await?;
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
          where id = $1 and state in ('queued','running')
          returning state,kind",
    )
    .bind(id)
    .bind(code)
    .bind(message)
    .bind(retryable)
    .fetch_one(&mut *tx)
    .await?;
    let queued = sqlx::Row::try_get::<String, _>(&row, "state")? == "queued";
    if !queued && sqlx::Row::try_get::<String, _>(&row, "kind")? == "backup.create" {
        sqlx::query(
            "update backups set status='failed',error_message=$2,completed_at=now()
                     where operation_id=$1 and status in ('queued','running')",
        )
        .bind(id)
        .bind(message)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(if queued { "queued" } else { "failed" })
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
          where state = 'running' and pve_upid is null and kind <> 'vm.reinstall' and started_at < now() - make_interval(secs => $1)",
    )
    .bind(older_than_secs as f64)
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}

/// Times out operations the provider never answered for.
pub async fn expire_timed_out(pool: &PgPool) -> Result<u64, StoreError> {
    let count = sqlx::query_scalar::<_, i64>(
        "with expired as (update operations set state = 'failed', finished_at = now(),
                error_code = 'TIMEOUT', error_message = 'The hypervisor did not answer in time'
         where state in ('queued','running') and timeout_at is not null and timeout_at < now() returning id),
         failed_backups as (update backups set status='failed',completed_at=now(),
         error_message='Backup could not be confirmed before its deadline.'
         where status in ('queued','running') and operation_id in (select id from expired))
         select count(*) from expired",
    )
    .fetch_one(pool)
    .await?;
    Ok(count as u64)
}

pub(crate) async fn active_in_tx(
    tx: &mut sqlx::PgConnection,
    vm_id: Uuid,
) -> Result<bool, StoreError> {
    Ok(sqlx::query_scalar(
        "select exists(select from operations where vm_id=$1 and state in ('queued','running'))",
    )
    .bind(vm_id)
    .fetch_one(tx)
    .await?)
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
