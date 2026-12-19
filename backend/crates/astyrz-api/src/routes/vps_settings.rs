//! The per-server sections: credentials, hostname, DNS, SSH keys, firewall, ISOs, rescue and
//! schedules. Every handler resolves the server through `find_owned`, so a customer can only ever
//! reach their own; a foreign id answers exactly like a missing one.

use crate::error::{ApiError, ApiResult};
use crate::extract::AuthUser;
use crate::guest_ops;
use crate::state::AppState;
use astyrz_core::rbac::Permission;
use astyrz_proxmox::PveClient;
use astyrz_store::models::Vm;
use astyrz_store::{platform, users as user_store, vms as vm_store, vps_sections as store};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::IpAddr;
use uuid::Uuid;

async fn load(state: &AppState, auth: &AuthUser, id: Uuid) -> ApiResult<Vm> {
    let vm = vm_store::find_owned(state.db.pool(), id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    auth.require_vm_access(vm.customer_id)?;
    Ok(vm)
}

async fn provider(state: &AppState, vm: &Vm) -> ApiResult<std::sync::Arc<PveClient>> {
    let node = astyrz_store::nodes::find_by_id(state.db.pool(), vm.node_id)
        .await?
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "NODE_MISSING",
                "That node no longer exists.",
            )
        })?;
    state.provider_for(&node).await
}

fn node_name(vm: &Vm) -> ApiResult<String> {
    vm.node_name.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "NODE_MISSING",
            "That node no longer exists.",
        )
    })
}

async fn audit(state: &AppState, auth: &AuthUser, action: &str, vm: &Vm, meta: Value) {
    let _ = platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: Some(auth.id()),
            actor_role: Some(auth.principal.role.as_str()),
            action,
            target_type: Some("vm"),
            target_id: Some(vm.id.to_string()),
            ip: None,
            request_id: None,
            metadata: meta,
        },
    )
    .await;
}

// ---------------------------------------------------------------- credentials

pub async fn credentials(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmRead)?;
    let vm = load(&state, &auth, id).await?;
    let meta = store::credential_meta(state.db.pool(), vm.id).await?;
    let pve = provider(&state, &vm).await?;
    let agent = guest_ops::reachable(&pve, &node_name(&vm)?, vm.vmid as u32).await;
    Ok(Json(json!({
        "credential": meta,
        "guest_agent": {
            "reachable": agent.is_ok(),
            "error": agent.err().map(|_| "The guest agent is not reachable."),
        },
    })))
}

pub async fn reveal_credential(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmCredentials)?;
    let vm = load(&state, &auth, id).await?;
    let sealed = store::credential_sealed(state.db.pool(), &vm)
        .await?
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "PASSWORD_UNKNOWN",
                "No stored password for this server. Use reinstall, rescue mode or a manual reset.",
            )
        })?;
    let password = state
        .secrets
        .open_string(&sealed)
        .map_err(|e| ApiError::internal("credential decrypt", e))?;
    audit(&state, &auth, "vm.password_reveal", &vm, json!({})).await;
    Ok(Json(json!({ "password": password.to_string() })))
}

#[derive(Debug, Deserialize)]
pub struct RotateBody {
    pub password: Option<String>,
}

pub async fn rotate_credential(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<RotateBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    auth.require(Permission::VmCredentials)?;
    let vm = load(&state, &auth, id).await?;
    let password = match body.password {
        Some(p) => {
            astyrz_core::validation::password(&p).map_err(|e| ApiError::validation(vec![e]))?;
            p
        }
        None => astyrz_auth::token::generate_password(24),
    };

    let outcome = change_password(&state, &auth, &vm, &password).await?;
    audit(
        &state,
        &auth,
        "vm.password_rotate",
        &vm,
        json!({ "verified": true }),
    )
    .await;

    Ok(Json(json!({
        "password": password,
        "verified": outcome.applied,
        "detail": outcome.detail,
    })))
}

// ---------------------------------------------------------------- hostname (OS level)

