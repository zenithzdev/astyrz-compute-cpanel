//! Customer VM management.
//!
//! Reading pattern for every handler here:
//!   1. `find_owned(id, tenant_filter)` — SQL enforces ownership for customers;
//!   2. `auth.require(permission)` — RBAC;
//!   3. `auth.require_vm_access(owner)` — belt and braces, so a SQL mistake cannot leak;
//!   4. the provider call.
//!
//! NOT-FOUND is returned for both "does not exist" and "not yours", so VM ids cannot be
//! enumerated across tenants.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use astyrz_core::power::{PowerAction, PowerIntent, VmState};
use astyrz_core::quota::{self, QuotaRequest};
use astyrz_core::validation;
use astyrz_core::SnapshotName;
use astyrz_proxmox::Hypervisor;
use astyrz_store::{operations, vms as store_vms, Vm};

use crate::error::{ApiError, ApiResult};
use crate::extract::AuthUser;
use crate::state::AppState;

// ---------------------------------------------------------------- helpers

async fn load_vm(state: &AppState, auth: &AuthUser, id: Uuid) -> ApiResult<Vm> {
    let vm = store_vms::find_owned(state.db.pool(), id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    // A customer must never address a VM that is not assigned to them, even if SQL changed.
    auth.require_vm_access(vm.customer_id)?;
    Ok(vm)
}

/// Refreshes the cached state and returns the live one.
async fn live_state(state: &AppState, vm: &Vm) -> ApiResult<VmState> {
    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let status = provider.guest_status(&node_name, vm.vmid as u32).await?;
    let live = status.state();
    let as_str = match live {
        VmState::Running => "running",
        VmState::Stopped => "stopped",
        VmState::Paused => "paused",
        VmState::Suspended => "suspended",
        VmState::Unknown => "unknown",
    };
    if vm.state != as_str {
        let _ = store_vms::set_state(state.db.pool(), vm.id, as_str).await;
    }
    Ok(live)
}

fn idempotency_key(headers: &HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(120).collect())
}

// ---------------------------------------------------------------- list / detail

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    pub limit: Option<u32>,
    pub offset: Option<u64>,
}

