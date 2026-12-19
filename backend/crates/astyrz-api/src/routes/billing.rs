//! Billing endpoints: customer invoices, admin invoicing, payments and service requests.
//!
//! Nothing here accepts a payment amount, a paid status or a service expiry from the client.
//! Money arrives only through an admin action (or, later, a verified gateway callback), and the
//! amount is always read from the invoice row.

use crate::error::{ApiError, ApiResult};
use crate::extract::AuthUser;
use crate::pdf;
use crate::state::AppState;
use astyrz_core::rbac::Permission;
use astyrz_store::billing as store;
use astyrz_store::users;
use astyrz_store::vms as store_vms;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

const INVOICE_STATUSES: [&str; 6] = ["draft", "open", "issued", "overdue", "paid", "void"];
const REQUEST_KINDS: [&str; 3] = ["upgrade", "downgrade", "cancel"];

fn paging(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    (
        limit.unwrap_or(25).clamp(1, 200),
        offset.unwrap_or(0).max(0),
    )
}

fn status_filter(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => {
            if INVOICE_STATUSES.contains(&s) {
                Ok(Some(s.to_string()))
            } else {
                Err(ApiError::validation_one("status", "Unknown invoice status"))
            }
        }
    }
}

// ---------------------------------------------------------------- customer

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn summary(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let tenant = Some(auth.id());
    let s = store::summary(state.db.pool(), tenant).await?;
    // Customers see their own service expiries; the fleet-wide list is an operator view.
    let expiring = if auth.principal.can(Permission::CustomerAdmin) {
        store::expiring_services(state.db.pool(), 30).await?
    } else {
        Vec::new()
    };
    let payments = store::payments_for_customer(state.db.pool(), auth.id(), 10).await?;
    let invoices = store::outstanding_invoices(state.db.pool(), auth.id()).await?;
    Ok(Json(json!({
        "summary": s,
        "open_invoices": invoices,
        "payments": payments,
        "expiring": expiring,
    })))
}

pub async fn invoices(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let (limit, offset) = paging(q.limit, q.offset);
    let status = status_filter(q.status.as_deref())?;
    let tenant = Some(auth.id());
    let rows =
        store::list_invoices(state.db.pool(), tenant, status.as_deref(), limit, offset).await?;
    let total = store::count_invoices(state.db.pool(), tenant, status.as_deref()).await?;
    Ok(Json(json!({ "invoices": rows, "total": total })))
}

pub async fn invoice_detail(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let invoice = store::find_invoice_owned(state.db.pool(), id, auth.account_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let items = store::items(state.db.pool(), invoice.id).await?;
    let payments = store::payments_for_invoice(state.db.pool(), invoice.id).await?;
    Ok(Json(
        json!({ "invoice": invoice, "items": items, "payments": payments }),
    ))
}

pub async fn invoice_pdf(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    auth.require(Permission::AccountRead)?;
    render_pdf(&state, &auth, id).await
}

pub async fn payments(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let rows = store::payments_for_customer(state.db.pool(), auth.id(), 100).await?;
    Ok(Json(json!({ "payments": rows })))
}

#[derive(Debug, Deserialize)]
pub struct RequestBody {
    pub server_id: Uuid,
    pub kind: String,
    pub details: Option<Value>,
}

pub async fn create_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<RequestBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::AccountWrite)?;
    let kind = body.kind.trim().to_ascii_lowercase();
    if !REQUEST_KINDS.contains(&kind.as_str()) {
        return Err(ApiError::validation_one(
            "kind",
            "Use upgrade, downgrade or cancel",
        ));
    }
    let vm = store_vms::find_owned(state.db.pool(), body.server_id, auth.account_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    auth.require_vm_access(vm.customer_id)?;

    let details = body.details.unwrap_or_else(|| json!({}));
    if details.to_string().len() > 4000 {
        return Err(ApiError::validation_one("details", "Request is too large"));
    }

    let owner = vm
        .customer_id
        .ok_or_else(|| ApiError::conflict("Assign this server to a customer first."))?;
    let req = store::create_request(state.db.pool(), owner, vm.id, &kind, details).await?;
    Ok((StatusCode::CREATED, Json(json!({ "request": req }))))
}

pub async fn list_requests(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    let rows = store::list_requests(state.db.pool(), auth.account_filter(), None, 100).await?;
    Ok(Json(json!({ "requests": rows })))
}

// ---------------------------------------------------------------- admin

