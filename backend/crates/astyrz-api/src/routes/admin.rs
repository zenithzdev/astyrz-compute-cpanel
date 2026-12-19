//! Administrator control plane.
//!
//! Every route here sits behind `AdminUser` in the router; handlers additionally state their
//! permission so that a missing extractor cannot silently widen access. Provider secrets are
//! encrypted on write and never returned.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::auth::hash_password;
use astyrz_auth::{generate_token, hash_token};
use astyrz_core::rbac::Permission;
use astyrz_core::validation;
use astyrz_proxmox::Hypervisor;
use astyrz_store::{
    nodes as store_nodes, operations, platform, users, vms as store_vms, NodePublic,
};

use crate::error::{ApiError, ApiResult};
use crate::extract::AdminUser;
use crate::state::AppState;

// ---------------------------------------------------------------- overview

pub async fn overview(State(state): State<AppState>, admin: AdminUser) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeRead)?;

    let node_rows = store_nodes::list(state.db.pool()).await?;
    let mut nodes = Vec::new();
    let mut capacity = json!({ "cores": 0, "mem_bytes": 0, "mem_used_bytes": 0, "disk_bytes": 0, "disk_used_bytes": 0 });

    let statuses = futures::stream::iter(node_rows)
        .map(|n| {
            let state = &state;
            async move {
                let live = if n.enabled {
                    state.node_status(&n).await.ok()
                } else {
                    None
                };
                (n, live)
            }
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await;
    for (n, status) in &statuses {
        let public = NodePublic::from(n);
        let mut live = Value::Null;
        if let Some(st) = status {
            capacity["cores"] =
                json!(capacity["cores"].as_i64().unwrap_or(0) + i64::from(st.cores()));
            capacity["mem_bytes"] =
                json!(capacity["mem_bytes"].as_i64().unwrap_or(0) + st.mem_total() as i64);
            capacity["mem_used_bytes"] =
                json!(capacity["mem_used_bytes"].as_i64().unwrap_or(0) + st.mem_used() as i64);
            capacity["disk_bytes"] =
                json!(capacity["disk_bytes"].as_i64().unwrap_or(0) + st.disk_total() as i64);
            capacity["disk_used_bytes"] =
                json!(capacity["disk_used_bytes"].as_i64().unwrap_or(0) + st.disk_used() as i64);
            live = json!({
                "cpu_fraction": st.cpu,
                "cores": st.cores(),
                "mem_used_bytes": st.mem_used(),
                "mem_total_bytes": st.mem_total(),
                "disk_used_bytes": st.disk_used(),
                "disk_total_bytes": st.disk_total(),
                "pveversion": st.pveversion,
            });
        }
        nodes.push(json!({ "node": public, "live": live }));
    }

    let totals = store_vms::totals(state.db.pool(), None).await?;
    let customers = users::count(state.db.pool(), Some("customer")).await?;

    Ok(Json(json!({
        "nodes": nodes,
        "capacity": capacity,
        "vms": {
            "total": totals.total,
            "running": totals.running,
            "stopped": totals.stopped,
            "paused": totals.paused,
            "unassigned": totals.unassigned,
            "allocated_cores": totals.vcpus,
            "allocated_mem_mib": totals.memory_mib,
            "allocated_disk_gib": totals.disk_gib,
        },
        "customers": customers,
    })))
}

// ---------------------------------------------------------------- nodes

pub async fn list_nodes(State(state): State<AppState>, admin: AdminUser) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeRead)?;
    let rows = store_nodes::list(state.db.pool()).await?;
    Ok(Json(
        json!({ "nodes": rows.iter().map(NodePublic::from).collect::<Vec<_>>() }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct CreateNodeBody {
    pub name: String,
    pub api_url: String,
    /// Full token id, e.g. `root@pam!astyrz`.
    pub token_id: String,
    pub token_secret: String,
    pub tls_verify: Option<bool>,
}

pub async fn create_node(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(body): Json<CreateNodeBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    admin.0.require(Permission::NodeWrite)?;

    let name = body.name.trim().to_string();
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(ApiError::validation_one(
            "name",
            "Use a short node name (letters, digits, - or _).",
        ));
    }
    if body.token_secret.trim().len() < 16 {
        return Err(ApiError::validation_one(
            "token_secret",
            "That token secret looks too short.",
        ));
    }

    // Validate the credentials before storing them: a node that cannot be reached is worse
    // than no node, because it makes discovery silently incomplete.
    let probe = astyrz_proxmox::PveClient::new(
        &body.api_url,
        &body.token_id,
        body.token_secret.trim(),
        body.tls_verify.unwrap_or(true),
    )
    .map_err(ApiError::from)?;
    let version = probe.version().await.map_err(|e| {
        tracing::warn!(
            code = e.code(),
            status = e.http_status(),
            "node probe failed during creation"
        );
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "NODE_UNREACHABLE",
            "Could not reach or authenticate to that node.",
        )
    })?;

    let sealed = state
        .secrets
        .seal(body.token_secret.trim().as_bytes())
        .map_err(|e| ApiError::internal("seal node secret", e))?;

    let node = store_nodes::create(
        state.db.pool(),
        store_nodes::NewNode {
            name: &name,
            api_url: body.api_url.trim(),
            api_token_id: &body.token_id,
            api_token_secret_enc: &sealed,
            tls_verify: body.tls_verify.unwrap_or(true),
        },
    )
    .await?;

    store_nodes::record_health(
        state.db.pool(),
        node.id,
        store_nodes::NodeHealth {
            status: "online",
            pve_version: Some(&version.version),
            cpu_cores: None,
            memory_bytes: None,
            storage_bytes: None,
            storage_used_bytes: None,
        },
    )
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "node": NodePublic::from(&node), "pve_version": version.version })),
    ))
}