/// Which inventory to list. Only an admin may ask for more than their own.
#[derive(Debug, Deserialize)]
pub struct VmListQuery {
    pub limit: Option<u32>,
    pub offset: Option<u64>,
    pub scope: Option<String>,
    pub q: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct VmListResponse {
    pub vms: Vec<Value>,
    pub total: i64,
    pub limit: u32,
    pub offset: u64,
}

pub async fn list(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<VmListQuery>,
) -> ApiResult<Json<VmListResponse>> {
    auth.require(astyrz_core::rbac::Permission::VmRead)?;
    let (limit, offset) = validation::pagination(q.limit, q.offset);
    let scope = q
        .scope
        .as_deref()
        .unwrap_or("mine")
        .trim()
        .to_ascii_lowercase();

    // A customer may only ever see their own inventory; asking for another scope is refused
    // rather than silently downgraded, so the client cannot believe it is looking at more.
    if scope != "mine" && !auth.is_admin() {
        return Err(ApiError::forbidden());
    }

    let search = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let rows = match (scope.as_str(), search) {
        ("all", None) => store_vms::list_all(state.db.pool(), None, limit, offset).await?,
        ("all", Some(term)) => {
            store_vms::list_all(state.db.pool(), Some(term), limit, offset).await?
        }
        ("unassigned", _) => store_vms::list_unassigned(state.db.pool(), limit, offset).await?,
        _ => store_vms::list_for_customer(state.db.pool(), auth.id(), limit, offset).await?,
    };

    let total = match scope.as_str() {
        "all" => store_vms::count_all(state.db.pool()).await?,
        "unassigned" => store_vms::count_unassigned(state.db.pool()).await?,
        _ => store_vms::count_for_customer(state.db.pool(), Some(auth.id())).await?,
    };

    // Owner labels are only meaningful (and only safe) for an operator view.
    let owners = if auth.is_admin() {
        let ids: Vec<uuid::Uuid> = rows.iter().filter_map(|v| v.customer_id).collect();
        store_vms::owner_emails(state.db.pool(), &ids).await?
    } else {
        Default::default()
    };

    let vms = rows
        .iter()
        .map(|v| {
            let mut obj = vm_json(v);
            if let Some(email) = v.customer_id.and_then(|id| owners.get(&id)) {
                obj["owner_email"] = json!(email);
            }
            obj
        })
        .collect();

    Ok(Json(VmListResponse {
        vms,
        total,
        limit,
        offset,
    }))
}

fn vm_json(vm: &Vm) -> Value {
    json!({
        "id": vm.id,
        "vmid": vm.vmid,
        "name": vm.name,
        "hostname": vm.hostname,
        "node": vm.node_name,
        "state": vm.state,
        "vcpus": vm.vcpus,
        "memory_mib": vm.memory_mib,
        "disk_gib": vm.disk_gib,
        "ostemplate": vm.ostemplate,
        "last_status_at": vm.last_status_at,
        "created_at": vm.created_at,
    })
}

pub async fn detail(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let vm = load_vm(&state, &auth, id).await?;
    let node = state.node_by_id(vm.node_id).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    // A node that is unreachable (network, revoked token, Proxmox restarting) must not turn the
    // whole server page into a 500. The inventory rows are authoritative; live data is a bonus.
    let provider = match state.provider_for(&node).await {
        Ok(p) => Some(p),
        Err(e) => {
            tracing::warn!(vm = %vm.id, node = %node.name, error = %e.message, "node provider unavailable; serving inventory only");
            None
        }
    };

    let live = match &provider {
        Some(p) => p.guest_status(&node_name, vm.vmid as u32).await.ok(),
        None => None,
    };
    let config = match &provider {
        Some(p) => p.guest_config(&node_name, vm.vmid as u32).await.ok(),
        None => None,
    };
    let ips = store_vms::list_ips(state.db.pool(), vm.id).await?;
    let recent = operations::list_for_vm(state.db.pool(), vm.id, 10, 0).await?;

    // Guest-reported addresses come straight from the QEMU agent on the node. They are real
    // observations, clearly labelled as such, so a VM whose address lives outside the panel's
    // own inventory still shows what the guest actually uses.
    let guest_network = match &provider {
        Some(p) => match p.agent_interfaces(&node_name, vm.vmid as u32).await {
            Ok(ifaces) => Some(
                ifaces
                    .into_iter()
                    .filter(|i| !i.addresses.is_empty())
                    .collect::<Vec<_>>(),
            ),
            // The agent may be missing or the guest off: addresses are a fallback layer, so
            // this is worth a log line, never an error to the customer.
            Err(e) => {
                tracing::warn!(vm = %vm.id, vmid = vm.vmid, error = %e, "guest agent interfaces unavailable");
                None
            }
        },
        None => None,
    };

    // An operator needs to know whose machine they are about to touch. Customers never see
    // this field, because for them the owner is always themselves.
    let owner_email = if auth.is_admin() {
        match vm.customer_id {
            Some(cid) => astyrz_store::users::find_by_id(state.db.pool(), cid)
                .await?
                .map(|u| u.email),
            None => None,
        }
    } else {
        None
    };

    Ok(Json(json!({
        "vm": vm_json(&vm),
        "owner_email": owner_email,
        "live": live.map(|s| json!({
            "state": format!("{:?}", s.state()).to_lowercase(),
            "uptime_secs": s.uptime,
            "mem_bytes": s.mem,
            "max_mem_bytes": s.maxmem,
            "cpu_fraction": s.cpu,
            "cpus": s.cpus,
        })),
        // Allocated vs guest-reported vs actual host usage are three different numbers and
        // are never conflated in the UI.
        "guest_network": guest_network,
        "allocation": {
            "vcpus": vm.vcpus,
            "memory_mib": vm.memory_mib,
            "disk_gib": vm.disk_gib,
        },
        "config": config.map(|c| json!({
            "name": c.name,
            "cores": c.cores,
            "sockets": c.sockets,
            "total_vcpus": c.total_vcpus(),
            "memory_mib": c.memory,
            "balloon_mib": c.balloon,
            "ostype": c.ostype,
            "boot": c.boot,
            "onboot": c.onboot,
            "agent": c.agent,
            "scsihw": c.scsihw,
            "net0": c.net0,
            "disks": c.disks,
        })),
        "network": ips,
        "recent_operations": recent,
    })))
}

pub async fn status(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let vm = load_vm(&state, &auth, id).await?;
    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let s = provider.guest_status(&node_name, vm.vmid as u32).await?;
    Ok(Json(json!({
        "state": format!("{:?}", s.state()).to_lowercase(),
        "raw_status": s.status,
        "qmpstatus": s.qmpstatus,
        "lock": s.lock,
        "uptime_secs": s.uptime,
        "cpu_fraction": s.cpu,
        "cpus": s.cpus,
        "mem_bytes": s.mem,
        "max_mem_bytes": s.maxmem,
    })))
}

pub async fn config(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let vm = load_vm(&state, &auth, id).await?;
    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let mut c = provider.guest_config(&node_name, vm.vmid as u32).await?;
    // Proxmox masks some of these for API tokens, but do not depend on it: anything in the
    // raw config that looks like a stored credential is blanked before it leaves the panel.
    redact_credentials(&mut c.raw);
    Ok(Json(json!({ "config": c })))
}

/// Blanks password-like values in a Proxmox config tree, recursively. Public keys and
/// ordinary settings are left untouched.
fn redact_credentials(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (k, val) in map.iter_mut() {
                let k = k.to_ascii_lowercase();
                if k.contains("password") || k.contains("secret") || k.ends_with("_key") {
                    *val = Value::String("********".into());
                } else {
                    redact_credentials(val);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_credentials),
        _ => {}
    }
}

// ---------------------------------------------------------------- power

#[derive(Debug, Deserialize)]
pub struct PowerBody {
    pub action: String,
    /// Required for stop/reset/suspend: proves the caller meant to interrupt the workload.
    pub confirm: Option<bool>,
}

pub async fn power(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<PowerBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(astyrz_core::rbac::Permission::VmPower)?;
    let vm = load_vm(&state, &auth, id).await?;

    let action = parse_action(&body.action)?;
    if action.requires_confirmation() && body.confirm != Some(true) {
        return Err(ApiError::validation_one(
            "confirm",
            format!(
                "{} interrupts the running guest. Send confirm=true to proceed.",
                action.as_str()
            ),
        ));
    }

    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    let current = provider
        .guest_status(&node_name, vm.vmid as u32)
        .await?
        .state();
    match action.decide(current) {
        PowerIntent::AlreadyInState => {
            return Ok((
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "already": true,
                    "state": format!("{current:?}").to_lowercase(),
                })),
            ))
        }
        PowerIntent::Reject(reason) => return Err(ApiError::conflict(reason)),
        PowerIntent::Proceed => {}
    }

    // One config read serves both checks below: a hypervisor lock (another task in progress)
    // and the hotplug/NUMA conflict.
    let live_cfg = provider
        .guest_config_json(&node_name, vm.vmid as u32)
        .await
        .ok();
    if let Some(lock) = live_cfg
        .as_ref()
        .and_then(|c| c.get("lock"))
        .and_then(|v| v.as_str())
    {
        // Reporting this beats queueing behind a task that may hold the lock for minutes.
        return Err(ApiError::conflict(format!(
            "Proxmox is still finishing a '{}' task on this server. Try again in a moment.",
            lock
        )));
    }

    // Pre-flight a known PVE conflict: `hotplug` with memory/cpu requires NUMA, and PVE only
    // reports it inside the start task (after the API already answered 200). Detect and
    // repair before queueing so the customer never sees a failed start.
    if matches!(
        action,
        PowerAction::Start | PowerAction::Reboot | PowerAction::Reset | PowerAction::Resume
    ) {
        if let Some(cfg) = live_cfg.clone() {
            // RAM must sit on the 512 MiB grid for memory hotplug to work at all.
            if let Some((current, aligned)) = crate::guest_ops::misaligned_memory(&cfg) {
                let form = [("memory", aligned.to_string()), ("balloon", aligned.to_string())];
                if provider
                    .set_guest_config(&node_name, vm.vmid as u32, &form)
                    .await
                    .is_ok()
                {
                    tracing::info!(vm = %vm.id, vmid = vm.vmid, current, aligned, "aligned RAM to the hotplug grid");
                    let _ = astyrz_store::platform::audit(
                        state.db.pool(),
                        astyrz_store::platform::AuditEntry {
                            actor_id: Some(auth.id()),
                            actor_role: Some(auth.principal.role.as_str()),
                            action: "vm.config_repair",
                            target_type: Some("vm"),
                            target_id: Some(vm.id.to_string()),
                            ip: None,
                            request_id: None,
                            metadata: json!({
                                "fix": "memory_alignment",
                                "from_mib": current,
                                "to_mib": aligned,
                            }),
                        },
                    )
                    .await;
                }
            }
            if crate::guest_ops::hotplug_must_drop_memory(&cfg) {
                let hp = crate::guest_ops::hotplug_without_memory(&cfg);
                if provider
                    .set_guest_config(&node_name, vm.vmid as u32, &[("hotplug", hp.clone())])
                    .await
                    .is_ok()
                {
                    tracing::info!(vm = %vm.id, vmid = vm.vmid, hotplug = %hp, "dropped memory hotplug for a large guest");
                    let _ = astyrz_store::platform::audit(
                        state.db.pool(),
                        astyrz_store::platform::AuditEntry {
                            actor_id: Some(auth.id()),
                            actor_role: Some(auth.principal.role.as_str()),
                            action: "vm.config_repair",
                            target_type: Some("vm"),
                            target_id: Some(vm.id.to_string()),
                            ip: None,
                            request_id: None,
                            metadata: json!({ "fix": "hotplug_drop_memory", "hotplug": hp }),
                        },
                    )
                    .await;
                }
            }
            if crate::guest_ops::config_needs_numa(&cfg)
                && crate::guest_ops::repair_numa_hotplug(provider.as_ref(), &node_name, vm.vmid as u32)
                    .await
            {
                tracing::info!(vm = %vm.id, vmid = vm.vmid, "enabled NUMA before start (memory hotplug)");
                let _ = astyrz_store::platform::audit(
                    state.db.pool(),
                    astyrz_store::platform::AuditEntry {
                        actor_id: Some(auth.id()),
                        actor_role: Some(auth.principal.role.as_str()),
                        action: "vm.config_repair",
                        target_type: Some("vm"),
                        target_id: Some(vm.id.to_string()),
                        ip: None,
                        request_id: None,
                        metadata: json!({ "fix": "numa=1", "reason": "memory hotplug requires NUMA" }),
                    },
                )
                .await;
            }
        }
    }

    // Queue first: the unique index guarantees only one in-flight op per VM.
    let (op, created) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: &format!("power.{}", action.as_str()),
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: idempotency_key(&headers).as_deref(),
            payload: json!({ "action": action.as_str() }),
            timeout_secs: 180,
        },
    )
    .await?;

    if !created {
        // Idempotent replay of the same request.
        return Ok((
            StatusCode::ACCEPTED,
            Json(json!({ "operation": op, "replayed": true })),
        ));
    }

    let mut attempt = provider
        .power(&node_name, vm.vmid as u32, action, Some(45))
        .await;

    // Self-heal a known PVE config conflict: `hotplug=...,memory` without NUMA makes every
    // start fail with "NUMA needs to be enabled for memory hotplug". Enabling NUMA is a
    // config-only change that keeps live RAM resizing working, so repair and retry once.
    if let Err(e) = &attempt {
        if crate::guest_ops::is_numa_hotplug_error(&e.to_string()) {
            tracing::warn!(vm = %vm.id, vmid = vm.vmid, "repairing NUMA/hotplug conflict before retry");
            if crate::guest_ops::repair_numa_hotplug(provider.as_ref(), &node_name, vm.vmid as u32).await {
                let _ = astyrz_store::platform::audit(
                    state.db.pool(),
                    astyrz_store::platform::AuditEntry {
                        actor_id: Some(auth.id()),
                        actor_role: Some(auth.principal.role.as_str()),
                        action: "vm.config_repair",
                        target_type: Some("vm"),
                        target_id: Some(vm.id.to_string()),
                        ip: None,
                        request_id: None,
                        metadata: json!({ "fix": "numa=1", "reason": "memory hotplug requires NUMA" }),
                    },
                )
                .await;
                attempt = provider
                    .power(&node_name, vm.vmid as u32, action, Some(45))
                    .await;
            }
        }
    }

    match attempt
    {
        Ok(task) => {
            operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;
            let _ = store_vms::set_state(
                state.db.pool(),
                vm.id,
                match action.target_state() {
                    VmState::Running => "running",
                    VmState::Stopped => "stopped",
                    VmState::Paused => "paused",
                    VmState::Suspended => "suspended",
                    VmState::Unknown => "unknown",
                },
            )
            .await;
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({
                    "operation_id": op.id,
                    "upid": task.upid,
                    "action": action.as_str(),
                    "state": "queued",
                })),
            ))
        }
        Err(e) => {
            let err = ApiError::from(e);
            operations::fail(
                state.db.pool(),
                op.id,
                err.code,
                &err.message,
                err.status.is_server_error(),
            )
            .await?;
            Err(err)
        }
    }
}

