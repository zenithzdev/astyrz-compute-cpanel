//! Router assembly.
//!
//! Layering, outermost first:
//!   TraceLayer -> security headers -> request id -> body limit -> CSRF guard -> routes
//!
//! Every `/api/v1/admin/*` route sits behind `AdminUser`, so an admin-only handler cannot be
//! reached by a customer even if it forgets its own permission check.

pub mod admin;
pub mod auth;
pub mod billing;
pub mod console;
pub mod discord;
pub mod ipam;
pub mod jobs;
pub mod monitor;
pub mod tickets;
pub mod vms;
pub mod vps_settings;

use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::middleware as mw;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::json;
use tower_http::trace::TraceLayer;

use crate::error::ApiError;
use crate::state::AppState;

async fn health() -> impl IntoResponse {
    Json(json!({ "status": "ok" }))
}

async fn not_found() -> ApiError {
    ApiError::not_found()
}

pub fn build(state: AppState) -> Router {
    let api = Router::new()
        // ---------------- public
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/version", get(version))
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/password/reset-request", post(auth::reset_request))
        .route("/auth/password/reset", post(auth::reset_confirm))
        .route("/auth/email/verify", post(auth::verify_email))
        // ---------------- session / account
        .route("/me", get(auth::me).patch(auth::update_profile))
        .route("/me/password", post(auth::change_password))
        .route("/me/sessions", get(auth::list_sessions))
        .route("/me/sessions/{id}", delete(auth::revoke_session))
        .route("/me/logins", get(auth::login_history))
        .route("/me/notifications", get(auth::notifications))
        .route("/me/2fa/setup", post(auth::totp_setup))
        .route("/me/2fa/enable", post(auth::totp_enable))
        .route("/me/2fa/disable", post(auth::totp_disable))
        .route(
            "/me/email/verify-request",
            post(auth::request_email_verification),
        )
        .route(
            "/me/tokens",
            get(auth::list_tokens).post(auth::create_token),
        )
        .route("/me/tokens/{id}", delete(auth::revoke_token))
        .route(
            "/me/ssh-keys",
            get(auth::list_ssh_keys).post(auth::add_ssh_key),
        )
        .route("/me/ssh-keys/{id}", delete(auth::delete_ssh_key))
        .route("/me/usage", get(vms::usage))
        .route("/me/plan", get(vms::plan))
        // ---------------- customer VMs
        .route("/vms", get(vms::list))
        .route("/vms/{id}", get(vms::detail))
        .route("/vms/{id}/config", get(vms::config))
        .route("/vms/{id}/status", get(vms::status))
        .route("/vms/{id}/power", post(vms::power))
        .route("/vms/{id}/operations", get(vms::operations))
        .route("/vms/{id}/resources", put(vms::resize))
        .route("/vms/{id}/hostname", put(vms::set_hostname))
        .route(
            "/vms/{id}/snapshots",
            get(vms::list_snapshots).post(vms::create_snapshot),
        )
        .route("/vms/{id}/snapshots/{name}", delete(vms::delete_snapshot))
        .route(
            "/vms/{id}/snapshots/{name}/rollback",
            post(vms::rollback_snapshot),
        )
        .route(
            "/vms/{id}/backups",
            get(vms::list_backups).post(vms::create_backup),
        )
        .route("/vms/{id}/backups/{bid}", delete(vms::delete_backup))
        .route("/vms/{id}/backups/{bid}/restore", post(vms::restore_backup))
        .route("/vms/{id}/network", get(vms::network))
        .route(
            "/vms/{id}/network/{ip_id}/primary",
            post(vms::set_primary_ip),
        )
        .route(
            "/vms/{id}/network/{ip_id}",
            put(vms::set_rdns).delete(vms::release_ip),
        )
        .route("/vms/{id}/metrics", get(monitor::vm_metrics))
        .route("/vms/{id}/console", post(console::mint_ticket))
        .route("/vms/{id}/console/ws", get(console::websocket))
        .route("/vms/{id}/reinstall", post(vms::reinstall))
        .route("/vms/{id}/clone", post(vms::clone_vm))
        .route(
            "/vms/{id}/credentials",
            get(vps_settings::credentials).put(vps_settings::set_credential),
        )
        .route(
            "/vms/{id}/credentials/reveal",
            post(vps_settings::reveal_credential),
        )
        .route(
            "/vms/{id}/credentials/rotate",
            post(vps_settings::rotate_credential),
        )
        .route(
            "/vms/{id}/os-hostname",
            get(vps_settings::os_hostname).put(vps_settings::set_os_hostname),
        )
        .route(
            "/vms/{id}/dns",
            get(vps_settings::dns_get).put(vps_settings::dns_set),
        )
        .route("/vms/{id}/ssh-keys", get(vps_settings::ssh_keys))
        .route(
            "/vms/{id}/ssh-keys/apply",
            post(vps_settings::apply_ssh_keys),
        )
        .route("/vms/{id}/firewall", get(vps_settings::firewall))
        .route(
            "/vms/{id}/allowlist",
            get(vps_settings::list_allowlist).post(vps_settings::add_allowlist),
        )
        .route(
            "/vms/{id}/allowlist/{entry_id}",
            delete(vps_settings::remove_allowlist),
        )
        .route("/vms/{id}/firewall/rules", post(vps_settings::add_rule))
        .route(
            "/vms/{id}/firewall/rules/{rid}",
            delete(vps_settings::delete_rule),
        )
        .route(
            "/vms/{id}/firewall/options",
            put(vps_settings::set_firewall_options),
        )
        .route("/vms/{id}/isos", get(vps_settings::isos))
        .route("/vms/{id}/iso/mount", post(vps_settings::mount_iso))
        .route("/vms/{id}/iso/unmount", post(vps_settings::unmount_iso))
        .route("/vms/{id}/rescue", get(vps_settings::rescue))
        .route("/vms/{id}/rescue/enable", post(vps_settings::rescue_enable))
        .route(
            "/vms/{id}/rescue/disable",
            post(vps_settings::rescue_disable),
        )
        .route(
            "/vms/{id}/schedules",
            get(vps_settings::schedules).post(vps_settings::create_schedule),
        )
        .route(
            "/vms/{id}/schedules/{sid}",
            put(vps_settings::toggle_schedule).delete(vps_settings::delete_schedule),
        )
        .route(
            "/vms/{id}/cancel-request",
            post(vps_settings::request_cancellation),
        )
        .route("/operations", get(vms::list_operations))
        .route("/operations/{id}", get(vms::operation))
        // ---------------- dashboard / realtime
        .route("/dashboard", get(monitor::dashboard))
        .route("/announcements", get(monitor::announcements))
        .route("/templates", get(monitor::templates))
        // support tickets (customer side; ownership enforced inside each handler)
        .route("/tickets", get(tickets::list).post(tickets::create))
        .route("/tickets/{id}", get(tickets::detail))
        .route("/tickets/{id}/messages", post(tickets::reply))
        .route("/tickets/{id}/close", post(tickets::close))
        .route("/ws", get(monitor::ws_upgrade))
        // ---------------- admin
        .route("/admin/overview", get(admin::overview))
        .route(
            "/admin/nodes",
            get(admin::list_nodes).post(admin::create_node),
        )
        .route(
            "/admin/nodes/{id}",
            put(admin::update_node).delete(admin::delete_node),
        )
        .route("/admin/nodes/{id}/test", post(admin::test_node))
        .route("/admin/nodes/{id}/sync", post(admin::sync_node))
        .route(
            "/admin/nodes/{id}/repair-guests",
            post(admin::repair_guests),
        )
        .route("/admin/discovery", get(admin::discovery))
        .route("/admin/import", post(admin::import_vms))
        .route(
            "/admin/customers",
            get(admin::list_customers).post(admin::create_customer),
        )
        .route(
            "/admin/customers/{id}",
            get(admin::customer_detail).patch(admin::update_customer),
        )
        .route(
            "/admin/customers/{id}/status",
            post(admin::set_customer_status),
        )
        .route(
            "/admin/customers/{id}/password",
            post(admin::reset_customer_password),
        )
        .route("/admin/customers/{id}/plan", put(admin::set_customer_plan))
        .route("/admin/vms", get(admin::list_vms))
        .route("/admin/vms/{id}/assign", post(admin::assign_vm))
        .route("/admin/vms/{id}/migrate", post(admin::migrate_vm))
        .route(
            "/admin/plans",
            get(admin::list_plans).post(admin::upsert_plan),
        )
        .route("/admin/audit", get(admin::audit_log))
        .route("/notifications", get(jobs::notifications))
        .route("/notifications/{id}/read", post(jobs::mark_read))
        .route("/admin/jobs", get(jobs::list_jobs))
        .route("/admin/jobs/{id}", get(jobs::job_detail))
        .route("/admin/jobs/{id}/cancel", post(jobs::cancel_job))
        .route("/admin/jobs/{id}/retry", post(jobs::retry_job))
        .route("/admin/automation/schedules/{id}", put(jobs::set_schedule))
        .route("/admin/automation/power", post(jobs::schedule_power))
        .route("/network/addresses", get(ipam::my_addresses))
        .route(
            "/network/requests",
            get(ipam::my_requests).post(ipam::create_request),
        )
        .route(
            "/admin/ipam/pools",
            get(ipam::list_pools).post(ipam::create_pool),
        )
        .route("/admin/ipam/pools/{id}", get(ipam::pool_detail))
        .route("/admin/ipam/allocate", post(ipam::allocate))
        .route("/admin/ipam/addresses/{id}/release", post(ipam::release))
        .route("/admin/ipam/addresses/{id}/status", post(ipam::set_status))
        .route("/admin/ipam/addresses/{id}/rdns", post(ipam::set_rdns))
        .route(
            "/admin/ipam/addresses/{id}/history",
            get(ipam::address_history),
        )
        .route("/admin/ipam/requests", get(ipam::list_requests))
        .route(
            "/admin/ipam/requests/{id}/decide",
            post(ipam::decide_request),
        )
        .route("/billing/summary", get(billing::summary))
        .route("/billing/invoices", get(billing::invoices))
        .route("/billing/invoices/{id}", get(billing::invoice_detail))
        .route("/billing/invoices/{id}/pdf", get(billing::invoice_pdf))
        .route("/billing/payments", get(billing::payments))
        .route(
            "/billing/requests",
            get(billing::list_requests).post(billing::create_request),
        )
        .route(
            "/admin/billing/settings",
            get(billing::admin_settings).put(billing::admin_update_settings),
        )
        .route("/admin/billing/revenue", get(billing::admin_revenue))
        .route("/admin/invoices", get(billing::admin_invoices))
        .route(
            "/admin/invoices/service",
            post(billing::admin_invoice_service),
        )
        .route("/admin/invoices/{id}/pay", post(billing::admin_mark_paid))
        .route("/admin/invoices/{id}/void", post(billing::admin_void))
        .route("/admin/invoices/{id}/pdf", get(billing::admin_invoice_pdf))
        .route("/admin/service-requests", get(billing::admin_requests))
        .route(
            "/admin/service-requests/{id}/decide",
            post(billing::admin_decide_request),
        )
        .route("/admin/tickets", get(tickets::admin_list))
        .route("/admin/tickets/{id}", get(tickets::admin_detail))
        .route("/admin/tickets/{id}/messages", post(tickets::admin_reply))
        .route("/admin/tickets/{id}/status", post(tickets::admin_status))
        .route("/admin/announcements", post(admin::create_announcement))
        .route(
            "/admin/templates",
            get(admin::list_templates).post(admin::upsert_template),
        )
        .route(
            "/admin/templates/{slug}",
            delete(admin::deactivate_template),
        )
        .route(
            "/admin/announcements/{id}",
            delete(admin::delete_announcement),
        )
        .merge(discord::routes())
        .fallback(not_found);

    Router::new()
        .nest("/api/v1", api)
        .layer(mw::from_fn_with_state(
            state.clone(),
            crate::middleware::csrf_guard,
        ))
        .layer(mw::from_fn_with_state(
            state.clone(),
            crate::middleware::rate_limit,
        ))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(mw::from_fn(crate::middleware::request_context))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|_req: &axum::http::Request<_>| tracing::info_span!("http")),
        )
        .with_state(state)
}

async fn ready(axum::extract::State(state): axum::extract::State<AppState>) -> impl IntoResponse {
    match state.db.ping().await {
        Ok(()) => (
            StatusCode::OK,
            Json(
                json!({ "status": "ready", "database": "ok", "redis": state.limiter.has_redis() }),
            ),
        ),
        Err(e) => {
            tracing::error!(error = %e, "readiness probe failed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "status": "degraded", "database": "unavailable" })),
            )
        }
    }
}

async fn version(axum::extract::State(state): axum::extract::State<AppState>) -> impl IntoResponse {
    Json(json!({
        "version": state.version,
        "uptime_secs": state.started.elapsed().as_secs(),
        "api": "v1",
    }))
}