#[derive(Debug, Deserialize)]
pub struct UpdateNodeBody {
    pub api_url: Option<String>,
    pub token_id: Option<String>,
    pub token_secret: Option<String>,
    pub tls_verify: Option<bool>,
    pub enabled: Option<bool>,
}

pub async fn update_node(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateNodeBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeWrite)?;

    let sealed = match body.token_secret.as_deref() {
        Some(secret) if !secret.trim().is_empty() => Some(
            state
                .secrets
                .seal(secret.trim().as_bytes())
                .map_err(|e| ApiError::internal("seal node secret", e))?,
        ),
        _ => None,
    };

    let ok = store_nodes::update_credentials(
        state.db.pool(),
        id,
        body.api_url.as_deref(),
        body.token_id.as_deref(),
        sealed.as_deref(),
        body.tls_verify,
        body.enabled,
    )
    .await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    // Ensure the next request rebuilds the cached client with the new credentials.
    state.invalidate_provider(id).await;

    let node = state.node_by_id(id).await?;
    platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(admin.0.id()),
            actor_role: Some("admin"),
            action: "node.update",
            target_type: Some("node"),
            target_id: Some(id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "credentials_rotated": body.token_secret.is_some() }),
        },
    )
    .await?;

    Ok(Json(json!({ "node": NodePublic::from(&node) })))
}

pub async fn delete_node(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeWrite)?;
    let ok = store_nodes::delete(state.db.pool(), id).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    state.invalidate_provider(id).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn test_node(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeRead)?;
    let node = state.node_by_id(id).await?;
    let provider = state.provider_for(&node).await?;
    let started = std::time::Instant::now();
    let version = provider.version().await?;
    let nodes = provider.nodes().await?;
    let ms = started.elapsed().as_millis() as u64;

    store_nodes::record_health(
        state.db.pool(),
        id,
        store_nodes::NodeHealth {
            status: "online",
            pve_version: Some(&version.version),
            cpu_cores: nodes.first().map(|n| i32::from(n.cores())),
            memory_bytes: nodes.first().and_then(|n| n.maxmem.map(|v| v as i64)),
            storage_bytes: nodes.first().and_then(|n| n.maxdisk.map(|v| v as i64)),
            storage_used_bytes: nodes.first().and_then(|n| n.disk.map(|v| v as i64)),
        },
    )
    .await?;

    Ok(Json(json!({
        "ok": true,
        "version": version.version,
        "latency_ms": ms,
        "nodes": nodes.iter().map(|n| json!({
            "node": n.node, "status": n.status, "cores": n.cores(),
            "mem_bytes": n.maxmem, "disk_bytes": n.maxdisk,
        })).collect::<Vec<_>>(),
    })))
}

pub async fn sync_node(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeWrite)?;
    let node = state.node_by_id(id).await?;
    let provider = state.provider_for(&node).await?;

    let guests = provider.list_guests(&node.name).await?;
    let existing = store_vms::list_all(state.db.pool(), None, 1000, 0).await?;
    let known: std::collections::HashSet<(Uuid, i32)> =
        existing.iter().map(|v| (v.node_id, v.vmid)).collect();

    let mut imported = 0;
    let mut refreshed = 0;
    for g in guests.iter().filter(|g| !g.is_template()) {
        let cfg = provider.guest_config(&node.name, g.vmid as u32).await.ok();
        let disk_gib = cfg
            .as_ref()
            .and_then(|c| {
                c.disks
                    .iter()
                    .find(|(k, _)| k == "scsi0")
                    .and_then(|(_, s)| s.trim_end_matches('G').parse::<i32>().ok())
            })
            .unwrap_or_else(|| (g.maxdisk.unwrap_or(0) / 1024 / 1024 / 1024) as i32);

        let (_, was_inserted) = store_vms::upsert_discovered(
            state.db.pool(),
            store_vms::NewVm {
                node_id: node.id,
                vmid: g.vmid as i32,
                customer_id: None,
                plan_id: None,
                name: g.name.as_deref().unwrap_or("unnamed"),
                hostname: cfg.as_ref().and_then(|c| c.name.clone()).as_deref(),
                state: match g.status.as_str() {
                    "running" => "running",
                    _ => "stopped",
                },
                vcpus: cfg.as_ref().map(|c| c.total_vcpus() as i32).unwrap_or(1),
                memory_mib: cfg.as_ref().and_then(|c| c.memory).unwrap_or(1024) as i32,
                disk_gib,
                ostemplate: cfg.as_ref().and_then(|c| c.ostype.clone()).as_deref(),
                imported_from: Some("proxmox"),
            },
        )
        .await?;

        if was_inserted {
            imported += 1;
        } else if known.contains(&(node.id, g.vmid as i32)) {
            refreshed += 1;
        }
    }

    store_nodes::record_health(
        state.db.pool(),
        id,
        store_nodes::NodeHealth {
            status: "online",
            pve_version: None,
            cpu_cores: None,
            memory_bytes: None,
            storage_bytes: None,
            storage_used_bytes: None,
        },
    )
    .await?;

    Ok(Json(json!({
        "ok": true,
        "guests_seen": guests.iter().filter(|g| !g.is_template()).count(),
        "imported": imported,
        "refreshed": refreshed,
    })))
}

