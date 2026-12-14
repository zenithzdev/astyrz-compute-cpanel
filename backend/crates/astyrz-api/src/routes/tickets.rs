//! Support tickets: customer thread endpoints and the staff queue.
//!
//! Rules enforced here, not in the UI:
//!   * a customer can only read and reply to their own ticket (unknown and foreign ids are both
//!     404, so a ticket id cannot be probed),
//!   * a ticket can only be attached to a VM the caller owns,
//!   * customers cannot set ticket status — only staff can — so a customer cannot fake a
//!     "closed" state or reopen escalations on their own.

use crate::error::{ApiError, ApiResult};
use crate::extract::AuthUser;
use crate::state::AppState;
use astyrz_core::rbac::Permission;
use astyrz_store::tickets as store;
use astyrz_store::vms as store_vms;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

const DEPARTMENTS: [&str; 4] = ["technical", "billing", "network", "abuse"];
const PRIORITIES: [&str; 4] = ["low", "normal", "high", "urgent"];
const STAFF_STATUSES: [&str; 4] = ["open", "answered", "customer_reply", "closed"];

fn check_subject(raw: &str) -> Result<String, ApiError> {
    let s = raw.trim();
    let n = s.chars().count();
    if n < 4 {
        return Err(ApiError::validation_one(
            "subject",
            "Use at least 4 characters",
        ));
    }
    if n > 160 {
        return Err(ApiError::validation_one(
            "subject",
            "Keep the subject under 160 characters",
        ));
    }
    Ok(s.to_string())
}

fn check_body(raw: &str) -> Result<String, ApiError> {
    let s = raw.trim();
    let n = s.chars().count();
    if n < 2 {
        return Err(ApiError::validation_one("body", "Write at least a word"));
    }
    if n > 8000 {
        return Err(ApiError::validation_one(
            "body",
            "Keep a message under 8000 characters",
        ));
    }
    Ok(s.to_string())
}

fn one_of(
    field: &'static str,
    raw: Option<&str>,
    allowed: &[&str],
    default: &'static str,
) -> Result<String, ApiError> {
    match raw {
        None => Ok(default.to_string()),
        Some(v) => {
            let v = v.trim().to_ascii_lowercase();
            if allowed.contains(&v.as_str()) {
                Ok(v)
            } else {
                Err(ApiError::validation_one(field, "That value is not allowed"))
            }
        }
    }
}

fn clamp_paging(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    (
        limit.unwrap_or(25).clamp(1, 100),
        offset.unwrap_or(0).max(0),
    )
}

/// Audit writes must never turn a successful customer action into a 500, so they are
/// best-effort here exactly as they are in the VM handlers.
async fn note(state: &AppState, auth: &AuthUser, action: &str, id: Uuid, meta: Value) {
    let _ = astyrz_store::platform::audit(
        state.db.pool(),
        astyrz_store::platform::AuditEntry {
            actor_id: Some(auth.id()),
            actor_role: Some(auth.principal.role.as_str()),
            action,
            target_type: Some("ticket"),
            target_id: Some(id.to_string()),
            ip: None,
            request_id: None,
            metadata: meta,
        },
    )
    .await;
}

// ---------------------------------------------------------------- customer

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn list(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let (limit, offset) = clamp_paging(q.limit, q.offset);
    let status = q.status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(s) = status {
        if !STAFF_STATUSES.contains(&s) {
            return Err(ApiError::validation_one("status", "Unknown status"));
        }
    }
    let tenant = Some(auth.id());
    let rows = store::list(state.db.pool(), tenant, status, limit, offset).await?;
    let total = store::count(state.db.pool(), tenant, status).await?;
    Ok(Json(
        json!({ "tickets": rows, "total": total, "limit": limit, "offset": offset }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct CreateBody {
    pub subject: String,
    pub body: String,
    pub department: Option<String>,
    pub priority: Option<String>,
    pub server_id: Option<Uuid>,
}

pub async fn create(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<CreateBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::AccountRead)?;
    let subject = check_subject(&body.subject)?;
    let text = check_body(&body.body)?;
    let department = one_of(
        "department",
        body.department.as_deref(),
        &DEPARTMENTS,
        "technical",
    )?;
    let priority = one_of("priority", body.priority.as_deref(), &PRIORITIES, "normal")?;

    // A ticket may point at a server the caller is looking at, but only one they own.
    if let Some(vm_id) = body.server_id {
        let vm = store_vms::find_owned(state.db.pool(), vm_id, auth.tenant_filter())
            .await?
            .ok_or_else(ApiError::not_found)?;
        auth.require_vm_access(vm.customer_id)?;
    }

    let ticket = store::create(
        state.db.pool(),
        auth.id(),
        body.server_id,
        &subject,
        &department,
        &priority,
        &text,
    )
    .await?;
    note(
        &state,
        &auth,
        "ticket.create",
        ticket.id,
        json!({ "subject": subject, "department": department }),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "ticket": ticket }))))
}