pub async fn os_hostname(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmRead)?;
    let vm = load(&state, &auth, id).await?;
    let pve = provider(&state, &vm).await?;
    match guest_ops::read_state(&pve, &node_name(&vm)?, vm.vmid as u32).await {
        Ok(s) => Ok(Json(json!({ "current": s, "display_name": vm.name }))),
        Err(_) => Ok(Json(json!({
            "current": null,
            "error": "The guest agent could not read the hostname or DNS state.",
            "display_name": vm.name
        }))),
    }
}

#[derive(Debug, Deserialize)]
pub struct HostnameBody {
    pub hostname: String,
}

pub async fn set_os_hostname(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<HostnameBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    let vm = load(&state, &auth, id).await?;
    let hostname = body.hostname.trim().to_ascii_lowercase();
    astyrz_core::validation::hostname(&hostname).map_err(|e| ApiError::validation(vec![e]))?;

    let pve = provider(&state, &vm).await?;
    let outcome = guest_ops::set_hostname(&pve, &node_name(&vm)?, vm.vmid as u32, &hostname)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::CONFLICT,
                "GUEST_AGENT_FAILED",
                "The guest agent could not confirm the hostname change.",
            )
        })?;
    vm_store::set_hostname(state.db.pool(), vm.id, &hostname).await?;
    audit(
        &state,
        &auth,
        "vm.hostname_set",
        &vm,
        json!({ "hostname": hostname }),
    )
    .await;
    Ok(Json(
        json!({ "ok": true, "hostname": hostname, "detail": outcome.detail }),
    ))
}

// ---------------------------------------------------------------- DNS

pub async fn dns_get(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkRead)?;
    let vm = load(&state, &auth, id).await?;
    let stored = store::dns_get(state.db.pool(), vm.id).await?;
    Ok(Json(json!({ "dns": stored })))
}

#[derive(Debug, Deserialize)]
pub struct DnsBody {
    pub nameservers: Vec<String>,
    pub search_domain: Option<String>,
}

pub async fn dns_set(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<DnsBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkWrite)?;
    let vm = load(&state, &auth, id).await?;

    if body.nameservers.is_empty() || body.nameservers.len() > 4 {
        return Err(ApiError::validation_one(
            "nameservers",
            "Give between 1 and 4 nameservers",
        ));
    }
    for ns in &body.nameservers {
        if ns.parse::<IpAddr>().is_err() {
            return Err(ApiError::validation_one(
                "nameservers",
                format!("{ns} is not an IP address; use IPs, not hostnames"),
            ));
        }
    }
    let search = body
        .search_domain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(d) = search {
        astyrz_core::validation::hostname(d).map_err(|e| ApiError::validation(vec![e]))?;
    }

    store::dns_set(state.db.pool(), vm.id, &body.nameservers, search).await?;

    let pve = provider(&state, &vm).await?;
    match guest_ops::set_dns(
        &pve,
        &node_name(&vm)?,
        vm.vmid as u32,
        &body.nameservers,
        search,
    )
    .await
    {
        Ok(o) => {
            store::dns_mark_applied(state.db.pool(), vm.id, None).await?;
            audit(
                &state,
                &auth,
                "vm.dns_set",
                &vm,
                json!({ "nameservers": body.nameservers }),
            )
            .await;
            Ok(Json(
                json!({ "ok": true, "applied": true, "detail": o.detail }),
            ))
        }
        Err(_) => {
            // Saved but not applied: the response says exactly that.
            let message = "The guest agent did not confirm the DNS change.";
            store::dns_mark_applied(state.db.pool(), vm.id, Some(message)).await?;
            Ok(Json(
                json!({ "ok": true, "applied": false, "error": message }),
            ))
        }
    }
}

// ---------------------------------------------------------------- SSH keys

pub async fn ssh_keys(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::SshKeyManage)?;
    let _vm = load(&state, &auth, id).await?;
    let keys = user_store::list_ssh_keys(state.db.pool(), auth.id()).await?;
    Ok(Json(json!({ "keys": keys })))
}