fn parse_action(s: &str) -> ApiResult<PowerAction> {
    Ok(match s {
        "start" => PowerAction::Start,
        "shutdown" => PowerAction::Shutdown,
        "stop" => PowerAction::Stop,
        "reboot" => PowerAction::Reboot,
        "reset" => PowerAction::Reset,
        "pause" => PowerAction::Pause,
        "resume" => PowerAction::Resume,
        "suspend" => PowerAction::Suspend,
        other => {
            return Err(ApiError::validation_one(
                "action",
                format!("Unknown power action '{other}'."),
            ))
        }
    })
}

// ---------------------------------------------------------------- operations

pub async fn operations(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    let vm = load_vm(&state, &auth, id).await?;
    let (limit, offset) = validation::pagination(q.limit, q.offset);
    let rows = operations::list_for_vm(state.db.pool(), vm.id, limit, offset).await?;
    Ok(Json(json!({ "operations": rows })))
}

/// Activity feed for the signed-in tenant (customers see only their own).
pub async fn list_operations(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    let (limit, _) = validation::pagination(q.limit, q.offset);
    let rows = operations::list_recent(state.db.pool(), auth.tenant_filter(), limit).await?;
    Ok(Json(json!({ "operations": rows })))
}

pub async fn operation(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let op = operations::find_owned(state.db.pool(), id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(json!({ "operation": op })))
}

