//! IPAM endpoints: pools and addresses for staff, requests and own addresses for customers.

use crate::error::{ApiError, ApiResult};
use crate::extract::AuthUser;
use crate::state::AppState;
use astyrz_core::rbac::Permission;
use astyrz_store::ipam as store;
use astyrz_store::vms as store_vms;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

const ADDRESS_STATUSES: [&str; 4] = ["free", "assigned", "reserved", "blocked"];

// ---------------------------------------------------------------- customer

pub async fn my_addresses(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkRead)?;
    let rows = store::list_for_customer(state.db.pool(), auth.id()).await?;
    Ok(Json(json!({ "addresses": rows })))
}

#[derive(Debug, Deserialize)]
pub struct RequestBody {
    pub server_id: Uuid,
    pub count: Option<i32>,
    pub reason: Option<String>,
}

pub async fn create_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<RequestBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::IpRequestWrite)?;
    let vm = store_vms::find_owned(state.db.pool(), body.server_id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    auth.require_vm_access(vm.customer_id)?;

    let count = body.count.unwrap_or(1);
    if !(1..=16).contains(&count) {
        return Err(ApiError::validation_one(
            "count",
            "Request between 1 and 16 addresses",
        ));
    }
    let reason = body
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(r) = reason {
        if r.chars().count() > 500 {
            return Err(ApiError::validation_one(
                "reason",
                "Keep the reason under 500 characters",
            ));
        }
    }

    let owner = vm
        .customer_id
        .ok_or_else(|| ApiError::conflict("Assign this server to a customer first."))?;
    if owner != auth.id() {
        auth.require(Permission::CustomerAdmin)?;
    }
    let req = store::create_request(state.db.pool(), owner, vm.id, count, reason).await?;
    Ok((StatusCode::CREATED, Json(json!({ "request": req }))))
}

pub async fn my_requests(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkRead)?;
    let rows = store::list_requests(state.db.pool(), auth.account_filter(), None).await?;
    Ok(Json(json!({ "requests": rows })))
}

// ---------------------------------------------------------------- staff: pools

pub async fn list_pools(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::NodeRead)?;
    Ok(Json(json!({
        "pools": store::list_pools(state.db.pool()).await?,
        "summary": store::summary(state.db.pool()).await?,
    })))
}

#[derive(Debug, Deserialize)]
pub struct PoolBody {
    pub name: String,
    pub cidr: String,
    pub gateway: Option<String>,
    pub dns: Option<Vec<String>>,
    pub vlan: Option<i32>,
    pub is_public: Option<bool>,
    pub notes: Option<String>,
}

pub async fn create_pool(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<PoolBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::NodeWrite)?;
    let name = body.name.trim();
    if name.len() < 2 || name.len() > 64 {
        return Err(ApiError::validation_one("name", "Use 2 to 64 characters"));
    }
    let parsed = store::parse_cidr(&body.cidr).map_err(|e| ApiError::validation_one("cidr", e))?;

    // Gateway must sit inside the network it serves.
    if let Some(gw) = body.gateway.as_deref().filter(|s| !s.trim().is_empty()) {
        let gw_ip: std::net::IpAddr = gw
            .trim()
            .parse()
            .map_err(|_| ApiError::validation_one("gateway", "Not a valid IP address"))?;
        let inside = match (gw_ip, parsed.network) {
            (std::net::IpAddr::V4(a), std::net::IpAddr::V4(n)) => {
                let mask = if parsed.prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - parsed.prefix)
                };
                u32::from(a) & mask == u32::from(n) & mask
            }
            (std::net::IpAddr::V6(a), std::net::IpAddr::V6(n)) => {
                let mask = if parsed.prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - parsed.prefix)
                };
                u128::from(a) & mask == u128::from(n) & mask
            }
            _ => false,
        };
        if !inside {
            return Err(ApiError::validation_one(
                "gateway",
                "The gateway is outside that network",
            ));
        }
    }

    let dns = body.dns.as_deref().unwrap_or_default();
    if dns.len() > 8
        || dns
            .iter()
            .any(|addr| addr.parse::<std::net::IpAddr>().is_err())
    {
        return Err(ApiError::validation_one(
            "dns",
            "Use up to eight valid IP addresses.",
        ));
    }
    if body.vlan.is_some_and(|v| !(0..=4094).contains(&v)) {
        return Err(ApiError::validation_one(
            "vlan",
            "Use a VLAN from 0 to 4094.",
        ));
    }
    let id = store::create_pool(
        state.db.pool(),
        name,
        &parsed,
        body.gateway
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        dns,
        body.vlan,
        body.is_public.unwrap_or(true),
        body.notes.as_deref(),
    )
    .await?;
    let pool = store::pool(state.db.pool(), id).await?;
    Ok((StatusCode::CREATED, Json(json!({ "pool": pool }))))
}