pub async fn apply_ssh_keys(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    auth.require(Permission::SshKeyManage)?;
    let vm = load(&state, &auth, id).await?;
    let keys = user_store::list_ssh_keys(state.db.pool(), auth.id()).await?;
    if keys.is_empty() {
        return Err(ApiError::validation_one(
            "keys",
            "Add a public key to your account first",
        ));
    }
    let material: Vec<String> = keys.iter().map(|k| k.public_key.clone()).collect();
    let pve = provider(&state, &vm).await?;
    let outcome = guest_ops::apply_ssh_keys(&pve, &node_name(&vm)?, vm.vmid as u32, &material)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::CONFLICT,
                "GUEST_AGENT_FAILED",
                "The guest agent could not confirm the SSH-key change.",
            )
        })?;
    audit(
        &state,
        &auth,
        "vm.ssh_keys_applied",
        &vm,
        json!({ "count": material.len() }),
    )
    .await;
    Ok(Json(
        json!({ "ok": true, "applied": material.len(), "detail": outcome.detail }),
    ))
}

// ---------------------------------------------------------------- firewall

pub async fn firewall(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkRead)?;
    let vm = load(&state, &auth, id).await?;
    let stored = store::firewall_list(state.db.pool(), vm.id).await?;
    let pve = provider(&state, &vm).await?;
    let node = node_name(&vm)?;
    let options = pve.firewall_options(&node, vm.vmid as u32).await;
    Ok(Json(json!({
        "rules": stored,
        "options": options.as_ref().ok().cloned(),
        "options_error": options.err().map(|e| e.public_message()),
    })))
}

#[derive(Debug, Deserialize)]
pub struct RuleBody {
    pub direction: String,
    pub action: String,
    pub proto: String,
    pub source: Option<String>,
    pub dest: Option<String>,
    pub dport: Option<String>,
    pub comment: Option<String>,
}

pub async fn add_rule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<RuleBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::VmNetworkWrite)?;
    let vm = load(&state, &auth, id).await?;

    let direction = body.direction.to_ascii_lowercase();
    if !["in", "out"].contains(&direction.as_str()) {
        return Err(ApiError::validation_one("direction", "Use in or out"));
    }
    let action = body.action.to_ascii_uppercase();
    if !["ACCEPT", "DROP", "REJECT"].contains(&action.as_str()) {
        return Err(ApiError::validation_one(
            "action",
            "Use ACCEPT, DROP or REJECT",
        ));
    }
    let proto = body.proto.to_ascii_lowercase();
    if !["tcp", "udp", "icmp", "icmpv6", "any"].contains(&proto.as_str()) {
        return Err(ApiError::validation_one(
            "proto",
            "Use tcp, udp, icmp, icmpv6 or any",
        ));
    }
    for (field, val) in [("source", &body.source), ("dest", &body.dest)] {
        if let Some(v) = val.as_deref().filter(|s| !s.is_empty()) {
            let ok = v.parse::<IpAddr>().is_ok()
                || v.split_once('/')
                    .map(|(a, p)| a.parse::<IpAddr>().is_ok() && p.parse::<u8>().is_ok())
                    .unwrap_or(false);
            if !ok {
                return Err(ApiError::validation_one(
                    field,
                    "Use an IP or CIDR such as 203.0.113.0/24",
                ));
            }
        }
    }
    if let Some(v) = body.dport.as_deref().filter(|s| !s.is_empty()) {
        let ok = v
            .split(':')
            .all(|p| p.parse::<u16>().map(|n| n > 0).unwrap_or(false));
        if !ok {
            return Err(ApiError::validation_one(
                "dport",
                "Use a port or range such as 22 or 8000:8100",
            ));
        }
    }

    let pve = provider(&state, &vm).await?;
    let node = node_name(&vm)?;
    let mut form: Vec<(&str, String)> = vec![
        ("type", direction.clone()),
        ("action", action.clone()),
        ("proto", proto.clone()),
    ];
    if let Some(v) = body.source.as_deref().filter(|s| !s.is_empty()) {
        form.push(("source", v.to_string()));
    }
    if let Some(v) = body.dest.as_deref().filter(|s| !s.is_empty()) {
        form.push(("dest", v.to_string()));
    }
    if let Some(v) = body.dport.as_deref().filter(|s| !s.is_empty()) {
        form.push(("dport", v.to_string()));
    }
    if let Some(v) = body.comment.as_deref().filter(|s| !s.is_empty()) {
        form.push(("comment", v.to_string()));
    }

    let created = pve
        .add_firewall_rule(&node, vm.vmid as u32, &form)
        .await
        .map_err(ApiError::from)?;
    let pos = created.get("pos").and_then(Value::as_i64).map(|p| p as i32);

    let rule = store::firewall_add(
        state.db.pool(),
        store::NewFirewallRule {
            vm_id: vm.id,
            direction: &direction,
            action: &action,
            proto: &proto,
            source: body.source.as_deref().filter(|s| !s.is_empty()),
            dest: body.dest.as_deref().filter(|s| !s.is_empty()),
            dport: body.dport.as_deref().filter(|s| !s.is_empty()),
            sport: None,
            comment: body.comment.as_deref().filter(|s| !s.is_empty()),
            created_by: Some(auth.id()),
            pve_pos: pos,
        },
    )
    .await?;
    audit(
        &state,
        &auth,
        "vm.firewall_rule_added",
        &vm,
        json!({ "rule": rule.id }),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "rule": rule }))))
}

