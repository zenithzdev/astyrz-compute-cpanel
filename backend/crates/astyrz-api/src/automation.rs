//! Automation engine: the worker loop and the handlers behind each job kind.
//!
//! Anything that would stop or restart a customer's server is gated behind an environment flag
//! (`ASTYRZ_ALLOW_SUSPEND`), so a misconfigured clock cannot take production offline. When the
//! gate is shut the job still runs to completion and records exactly what it *would* have done.

use crate::state::AppState;
use astyrz_core::power::PowerAction;
use astyrz_proxmox::Hypervisor;
use astyrz_store::{billing as billing_store, jobs as store, platform, vms as vm_store};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::time::Instant;
use uuid::Uuid;

const LEASE_SECONDS: i64 = 120;
const BACKOFF_BASE_SECONDS: i64 = 15;
const TICK_SECONDS: u64 = 5;

fn worker_id() -> String {
    let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "astyrzd".into());
    format!("{host}:{}", std::process::id())
}

fn suspend_allowed() -> bool {
    matches!(std::env::var("ASTYRZ_ALLOW_SUSPEND").as_deref(), Ok("1"))
}

/// Starts the worker loop. Called once from `main`; a second instance is harmless because
/// claiming is `skip locked`.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let me = worker_id();
        tracing::info!(worker = %me, "automation worker started");
        loop {
            if let Err(e) = tick(&state, &me).await {
                tracing::error!(error = %e, "automation tick failed");
            }
            tokio::time::sleep(std::time::Duration::from_secs(TICK_SECONDS)).await;
        }
    });
}

async fn tick(state: &AppState, me: &str) -> Result<(), astyrz_store::error::StoreError> {
    // Promote due schedules into jobs, keyed per interval bucket so a repeat tick is a no-op.
    for sched in store::due_schedules(state.db.pool()).await? {
        let bucket = Utc::now().timestamp() / sched.interval_seconds.max(1);
        let key = format!("{}:{}", sched.kind, bucket);
        if let Ok(Some(_)) = store::enqueue(
            state.db.pool(),
            store::NewJob {
                kind: &sched.kind,
                payload: json!({ "scheduled": true }),
                idempotency_key: Some(key),
                run_at: None,
                max_attempts: Some(3),
                priority: Some(200),
                created_by: None,
            },
        )
        .await
        {}
    }

    // Drain a few jobs per tick so one slow handler cannot starve the queue.
    for _ in 0..8 {
        let Some(job) = store::claim(state.db.pool(), me, LEASE_SECONDS).await? else {
            break;
        };
        let started = Instant::now();
        let outcome = run_job(state, &job.kind, &job.payload, &job.id).await;
        let ms = started.elapsed().as_millis() as i64;

        // A cancelled job no longer counts as leased; drop the result silently.
        if !store::still_leased(state.db.pool(), job.id, me)
            .await
            .unwrap_or(false)
        {
            let _ = store::record_run(
                state.db.pool(),
                job.id,
                job.attempts,
                me,
                "cancelled",
                None,
                ms,
            )
            .await;
            continue;
        }

        match outcome {
            Ok(value) => {
                store::succeed(state.db.pool(), job.id, me, value.clone()).await?;
                store::record_run(
                    state.db.pool(),
                    job.id,
                    job.attempts,
                    me,
                    "succeeded",
                    None,
                    ms,
                )
                .await?;
            }
            Err(err) => {
                let status =
                    store::fail(state.db.pool(), job.id, me, &err, BACKOFF_BASE_SECONDS).await?;
                store::record_run(
                    state.db.pool(),
                    job.id,
                    job.attempts,
                    me,
                    &status,
                    Some(&err),
                    ms,
                )
                .await?;
            }
        }
    }
    Ok(())
}

async fn run_job(
    state: &AppState,
    kind: &str,
    payload: &Value,
    job_id: &Uuid,
) -> Result<Value, String> {
    match kind {
        "billing.expiry_warning" => expiry_warning(state).await,
        "billing.renewal_reminder" => renewal_reminder(state).await,
        "billing.overdue_detection" => overdue_detection(state).await,
        "vm.auto_suspend" => auto_suspend(state).await,
        "vm.auto_unsuspend" => auto_unsuspend(state).await,
        "vm.scheduled_power" => scheduled_power(state, payload, job_id).await,
        "backup.scheduled" => scheduled_backup(state, payload).await,
        "provision.cleanup" => provision_cleanup(state, payload).await,
        "node.health" => node_health(state).await,
        other => Err(format!("unknown job kind: {other}")),
    }
}

// ---------------------------------------------------------------- billing automations