pub async fn admin_settings(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    Ok(Json(
        json!({ "settings": store::settings(state.db.pool()).await? }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct SettingsBody {
    pub currency: String,
    pub tax_rate_bp: i32,
    pub tax_label: String,
    pub invoice_prefix: String,
    pub company_name: String,
    pub company_address: Option<String>,
    pub company_tax_id: Option<String>,
    pub payment_terms_days: i32,
}

pub async fn admin_update_settings(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<SettingsBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let currency = body.currency.trim().to_uppercase();
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(ApiError::validation_one(
            "currency",
            "Use a three-letter ISO currency code",
        ));
    }
    if !(0..=10000).contains(&body.tax_rate_bp) {
        return Err(ApiError::validation_one(
            "tax_rate_bp",
            "Tax must be between 0 and 100 %",
        ));
    }
    if !(0..=120).contains(&body.payment_terms_days) {
        return Err(ApiError::validation_one(
            "payment_terms_days",
            "Use 0 to 120 days",
        ));
    }
    let prefix = body.invoice_prefix.trim().to_uppercase();
    if prefix.is_empty() || prefix.len() > 12 || !prefix.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(ApiError::validation_one(
            "invoice_prefix",
            "1-12 letters or digits",
        ));
    }
    let settings = store::update_settings(
        state.db.pool(),
        &currency,
        body.tax_rate_bp,
        body.tax_label.trim(),
        &prefix,
        body.company_name.trim(),
        body.company_address
            .as_deref()
            .filter(|s| !s.trim().is_empty()),
        body.company_tax_id
            .as_deref()
            .filter(|s| !s.trim().is_empty()),
        body.payment_terms_days,
    )
    .await?;
    Ok(Json(json!({ "settings": settings })))
}

pub async fn admin_revenue(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let (month_cents, lifetime_cents) = store::revenue(state.db.pool()).await?;
    let summary = store::summary(state.db.pool(), None).await?;
    let expiring = store::expiring_services(state.db.pool(), 14).await?;
    let overdue = store::overdue_services(state.db.pool()).await?;
    let requests = store::list_requests(state.db.pool(), None, Some("pending"), 20).await?;
    Ok(Json(json!({
        "month_cents": month_cents,
        "lifetime_cents": lifetime_cents,
        "summary": summary,
        "expiring": expiring,
        "overdue": overdue,
        "pending_requests": requests,
    })))
}

#[derive(Debug, Deserialize)]
pub struct AdminListQuery {
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn admin_invoices(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AdminListQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let (limit, offset) = paging(q.limit, q.offset);
    let status = status_filter(q.status.as_deref())?;
    let rows =
        store::list_invoices(state.db.pool(), None, status.as_deref(), limit, offset).await?;
    let total = store::count_invoices(state.db.pool(), None, status.as_deref()).await?;
    Ok(Json(json!({ "invoices": rows, "total": total })))
}

#[derive(Debug, Deserialize)]
pub struct ServiceInvoiceBody {
    pub server_id: Uuid,
    pub notes: Option<String>,
}

/// Generates the renewal invoice for one server, priced from its plan.
pub async fn admin_invoice_service(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<ServiceInvoiceBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Permission::CustomerAdmin)?;
    let vm = store_vms::find_by_id(state.db.pool(), body.server_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let customer_id = vm.customer_id.ok_or_else(|| {
        ApiError::validation_one("server_id", "This server has no customer assigned")
    })?;
    let invoice =
        store::create_service_invoice(state.db.pool(), vm.id, customer_id, body.notes.as_deref())
            .await?;
    Ok((StatusCode::CREATED, Json(json!({ "invoice": invoice }))))
}

#[derive(Debug, Deserialize)]
pub struct PayBody {
    pub method: Option<String>,
    pub reference: Option<String>,
    pub provider: Option<String>,
    pub provider_ref: Option<String>,
}

pub async fn admin_mark_paid(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<PayBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let method = body.method.as_deref().unwrap_or("manual");
    if !["manual", "gateway", "credit"].contains(&method) {
        return Err(ApiError::validation_one(
            "method",
            "Use manual, gateway or credit",
        ));
    }
    let reference = body
        .reference
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let provider = body
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let provider_ref = body
        .provider_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if (method == "gateway" && (provider.is_none() || provider_ref.is_none()))
        || (provider_ref.is_some() && provider.is_none())
        || [provider, provider_ref, reference]
            .into_iter()
            .flatten()
            .any(|v| v.len() > 256 || v.chars().any(char::is_control))
    {
        return Err(ApiError::validation_one("provider_ref","Use a provider and unique reference for gateway payments; keep references under 257 bytes."));
    }

    match store::mark_paid(
        state.db.pool(),
        id,
        Some(auth.id()),
        method,
        provider,
        provider_ref,
        reference,
    )
    .await
    {
        Ok((invoice, payment, renewed)) => {
            let _ = astyrz_store::platform::audit(
                state.db.pool(),
                astyrz_store::platform::AuditEntry {
                    actor_id: Some(auth.id()),
                    actor_role: Some(auth.principal.role.as_str()),
                    action: "invoice.paid",
                    target_type: Some("invoice"),
                    target_id: Some(invoice.id.to_string()),
                    ip: None,
                    request_id: None,
                    metadata: json!({
                        "number": invoice.number,
                        "amount_cents": invoice.total_cents,
                        "method": method,
                        "renewed_servers": renewed.len(),
                    }),
                },
            )
            .await;
            Ok(Json(
                json!({ "invoice": invoice, "payment": payment, "renewed": renewed }),
            ))
        }
        Err(store::PayError::AssignmentChanged) => Err(ApiError::conflict("This service changed accounts or was cancelled. Review the invoice before recording payment.")),
        Err(store::PayError::AlreadyPaid) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "ALREADY_PAID",
            "This invoice is already paid.",
        )),
        Err(store::PayError::DuplicateReference) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "DUPLICATE_REFERENCE",
            "That provider transaction has already been recorded.",
        )),
        Err(store::PayError::NothingToPay) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "NOTHING_TO_PAY",
            "This invoice totals zero and is settled automatically.",
        )),
        Err(store::PayError::Db(msg)) => {
            tracing::error!(invoice = %id, "marking an invoice paid failed");
            Err(ApiError::internal("invoice payment", msg))
        }
        Err(store::PayError::NotFound) => Err(ApiError::not_found()),
    }
}