pub async fn delete_rule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, rid)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkWrite)?;
    let vm = load(&state, &auth, id).await?;
    let pos = store::firewall_delete(state.db.pool(), vm.id, rid)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let mut pve_error = None;
    if let Some(p) = pos {
        let pve = provider(&state, &vm).await?;
        if let Err(e) = pve
            .delete_firewall_rule(&node_name(&vm)?, vm.vmid as u32, p as i64)
            .await
        {
            pve_error = Some(e.public_message().to_string());
        }
    }
    audit(
        &state,
        &auth,
        "vm.firewall_rule_deleted",
        &vm,
        json!({ "rule": rid }),
    )
    .await;
    Ok(Json(json!({ "ok": true, "pve_error": pve_error })))
}

#[derive(Debug, Deserialize)]
pub struct FirewallOptionsBody {
    pub enable: bool,
    pub policy_in: Option<String>,
    pub policy_out: Option<String>,
}

pub async fn set_firewall_options(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<FirewallOptionsBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkWrite)?;
    let vm = load(&state, &auth, id).await?;
    let mut form: Vec<(&str, String)> =
        vec![("enable", if body.enable { "1".into() } else { "0".into() })];
    for (key, val) in [
        ("policy_in", &body.policy_in),
        ("policy_out", &body.policy_out),
    ] {
        if let Some(v) = val.as_deref().filter(|s| !s.is_empty()) {
            let up = v.to_ascii_uppercase();
            if !["ACCEPT", "DROP", "REJECT"].contains(&up.as_str()) {
                return Err(ApiError::validation_one(key, "Use ACCEPT, DROP or REJECT"));
            }
            form.push((key, up));
        }
    }
    let pve = provider(&state, &vm).await?;
    pve.set_firewall_options(&node_name(&vm)?, vm.vmid as u32, &form)
        .await
        .map_err(ApiError::from)?;
    audit(
        &state,
        &auth,
        "vm.firewall_options_set",
        &vm,
        json!({ "enable": body.enable }),
    )
    .await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- ISO

