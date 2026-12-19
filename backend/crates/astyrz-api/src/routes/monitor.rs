//! Dashboard, metrics and the real-time WebSocket feed.
//!
//! Numbers rule enforced here: `allocated` comes from the database (what the customer bought),
//! `guest` comes from the guest agent / hypervisor (what the OS thinks it has) and `host`
//! comes from Proxmox (what the machine is actually consuming). They are emitted as separate
//! fields and never summed into one "memory usage".

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

use astyrz_core::rbac::Permission;
use astyrz_proxmox::Hypervisor;
use astyrz_store::{operations, vms as store_vms};

use crate::error::{ApiError, ApiResult};
use crate::extract::AuthUser;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct TimeframeQuery {
    /// hour | day | week | month | year
    pub timeframe: Option<String>,
}

fn norm_timeframe(t: Option<&str>) -> &'static str {
    match t {
        Some("day") | Some("24h") => "day",
        Some("week") | Some("7d") => "week",
        Some("month") | Some("30d") => "month",
        Some("year") | Some("1y") => "year",
        _ => "hour",
    }
}

pub async fn dashboard(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmRead)?;

    let pool = state.db.pool();
    let (totals, recent, announcements, usage, plan) = tokio::try_join!(
        store_vms::totals(pool, Some(auth.id())),
        operations::list_recent(pool, auth.tenant_filter(), 12, 0),
        astyrz_store::platform::list_active_announcements(pool, 5),
        store_vms::usage_for_customer(pool, auth.id()),
        astyrz_store::platform::plan_for_user(pool, auth.id()),
    )?;

    let allocated = json!({
        "vcpus": totals.vcpus,
        "memory_mib": totals.memory_mib,
        "disk_gib": totals.disk_gib,
    });

    // Node health is operator data: a customer only ever sees their own servers' resources.
    // Only an admin gets host CPU/RAM/disk figures here.
    let mut nodes = Vec::new();
    let mut live_totals =
        json!({ "cpu_fraction": 0.0, "mem_used_bytes": 0i64, "mem_total_bytes": 0i64 });
    let ids = if auth.principal.can(Permission::NodeRead) {
        sqlx::query_scalar::<_, Uuid>("select distinct node_id from vms where customer_id=$1")
            .bind(auth.id())
            .fetch_all(pool)
            .await?
    } else {
        Vec::new()
    };
    for node_id in ids {
        let Ok(node) = state.node_by_id(node_id).await else {
            continue;
        };
        if let Ok(st) = state.node_status(&node).await {
            live_totals["cpu_fraction"] =
                json!(live_totals["cpu_fraction"].as_f64().unwrap_or(0.0) + st.cpu.unwrap_or(0.0));
            live_totals["mem_used_bytes"] =
                json!(live_totals["mem_used_bytes"].as_i64().unwrap_or(0) + st.mem_used() as i64);
            live_totals["mem_total_bytes"] =
                json!(live_totals["mem_total_bytes"].as_i64().unwrap_or(0) + st.mem_total() as i64);
            nodes.push(json!({
                "id": node.id,
                "name": node.name,
                "status": node.status,
                "cores": st.cores(),
                "cpu_fraction": st.cpu,
                "mem_used_bytes": st.mem_used(),
                "mem_total_bytes": st.mem_total(),
                "disk_used_bytes": st.disk_used(),
                "disk_total_bytes": st.disk_total(),
            }));
        }
    }

    if !nodes.is_empty() {
        live_totals["cpu_fraction"] =
            json!(live_totals["cpu_fraction"].as_f64().unwrap_or(0.0) / nodes.len() as f64);
    }
    Ok(Json(json!({
        "counts": {
            "total": totals.total,
            "running": totals.running,
            "stopped": totals.stopped,
            "paused": totals.paused,
        },
        "allocated": allocated,
        "live": live_totals,
        "nodes": nodes,
        "recent_activity": recent,
        "announcements": announcements,
        "account": auth.principal.can(Permission::AccountRead).then(|| json!({
            "email": auth.user.email,
            "display_name": auth.user.display_name,
            "created_at": auth.user.created_at,
            "last_login_at": auth.user.last_login_at,
            "email_verified": auth.user.email_verified_at.is_some(),
            "totp_enabled": auth.user.totp_enabled,
        })),
        "usage": auth.principal.can(Permission::AccountRead).then_some(usage),
        "limits": plan.filter(|_| auth.principal.can(Permission::AccountRead)).map(|p| p.limits()),
    })))
}