pub async fn detail(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let ticket = store::find_owned(state.db.pool(), id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let messages = store::messages(state.db.pool(), ticket.id).await?;
    Ok(Json(json!({ "ticket": ticket, "messages": messages })))
}

#[derive(Debug, Deserialize)]
pub struct ReplyBody {
    pub body: String,
}

pub async fn reply(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ReplyBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let ticket = store::find_owned(state.db.pool(), id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    if ticket.status == "closed" {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "TICKET_CLOSED",
            "This ticket is closed. Open a new one if the problem is back.",
        ));
    }
    let text = check_body(&body.body)?;
    let msg = store::add_message(state.db.pool(), ticket.id, auth.id(), "customer", &text).await?;
    Ok(Json(json!({ "message": msg })))
}

pub async fn close(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let ticket = store::find_owned(state.db.pool(), id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let updated = store::set_status(state.db.pool(), ticket.id, "closed").await?;
    Ok(Json(json!({ "ticket": updated })))
}

// ---------------------------------------------------------------- staff

#[derive(Debug, Deserialize)]
pub struct AdminListQuery {
    pub status: Option<String>,
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn admin_list(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AdminListQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let (limit, offset) = clamp_paging(q.limit, q.offset);
    let status = q.status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(s) = status {
        if !STAFF_STATUSES.contains(&s) {
            return Err(ApiError::validation_one("status", "Unknown status"));
        }
    }
    let mut rows = store::list(state.db.pool(), None, status, limit, offset).await?;

    // Free-text search runs over the page rather than the whole table: the queue is small and
    // this keeps one parameterised query instead of string-built SQL.
    if let Some(term) = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let t = term.to_ascii_lowercase();
        rows.retain(|r| {
            r.subject.to_ascii_lowercase().contains(&t)
                || r.customer_email.to_ascii_lowercase().contains(&t)
                || r.server_name
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(&t))
                || r.id.to_string() == t
        });
    }
    let total = store::count(state.db.pool(), None, status).await?;
    Ok(Json(
        json!({ "tickets": rows, "total": total, "open": store::open_count(state.db.pool(), None).await? }),
    ))
}

pub async fn admin_detail(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let ticket = store::find(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let messages = store::messages(state.db.pool(), ticket.id).await?;
    Ok(Json(json!({ "ticket": ticket, "messages": messages })))
}

pub async fn admin_reply(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ReplyBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let ticket = store::find(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let text = check_body(&body.body)?;
    let msg = store::add_message(state.db.pool(), ticket.id, auth.id(), "staff", &text).await?;
    note(&state, &auth, "ticket.reply", ticket.id, json!({})).await;
    Ok(Json(json!({ "message": msg })))
}

#[derive(Debug, Deserialize)]
pub struct StatusBody {
    pub status: String,
}

pub async fn admin_status(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<StatusBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let status = one_of("status", Some(&body.status), &STAFF_STATUSES, "open")?;
    let updated = store::set_status(state.db.pool(), id, &status)
        .await?
        .ok_or_else(ApiError::not_found)?;
    note(
        &state,
        &auth,
        "ticket.status",
        id,
        json!({ "status": status }),
    )
    .await;
    Ok(Json(json!({ "ticket": updated })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_bounds() {
        assert!(check_subject("hi").is_err());
        assert!(check_subject("  VM will not boot  ").is_ok());
        assert!(check_subject(&"x".repeat(161)).is_err());
    }

    #[test]
    fn body_bounds() {
        assert!(check_body("").is_err());
        assert!(check_body("ok").is_ok());
        assert!(check_body(&"x".repeat(8001)).is_err());
    }

    #[test]
    fn enums_are_whitelisted() {
        assert!(
            one_of("department", Some("BILLING"), &DEPARTMENTS, "technical").unwrap() == "billing"
        );
        assert!(one_of("department", Some("hacking"), &DEPARTMENTS, "technical").is_err());
        assert!(one_of("priority", None, &PRIORITIES, "normal").is_ok());
        assert!(one_of("status", Some("deleted"), &STAFF_STATUSES, "open").is_err());
    }

    #[test]
    fn paging_is_bounded() {
        assert_eq!(clamp_paging(Some(1000), Some(-5)), (100, 0));
        assert_eq!(clamp_paging(None, None), (25, 0));
    }
}