// ---------------------------------------------------------------- resize

#[derive(Debug, Deserialize)]
pub struct ResizeBody {
    pub vcpus: Option<u16>,
    pub memory_mib: Option<u32>,
    pub disk_gib: Option<u32>,
}

pub async fn resize(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ResizeBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(astyrz_core::rbac::Permission::VmResize)?;
    let vm = load_vm(&state, &auth, id).await?;

    if body.vcpus.is_none() && body.memory_mib.is_none() && body.disk_gib.is_none() {
        return Err(ApiError::validation_one("body", "Nothing to change."));
    }
    if body.vcpus == Some(0) || body.memory_mib == Some(0) {
        return Err(ApiError::validation_one(
            "vcpus",
            "Values must be greater than zero.",
        ));
    }
    // Hard sanity ceiling; the plan check below is the real limit.
    if let Some(v) = body.vcpus {
        if !(1..=128).contains(&v) {
            return Err(ApiError::validation_one(
                "vcpus",
                "Use between 1 and 128 cores.",
            ));
        }
    }
    if let Some(m) = body.memory_mib {
        if !(512..=524_288).contains(&m) {
            return Err(ApiError::validation_one(
                "memory_mib",
                "Use between 512 MiB and 512 GiB.",
            ));
        }
    }
    if let Some(d) = body.disk_gib {
        if d < vm.disk_gib as u32 {
            return Err(ApiError::validation_one("disk_gib", "Disks can only grow."));
        }
    }

    // Quota: compute the delta against the tenant's plan before touching the hypervisor.
    let plan = astyrz_store::platform::plan_for_user(state.db.pool(), auth.id()).await?;
    if let Some(plan) = plan {
        let usage = store_vms::usage_for_customer(state.db.pool(), auth.id()).await?;
        let delta_cores = body
            .vcpus
            .map(|v| (i64::from(v) - i64::from(vm.vcpus as u16)).max(0) as u32)
            .unwrap_or(0);
        let delta_ram = body
            .memory_mib
            .map(|m| (i64::from(m) - i64::from(vm.memory_mib)).max(0) as u32)
            .unwrap_or(0);
        let delta_disk = body
            .disk_gib
            .map(|d| (i64::from(d) - i64::from(vm.disk_gib)).max(0) as u32)
            .unwrap_or(0);
        let violations = quota::check(
            plan.limits(),
            usage.to_quota_usage(),
            QuotaRequest {
                cores: delta_cores,
                ram_mib: delta_ram,
                disk_gib: delta_disk,
                ..Default::default()
            },
        );
        if !violations.is_empty() {
            return Err(ApiError::new(
                StatusCode::PAYMENT_REQUIRED,
                violations[0].code(),
                violations[0].message(),
            ));
        }
    }

    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    let (op, created) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "vm.resize",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: None,
            payload: json!({ "vcpus": body.vcpus, "memory_mib": body.memory_mib, "disk_gib": body.disk_gib }),
            timeout_secs: state.cfg.task_timeout_secs as i64,
        },
    )
    .await?;
    debug_assert!(created);

    // CPU and RAM are hot-pluggable on these guests; disk growth is too (virtio-scsi + discard).
    if body.vcpus.is_some() || body.memory_mib.is_some() {
        match provider
            .set_resources(&node_name, vm.vmid as u32, body.vcpus, body.memory_mib)
            .await
        {
            Ok(Some(task)) => {
                operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;
            }
            Ok(None) => {}
            Err(e) => {
                let err = ApiError::from(e);
                operations::fail(state.db.pool(), op.id, err.code, &err.message, false).await?;
                return Err(err);
            }
        }
    }

    let mut new_disk = None;
    if let Some(target) = body.disk_gib {
        match provider
            .resize_disk(&node_name, vm.vmid as u32, "scsi0", target)
            .await
        {
            Ok(task) => {
                operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;
                new_disk = Some(target as i32);
            }
            Err(e) => {
                let err = ApiError::from(e);
                operations::fail(state.db.pool(), op.id, err.code, &err.message, false).await?;
                return Err(err);
            }
        }
    }

    store_vms::set_spec(
        state.db.pool(),
        vm.id,
        body.vcpus.map(i32::from),
        body.memory_mib.map(|m| m as i32),
        new_disk,
    )
    .await?;

    let _ = astyrz_store::platform::audit(
        state.db.pool(),
        astyrz_store::platform::AuditEntry {
            actor_id: Some(auth.id()),
            actor_role: Some(auth.principal.role.as_str()),
            action: "vm.resize",
            target_type: Some("vm"),
            target_id: Some(vm.id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "vcpus": body.vcpus, "memory_mib": body.memory_mib, "disk_gib": body.disk_gib }),
        },
    )
    .await;

    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "operation_id": op.id, "state": "queued" })),
    ))
}