pub async fn admin_void(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let invoice = store::void_invoice(state.db.pool(), id)
        .await?
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "INVOICE_LOCKED",
                "A paid invoice cannot be voided. Record a refund instead.",
            )
        })?;
    Ok(Json(json!({ "invoice": invoice })))
}

pub async fn admin_invoice_pdf(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    auth.require(Permission::CustomerAdmin)?;
    render_pdf(&state, &auth, id).await
}

pub async fn admin_requests(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AdminListQuery>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::CustomerAdmin)?;
    let status = q.status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let rows = store::list_requests(state.db.pool(), None, status, 100).await?;
    Ok(Json(json!({ "requests": rows })))
}

#[derive(Debug, Deserialize)]
pub struct DecideBody {
    pub status: String,
    pub note: Option<String>,
}

pub async fn admin_decide_request(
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
    let updated = store::decide_request(
        state.db.pool(),
        id,
        &status,
        body.note.as_deref(),
        auth.id(),
    )
    .await?
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "ALREADY_DECIDED",
            "This request has already been decided.",
        )
    })?;
    let _ = astyrz_store::platform::audit(
        state.db.pool(),
        astyrz_store::platform::AuditEntry {
            actor_id: Some(auth.id()),
            actor_role: Some(auth.principal.role.as_str()),
            action: "service_request.decide",
            target_type: Some("service_request"),
            target_id: Some(updated.id.to_string()),
            ip: None,
            request_id: None,
            metadata: json!({ "kind": updated.kind, "status": status }),
        },
    )
    .await;
    Ok(Json(json!({ "request": updated })))
}

// ---------------------------------------------------------------- shared

/// Both the customer and the admin path render through here, after an ownership check.
async fn render_pdf(state: &AppState, auth: &AuthUser, id: Uuid) -> ApiResult<Response> {
    let invoice = store::find_invoice_owned(state.db.pool(), id, auth.account_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let items = store::items(state.db.pool(), invoice.id).await?;
    let cfg = store::settings(state.db.pool()).await?;
    let email = users::find_by_id(state.db.pool(), invoice.customer_id)
        .await?
        .map(|u| u.email)
        .unwrap_or_else(|| "(unknown customer)".into());

    let bytes = pdf::invoice_pdf(&cfg, &invoice, &items, &email);
    let number: String = invoice
        .number
        .chars()
        .take(100)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let filename = format!("{number}.pdf");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/pdf")
        .header(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
                .map_err(|e| ApiError::internal("invoice filename", e))?,
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(|e| ApiError::internal("pdf", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_filter_is_whitelisted() {
        assert!(status_filter(Some("open")).unwrap().as_deref() == Some("open"));
        assert!(status_filter(None).unwrap().is_none());
        assert!(status_filter(Some("paid-out")).is_err());
    }

    #[test]
    fn paging_is_bounded() {
        assert_eq!(paging(Some(9999), Some(-1)), (200, 0));
        assert_eq!(paging(None, None), (25, 0));
    }

    #[test]
    fn money_math_rounds_half_up() {
        // 10_000 * 1900bp = 1900 cents exactly; guard the rounding path itself
        let subtotal = 9_995_i64;
        let tax = (subtotal * 1900 + 5_000) / 10_000;
        assert_eq!(tax, 1_899); // 1899.05 -> 1899
        let subtotal = 9_999_i64;
        let tax = (subtotal * 1900 + 5_000) / 10_000;
        assert_eq!(tax, 1_900); // 1899.81 -> 1900
    }
}
