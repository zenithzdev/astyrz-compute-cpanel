//! Staff-facing automation endpoints: queue inspection, cancellation, retry, schedules, and the
//! customer notification inbox.

use crate::error::{ApiError, ApiResult};
use crate::extract::AuthUser;
use crate::state::AppState;
use astyrz_core::rbac::Permission;
use astyrz_store::jobs as store;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub status: Option<String>,
    pub kind: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn list_jobs(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AuditRead)?;
    let status = q.status.as_deref().filter(|s| !s.trim().is_empty());
    let kind = q.kind.as_deref().filter(|s| !s.trim().is_empty());
    let rows = store::list(
        state.db.pool(),
        status,
        kind,
        q.limit.unwrap_or(50).clamp(1, 200),
        q.offset.unwrap_or(0).max(0),
    )
    .await?;
    Ok(Json(json!({
        "jobs": rows,
        "summary": store::summary(state.db.pool()).await?,
        "schedules": store::schedules(state.db.pool()).await?,
    })))
}

pub async fn job_detail(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AuditRead)?;
    let job = store::find(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(
        json!({ "job": job, "runs": store::runs(state.db.pool(), id).await? }),
    ))
}

pub async fn cancel_job(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::NodeWrite)?;
    if !store::cancel(state.db.pool(), id).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "JOB_FINISHED",
            "That job has already finished or was cancelled.",
        ));
    }
    Ok(Json(json!({ "ok": true })))
}

/// Requeues a failed job as a fresh attempt budget.
pub async fn retry_job(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::NodeWrite)?;
    let job = store::find(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if job.status == "succeeded" {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "JOB_SUCCEEDED",
            "That job already succeeded.",
        ));
    }
    let new_id = store::enqueue(
        state.db.pool(),
        store::NewJob {
            kind: &job.kind,
            payload: job.payload.clone(),
            idempotency_key: None,
            run_at: None,
            max_attempts: Some(job.max_attempts),
            priority: Some(50),
            created_by: Some(auth.id()),
        },
    )
    .await?;
    Ok(Json(json!({ "job_id": new_id })))
}

#[derive(Debug, Deserialize)]
pub struct ScheduleBody {
    pub enabled: bool,
}

pub async fn set_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ScheduleBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::NodeWrite)?;
    if !store::set_schedule_enabled(state.db.pool(), id, body.enabled).await? {
        return Err(ApiError::not_found());
    }
    Ok(Json(
        json!({ "schedules": store::schedules(state.db.pool()).await? }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct PowerBody {
    pub server_id: Uuid,
    pub action: String,
    pub run_at: DateTime<Utc>,
}

/// Queues a one-off power action. The worker performs it at `run_at`.
pub async fn schedule_power(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<PowerBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::NodeWrite)?;
    let action = body.action.trim().to_ascii_lowercase();
    if !["start", "shutdown", "reboot"].contains(&action.as_str()) {
        return Err(ApiError::validation_one(
            "action",
            "Use start, shutdown or reboot",
        ));
    }
    let vm = astyrz_store::vms::find_by_id(state.db.pool(), body.server_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if body.run_at < Utc::now() - chrono::Duration::seconds(60) {
        return Err(ApiError::validation_one(
            "run_at",
            "Pick a time in the future",
        ));
    }
    let id = store::enqueue(
        state.db.pool(),
        store::NewJob {
            kind: "vm.scheduled_power",
            payload: json!({ "vm_id": vm.id, "action": action }),
            idempotency_key: Some(format!(
                "power:{}:{}:{}",
                vm.id,
                action,
                body.run_at.timestamp()
            )),
            run_at: Some(body.run_at),
            max_attempts: Some(3),
            priority: Some(50),
            created_by: Some(auth.id()),
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(json!({ "job_id": id }))))
}

// ---------------------------------------------------------------- notifications (customer)

pub async fn notifications(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    Ok(Json(json!({
        "notifications": store::notifications_for(state.db.pool(), auth.id(), 30).await?
    })))
}

pub async fn mark_read(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let ok = store::mark_read(state.db.pool(), auth.id(), id).await?;
    Ok(Json(json!({ "ok": ok })))
}