// ---------------------------------------------------------------- hostname

#[derive(Debug, Deserialize)]
pub struct HostnameBody {
    pub hostname: String,
}

pub async fn set_hostname(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<HostnameBody>,
) -> ApiResult<Json<Value>> {
    auth.require(astyrz_core::rbac::Permission::VmResize)?;
    let vm = load_vm(&state, &auth, id).await?;
    let hostname =
        validation::hostname(&body.hostname).map_err(|e| ApiError::validation(vec![e]))?;
    if store_vms::hostname_in_use(state.db.pool(), &hostname, vm.id).await? {
        return Err(ApiError::conflict("Another VM already uses that hostname."));
    }
    store_vms::set_hostname(state.db.pool(), vm.id, &hostname).await?;

    // The OS-side hostname of a cloud-init guest applies on its next boot; we say so rather
    // than pretending the running guest was renamed.
    Ok(Json(json!({
        "ok": true,
        "hostname": hostname,
        "applies_to_running_guest": false,
        "note": "The guest OS hostname is applied by cloud-init on the next boot."
    })))
}

// ---------------------------------------------------------------- snapshots

pub async fn list_snapshots(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let vm = load_vm(&state, &auth, id).await?;
    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let live = provider.list_snapshots(&node_name, vm.vmid as u32).await?;
    let recorded = store_vms::list_snapshots(state.db.pool(), vm.id).await?;
    Ok(Json(json!({
        "snapshots": live,
        "recorded": recorded,
        "warning": "A snapshot lives on the same storage as the VM. It is not a backup."
    })))
}

#[derive(Debug, Deserialize)]
pub struct SnapshotBody {
    pub name: Option<String>,
    pub description: Option<String>,
}

pub async fn create_snapshot(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<SnapshotBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(astyrz_core::rbac::Permission::VmSnapshot)?;
    let vm = load_vm(&state, &auth, id).await?;

    let name = match body.name {
        Some(n) => SnapshotName::new(&n).map_err(|e| ApiError::validation(vec![e]))?,
        None => SnapshotName::timestamped("snap", Utc::now()),
    };

    // Plan snapshot limit.
    if let Some(plan) = astyrz_store::platform::plan_for_user(state.db.pool(), auth.id()).await? {
        if let Some(limit) = plan.snapshot_limit {
            let used = store_vms::count_snapshots_for_customer(state.db.pool(), auth.id()).await?;
            if used >= limit.max(0) as u32 {
                return Err(ApiError::new(
                    StatusCode::PAYMENT_REQUIRED,
                    "QUOTA_SNAPSHOTS",
                    format!("Your plan allows {limit} snapshots and you have {used}."),
                ));
            }
        }
    }

    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "snapshot.create",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: None,
            payload: json!({ "name": name.as_str() }),
            timeout_secs: state.cfg.task_timeout_secs as i64,
        },
    )
    .await?;

    match provider
        .snapshot(
            &node_name,
            vm.vmid as u32,
            name.as_str(),
            body.description.as_deref(),
        )
        .await
    {
        Ok(task) => {
            operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;
            store_vms::record_snapshot(
                state.db.pool(),
                vm.id,
                name.as_str(),
                body.description.as_deref(),
            )
            .await?;
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({ "operation_id": op.id, "name": name.as_str() })),
            ))
        }
        Err(e) => {
            let err = ApiError::from(e);
            operations::fail(state.db.pool(), op.id, err.code, &err.message, false).await?;
            Err(err)
        }
    }
}

pub async fn delete_snapshot(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, name)): Path<(Uuid, String)>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(astyrz_core::rbac::Permission::VmSnapshot)?;
    let vm = load_vm(&state, &auth, id).await?;
    let name = SnapshotName::new(&name).map_err(|e| ApiError::validation(vec![e]))?;
    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "snapshot.delete",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: None,
            payload: json!({ "name": name.as_str() }),
            timeout_secs: state.cfg.task_timeout_secs as i64,
        },
    )
    .await?;

    match provider
        .delete_snapshot(&node_name, vm.vmid as u32, name.as_str())
        .await
    {
        Ok(task) => {
            if !task.upid.is_empty() {
                operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;
            } else {
                operations::succeed(state.db.pool(), op.id, None).await?;
            }
            store_vms::delete_snapshot_record(state.db.pool(), vm.id, name.as_str()).await?;
            Ok((StatusCode::ACCEPTED, Json(json!({ "operation_id": op.id }))))
        }
        Err(e) => {
            let err = ApiError::from(e);
            operations::fail(state.db.pool(), op.id, err.code, &err.message, false).await?;
            Err(err)
        }
    }
}