// ---------------------------------------------------------------- discovery / import

pub async fn discovery(State(state): State<AppState>, admin: AdminUser) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeRead)?;
    let nodes = store_nodes::list_enabled(state.db.pool()).await?;
    let existing = store_vms::list_all(state.db.pool(), None, 1000, 0).await?;
    let known: std::collections::HashMap<(Uuid, i32), &astyrz_store::Vm> =
        existing.iter().map(|v| ((v.node_id, v.vmid), v)).collect();

    let mut out = Vec::new();
    for node in &nodes {
        let provider = match state.provider_for(node).await {
            Ok(p) => p,
            Err(_) => {
                out.push(json!({
                    "node": node.name,
                    "error": "The node provider is unavailable."
                }));
                continue;
            }
        };
        let guests = match provider.list_guests(&node.name).await {
            Ok(g) => g,
            Err(e) => {
                out.push(json!({ "node": node.name, "error": e.public_message() }));
                continue;
            }
        };
        for g in guests.iter().filter(|g| !g.is_template()) {
            let mapped = known.get(&(node.id, g.vmid as i32));
            let cfg = provider.guest_config(&node.name, g.vmid as u32).await.ok();
            out.push(json!({
                "node_id": node.id,
                "node": node.name,
                "vmid": g.vmid,
                "name": g.name,
                "status": g.status,
                "vcpus": cfg.as_ref().map(|c| c.total_vcpus()).unwrap_or(0),
                "memory_mib": cfg.as_ref().and_then(|c| c.memory).unwrap_or(0),
                "imported": mapped.is_some(),
                "customer_id": mapped.and_then(|v| v.customer_id),
                "vm_id": mapped.map(|v| v.id),
            }));
        }
    }

    Ok(Json(json!({ "guests": out })))
}

#[derive(Debug, Deserialize)]
pub struct ImportItem {
    pub node_id: Uuid,
    pub vmid: i32,
    pub customer_id: Option<Uuid>,
    pub plan_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct ImportBody {
    pub items: Vec<ImportItem>,
    pub default_customer_id: Option<Uuid>,
}

pub async fn import_vms(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(body): Json<ImportBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::VmCreate)?;
    if body.items.len() > 500 {
        return Err(ApiError::validation_one(
            "items",
            "Import at most 500 VMs at a time.",
        ));
    }

    // Existence check up-front: importing to a non-existent customer must fail loudly.
    let mut results = Vec::new();
    let customers: std::collections::BTreeSet<_> = body
        .items
        .iter()
        .filter_map(|item| item.customer_id.or(body.default_customer_id))
        .collect();
    let plans: std::collections::BTreeSet<_> =
        body.items.iter().filter_map(|item| item.plan_id).collect();
    if !plans.is_empty() {
        admin.0.require(Permission::PlanAdmin)?;
        if sqlx::query_scalar::<_, i64>("select count(*) from plans where id=any($1)")
            .bind(Vec::from_iter(plans.iter().copied()))
            .fetch_one(state.db.pool())
            .await?
            != plans.len() as i64
        {
            return Err(ApiError::validation_one("plan_id", "No such plan."));
        }
    }
    if !customers.is_empty()
        && sqlx::query_scalar::<_, i64>("select count(*) from users where id=any($1)")
            .bind(Vec::from_iter(customers.iter().copied()))
            .fetch_one(state.db.pool())
            .await?
            != customers.len() as i64
    {
        return Err(ApiError::validation_one("customer_id", "No such customer."));
    }

    let mut inventory = std::collections::HashMap::new();
    for item in &body.items {
        if let std::collections::hash_map::Entry::Vacant(entry) = inventory.entry(item.node_id) {
            let node = state.node_by_id(item.node_id).await?;
            let provider = state.provider_for(&node).await?;
            let guests = provider
                .list_guests(&node.name)
                .await?
                .into_iter()
                .filter(|g| !g.is_template())
                .map(|g| (g.vmid as i32, g))
                .collect::<std::collections::HashMap<_, _>>();
            entry.insert((node, provider, guests));
        }
        let (node, provider, guests) = &inventory[&item.node_id];
        let Some(g) = guests.get(&item.vmid) else {
            results.push(json!({ "vmid": item.vmid, "ok": false, "error": "not present on node" }));
            continue;
        };
        let cfg = provider
            .guest_config(&node.name, item.vmid as u32)
            .await
            .ok();
        let (vm, inserted) = store_vms::upsert_discovered(
            state.db.pool(),
            store_vms::NewVm {
                node_id: node.id,
                vmid: item.vmid,
                customer_id: item.customer_id.or(body.default_customer_id),
                plan_id: item.plan_id,
                name: g.name.as_deref().unwrap_or("unnamed"),
                hostname: cfg.as_ref().and_then(|c| c.name.clone()).as_deref(),
                state: if g.status == "running" {
                    "running"
                } else {
                    "stopped"
                },
                vcpus: cfg.as_ref().map(|c| c.total_vcpus() as i32).unwrap_or(1),
                memory_mib: cfg.as_ref().and_then(|c| c.memory).unwrap_or(1024) as i32,
                disk_gib: cfg
                    .as_ref()
                    .and_then(|c| c.disks.iter().find(|(k, _)| k == "scsi0"))
                    .and_then(|(_, s)| s.trim_end_matches('G').parse::<i32>().ok())
                    .unwrap_or(0),
                ostemplate: cfg.as_ref().and_then(|c| c.ostype.clone()).as_deref(),
                imported_from: Some("proxmox"),
            },
        )
        .await?;
        results.push(json!({
            "vmid": item.vmid,
            "vm_id": vm.id,
            "created": inserted,
            "customer_id": vm.customer_id,
        }));
    }

    platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(admin.0.id()),
            actor_role: Some("admin"),
            action: "vm.import",
            target_type: Some("vm"),
            target_id: None,
            ip: None,
            request_id: None,
            metadata: json!({ "count": results.len() }),
        },
    )
    .await?;

    Ok(Json(json!({ "results": results })))
}

// ---------------------------------------------------------------- customers

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    pub limit: Option<u32>,
    pub offset: Option<u64>,
    pub search: Option<String>,
}

pub async fn list_customers(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    let (limit, offset) = validation::pagination(q.limit, q.offset);
    let rows = users::list_by_role(
        state.db.pool(),
        "customer",
        q.search.as_deref(),
        limit,
        offset,
    )
    .await?;
    let total = users::count(state.db.pool(), Some("customer")).await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|u| {
            json!({
                "id": u.id, "email": u.email, "role": u.role, "status": u.status,
                "display_name": u.display_name, "plan_id": u.plan_id,
                "totp_enabled": u.totp_enabled, "email_verified": u.email_verified_at.is_some(),
                "last_login_at": u.last_login_at, "created_at": u.created_at,
            })
        })
        .collect();
    Ok(Json(json!({ "customers": items, "total": total })))
}

#[derive(Debug, Deserialize)]
pub struct CreateCustomerBody {
    pub email: String,
    pub password: Option<String>,
    pub display_name: Option<String>,
    pub plan_id: Option<Uuid>,
    pub role: Option<String>,
}

fn requested_customer_role(role: Option<&str>) -> ApiResult<&'static str> {
    match role.map(str::trim) {
        None | Some("") | Some("customer") => Ok("customer"),
        Some(_) => Err(ApiError::validation_one(
            "role",
            "Only customer accounts can be created from this endpoint.",
        )),
    }
}

async fn customer_target(state: &AppState, id: Uuid) -> ApiResult<astyrz_store::User> {
    match users::find_by_id(state.db.pool(), id).await? {
        Some(user) if user.role == "customer" => Ok(user),
        // Do not disclose whether a staff account exists through a customer-management route.
        _ => Err(ApiError::not_found()),
    }
}

pub async fn create_customer(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(body): Json<CreateCustomerBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    admin.0.require(Permission::CustomerAdmin)?;
    let email = validation::email(&body.email).map_err(|e| ApiError::validation(vec![e]))?;

    // Generated passwords are returned once; the operator hands them over out of band.
    let generated = body.password.is_none();
    let password = body
        .password
        .unwrap_or_else(|| format!("{}-{}", generate_token(), generate_token()));
    validation::password(&password).map_err(|e| ApiError::validation(vec![e]))?;

    let role = requested_customer_role(body.role.as_deref())?;

    let hash = hash_password(&password).await?;
    let user = users::create(
        state.db.pool(),
        users::NewUser {
            email: &email,
            password_hash: &hash,
            role,
            display_name: body.display_name.as_deref(),
            plan_id: body.plan_id,
        },
    )
    .await?;

    platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(admin.0.id()),
            actor_role: Some("admin"),
            action: "customer.create",
            target_type: Some("user"),
            target_id: Some(user.id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "email": email, "role": role }),
        },
    )
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "customer": astyrz_store::UserPublic::from(&user),
            "password": if generated { Some(password) } else { None },
            "note": if generated { "Shown once. Deliver it securely." } else { "Password set by the operator." },
        })),
    ))
}

pub async fn customer_detail(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    let user = customer_target(&state, id).await?;
    let usage = store_vms::usage_for_customer(state.db.pool(), id).await?;
    let vms = store_vms::list_for_customer(state.db.pool(), id, 100, 0).await?;
    let plan = platform::plan_for_user(state.db.pool(), id).await?;
    let logins = users::list_login_events(state.db.pool(), id, 20, 0).await?;

    Ok(Json(json!({
        "customer": astyrz_store::UserPublic::from(&user),
        "usage": usage,
        "plan": plan,
        "vms": vms.iter().map(|v| json!({
            "id": v.id, "vmid": v.vmid, "name": v.name, "state": v.state,
            "vcpus": v.vcpus, "memory_mib": v.memory_mib, "disk_gib": v.disk_gib,
        })).collect::<Vec<_>>(),
        "recent_logins": logins,
    })))
}

#[derive(Debug, Deserialize)]
pub struct UpdateCustomerBody {
    pub display_name: Option<String>,
    pub company: Option<String>,
}