pub async fn isos(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmRead)?;
    let vm = load(&state, &auth, id).await?;
    let node = node_name(&vm)?;
    let allowed = store::isos_for_node(state.db.pool(), &node).await?;
    let pve = provider(&state, &vm).await?;
    let config = pve
        .guest_config_json(&node, vm.vmid as u32)
        .await
        .unwrap_or(Value::Null);
    let mounted = ["ide2", "sata2", "ide0"]
        .iter()
        .find_map(|k| config.get(*k).and_then(Value::as_str))
        .filter(|v| v.contains("iso"))
        .map(str::to_string);
    Ok(Json(json!({ "allowed": allowed, "mounted": mounted })))
}

#[derive(Debug, Deserialize)]
pub struct MountBody {
    pub volid: String,
}

pub async fn mount_iso(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<MountBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    let vm = load(&state, &auth, id).await?;
    if !store::iso_is_allowed(state.db.pool(), &node_name(&vm)?, &body.volid).await? {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "ISO_NOT_ALLOWED",
            "That image is not on the approved list.",
        ));
    }
    let pve = provider(&state, &vm).await?;
    let node = node_name(&vm)?;
    pve.set_guest_config(
        &node,
        vm.vmid as u32,
        &[("ide2", format!("{},media=cdrom", body.volid))],
    )
    .await
    .map_err(ApiError::from)?;
    audit(
        &state,
        &auth,
        "vm.iso_mounted",
        &vm,
        json!({ "volid": body.volid }),
    )
    .await;
    Ok(Json(json!({ "ok": true, "mounted": body.volid })))
}

pub async fn unmount_iso(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    let vm = load(&state, &auth, id).await?;
    let pve = provider(&state, &vm).await?;
    pve.unset_guest_config(&node_name(&vm)?, vm.vmid as u32, "ide2")
        .await
        .map_err(ApiError::from)?;
    audit(&state, &auth, "vm.iso_unmounted", &vm, json!({})).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- rescue

pub async fn rescue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmRead)?;
    let vm = load(&state, &auth, id).await?;
    let rescue = store::rescue_get(state.db.pool(), vm.id).await?;
    let node = node_name(&vm)?;
    Ok(Json(json!({
        "rescue": rescue,
        "allowed": store::isos_for_node(state.db.pool(), &node).await?,
    })))
}

#[derive(Debug, Deserialize)]
pub struct RescueBody {
    pub iso_volid: Option<String>,
}

pub async fn rescue_enable(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<RescueBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    let vm = load(&state, &auth, id).await?;
    let node = node_name(&vm)?;
    let allowed = store::isos_for_node(state.db.pool(), &node).await?;
    let iso = body
        .iso_volid
        .or_else(|| allowed.first().map(|i| i.volid.clone()))
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::PRECONDITION_FAILED,
                "NO_RESCUE_IMAGE",
                "No rescue image is approved for this node yet.",
            )
        })?;
    if !store::iso_is_allowed(state.db.pool(), &node, &iso).await? {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "ISO_NOT_ALLOWED",
            "That image is not approved.",
        ));
    }
    let pve = provider(&state, &vm).await?;
    pve.set_guest_config(
        &node,
        vm.vmid as u32,
        &[
            ("ide2", format!("{iso},media=cdrom")),
            ("boot", "order=ide2".to_string()),
        ],
    )
    .await
    .map_err(ApiError::from)?;
    store::rescue_set(state.db.pool(), vm.id, true, Some(&iso), None).await?;
    audit(
        &state,
        &auth,
        "vm.rescue_enabled",
        &vm,
        json!({ "iso": iso }),
    )
    .await;
    Ok(Json(
        json!({ "ok": true, "iso": iso, "boot_order": "ide2" }),
    ))
}