pub async fn rollback_snapshot(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, name)): Path<(Uuid, String)>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(astyrz_core::rbac::Permission::VmSnapshot)?;
    let vm = load_vm(&state, &auth, id).await?;
    let name = SnapshotName::new(&name).map_err(|e| ApiError::validation(vec![e]))?;
    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "snapshot.rollback",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: None,
            payload: json!({ "name": name.as_str() }),
            timeout_secs: state.cfg.task_timeout_secs as i64,
        },
    )
    .await?;

    match provider
        .rollback_snapshot(&node_name, vm.vmid as u32, name.as_str())
        .await
    {
        Ok(task) => {
            operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({
                    "operation_id": op.id,
                    "warning": "Rolling back discards every change since that snapshot."
                })),
            ))
        }
        Err(e) => {
            let err = ApiError::from(e);
            operations::fail(state.db.pool(), op.id, err.code, &err.message, false).await?;
            Err(err)
        }
    }
}

// ---------------------------------------------------------------- backups

pub async fn list_backups(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let vm = load_vm(&state, &auth, id).await?;
    let rows = astyrz_store::backups::list_for_vm(state.db.pool(), vm.id, 50).await?;
    Ok(Json(json!({ "backups": rows })))
}

#[derive(Debug, Deserialize)]
pub struct BackupBody {
    pub storage: Option<String>,
}

pub async fn create_backup(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<BackupBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(astyrz_core::rbac::Permission::VmBackup)?;
    let vm = load_vm(&state, &auth, id).await?;

    if let Some(plan) = astyrz_store::platform::plan_for_user(state.db.pool(), auth.id()).await? {
        if let Some(limit) = plan.backup_limit {
            let used = store_vms::usage_for_customer(state.db.pool(), auth.id())
                .await?
                .backups;
            if used >= limit.max(0) as u32 {
                return Err(ApiError::new(
                    StatusCode::PAYMENT_REQUIRED,
                    "QUOTA_BACKUPS",
                    format!("Your plan allows {limit} backups and you have {used}."),
                ));
            }
        }
    }

    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    // Pick a storage that actually accepts backups.
    let storage = match body.storage {
        Some(s) => s,
        None => {
            let all = provider.storages(&node_name).await?;
            all.iter()
                .find(|s| s.supports("backup"))
                .map(|s| s.storage.clone())
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "NO_BACKUP_STORAGE",
                        "No storage on this node accepts backups.",
                    )
                })?
        }
    };

    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "backup.create",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: None,
            // backup_id is merged into the payload right after the row exists, so the
            // task follow loop can mark this backup ok/failed when vzdump concludes.
            payload: json!({ "storage": storage }),
            timeout_secs: 7200,
        },
    )
    .await?;

    let backup = astyrz_store::backups::create(
        state.db.pool(),
        vm.id,
        &storage,
        "manual",
        Some(op.id),
        None,
    )
    .await?;
    astyrz_store::operations::merge_payload(
        state.db.pool(),
        op.id,
        &json!({ "backup_id": backup.id }),
    )
    .await?;

    match provider
        .backup(&node_name, vm.vmid as u32, &storage, "snapshot")
        .await
    {
        Ok(task) => {
            operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;
            astyrz_store::backups::mark_running(state.db.pool(), backup.id).await?;
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({ "operation_id": op.id, "backup_id": backup.id, "storage": storage })),
            ))
        }
        Err(e) => {
            let err = ApiError::from(e);
            operations::fail(state.db.pool(), op.id, err.code, &err.message, false).await?;
            astyrz_store::backups::mark_failed(state.db.pool(), backup.id, &err.message).await?;
            Err(err)
        }
    }
}

pub async fn delete_backup(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, bid)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    auth.require(astyrz_core::rbac::Permission::VmBackup)?;
    let vm = load_vm(&state, &auth, id).await?;
    let backup = astyrz_store::backups::find_by_id(state.db.pool(), bid)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if backup.vm_id != vm.id {
        return Err(ApiError::not_found());
    }
    // Records are marked deleted; the volume itself is removed through the Proxmox task log
    // by an admin action, so a customer cannot delete another tenant's archive by volume id.
    astyrz_store::backups::mark_deleted(state.db.pool(), backup.id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
pub struct RestoreBody {
    pub confirm: bool,
}

pub async fn restore_backup(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, bid)): Path<(Uuid, Uuid)>,
    Json(body): Json<RestoreBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(astyrz_core::rbac::Permission::VmBackup)?;
    let vm = load_vm(&state, &auth, id).await?;
    let backup = astyrz_store::backups::find_by_id(state.db.pool(), bid)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if backup.vm_id != vm.id || backup.status != "ok" || backup.volid.is_none() {
        return Err(ApiError::conflict("That backup is not ready to restore."));
    }
    if !body.confirm {
        return Err(ApiError::validation_one(
            "confirm",
            "Restoring overwrites the VM's disks. Send confirm=true.",
        ));
    }

    let live = live_state(&state, &vm).await?;
    if live != VmState::Stopped {
        return Err(ApiError::conflict("Stop the VM before restoring a backup."));
    }

    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let volid = backup.volid.clone().unwrap_or_default();

    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "backup.restore",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: None,
            payload: json!({ "volid": volid, "backup_id": backup.id }),
            timeout_secs: 7200,
        },
    )
    .await?;

    match provider
        .restore_backup(&node_name, vm.vmid as u32, &volid, &backup.storage)
        .await
    {
        Ok(task) => {
            operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;
            Ok((StatusCode::ACCEPTED, Json(json!({ "operation_id": op.id }))))
        }
        Err(e) => {
            let err = ApiError::from(e);
            operations::fail(state.db.pool(), op.id, err.code, &err.message, false).await?;
            Err(err)
        }
    }
}