pub async fn vm_metrics(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Query(q): Query<TimeframeQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmRead)?;
    let vm = store_vms::find_owned(state.db.pool(), id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    auth.require_vm_access(vm.customer_id)?;

    let node = state.node_by_id(vm.node_id).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let timeframe = norm_timeframe(q.timeframe.as_deref());

    // Metrics are a convenience, not the source of truth. A node that is rebooting, unreachable
    // or whose token was rotated must return an empty series with `available: false` instead of
    // failing the server page with a 500.
    let (points, available, reason) = match state.provider_for(&node).await {
        Ok(provider) => match provider.rrd(&node_name, vm.vmid as u32, timeframe).await {
            Ok(p) => (p, true, None),
            Err(e) => {
                tracing::warn!(
                    vm = %vm.id,
                    vmid = vm.vmid,
                    error = e.public_message(),
                    "RRD metrics unavailable"
                );
                (
                    Vec::new(),
                    false,
                    Some("Metrics are temporarily unavailable from the node."),
                )
            }
        },
        Err(e) => {
            tracing::warn!(
                vm = %vm.id,
                node = %node.name,
                error = %e.message,
                "node provider unavailable for metrics"
            );
            (
                Vec::new(),
                false,
                Some("The node is not reachable right now."),
            )
        }
    };

    Ok(Json(json!({
        "timeframe": timeframe,
        "vm": { "id": vm.id, "vmid": vm.vmid, "name": vm.name },
        // Allocated is what was sold; it is not "usage".
        "allocated": { "vcpus": vm.vcpus, "memory_mib": vm.memory_mib, "disk_gib": vm.disk_gib },
        "available": available,
        "reason": reason,
        "points": points,
    })))
}

pub async fn announcements(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let rows = astyrz_store::platform::list_active_announcements(state.db.pool(), 20).await?;
    Ok(Json(json!({ "announcements": rows })))
}

pub async fn templates(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmRead)?;
    let rows = astyrz_store::nodes::list_templates(state.db.pool(), true).await?;
    Ok(Json(json!({ "templates": rows,
        "reinstall_enabled": std::env::var("ASTYRZ_ALLOW_REINSTALL").as_deref()==Ok("1")
    })))
}

// ---------------------------------------------------------------- websocket

pub async fn ws_upgrade(
    State(state): State<AppState>,
    auth: AuthUser,
    ws: WebSocketUpgrade,
) -> Response {
    if auth.require(Permission::VmRead).is_err() {
        return ApiError::forbidden().into_response();
    }
    ws.max_message_size(4096)
        .max_frame_size(4096)
        .on_upgrade(move |socket| async move {
            auth.supervise(
                &state,
                None,
                stream_loop(state.clone(), auth.clone(), socket),
            )
            .await;
        })
}

async fn stream_loop(state: AppState, auth: AuthUser, socket: WebSocket) {
    let (mut tx, mut rx) = socket.split();
    let mut ticker = tokio::time::interval(Duration::from_secs(3));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let frame = match build_frame(&state, &auth).await {
                    Ok(f) => f,
                    Err(e) => {
                        tracing::warn!(user = %auth.id(), code = e.code, "dashboard websocket frame failed");
                        let _ = tx.send(Message::Text(json!({
                            "type": "error",
                            "message": "Dashboard updates are temporarily unavailable."
                        }).to_string().into())).await;
                        break;
                    }
                };
                if tx.send(Message::Text(frame.to_string().into())).await.is_err() {
                    break;
                }
            }
            incoming = rx.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Text(t))) if t.as_str() == "ping" => {
                        let _ = tx.send(Message::Text(json!({"type":"pong"}).to_string().into())).await;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
    tracing::debug!(user = %auth.id(), "dashboard websocket closed");
}

async fn build_frame(state: &AppState, auth: &AuthUser) -> ApiResult<Value> {
    const MAX_FRAME_VMS: u32 = 1000;
    let mut vms =
        store_vms::list_for_customer(state.db.pool(), auth.id(), MAX_FRAME_VMS + 1, 0).await?;
    let truncated = vms.len() > MAX_FRAME_VMS as usize;
    vms.truncate(MAX_FRAME_VMS as usize);

    let mut items = Vec::with_capacity(vms.len());
    let mut node_cache: std::collections::HashMap<Uuid, Value> = std::collections::HashMap::new();

    for vm in &vms {
        if auth.principal.can(Permission::NodeRead) && !node_cache.contains_key(&vm.node_id) {
            let node = state.node_by_id(vm.node_id).await?;
            let value = match state.node_status(&node).await {
                Ok(st) => json!({
                    "id": node.id,
                    "name": node.name,
                    "status": node.status,
                    "cores": st.cores(),
                    "cpu_fraction": st.cpu,
                    "mem_used_bytes": st.mem_used(),
                    "mem_total_bytes": st.mem_total(),
                    "disk_used_bytes": st.disk_used(),
                    "disk_total_bytes": st.disk_total(),
                }),
                Err(_) => {
                    json!({ "id": node.id, "name": node.name, "status": "unreachable" })
                }
            };
            node_cache.insert(vm.node_id, value);
        }

        items.push(json!({
            "id": vm.id,
            "vmid": vm.vmid,
            "name": vm.name,
            "state": vm.state,
            "allocated": { "vcpus": vm.vcpus, "memory_mib": vm.memory_mib, "disk_gib": vm.disk_gib },
        }));
    }

    Ok(json!({
        "type": "snapshot",
        "truncated": truncated,
        "ts": chrono::Utc::now(),
        "vms": items,
        "nodes": node_cache.values().cloned().collect::<Vec<_>>(),
    }))
}