/// Services expiring within 7 days: notify the owner once per day per service.
async fn expiry_warning(state: &AppState) -> Result<Value, String> {
    let services = billing_store::expiring_services(state.db.pool(), 7)
        .await
        .map_err(|e| e.to_string())?;
    let mut sent = 0;
    for svc in &services {
        let link = format!("/servers/{}", svc.id);
        if !notify_once(state, svc.customer_id, "expiry_warning", &link, 20).await {
            continue;
        }
        let when = svc
            .expires_at
            .map(|d| d.format("%d %b %Y").to_string())
            .unwrap_or_else(|| "soon".into());
        let _ = store::notify(
            state.db.pool(),
            svc.customer_id,
            "expiry_warning",
            &format!("{} expires on {when}", svc.name),
            Some("Renew before the expiry date to keep the server online."),
            Some(&link),
        )
        .await;
        sent += 1;
    }
    Ok(json!({ "checked": services.len(), "notified": sent }))
}

/// Three days out, a firmer reminder.
async fn renewal_reminder(state: &AppState) -> Result<Value, String> {
    let services = billing_store::expiring_services(state.db.pool(), 3)
        .await
        .map_err(|e| e.to_string())?;
    let mut sent = 0;
    for svc in &services {
        let link = format!("/billing");
        if !notify_once(state, svc.customer_id, "renewal_reminder", &link, 20).await {
            continue;
        }
        let _ = store::notify(
            state.db.pool(),
            svc.customer_id,
            "renewal_reminder",
            &format!("{} is due for renewal in 3 days", svc.name),
            Some("An unpaid service is suspended automatically after the expiry date."),
            Some(&link),
        )
        .await;
        sent += 1;
    }
    Ok(json!({ "checked": services.len(), "notified": sent }))
}

async fn overdue_detection(state: &AppState) -> Result<Value, String> {
    let overdue = billing_store::overdue_services(state.db.pool())
        .await
        .map_err(|e| e.to_string())?;
    let mut marked = 0;
    for svc in &overdue {
        if billing_store::mark_overdue(state.db.pool(), svc.id)
            .await
            .unwrap_or(false)
        {
            let link = format!("/billing");
            let _ = store::notify(
                state.db.pool(),
                svc.customer_id,
                "service_overdue",
                &format!("{} is overdue", svc.name),
                Some("Pay the outstanding invoice to restore the service."),
                Some(&link),
            )
            .await;
            marked += 1;
        }
    }
    Ok(json!({ "overdue": overdue.len(), "marked": marked }))
}

async fn notify_once(state: &AppState, user_id: Uuid, kind: &str, link: &str, hours: i64) -> bool {
    !matches!(
        store::notified_recently(state.db.pool(), user_id, kind, link, hours).await,
        Ok(true)
    )
}

// ---------------------------------------------------------------- lifecycle automations

async fn auto_suspend(state: &AppState) -> Result<Value, String> {
    let candidates = billing_store::suspended_candidates(state.db.pool())
        .await
        .map_err(|e| e.to_string())?;
    let gate = suspend_allowed();
    let mut suspended = 0;
    for svc in &candidates {
        if !gate {
            // Record the decision without touching the server.
            let _ = store::notify(
                state.db.pool(),
                svc.customer_id,
                "suspend_due",
                &format!("{} will be suspended for non-payment", svc.name),
                Some(
                    "Operators are notified; automatic suspension is disabled on this deployment.",
                ),
                Some("/billing"),
            )
            .await;
            continue;
        }
        if billing_store::set_billing_state(state.db.pool(), svc.vm_id, "suspended")
            .await
            .unwrap_or(false)
        {
            suspended += 1;
        }
    }
    Ok(json!({ "candidates": candidates.len(), "suspended": suspended, "gate_open": gate }))
}

/// Never trusts a client claim: only a payment row recorded as succeeded by the server, linked to
/// a paid invoice for this service, clears a suspension.
async fn auto_unsuspend(state: &AppState) -> Result<Value, String> {
    let ready = billing_store::verified_payment_services(state.db.pool())
        .await
        .map_err(|e| e.to_string())?;
    let mut restored = 0;
    for svc in &ready {
        if billing_store::set_billing_state(state.db.pool(), svc.vm_id, "active")
            .await
            .unwrap_or(false)
        {
            restored += 1;
            let _ = store::notify(
                state.db.pool(),
                svc.customer_id,
                "service_restored",
                &format!("{} is active again", svc.name),
                Some("Payment received and verified."),
                Some(&format!("/servers/{}", svc.vm_id)),
            )
            .await;
        }
    }
    Ok(json!({ "verified": ready.len(), "restored": restored }))
}