pub async fn pool_detail(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Query(q): Query<AddressQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::NodeRead)?;
    let pool = store::pool(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let status = q.status.as_deref().filter(|s| ADDRESS_STATUSES.contains(s));
    if q.status.is_some() && status.is_none() {
        return Err(ApiError::validation_one("status", "Unknown address status"));
    }
    let rows = store::list_addresses(
        state.db.pool(),
        id,
        status,
        q.limit.unwrap_or(100).clamp(1, 500),
        q.offset.unwrap_or(0).max(0),
    )
    .await?;
    Ok(Json(json!({ "pool": pool, "addresses": rows })))
}

#[derive(Debug, Deserialize)]
pub struct AddressQuery {
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

// ---------------------------------------------------------------- staff: addresses

#[derive(Debug, Deserialize)]
pub struct AllocateBody {
    pub server_id: Uuid,
    pub pool_id: Option<Uuid>,
    pub family: Option<i16>,
    pub note: Option<String>,
}

pub async fn allocate(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<AllocateBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::CustomerAdmin)?;
    let vm = store_vms::find_by_id(state.db.pool(), body.server_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let customer_id = vm.customer_id.ok_or_else(|| {
        ApiError::validation_one("server_id", "Assign the server to a customer first")
    })?;

    if body.family.is_some_and(|f| !matches!(f, 4 | 6)) {
        return Err(ApiError::validation_one("family", "Choose IPv4 or IPv6."));
    }
    let addr = store::allocate_for_vm(
        state.db.pool(),
        vm.id,
        customer_id,
        body.pool_id,
        body.family,
        Some(auth.id()),
        body.note.as_deref(),
    )
    .await?;
    let _ = astyrz_store::platform::audit(
        state.db.pool(),
        astyrz_store::platform::AuditEntry {
            actor_id: Some(auth.id()),
            actor_role: Some(auth.principal.role.as_str()),
            action: "ip.allocate",
            target_type: Some("vm"),
            target_id: Some(vm.id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "address": addr.address, "pool_id": addr.pool_id }),
        },
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "address": addr }))))
}

pub async fn release(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let addr = store::release(state.db.pool(), id, Some(auth.id()))
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(json!({ "address": addr })))
}

#[derive(Debug, Deserialize)]
pub struct StatusBody {
    pub status: String,
    pub note: Option<String>,
}

pub async fn set_status(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<StatusBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let status = body.status.trim().to_ascii_lowercase();
    if !["free", "reserved", "blocked"].contains(&status.as_str()) {
        return Err(ApiError::validation_one(
            "status",
            "Use free, reserved or blocked",
        ));
    }
    let updated = store::set_status(
        state.db.pool(),
        id,
        &status,
        body.note.as_deref(),
        Some(auth.id()),
    )
    .await?
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "ADDRESS_ASSIGNED",
            "Release an assigned address before reserving or blocking it.",
        )
    })?;
    Ok(Json(json!({ "address": updated })))
}

#[derive(Debug, Deserialize)]
pub struct RdnsBody {
    pub rdns: Option<String>,
}

pub async fn set_rdns(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<RdnsBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let value = body
        .rdns
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(v) = value {
        let ok = v.len() <= 253
            && v.contains('.')
            && v.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        if !ok {
            return Err(ApiError::validation_one(
                "rdns",
                "Use a hostname such as host.example.com",
            ));
        }
    }
    let addr = store::set_rdns(state.db.pool(), id, value)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(json!({ "address": addr })))
}

pub async fn address_history(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::NodeRead)?;
    Ok(Json(
        json!({ "history": store::history_for(state.db.pool(), id).await? }),
    ))
}

// ---------------------------------------------------------------- staff: requests

pub async fn list_requests(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AddressQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let status = q.status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let rows = store::list_requests(state.db.pool(), None, status).await?;
    Ok(Json(json!({ "requests": rows })))
}

#[derive(Debug, Deserialize)]
pub struct DecideBody {
    pub status: String,
    pub note: Option<String>,
    /// Which pool to draw from when approving; required for IPv4 requests.
    pub pool_id: Option<Uuid>,
}

pub async fn decide_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<DecideBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let status = body.status.trim().to_ascii_lowercase();
    if !["approved", "rejected"].contains(&status.as_str()) {
        return Err(ApiError::validation_one(
            "status",
            "Use approved or rejected",
        ));
    }

    let (updated, allocated) = store::decide_request(
        state.db.pool(),
        id,
        &status,
        body.note.as_deref(),
        auth.id(),
        body.pool_id,
    )
    .await?
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "ALREADY_DECIDED",
            "This request is no longer pending for this account.",
        )
    })?;
    Ok(Json(json!({ "request": updated, "allocated": allocated })))
}