pub async fn rescue_disable(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    let vm = load(&state, &auth, id).await?;
    let pve = provider(&state, &vm).await?;
    pve.set_guest_config(
        &node_name(&vm)?,
        vm.vmid as u32,
        &[("boot", "order=scsi0".to_string())],
    )
    .await
    .map_err(ApiError::from)?;
    store::rescue_set(state.db.pool(), vm.id, false, None, None).await?;
    audit(&state, &auth, "vm.rescue_disabled", &vm, json!({})).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- schedules

pub async fn schedules(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmRead)?;
    let vm = load(&state, &auth, id).await?;
    let (power, backup) = crate::automation::schedule_flags();
    Ok(Json(
        json!({ "schedules": store::schedules_list(state.db.pool(), vm.id).await?,
            "execution":{"power":power,"backup":backup} }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ScheduleBody {
    pub kind: String,
    pub time_of_day: String,
    pub weekday: Option<i16>,
    pub timezone: Option<String>,
}

pub async fn create_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ScheduleBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::VmPower)?;
    let vm = load(&state, &auth, id).await?;
    let kind = body.kind.to_ascii_lowercase();
    if !["reboot", "shutdown", "start", "backup"].contains(&kind.as_str()) {
        return Err(ApiError::validation_one(
            "kind",
            "Use reboot, shutdown, start or backup",
        ));
    }
    if kind == "backup" {
        auth.require(Permission::VmBackup)?;
    }
    if body.weekday.is_some_and(|day| !(0..=6).contains(&day)) {
        return Err(ApiError::validation_one(
            "weekday",
            "Choose a weekday between 0 and 6.",
        ));
    }
    let t = body.time_of_day.trim();
    let ok = t
        .split_once(':')
        .map(|(h, m)| {
            h.parse::<u8>().map(|h| h < 24).unwrap_or(false)
                && m.parse::<u8>().map(|m| m < 60).unwrap_or(false)
        })
        .unwrap_or(false);
    if !ok
        || t.len() != 5
        || t.as_bytes()[2] != b':'
        || !t.bytes().all(|c| c.is_ascii_digit() || c == b':')
    {
        return Err(ApiError::validation_one(
            "time_of_day",
            "Use HH:MM in 24-hour time",
        ));
    }
    let existing = store::schedules_list(state.db.pool(), vm.id).await?;
    if existing.len() >= 8 {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "TOO_MANY_SCHEDULES",
            "This server already has the maximum of 8 schedules.",
        ));
    }
    let tz = body.timezone.as_deref().unwrap_or("UTC");
    if tz.len() > 100
        || !sqlx::query_scalar::<_, bool>(
            "select exists(select from pg_timezone_names where name=$1)",
        )
        .bind(tz)
        .fetch_one(state.db.pool())
        .await?
    {
        return Err(ApiError::validation_one(
            "timezone",
            "Use a valid time zone, such as Europe/Paris.",
        ));
    }
    let sched = store::schedule_create(
        state.db.pool(),
        &vm,
        &kind,
        t,
        body.weekday,
        tz,
        Some(auth.id()),
    )
    .await?;
    audit(
        &state,
        &auth,
        "vm.schedule_created",
        &vm,
        json!({ "kind": kind, "at": t }),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "schedule": sched }))))
}

#[derive(Debug, Deserialize)]
pub struct ToggleBody {
    pub enabled: bool,
}

pub async fn toggle_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, sid)): Path<(Uuid, Uuid)>,
    Json(body): Json<ToggleBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    let vm = load(&state, &auth, id).await?;
    check_schedule_scope(&state, &auth, &vm, sid).await?;
    if !store::schedule_toggle(state.db.pool(), &vm, sid, body.enabled, auth.id()).await? {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, sid)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmPower)?;
    let vm = load(&state, &auth, id).await?;
    check_schedule_scope(&state, &auth, &vm, sid).await?;
    if !store::schedule_delete(state.db.pool(), &vm, sid).await? {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
}