pub async fn update_customer(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateCustomerBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    customer_target(&state, id).await?;
    let changed = sqlx::query(
        "update users set display_name = coalesce($2, display_name),
                company = coalesce($3, company), updated_at = now()
         where id = $1 and role = 'customer'",
    )
    .bind(id)
    .bind(body.display_name)
    .bind(body.company)
    .execute(state.db.pool())
    .await?;
    if changed.rows_affected() != 1 {
        return Err(ApiError::not_found());
    }
    let user = users::find_by_id(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(
        json!({ "customer": astyrz_store::UserPublic::from(&user) }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct StatusBody {
    pub status: String,
    pub reason: Option<String>,
}

pub async fn set_customer_status(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(body): Json<StatusBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    if !["active", "suspended", "banned"].contains(&body.status.as_str()) {
        return Err(ApiError::validation_one(
            "status",
            "Use active, suspended or banned.",
        ));
    }
    customer_target(&state, id).await?;

    let revoked = users::set_status(state.db.pool(), id, &body.status).await?;

    platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(admin.0.id()),
            actor_role: Some("admin"),
            action: "customer.status",
            target_type: Some("user"),
            target_id: Some(id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "status": body.status, "reason": body.reason, "sessions_revoked": revoked }),
        },
    )
    .await?;

    Ok(Json(
        json!({ "ok": true, "status": body.status, "sessions_revoked": revoked }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ResetPasswordBody {
    pub password: Option<String>,
}

pub async fn reset_customer_password(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ResetPasswordBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    customer_target(&state, id).await?;
    let generated = body.password.is_none();
    let password = body
        .password
        .unwrap_or_else(|| format!("{}-{}", generate_token(), generate_token()));
    validation::password(&password).map_err(|e| ApiError::validation(vec![e]))?;
    let hash = hash_password(&password).await?;
    let revoked = users::replace_password(
        state.db.pool(),
        id,
        &hash,
        users::PasswordProof::CustomerAdmin,
    )
    .await?
    .ok_or_else(ApiError::not_found)?;

    platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(admin.0.id()),
            actor_role: Some("admin"),
            action: "customer.password_reset",
            target_type: Some("user"),
            target_id: Some(id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "sessions_revoked": revoked }),
        },
    )
    .await?;

    Ok(Json(json!({
        "ok": true,
        "password": if generated { Some(password) } else { None },
        "sessions_revoked": revoked,
    })))
}

#[derive(Debug, Deserialize)]
pub struct PlanBody {
    pub plan_id: Option<Uuid>,
}

pub async fn set_customer_plan(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(body): Json<PlanBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::PlanAdmin)?;
    customer_target(&state, id).await?;
    if let Some(plan_id) = body.plan_id {
        if platform::find_plan(state.db.pool(), plan_id)
            .await?
            .is_none()
        {
            return Err(ApiError::validation_one("plan_id", "No such plan."));
        }
    }
    platform::assign_plan(state.db.pool(), id, body.plan_id).await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- VMs (admin)

pub async fn list_vms(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::VmRead)?;
    let (limit, offset) = validation::pagination(q.limit, q.offset);
    let rows = store_vms::list_all(state.db.pool(), q.search.as_deref(), limit, offset).await?;
    Ok(Json(json!({ "vms": rows })))
}

#[derive(Debug, Deserialize)]
pub struct AssignBody {
    pub customer_id: Option<Uuid>,
    pub plan_id: Option<Uuid>,
}

pub async fn assign_vm(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(body): Json<AssignBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::VmCreate)?;
    let vm = store_vms::find_by_id(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;

    if let Some(cid) = body.customer_id {
        if users::find_by_id(state.db.pool(), cid).await?.is_none() {
            return Err(ApiError::validation_one("customer_id", "No such customer."));
        }
    }
    if let Some(plan) = body.plan_id {
        admin.0.require(Permission::PlanAdmin)?;
        if platform::find_plan(state.db.pool(), plan).await?.is_none() {
            return Err(ApiError::validation_one("plan_id", "No such plan."));
        }
    }
    store_vms::assign_customer(state.db.pool(), &vm, body.customer_id, body.plan_id).await?;

    platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(admin.0.id()),
            actor_role: Some("admin"),
            action: "vm.transfer",
            target_type: Some("vm"),
            target_id: Some(vm.id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "from": vm.customer_id, "to": body.customer_id, "plan_id": body.plan_id }),
        },
    )
    .await?;

    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
pub struct MigrateBody {
    pub target_node: String,
    pub online: Option<bool>,
}