// ---------------------------------------------------------------- network

pub async fn network(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let vm = load_vm(&state, &auth, id).await?;
    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let config = provider.guest_config(&node_name, vm.vmid as u32).await?;
    let ips = store_vms::list_ips(state.db.pool(), vm.id).await?;
    // What the guest itself reports through the agent on the node (real observation).
    let guest_network = provider
        .agent_interfaces(&node_name, vm.vmid as u32)
        .await
        .ok()
        .map(|ifaces| {
            ifaces
                .into_iter()
                .filter(|i| !i.addresses.is_empty())
                .collect::<Vec<_>>()
        });

    // MAC comes from net0: "virtio=BC:24:11:CB:8C:12,bridge=vmbr0,firewall=1"
    let mac = config
        .net0
        .as_deref()
        .and_then(|n| n.split(',').find_map(|p| p.strip_prefix("virtio=")))
        .map(str::to_string);

    Ok(Json(json!({
        "ips": ips,
        "mac": mac,
        "guest_network": guest_network,
        "interfaces": config.net0,
        "note": "Bridge and physical interface configuration is managed by Astyrz and is not editable here."
    })))
}

pub async fn set_primary_ip(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, ip_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    auth.require(astyrz_core::rbac::Permission::VmNetworkWrite)?;
    let vm = load_vm(&state, &auth, id).await?;
    let ok = store_vms::set_primary_ip(state.db.pool(), vm.id, ip_id).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
pub struct RdnsBody {
    pub rdns: String,
}

pub async fn set_rdns(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, ip_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<RdnsBody>,
) -> ApiResult<Json<Value>> {
    auth.require(astyrz_core::rbac::Permission::VmNetworkWrite)?;
    let vm = load_vm(&state, &auth, id).await?;
    let rdns = validation::hostname(&body.rdns).map_err(|e| ApiError::validation(vec![e]))?;
    let ok = store_vms::set_rdns(state.db.pool(), vm.id, ip_id, &rdns).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    if let Ok(Some(addr)) = store_vms::ip_address_by_id(state.db.pool(), ip_id).await {
        let _ = astyrz_store::ipam::sync_rdns_for_vm(state.db.pool(), vm.id, &addr, &rdns).await;
    }
    // Reverse DNS is published by the operator's DNS provider; the panel records the request
    // and the response says so instead of implying it is already live.
    Ok(Json(json!({
        "ok": true,
        "rdns": rdns,
        "applied_upstream": false,
        "note": "Reverse DNS requests are applied by Astyrz staff on the next DNS sync."
    })))
}

pub async fn release_ip(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, ip_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    auth.require(astyrz_core::rbac::Permission::VmNetworkWrite)?;
    let vm = load_vm(&state, &auth, id).await?;
    let address = store_vms::ip_address_by_id(state.db.pool(), ip_id).await?;
    let ok = store_vms::remove_ip(state.db.pool(), vm.id, ip_id).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    // Keep the pool ledger in step: an address removed from a server returns to the pool.
    if let Some(addr) = address {
        let _ = astyrz_store::ipam::free_for_vm_address(state.db.pool(), vm.id, &addr).await;
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- reinstall / clone

#[derive(Debug, Deserialize)]
pub struct ReinstallBody {
    pub template: String,
    pub confirm_hostname: String,
    pub ssh_key_ids: Option<Vec<Uuid>>,
}

pub async fn reinstall(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<ReinstallBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    // 1) permission + ownership (foreign ids answer 404 exactly like missing ones).
    auth.require(astyrz_core::rbac::Permission::VmReinstall)?;
    let vm = load_vm(&state, &auth, id).await?;

    // 2) operator switch: a destructive feature stays off until the deployment has images.
    if std::env::var("ASTYRZ_ALLOW_REINSTALL").as_deref() != Ok("1") {
        return Err(ApiError::new(
            StatusCode::NOT_IMPLEMENTED,
            "REINSTALL_DISABLED",
            "Reinstalls are disabled on this deployment. Ask an administrator.",
        ));
    }

    // 3) explicit destructive confirmation: the caller must type the exact hostname.
    let expected = vm.hostname.clone().unwrap_or_else(|| vm.name.clone());
    if body.confirm_hostname.trim() != expected {
        return Err(ApiError::validation_one(
            "confirm_hostname",
            format!("Type the VM name exactly ({expected}) to confirm."),
        ));
    }

    // 4) rate limit: a reinstall is heavy; three attempts an hour is plenty.
    let ip = crate::extract::client_ip_from_headers(&headers, state.cfg.behind_proxy);
    let d = state
        .limiter
        .check(
            &format!("reinstall:{}", auth.id()),
            3,
            std::time::Duration::from_secs(3600),
        )
        .await;
    if !d.allowed {
        return Err(ApiError::rate_limited(d.retry_after_secs));
    }

    // 5) no conflicting operation of any kind may be in flight on this VM.
    if astyrz_store::operations::count_active_for_vm(state.db.pool(), vm.id).await? > 0 {
        return Err(ApiError::conflict(
            "Another operation is already running on this server. Wait for it to finish.",
        ));
    }

    // 6) the operating system must exist, be provisioned, and be usable on this node.
    let template = astyrz_store::nodes::find_template(state.db.pool(), &body.template)
        .await?
        .ok_or_else(|| ApiError::validation_one("template", "Unknown operating system."))?;
    let Some(template_vmid) = template.pve_vmid else {
        return Err(ApiError::conflict(
            "That operating system is not provisioned on any node yet.",
        ));
    };
    if let Some(t_node) = template.node_id {
        if t_node != vm.node_id {
            return Err(ApiError::conflict(
                "That operating system is provisioned on a different node.",
            ));
        }
    }

    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    // 7) the template must really be a template on the node right now.
    let cfg = provider
        .guest_config_json(&node_name, template_vmid as u32)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::CONFLICT,
                "TEMPLATE_UNAVAILABLE",
                format!(
                    "The template for {} is not reachable on node {}.",
                    template.name, node_name
                ),
            )
        })?;
    let is_template = cfg
        .get("template")
        .and_then(|v| v.as_i64())
        .map(|v| v == 1)
        .unwrap_or(false);
    if !is_template {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "TEMPLATE_NOT_A_TEMPLATE",
            format!(
                "VMID {} for {} is a normal VM, not a template. Convert it in Proxmox first.",
                template_vmid, template.name
            ),
        ));
    }

    // 8) the guest must not be locked by the hypervisor (backup/clone/migrate in progress).
    if let Some(lock) = cfg.get("lock").and_then(|v| v.as_str()) {
        return Err(ApiError::conflict(format!(
            "The server is locked by Proxmox ({lock}). Try again when that task finishes."
        )));
    }

    // 9) queue the operation and record the destructive intent in the audit log.
    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "vm.reinstall",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: idempotency_key(&headers).as_deref(),
            payload: json!({
                "template": template.slug,
                "step": 0,
                "ssh_key_ids": body.ssh_key_ids,
                "ip": ip,
            }),
            timeout_secs: 7200,
        },
    )
    .await?;
    astyrz_store::platform::audit(
        state.db.pool(),
        astyrz_store::platform::AuditEntry {
            actor_id: Some(auth.id()),
            actor_role: Some(auth.principal.role.as_str()),
            action: "vm.reinstall_requested",
            target_type: Some("vm"),
            target_id: Some(vm.id.to_string()),
            ip: ip.as_deref(),
            request_id: None,
            metadata: json!({ "template": template.slug, "vmid": vm.vmid, "operation_id": op.id }),
        },
    )
    .await;

    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "operation_id": op.id,
            "state": "queued",
            "template": template.slug,
            "warning": "Reinstalling erases every disk on this VM. Backups are untouched."
        })),
    ))
}