async fn check_schedule_scope(
    state: &AppState,
    auth: &AuthUser,
    vm: &Vm,
    id: Uuid,
) -> ApiResult<()> {
    if !auth.principal.can(Permission::VmBackup)
        && sqlx::query_scalar::<_, bool>(
            "select exists(select from vm_schedules where id=$1 and vm_id=$2 and kind='backup')",
        )
        .bind(id)
        .bind(vm.id)
        .fetch_one(state.db.pool())
        .await?
    {
        auth.require(Permission::VmBackup)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- cancellation request

#[derive(Debug, Deserialize)]
pub struct CancelBody {
    pub reason: Option<String>,
}

pub async fn request_cancellation(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<CancelBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::AccountWrite)?;
    let vm = load(&state, &auth, id).await?;
    if vm.customer_id != Some(auth.id()) {
        auth.require(Permission::CustomerAdmin)?;
    }
    if body.reason.as_ref().is_some_and(|r| r.len() > 4000) {
        return Err(ApiError::validation_one(
            "reason",
            "Keep the reason under 4,000 bytes.",
        ));
    }
    let customer_id = vm.customer_id.ok_or_else(|| {
        ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "UNASSIGNED",
            "This server is not attached to a customer account.",
        )
    })?;
    let req = astyrz_store::billing::create_request(
        state.db.pool(),
        customer_id,
        vm.id,
        "cancel",
        json!({ "reason": body.reason }),
    )
    .await?;
    audit(&state, &auth, "vm.cancellation_requested", &vm, json!({})).await;
    Ok((StatusCode::CREATED, Json(json!({ "request": req }))))
}

// ---------------------------------------------------------------- IP allowlist

#[derive(Debug, Deserialize)]
pub struct AllowBody {
    pub cidr: String,
    pub note: Option<String>,
}

fn valid_cidr(v: &str) -> bool {
    let (address, prefix) = v.split_once('/').map_or((v, None), |(a, p)| (a, Some(p)));
    let Ok(ip) = address.parse::<IpAddr>() else {
        return false;
    };
    prefix.is_none_or(|p| {
        p.bytes().all(|c| c.is_ascii_digit())
            && p.parse::<u8>()
                .is_ok_and(|n| n <= if ip.is_ipv4() { 32 } else { 128 })
    })
}

pub async fn list_allowlist(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkRead)?;
    let vm = load(&state, &auth, id).await?;
    let entries = astyrz_store::allowlist::list(state.db.pool(), vm.id).await?;
    Ok(Json(json!({ "entries": entries })))
}

/// A customer may change only the guest. Serialize updates with transfers and
/// other operations, and report an unconfirmed guest update on either path.
async fn change_allowlist(
    state: &AppState,
    auth: &AuthUser,
    vm: &Vm,
    remove: Option<Uuid>,
    add: Option<&AllowBody>,
) -> ApiResult<Value> {
    use astyrz_store::{allowlist, operations};
    let pve = provider(state, vm).await?;
    let node = node_name(vm)?;
    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "vm.allowlist",
            vm_id: Some(vm.id),
            customer_id: vm.customer_id,
            node_id: Some(vm.node_id),
            actor_id: Some(auth.id()),
            idempotency_key: None,
            payload: json!({}),
            timeout_secs: 300,
        },
    )
    .await?;
    let result: ApiResult<Value> = async {
        let response = if let Some(body) = add {
            let entry = allowlist::add(
                state.db.pool(),
                vm.id,
                body.cidr.trim(),
                body.note.as_deref(),
                Some(auth.id()),
            )
            .await?;
            audit(
                state,
                auth,
                "vm.allowlist_add",
                vm,
                json!({ "entry_id": entry.id }),
            )
            .await;
            json!({ "entry": entry })
        } else {
            let entry = remove.ok_or_else(ApiError::not_found)?;
            if !allowlist::remove(state.db.pool(), vm.id, entry).await? {
                return Err(ApiError::not_found());
            }
            audit(
                state,
                auth,
                "vm.allowlist_remove",
                vm,
                json!({ "entry_id": entry }),
            )
            .await;
            json!({ "ok": true })
        };
        let nets: Vec<_> = allowlist::list(state.db.pool(), vm.id)
            .await?
            .into_iter()
            .map(|e| e.cidr)
            .collect();
        if !nets.iter().all(|n| valid_cidr(n))
            || guest_ops::sync_allowlist(&pve, &node, vm.vmid as u32, &nets)
                .await
                .is_err()
        {
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "GUEST_SYNC_FAILED",
                "Saved the list, but the guest did not confirm the change. Check the guest before relying on it.",
            ));
        }
        Ok(response)
    }
    .await;
    match &result {
        Ok(_) => operations::succeed(state.db.pool(), op.id, None).await?,
        Err(e) => {
            operations::fail(state.db.pool(), op.id, e.code, &e.message, false).await?;
        }
    }
    result
}

