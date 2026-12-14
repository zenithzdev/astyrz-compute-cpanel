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

fn addrs(pool: Option<&str>) -> Vec<String> {
    pool.map(str::to_string).into_iter().collect()
}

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

    let open = store::list_requests(state.db.pool(), Some(auth.id()), Some("pending")).await?;
    if open.iter().any(|r| r.server_id == vm.id) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "REQUEST_EXISTS",
            "An address request for this server is already waiting for review.",
        ));
    }

    let req = store::create_request(state.db.pool(), auth.id(), vm.id, count, reason).await?;
    Ok((StatusCode::CREATED, Json(json!({ "request": req }))))
}

pub async fn my_requests(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::VmNetworkRead)?;
    let rows = store::list_requests(state.db.pool(), auth.tenant_filter(), None).await?;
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

    let id = store::create_pool(
        state.db.pool(),
        name,
        &parsed,
        body.gateway.as_deref(),
        &addrs(None)
            .into_iter()
            .chain(body.dns.clone().unwrap_or_default())
            .collect::<Vec<_>>(),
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

    match store::allocate_for_vm(
        state.db.pool(),
        vm.id,
        customer_id,
        body.pool_id,
        body.family,
        Some(auth.id()),
        body.note.as_deref(),
    )
    .await
    {
        Ok(addr) => {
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
        Err(store::AllocError::Exhausted) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "POOL_EXHAUSTED",
            "No free address is available in that range.",
        )),
        Err(store::AllocError::Store(e)) => {
            tracing::error!(error = %e, "ip allocation failed");
            Err(ApiError::internal("ip allocation", e))
        }
    }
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

    let pending = store::list_requests(state.db.pool(), None, Some("pending")).await?;
    let req = pending.iter().find(|r| r.id == id).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "ALREADY_DECIDED",
            "This request is not pending.",
        )
    })?;

    let mut allocated = Vec::new();
    if status == "approved" {
        for _ in 0..req.count {
            match store::allocate_for_vm(
                state.db.pool(),
                req.server_id,
                req.customer_id,
                body.pool_id,
                None,
                Some(auth.id()),
                Some("granted from customer request"),
            )
            .await
            {
                Ok(a) => allocated.push(a),
                Err(store::AllocError::Exhausted) => {
                    return Err(ApiError::new(
                        StatusCode::CONFLICT,
                        "POOL_EXHAUSTED",
                        "Not enough free addresses to grant this request.",
                    ))
                }
                Err(store::AllocError::Store(e)) => {
                    return Err(ApiError::internal("ip allocation", e))
                }
            }
        }
    }

    let updated = store::decide_request(
        state.db.pool(),
        id,
        &status,
        body.note.as_deref(),
        auth.id(),
    )
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok(Json(json!({ "request": updated, "allocated": allocated })))
}