pub async fn migrate_vm(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(body): Json<MigrateBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    admin.0.require(Permission::VmMigrate)?;
    let vm = store_vms::find_by_id(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let dest = store_nodes::find_by_name(state.db.pool(), &body.target_node)
        .await?
        .filter(|n| n.enabled && n.id != vm.node_id)
        .ok_or_else(|| {
            ApiError::validation_one("target_node", "Choose a different, enabled node.")
        })?;
    if store_vms::find_by_node_vmid(state.db.pool(), dest.id, vm.vmid)
        .await?
        .is_some()
    {
        return Err(ApiError::conflict(
            "The destination already contains this VMID.",
        ));
    }

    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "vm.migrate",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(admin.0.id()),
            idempotency_key: None,
            payload: json!({ "target": body.target_node, "target_node_id":dest.id }),
            timeout_secs: state.cfg.task_timeout_secs as i64,
        },
    )
    .await?;
    let task = match provider
        .migrate_guest(
            &node.name,
            vm.vmid as u32,
            &body.target_node,
            body.online.unwrap_or(true),
        )
        .await
    {
        Ok(task) => task,
        Err(e) => {
            let err = ApiError::from(e);
            operations::fail(state.db.pool(), op.id, err.code, &err.message, false).await?;
            return Err(err);
        }
    };
    operations::attach_upid(state.db.pool(), op.id, &task.upid).await?;

    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "operation_id": op.id, "upid": task.upid })),
    ))
}

// ---------------------------------------------------------------- plans / audit / announcements

pub async fn list_plans(State(state): State<AppState>, admin: AdminUser) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::PlanAdmin)?;
    let rows = platform::list_plans(state.db.pool(), false).await?;
    Ok(Json(json!({ "plans": rows })))
}

#[derive(Debug, Deserialize)]
pub struct UpsertPlanBody {
    pub slug: String,
    pub name: String,
    pub cpu_cores: Option<i32>,
    pub ram_mib: Option<i32>,
    pub disk_gib: Option<i32>,
    pub bandwidth_mbps: Option<i32>,
    pub ipv4_count: Option<i32>,
    pub ipv6_count: Option<i32>,
    pub max_vms: Option<i32>,
    pub snapshot_limit: Option<i32>,
    pub backup_limit: Option<i32>,
    pub price_cents: Option<i32>,
    pub is_active: Option<bool>,
}

pub async fn upsert_plan(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(b): Json<UpsertPlanBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::PlanAdmin)?;
    if b.slug.trim().is_empty() || b.name.trim().is_empty() {
        return Err(ApiError::validation_one(
            "slug",
            "Slug and name are required.",
        ));
    }
    // RAM must sit on the 512 MiB grid: anything else cannot be memory-hotplugged and
    // makes every start fail on PVE 8+. Round up so a plan never sells unusable memory.
    let ram_mib = b.ram_mib.map(|m| {
        let m = m.max(0) as u32;
        if m == 0 {
            0
        } else {
            crate::guest_ops::align_memory_mib(m) as i32
        }
    });
    let plan = platform::upsert_plan(
        state.db.pool(),
        b.slug.trim(),
        b.name.trim(),
        b.cpu_cores,
        ram_mib,
        b.disk_gib,
        b.bandwidth_mbps,
        b.ipv4_count,
        b.ipv6_count,
        b.max_vms,
        b.snapshot_limit,
        b.backup_limit,
        b.price_cents.unwrap_or(0),
        b.is_active.unwrap_or(true),
    )
    .await?;
    Ok(Json(json!({ "plan": plan })))
}

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    pub limit: Option<u32>,
    pub offset: Option<u64>,
    pub actor: Option<Uuid>,
    pub action: Option<String>,
}

pub async fn audit_log(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    let (limit, offset) = validation::pagination(q.limit, q.offset);
    let rows =
        platform::list_audit(state.db.pool(), q.actor, q.action.as_deref(), limit, offset).await?;
    Ok(Json(json!({ "audit": rows })))
}

#[derive(Debug, Deserialize)]
pub struct AnnouncementBody {
    pub title: String,
    pub body: String,
    pub level: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
}

pub async fn create_announcement(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(b): Json<AnnouncementBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    let level = b.level.unwrap_or_else(|| "info".into());
    if !["info", "warning", "critical"].contains(&level.as_str()) {
        return Err(ApiError::validation_one(
            "level",
            "Use info, warning or critical.",
        ));
    }
    let a = platform::create_announcement(
        state.db.pool(),
        b.title.trim(),
        b.body.trim(),
        &level,
        b.expires_at,
    )
    .await?;
    Ok(Json(json!({ "announcement": a })))
}

pub async fn delete_announcement(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    let ok = platform::delete_announcement(state.db.pool(), id).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
}

// Silence an unused import warning while keeping the helper obvious for future use.
#[allow(dead_code)]
fn _hash_helper(s: &str) -> Vec<u8> {
    hash_token(s)
}

// ---------------------------------------------------------------- OS templates

#[derive(Debug, Deserialize)]
pub struct TemplateBody {
    pub slug: String,
    pub name: String,
    pub family: String,
    /// The PVE VMID of the template this OS deploys from. `None` registers the OS as
    /// not-yet-provisioned: it stays listed but reinstall refuses it.
    pub pve_vmid: Option<i32>,
    pub node_id: Option<Uuid>,
    pub requires_cloudinit: Option<bool>,
    pub min_disk_gib: Option<i32>,
    pub is_active: Option<bool>,
    /// linux | windows | bsd — how the executor configures the guest after deploy.
    pub os_type: Option<String>,
    pub arch: Option<String>,
    pub version: Option<String>,
    pub sort_order: Option<i32>,
    /// Optional provisioning hints; `ciuser:` names the image's default cloud-init user.
    pub notes: Option<String>,
}