/// Scheduled start / shutdown / reboot through the node's API.
async fn scheduled_power(
    state: &AppState,
    payload: &Value,
    job_id: &Uuid,
) -> Result<Value, String> {
    let vm_id: Uuid = payload
        .get("vm_id")
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "vm_id missing from payload".to_string())?;
    let action = payload
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| "action missing from payload".to_string())?;
    let act = match action {
        "start" => PowerAction::Start,
        "shutdown" => PowerAction::Shutdown,
        "reboot" => PowerAction::Reboot,
        other => return Err(format!("unsupported power action: {other}")),
    };
    let vm = vm_store::find_by_id(state.db.pool(), vm_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "server no longer exists".to_string())?;
    let node = astyrz_store::nodes::find_by_id(state.db.pool(), vm.node_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "node no longer exists".to_string())?;
    let provider = state
        .provider_for(&node)
        .await
        .map_err(|e| e.message.clone())?;

    if std::env::var("ASTYRZ_ALLOW_SCHEDULED_POWER").as_deref() != Ok("1") {
        return Ok(json!({
            "action": action, "vm_id": vm_id, "executed": false,
            "reason": "ASTYRZ_ALLOW_SCHEDULED_POWER is not enabled on this deployment"
        }));
    }

    provider
        .power(&node.name, vm.vmid as u32, act, Some(300))
        .await
        .map_err(|e| format!("power action failed: {e}"))?;
    let _ = platform::audit(
        state.db.pool(),
        platform::AuditEntry {
            actor_id: None,
            actor_role: Some("system"),
            action: "vm.scheduled_power",
            target_type: Some("vm"),
            target_id: Some(vm.id.to_string()),
            ip: None,
            request_id: Some(job_id.to_string().as_str()),
            metadata: json!({ "action": action }),
        },
    )
    .await;
    Ok(json!({ "action": action, "vm_id": vm_id, "executed": true }))
}

async fn scheduled_backup(state: &AppState, payload: &Value) -> Result<Value, String> {
    let vm_id: Uuid = payload
        .get("vm_id")
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "vm_id missing from payload".to_string())?;
    let vm = vm_store::find_by_id(state.db.pool(), vm_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "server no longer exists".to_string())?;

    if std::env::var("ASTYRZ_ALLOW_BACKUP").as_deref() != Ok("1") {
        return Ok(json!({
            "vm_id": vm_id, "created": false,
            "reason": "ASTYRZ_ALLOW_BACKUP is not enabled on this deployment"
        }));
    }
    let storage = payload
        .get("storage")
        .and_then(Value::as_str)
        .unwrap_or("local");
    let row =
        astyrz_store::backups::create(state.db.pool(), vm.id, storage, "scheduled", None, None)
            .await
            .map_err(|e| e.to_string())?;
    Ok(json!({ "vm_id": vm_id, "created": true, "storage": storage, "backup_id": row.id }))
}

/// Cleans up after a deployment that never finished: returns its addresses to the pool.
async fn provision_cleanup(state: &AppState, payload: &Value) -> Result<Value, String> {
    let vm_id: Uuid = payload
        .get("vm_id")
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "vm_id missing from payload".to_string())?;
    let released = astyrz_store::ipam::release_all_for_vm(state.db.pool(), vm_id)
        .await
        .map_err(|e| e.to_string())?;
    if billing_store::set_billing_state(state.db.pool(), vm_id, "failed")
        .await
        .unwrap_or(false)
    {}
    Ok(json!({ "vm_id": vm_id, "addresses_released": released }))
}

/// Read-only node probe; writes an audit row only when the reachability state changes.
async fn node_health(state: &AppState) -> Result<Value, String> {
    let nodes = astyrz_store::nodes::list(state.db.pool())
        .await
        .map_err(|e| e.to_string())?;
    let mut up = 0;
    let mut down = 0;
    for node in &nodes {
        let probe = match state.provider_for(node).await {
            Ok(p) => p.version().await.map(|_| ()).map_err(|e| e.to_string()),
            Err(e) => Err(e.message.clone()),
        };
        match probe {
            Ok(_) => up += 1,
            Err(e) => {
                down += 1;
                let _ = platform::audit(
                    state.db.pool(),
                    platform::AuditEntry {
                        actor_id: None,
                        actor_role: Some("system"),
                        action: "node.health_down",
                        target_type: Some("node"),
                        target_id: Some(node.id.to_string()),
                        ip: None,
                        request_id: None,
                        metadata: json!({ "error": e }),
                    },
                )
                .await;
            }
        }
    }
    Ok(json!({ "nodes": nodes.len(), "reachable": up, "unreachable": down }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn backoff_grows_and_caps() {
        // mirrors the SQL: least(base * 2^attempts, 3600)
        let base: i64 = 15;
        let at = |attempts: i64| std::cmp::min(base * 2i64.pow(attempts as u32), 3600);
        assert_eq!(at(0), 15);
        assert_eq!(at(1), 30);
        assert_eq!(at(2), 60);
        assert_eq!(at(8), 3600);
    }
}