pub async fn add_allowlist(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<AllowBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::VmNetworkWrite)?;
    let vm = load(&state, &auth, id).await?;
    let cidr = body.cidr.trim().to_string();
    if !valid_cidr(&cidr) {
        return Err(ApiError::validation_one(
            "cidr",
            "Use an IP or CIDR such as 203.0.113.7",
        ));
    }

    if body
        .note
        .as_ref()
        .is_some_and(|v| v.len() > 256 || v.chars().any(char::is_control))
    {
        return Err(ApiError::validation_one(
            "note",
            "Use a short, single-line label.",
        ));
    }
    let value = change_allowlist(&state, &auth, &vm, None, Some(&body)).await?;
    Ok((StatusCode::CREATED, Json(value)))
}

pub async fn remove_allowlist(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, entry_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkWrite)?;
    let vm = load(&state, &auth, id).await?;
    Ok(Json(
        change_allowlist(&state, &auth, &vm, Some(entry_id), None).await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct SetCredentialBody {
    /// Omit to have the panel generate a strong one.
    pub password: Option<String>,
}

/// Sets (or generates) the root password, pushes it into the guest through the agent and stores
/// it sealed, so the revealed value is always the one that actually works.
pub async fn set_credential(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<SetCredentialBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::VmPower)?;
    auth.require(Permission::VmCredentials)?;
    let vm = load(&state, &auth, id).await?;
    let password = match body.password.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => {
            astyrz_core::validation::password(p).map_err(|e| ApiError::validation(vec![e]))?;
            p.to_string()
        }
        None => astyrz_auth::token::generate_password(20),
    };

    change_password(&state, &auth, &vm, &password).await?;

    let _ = astyrz_store::platform::audit(
        state.db.pool(),
        astyrz_store::platform::AuditEntry {
            actor_id: Some(auth.id()),
            actor_role: Some(auth.principal.role.as_str()),
            action: "vm.password_reset",
            target_type: Some("vm"),
            target_id: Some(vm.id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "username": "root" }),
        },
    )
    .await;

    Ok((
        StatusCode::OK,
        Json(json!({ "ok": true, "username": "root", "password": password })),
    ))
}

async fn change_password(
    state: &AppState,
    auth: &AuthUser,
    vm: &Vm,
    password: &str,
) -> ApiResult<guest_ops::GuestOutcome> {
    use astyrz_store::operations;
    let pve = provider(state, vm).await?;
    let node = node_name(vm)?;
    let sealed = state
        .secrets
        .seal(password.as_bytes())
        .map_err(|e| ApiError::internal("credential seal", e))?;
    let (op, _) = operations::enqueue(
        state.db.pool(),
        operations::NewOperation {
            kind: "vm.credential",
            vm_id: Some(vm.id),
            node_id: Some(vm.node_id),
            customer_id: vm.customer_id,
            actor_id: Some(auth.id()),
            idempotency_key: None,
            payload: json!({}),
            timeout_secs: 300,
        },
    )
    .await?;
    let outcome = match guest_ops::change_root_password(&pve, &node, vm.vmid as u32, password).await
    {
        Ok(outcome) => outcome,
        Err(_) => {
            let message = "The guest agent could not confirm the password change.";
            operations::fail(state.db.pool(), op.id, "GUEST_AGENT_FAILED", message, false).await?;
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "GUEST_AGENT_FAILED",
                message,
            ));
        }
    };
    store::finish_credential(state.db.pool(), vm, op.id, &sealed).await?;
    Ok(outcome)
}