#[derive(Debug, Deserialize)]
pub struct CloneBody {
    pub name: String,
    pub customer_id: Option<Uuid>,
}

pub async fn clone_vm(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<CloneBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(astyrz_core::rbac::Permission::VmClone)?;
    let vm = load_vm(&state, &auth, id).await?;
    let hostname = validation::hostname(&body.name).map_err(|e| ApiError::validation(vec![e]))?;

    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    // Allocate a free VMID inside the Proxmox range.
    let used: std::collections::HashSet<i32> = provider
        .list_guests(&node_name)
        .await?
        .into_iter()
        .map(|g| g.vmid as i32)
        .collect();
    let new_vmid = (100..999).find(|v| !used.contains(v)).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "NO_VMID",
            "No free VMID is available on this node.",
        )
    })?;

    let owner = body.customer_id.or(auth.tenant_filter());
    let task = provider
        .clone_guest(&node_name, vm.vmid as u32, new_vmid as u32, &hostname, true)
        .await?;

    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "vm.clone",
            vm_id: None,
            node_id: Some(vm.node_id),
            customer_id: owner,
            actor_id: Some(auth.id()),
            idempotency_key: None,
            payload: json!({ "source_vmid": vm.vmid, "new_vmid": new_vmid, "name": hostname }),
            timeout_secs: state.cfg.task_timeout_secs as i64,
        },
    )
    .await?;
    operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;

    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "operation_id": op.id, "vmid": new_vmid, "name": hostname })),
    ))
}

// ---------------------------------------------------------------- usage / plan

pub async fn usage(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    let usage = store_vms::usage_for_customer(state.db.pool(), auth.id()).await?;
    let plan = astyrz_store::platform::plan_for_user(state.db.pool(), auth.id()).await?;
    Ok(Json(json!({
        "usage": usage,
        "limits": plan.as_ref().map(|p| p.limits()),
        "plan": plan,
    })))
}

pub async fn plan(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    let plan = astyrz_store::platform::plan_for_user(state.db.pool(), auth.id()).await?;
    Ok(Json(json!({ "plan": plan })))
}

#[cfg(test)]
mod redaction_tests {
    use super::*;

    #[test]
    fn redaction_blanks_credentials_only() {
        let mut v = serde_json::json!({
            "name": "vm-1",
            "cipassword": "$6$abc",
            "raw": { "secret_note": "x", "network_key": "y", "cores": 4 }
        });
        redact_credentials(&mut v);
        assert_eq!(v["cipassword"], "********");
        assert_eq!(v["raw"]["secret_note"], "********");
        assert_eq!(v["raw"]["network_key"], "********");
        assert_eq!(v["raw"]["cores"], 4);
        assert_eq!(v["name"], "vm-1");
    }
}