/// Register or update an OS template. Preparing the actual PVE template VM (import a
/// cloud image, install qemu-ga, convert to template) is an operator task in Proxmox;
/// this endpoint points the panel at it.
/// Metadata rules for an OS image. Kept pure so the rules are unit-tested without a node.
///
/// Windows and BSD images do not speak the Linux cloud-init user/network model, so they are
/// registered without it and the executor configures them through the guest agent instead.
pub fn validate_template_meta(
    os_type: &str,
    arch: &str,
    requires_cloudinit: bool,
) -> Result<(), (&'static str, &'static str)> {
    if !["linux", "windows", "bsd"].contains(&os_type) {
        return Err(("os_type", "Use linux, windows or bsd."));
    }
    if !["amd64", "arm64"].contains(&arch) {
        return Err(("arch", "Use amd64 or arm64."));
    }
    if os_type != "linux" && requires_cloudinit {
        return Err((
            "requires_cloudinit",
            "Only Linux images use cloud-init here; register Windows/BSD with requires_cloudinit=false.",
        ));
    }
    Ok(())
}

pub async fn upsert_template(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(b): Json<TemplateBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeWrite)?;
    let slug = b.slug.trim().to_ascii_lowercase();
    if slug.len() < 2
        || !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
    {
        return Err(ApiError::validation_one(
            "slug",
            "Use lowercase letters, digits, dots or hyphens.",
        ));
    }
    if b.name.trim().is_empty() || b.family.trim().is_empty() {
        return Err(ApiError::validation_one(
            "name",
            "Name and family are required.",
        ));
    }
    if let Some(vmid) = b.pve_vmid {
        if !(100..=999999).contains(&vmid) {
            return Err(ApiError::validation_one(
                "pve_vmid",
                "Use a VMID between 100 and 999999.",
            ));
        }
    }
    let os_type = b.os_type.as_deref().unwrap_or("linux").to_ascii_lowercase();
    let arch = b.arch.as_deref().unwrap_or("amd64").to_ascii_lowercase();
    if let Err((field, msg)) = validate_template_meta(
        &os_type,
        &arch,
        b.requires_cloudinit.unwrap_or(os_type == "linux"),
    ) {
        return Err(ApiError::validation_one(field, msg));
    }
    // Live validation: when the operator points at a VMID, prove it is a template on that
    // node before the row is saved — an unverified pointer would only fail at reinstall time.
    if let (Some(vmid), Some(node_id)) = (b.pve_vmid, b.node_id) {
        let node = state.node_by_id(node_id).await?;
        let provider = state.provider_for(&node).await?;
        let cfg = provider
            .guest_config_json(&node.name, vmid as u32)
            .await
            .map_err(|_| {
                ApiError::validation_one(
                    "pve_vmid",
                    format!("No guest with VMID {vmid} answers on node {}.", node.name),
                )
            })?;
        let is_template = cfg
            .get("template")
            .and_then(|v| v.as_i64())
            .map(|v| v == 1)
            .unwrap_or(false);
        if !is_template {
            return Err(ApiError::validation_one(
                "pve_vmid",
                format!(
                    "VMID {vmid} is a normal VM. Convert it to a template in Proxmox first (right-click → Convert to template)."
                ),
            ));
        }
        if b.requires_cloudinit.unwrap_or(true)
            && !cfg.get("ide2").is_some()
            && !cfg.get("scsi1").is_some()
            && !cfg.get("cicustom").is_some()
        {
            return Err(ApiError::validation_one(
                "requires_cloudinit",
                "This template has no cloud-init drive. Add one in Proxmox (Hardware → Add → CloudInit Drive) or register it with requires_cloudinit=false.",
            ));
        }
    }

    let row = astyrz_store::nodes::upsert_template(
        state.db.pool(),
        &slug,
        b.name.trim(),
        b.family.trim(),
        b.pve_vmid,
        b.node_id,
        b.requires_cloudinit.unwrap_or(true),
        b.min_disk_gib.unwrap_or(10).max(1),
        b.is_active.unwrap_or(true),
        b.sort_order.unwrap_or(100),
        &os_type,
        &arch,
        b.version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        b.notes.as_deref(),
    )
    .await?;
    platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(admin.0.id()),
            actor_role: Some("admin"),
            action: "template.upsert",
            target_type: Some("os_template"),
            target_id: Some(slug.clone()),
            ip: None,
            request_id: None,
            metadata: serde_json::json!({ "pve_vmid": b.pve_vmid, "active": b.is_active }),
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "template": row })))
}

/// Every registered OS template with its live health, so an operator can see at a glance
/// whether reinstalls would actually work.
pub async fn list_templates(
    State(state): State<AppState>,
    admin: AdminUser,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeRead)?;
    let rows = astyrz_store::nodes::list_templates(state.db.pool(), false).await?;
    let mut out = Vec::new();
    for t in rows {
        let mut health = "unprovisioned".to_string();
        let mut detail = "No VMID registered: reinstalls cannot use this image yet.".to_string();
        if let Some(vmid) = t.pve_vmid {
            if let Some(node_id) = t.node_id {
                let probe = async {
                    let node = state.node_by_id(node_id).await.ok()?;
                    let provider = state.provider_for(&node).await.ok()?;
                    let cfg = provider
                        .guest_config_json(&node.name, vmid as u32)
                        .await
                        .ok()?;
                    Some((node.name.clone(), cfg))
                }
                .await;
                match probe {
                    Some((node_name, cfg)) => {
                        let is_template = cfg
                            .get("template")
                            .and_then(|v| v.as_i64())
                            .map(|v| v == 1)
                            .unwrap_or(false);
                        if !is_template {
                            health = "not_template".into();
                            detail = format!(
                                "VMID {vmid} on {node_name} is a normal VM, not a template."
                            );
                        } else if cfg.get("lock").and_then(|v| v.as_str()).is_some() {
                            health = "locked".into();
                            detail =
                                format!("VMID {vmid} on {node_name} is locked by a running task.");
                        } else {
                            health = "ready".into();
                            detail = format!("Template VMID {vmid} verified on {node_name}.");
                        }
                    }
                    None => {
                        health = "missing".into();
                        detail = format!("VMID {vmid} does not answer on its node.");
                    }
                }
            } else {
                health = "unprovisioned".into();
                detail = "A VMID is set but no node is assigned.".into();
            }
        }
        out.push(serde_json::json!({
            "id": t.id,
            "slug": t.slug,
            "name": t.name,
            "family": t.family,
            "pve_vmid": t.pve_vmid,
            "node_id": t.node_id,
            "requires_cloudinit": t.requires_cloudinit,
            "min_disk_gib": t.min_disk_gib,
            "is_active": t.is_active,
            "os_type": t.os_type,
            "arch": t.arch,
            "version": t.version,
            "sort_order": t.sort_order,
            "notes": t.notes,
            "health": health,
            "health_detail": detail,
        }));
    }
    Ok(Json(serde_json::json!({
        "templates": out,
        "reinstall_enabled": std::env::var("ASTYRZ_ALLOW_REINSTALL").as_deref() == Ok("1"),
    })))
}

/// Deactivating keeps the row (history/audit) but removes the OS from customer selection.
pub async fn deactivate_template(
    State(state): State<AppState>,
    admin: AdminUser,
    axum::extract::Path(slug): axum::extract::Path<String>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeWrite)?;
    let r = sqlx::query("update os_templates set is_active = false where slug = $1")
        .bind(&slug)
        .execute(state.db.pool())
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(admin.0.id()),
            actor_role: Some("admin"),
            action: "template.deactivate",
            target_type: Some("os_template"),
            target_id: Some(slug),
            ip: None,
            request_id: None,
            metadata: serde_json::json!({}),
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[cfg(test)]
mod template_meta_tests {
    use super::{requested_customer_role, validate_template_meta};

    #[test]
    fn customer_creation_cannot_select_an_admin_role() {
        assert_eq!(requested_customer_role(None).unwrap(), "customer");
        assert_eq!(
            requested_customer_role(Some("customer")).unwrap(),
            "customer"
        );
        assert!(requested_customer_role(Some("admin")).is_err());
        assert!(requested_customer_role(Some("staff")).is_err());
    }

    #[test]
    fn accepts_linux_with_and_without_cloudinit() {
        assert!(validate_template_meta("linux", "amd64", true).is_ok());
        assert!(validate_template_meta("linux", "arm64", false).is_ok());
    }

    #[test]
    fn accepts_windows_and_bsd_without_cloudinit() {
        assert!(validate_template_meta("windows", "amd64", false).is_ok());
        assert!(validate_template_meta("bsd", "amd64", false).is_ok());
    }

    #[test]
    fn rejects_cloudinit_on_windows_and_bsd() {
        assert_eq!(
            validate_template_meta("windows", "amd64", true)
                .unwrap_err()
                .0,
            "requires_cloudinit"
        );
        assert_eq!(
            validate_template_meta("bsd", "amd64", true).unwrap_err().0,
            "requires_cloudinit"
        );
    }

    #[test]
    fn rejects_unknown_family_and_arch() {
        assert_eq!(
            validate_template_meta("solaris", "amd64", false)
                .unwrap_err()
                .0,
            "os_type"
        );
        assert_eq!(
            validate_template_meta("linux", "sparc", false)
                .unwrap_err()
                .0,
            "arch"
        );
    }
}

/// Sweeps every guest on a node and fixes the config combinations that make PVE refuse to
/// start a VM. Shared with the CLI (`astyrzd-api repair-guests`) used by the weekly timer.
pub async fn repair_guests(
    State(state): State<AppState>,
    admin: AdminUser,
    axum::extract::Path(node_id): axum::extract::Path<Uuid>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::NodeWrite)?;
    let node = state.node_by_id(node_id).await?;
    let sweep = crate::maintenance::repair_node_guests(&state, &node)
        .await
        .map_err(|e| ApiError::internal("repair sweep", e))?;

    if !sweep.repaired.is_empty() {
        platform::audit(
            state.db.pool(),
            platform::AuditEntry {
                actor_id: Some(admin.0.id()),
                actor_role: Some("admin"),
                action: "platform.guest_repair",
                target_type: Some("node"),
                target_id: Some(node.id.to_string()),
                ip: None,
                request_id: None,
                metadata: serde_json::json!({
                    "repaired": sweep.repaired,
                    "failed": sweep.failed,
                }),
            },
        )
        .await?;
    }

    Ok(Json(serde_json::json!({
        "node": sweep.node,
        "checked": sweep.checked,
        "repaired": sweep.repaired,
        "failed": sweep.failed,
    })))
}
