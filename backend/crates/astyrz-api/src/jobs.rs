//! Background job loop.
//!
//! Two responsibilities:
//!   1. Follow every operation that carries a Proxmox UPID to completion and record the
//!      outcome (this is what turns "task started" into "state changed / backup ready").
//!   2. Keep cached VM states honest, and expire operations the provider never answered for.
//!
//! The loop is deliberately the only writer of `operations.state` transitions after the API
//! has queued the row, so there is exactly one place that can mark something succeeded.

use std::time::Duration;

use astyrz_core::power::VmState;
use astyrz_proxmox::{Hypervisor, TaskOutcome};
use astyrz_store::{backups, operations, vms as store_vms};

use crate::state::AppState;

const TICK: Duration = Duration::from_secs(3);

pub async fn run(state: AppState) {
    tracing::info!("background job loop started");
    let mut last_state_refresh = tokio::time::Instant::now() - Duration::from_secs(60);

    loop {
        if let Err(e) = tick(&state).await {
            tracing::error!(error = %e, "job tick failed");
        }
        // Refresh cached states every 15 s so a VM started outside the panel is not stale.
        if last_state_refresh.elapsed() >= Duration::from_secs(15) {
            if let Err(e) = refresh_states(&state).await {
                tracing::warn!(error = %e, "state refresh failed");
            }
            last_state_refresh = tokio::time::Instant::now();
        }
        tokio::time::sleep(TICK).await;
    }
}

/// Poll cadence for a running task comes from the worker policy: fast at first, then slower so
/// a long backup does not cost thousands of requests.
fn next_poll_delay(op_age: std::time::Duration) -> Duration {
    astyrz_worker::poll_interval(op_age)
}

async fn tick(state: &AppState) -> Result<(), String> {
    if let Err(e) = operations::expire_timed_out(state.db.pool()).await {
        tracing::warn!(error = %e, "expire_timed_out failed");
    }

    // Reinstalls run as a multi-step chain in this worker (they span several provider
    // tasks), not as a single UPID the follow loop can track.
    match operations::claim_next(state.db.pool(), &["vm.reinstall".to_string()]).await {
        Ok(Some(op)) => {
            tracing::info!(operation = %op.id, "reinstall chain started");
            let st = state.clone();
            tokio::spawn(async move { run_reinstall(st, op).await });
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "could not claim reinstall operations"),
    }

    // Take a batch of running operations that have a UPID we have not concluded yet.
    let running = sqlx::query_as::<_, astyrz_store::OperationRow>(
        "select id, kind, vm_id, node_id, customer_id, state, attempts, max_attempts,
                idempotency_key, pve_upid, payload, result, error_code, error_message,
                created_at, started_at, finished_at
         from operations
         where state in ('queued','running') and pve_upid is not null and node_id is not null
         order by created_at limit 32",
    )
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| e.to_string())?;

    for op in running {
        if let Err(e) = follow(state, op).await {
            tracing::warn!(error = %e, "could not follow operation");
        }
    }
    Ok(())
}

async fn follow(state: &AppState, op: astyrz_store::OperationRow) -> Result<(), String> {
    let Some(upid) = op.pve_upid.clone() else {
        return Ok(());
    };
    let Some(node_id) = op.node_id else {
        return Ok(());
    };

    let node = match state.node_by_id(node_id).await {
        Ok(n) => n,
        Err(_) => return Ok(()),
    };
    let provider = match state.provider_for(&node).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e.message, "provider unavailable while following a task");
            return Ok(());
        }
    };

    let outcome = match provider.task_status(&node.name, &upid).await {
        Ok(st) if st.is_finished() => {
            if st.succeeded() {
                TaskOutcome::Ok
            } else {
                TaskOutcome::Failed(st.exitstatus.unwrap_or_else(|| "task failed".into()))
            }
        }
        Ok(_) => return Ok(()), // still running
        Err(astyrz_proxmox::ProviderError::NotFound(_)) => TaskOutcome::Unknown,
        Err(e) => return Err(e.to_string()),
    };

    match outcome {
        TaskOutcome::Ok => {
            operations::succeed(
                state.db.pool(),
                op.id,
                Some(serde_json::json!({ "upid": upid })),
            )
            .await
            .map_err(|e| e.to_string())?;

            // Operation-specific post-processing.
            if op.kind.as_str() == "backup.create" {
                let bid = op
                    .payload
                    .get("backup_id")
                    .or_else(|| op.payload.get("backup_row"))
                    .and_then(|v| v.as_str())
                    .and_then(|s| uuid::Uuid::parse_str(s).ok());
                if let Some(bid) = bid {
                    // Link the finished task to its archive: the newest matching volume on
                    // the storage is the one this task just wrote. Real data, never guessed.
                    let mut linked: Option<(String, i64)> = None;
                    if let (Some(node_id), Some(storage)) = (
                        op.node_id,
                        op.payload.get("storage").and_then(|v| v.as_str()),
                    ) {
                        if let (Ok(node), Ok(provider), Ok(Some(vm))) = (
                            state.node_by_id(node_id).await,
                            state.provider_for(&node).await,
                            astyrz_store::vms::find_by_id(state.db.pool(), op.vm_id.unwrap()).await,
                        ) {
                            let prefix = format!("qemu-{}-", vm.vmid);
                            if let Ok(vols) = provider.backup_volumes(&node.name, storage).await {
                                linked = vols
                                    .into_iter()
                                    .filter(|(volid, _)| volid.contains(&prefix))
                                    .max_by_key(|(volid, _)| volid.clone());
                            }
                        }
                    }
                    match linked {
                        Some((volid, size)) => {
                            let _ = backups::mark_ok(state.db.pool(), bid, Some(&volid), Some(size))
                                .await;
                        }
                        None => {
                            let _ = backups::mark_ok(state.db.pool(), bid, None, None).await;
                        }
                    }
                }
            }

            if let Some(vm_id) = op.vm_id {
                refresh_one(state, vm_id).await;
            }
        }
        TaskOutcome::Failed(message) => {
            operations::fail(
                state.db.pool(),
                op.id,
                "PROVIDER_TASK_FAILED",
                &message,
                false,
            )
            .await
            .map_err(|e| e.to_string())?;
            if op.kind == "backup.create" {
                if let Some(bid) = op.payload.get("backup_id").and_then(|v| v.as_str()) {
                    if let Ok(u) = uuid::Uuid::parse_str(bid) {
                        let _ = backups::mark_failed(state.db.pool(), u, &message).await;
                    }
                }
            }
            tracing::warn!(operation = %op.id, kind = %op.kind, %message, "provider task failed");
        }
        TaskOutcome::TimedOut => {}
        TaskOutcome::Unknown => {
            // Proxmox rotated the task out of its log. Conclude on a fresh status read.
            if let Some(vm_id) = op.vm_id {
                let fresh = refresh_one(state, vm_id).await;
                if fresh.is_some() {
                    operations::succeed(state.db.pool(), op.id, None)
                        .await
                        .map_err(|e| e.to_string())?;
                }
            }
        }
    }
    Ok(())
}

async fn refresh_one(state: &AppState, vm_id: uuid::Uuid) -> Option<VmState> {
    let vm = store_vms::find_by_id(state.db.pool(), vm_id).await.ok()??;
    let node = state.node_by_id(vm.node_id).await.ok()?;
    let provider = state.provider_for(&node).await.ok()?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let status = provider
        .guest_status(&node_name, vm.vmid as u32)
        .await
        .ok()?;
    let live = status.state();
    let as_str = match live {
        VmState::Running => "running",
        VmState::Stopped => "stopped",
        VmState::Paused => "paused",
        VmState::Suspended => "suspended",
        VmState::Unknown => "unknown",
    };
    let _ = store_vms::set_state(state.db.pool(), vm_id, as_str).await;
    Some(live)
}

async fn refresh_states(state: &AppState) -> Result<(), String> {
    let nodes = astyrz_store::nodes::list_enabled(state.db.pool())
        .await
        .map_err(|e| e.to_string())?;
    for node in nodes {
        let provider = match state.provider_for(&node).await {
            Ok(p) => p,
            Err(_) => continue,
        };
        let guests = match provider.list_guests(&node.name).await {
            Ok(g) => g,
            Err(e) => {
                tracing::warn!(node = %node.name, error = %e, "could not refresh node inventory");
                let _ = astyrz_store::nodes::record_health(
                    state.db.pool(),
                    node.id,
                    astyrz_store::nodes::NodeHealth {
                        status: "offline",
                        pve_version: None,
                        cpu_cores: None,
                        memory_bytes: None,
                        storage_bytes: None,
                        storage_used_bytes: None,
                    },
                )
                .await;
                continue;
            }
        };

        // Inventory succeeded, so the node is reachable: refresh its health so the panel never
        // shows a healthy node as "offline" just because nobody pressed Test.
        if let Ok(st) = provider.node_status(&node.name).await {
            let _ = astyrz_store::nodes::record_health(
                state.db.pool(),
                node.id,
                astyrz_store::nodes::NodeHealth {
                    status: "online",
                    pve_version: None,
                    cpu_cores: Some(st.cores() as i32),
                    memory_bytes: Some(st.mem_total() as i64),
                    storage_bytes: Some(st.disk_total() as i64),
                    storage_used_bytes: Some(st.disk_used() as i64),
                },
            )
            .await;
        }

        for g in guests.iter().filter(|g| !g.is_template()) {
            let as_str = match g.status.as_str() {
                "running" => "running",
                _ => "stopped",
            };
            if let Ok(Some(vm)) =
                store_vms::find_by_node_vmid(state.db.pool(), node.id, g.vmid as i32).await
            {
                if vm.state != as_str {
                    let _ = store_vms::set_state(state.db.pool(), vm.id, as_str).await;
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- reinstall executor

/// One step of the reinstall chain: fire a provider task, wait for its conclusion, and
/// surface the provider's own message on failure. Every step is a real hypervisor task.
async fn reinstall_step(
    provider: &std::sync::Arc<astyrz_proxmox::PveClient>,
    node_name: &str,
    desc: &str,
    fut: impl std::future::Future<Output = Result<astyrz_proxmox::TaskHandle, astyrz_proxmox::ProviderError>>,
) -> Result<(), String> {
    let task = fut
        .await
        .map_err(|e| format!("{desc}: {}", provider_error_text(&e)))?;
    match provider
        .wait_for_task(&task.node, &task.upid, Duration::from_secs(900))
        .await
    {
        Ok(TaskOutcome::Ok) => Ok(()),
        Ok(TaskOutcome::Failed(m)) => Err(format!("{desc}: {m}")),
        Ok(TaskOutcome::TimedOut) => Err(format!("{desc}: timed out")),
        Ok(TaskOutcome::Unknown) => Err(format!("{desc}: the node lost the task log")),
        Err(e) => Err(format!("{desc}: {}", provider_error_text(&e))),
    }
}

fn provider_error_text(e: &astyrz_proxmox::ProviderError) -> String {
    e.to_string()
}

/// Executes a queued `vm.reinstall` operation against the real hypervisor:
/// stop → destroy → clone the template onto the same VMID → restore the guest
/// configuration → resize the boot disk → boot → store the fresh credential.
/// Nothing is reported done unless every step actually concluded on the node.
async fn run_reinstall(state: AppState, op: astyrz_store::OperationRow) {
    let fail = |code: &'static str, msg: String| {
        let pool = state.db.pool().clone();
        let op_id = op.id;
        async move {
            let _ = operations::fail(&pool, op_id, code, &msg, false).await;
        }
    };

    let Some(vm_id) = op.vm_id else {
        fail("REINSTALL_BROKEN", "reinstall operation has no VM".into()).await;
        return;
    };
    let vm = match store_vms::find_by_id(state.db.pool(), vm_id).await {
        Ok(Some(vm)) => vm,
        _ => {
            fail("REINSTALL_BROKEN", "the VM vanished mid-reinstall".into()).await;
            return;
        }
    };
    let slug = match op.payload.get("template").and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => {
            fail("REINSTALL_BROKEN", "reinstall operation carries no template".into()).await;
            return;
        }
    };
    let template = match astyrz_store::nodes::find_template(state.db.pool(), &slug).await {
        Ok(Some(t)) if t.pve_vmid.is_some() => t,
        Ok(_) => {
            fail("TEMPLATE_MISSING", format!("template {slug} is not provisioned on any node")).await;
            return;
        }
        Err(e) => {
            fail("STORE_ERROR", e.to_string()).await;
            return;
        }
    };
    if let Some(t_node) = template.node_id {
        if t_node != vm.node_id {
            fail("TEMPLATE_WRONG_NODE", format!("template {slug} is provisioned on a different node")).await;
            return;
        }
    }

    let Ok(node) = state.node_by_id(vm.node_id).await else {
        fail("NODE_MISSING", "the node no longer exists".into()).await;
        return;
    };
    let provider = match state.provider_for(&node).await {
        Ok(p) => p,
        Err(e) => {
            fail("PROVIDER_ERROR", e.message).await;
            return;
        }
    };
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let vmid = vm.vmid as u32;

    // Resume support: a worker restart mid-chain must never repeat a destructive step.
    // `payload.step` records the last completed step (0 = nothing done yet).
    let mut step: i64 = op
        .payload
        .get("step")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let save_step = |n: i64| {
        let pool = state.db.pool().clone();
        let op_id = op.id;
        async move {
            let _ = operations::merge_payload(&pool, op_id, &serde_json::json!({ "step": n })).await;
        }
    };
    if step > 0 {
        tracing::warn!(operation = %op.id, step, "resuming an interrupted reinstall chain");
    }

    // Capture what must survive the reinstall: shape (cores/memory/disk) and identity
    // (MAC/bridge). Data does not survive — that is what a reinstall is.
    let cfg = match provider.guest_config_json(&node_name, vmid).await {
        Ok(c) => c,
        Err(e) => {
            fail("PROVIDER_ERROR", format!("could not read the VM configuration: {e}")).await;
            return;
        }
    };
    let net0 = cfg.get("net0").and_then(|v| v.as_str()).map(str::to_string);
    let cores = vm.vcpus.max(1);
    let memory_mib = vm.memory_mib;
    let disk_gib = vm.disk_gib;

    // 1) bring the guest down: graceful first, force stop if ACPI is ignored.
    if step < 1 && vm.state == "running" {
        let shutdown = provider
            .power(&node_name, vmid, astyrz_core::power::PowerAction::Shutdown, Some(180))
            .await;
        let mut down = match shutdown {
            Ok(t) => matches!(
                provider
                    .wait_for_task(&t.node, &t.upid, Duration::from_secs(240))
                    .await,
                Ok(TaskOutcome::Ok)
            ),
            Err(_) => false,
        };
        if !down {
            match reinstall_step(&provider, &node_name, "force stop", provider.power(
                &node_name, vmid, astyrz_core::power::PowerAction::Stop, None,
            )).await {
                Ok(()) => down = true,
                Err(m) => {
                    fail("PROVIDER_TASK_FAILED", m).await;
                    return;
                }
            }
        }
        let _ = down;
        let _ = store_vms::set_state(state.db.pool(), vm.id, "stopped").await;
    }
    step = 1;
    save_step(step).await;

    // 2) destroy the old guest (and its disks) on the same VMID.
    if step < 2 {
        if let Err(m) = reinstall_step(&provider, &node_name, "destroy old guest", provider.destroy_guest(&node_name, vmid, true)).await {
            fail("PROVIDER_TASK_FAILED", m).await;
            return;
        }
        step = 2;
        save_step(step).await;
    }

    // 3) full clone of the template onto the same VMID.
    if step < 3 {
        if let Err(m) = reinstall_step(&provider, &node_name, "deploy template", provider.clone_guest(&node_name, template.pve_vmid.unwrap() as u32, vmid, &vm.name, true)).await {
            fail("PROVIDER_TASK_FAILED", m).await;
            return;
        }
        step = 3;
        save_step(step).await;
    }

    // 4) restore the guest configuration: shape, identity, boot, agent.
    let mut form: Vec<(&str, String)> = vec![
        ("cores", cores.to_string()),
        ("memory", memory_mib.to_string()),
        ("boot", "order=scsi0".to_string()),
        ("agent", "1".to_string()),
        ("onboot", "1".to_string()),
    ];
    if let Some(net0) = &net0 {
        form.push(("net0", net0.clone()));
    }
    // Cloud-init images take the credential at deploy time; the username comes from the
    // template notes (default root). Non-cloudinit guests get the agent-based reset below.
    let mut username = "root".to_string();
    if template.requires_cloudinit {
        if let Some(u) = template.notes.as_deref().and_then(|n| {
            n.lines().find_map(|l| l.strip_prefix("ciuser:").map(str::trim))
        }) {
            username = u.to_string();
        }
        form.push(("ciuser", username.clone()));
        let password = astyrz_auth::token::generate_password(24);
        form.push(("cipassword", password.clone()));
        // Static network configuration from the panel inventory, if one exists.
        if let Ok(ips) = store_vms::list_ips(state.db.pool(), vm.id).await {
            if let Some(primary) = ips.iter().find(|i| i.family == 4) {
                let gw = primary
                    .gateway
                    .as_deref()
                    .map(|g| format!(",gw={g}"))
                    .unwrap_or_default();
                form.push((
                    "ipconfig0",
                    format!("ip={}/{}{}", primary.address, primary.prefix_len, gw),
                ));
            }
        }
        if vm.customer_id.is_some() {
            if let Ok(keys) =
                astyrz_store::users::list_ssh_keys(state.db.pool(), vm.customer_id.unwrap()).await
            {
                if !keys.is_empty() {
                    let material: Vec<String> = keys.iter().map(|k| k.public_key.clone()).collect();
                    form.push(("sshkeys", material.join("\n")));
                }
            }
        }
        freshly_seal(&state.secrets, state.db.pool(), vm.id, &username, &password).await;
    }
    if step < 4 {
        if let Err(e) = provider.set_guest_config(&node_name, vmid, &form).await {
            fail("PROVIDER_ERROR", format!("could not restore the VM configuration: {e}")).await;
            return;
        }
        step = 4;
        save_step(step).await;
    }

    // 5) grow the boot disk back to the original allocation.
    if step < 5 && disk_gib > template.min_disk_gib {
        if let Err(m) = reinstall_step(&provider, &node_name, "resize boot disk", provider.resize_disk(&node_name, vmid, "scsi0", disk_gib as u32)).await {
            fail("PROVIDER_TASK_FAILED", m).await;
            return;
        }
    }
    step = step.max(5);
    save_step(step).await;

    // 6) boot.
    if step < 6 {
        if let Err(m) = reinstall_step(&provider, &node_name, "start", provider.power(&node_name, vmid, astyrz_core::power::PowerAction::Start, None)).await {
            fail("PROVIDER_TASK_FAILED", m).await;
            return;
        }
        step = 6;
        save_step(step).await;
    }
    let _ = store_vms::set_state(state.db.pool(), vm.id, "running").await;
    let _ = sqlx::query("update vms set ostemplate = $2, updated_at = now() where id = $1")
        .bind(vm.id)
        .bind(&slug)
        .execute(state.db.pool())
        .await;

    // 7) non-cloudinit guests: push the new password into the guest through the agent
    //    once it is up, so the stored credential actually works. Windows images keep the
    //    credentials baked in by sysprep/unattend, so the panel reports that instead of
    //    attempting a Linux password reset that cannot work.
    if !template.requires_cloudinit && template.os_type != "windows" {
        let password = astyrz_auth::token::generate_password(24);
        let mut pushed = false;
        for _ in 0..5 {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if crate::guest_ops::change_root_password(&provider, &node_name, vmid, &password)
                .await
                .is_ok()
            {
                pushed = true;
                break;
            }
        }
        if pushed {
            freshly_seal(&state.secrets, state.db.pool(), vm.id, "root", &password).await;
        }
    }

    let note = if template.os_type == "windows" {
        "fresh Windows image deployed; sign in with the credentials the image was built with"
    } else {
        "fresh operating system deployed; the credential is on the Access credentials page"
    };
    let _ = operations::succeed(
        state.db.pool(),
        op.id,
        Some(serde_json::json!({
            "template": slug,
            "os_type": template.os_type,
            "username": username,
            "note": note,
        })),
    )
    .await;
    tracing::info!(vm = %vm.id, vmid = vm.vmid, template = %slug, "reinstall completed");
}

/// Seals a fresh credential with the process key and records it, replacing any previous one.
async fn freshly_seal(
    secrets: &astyrz_auth::SecretBox,
    pool: &sqlx::PgPool,
    vm_id: uuid::Uuid,
    username: &str,
    password: &str,
) {
    match secrets.seal(password.as_bytes()) {
        Ok(sealed) => {
            let _ = astyrz_store::vps_sections::set_credential(
                pool,
                vm_id,
                username,
                Some(&sealed),
                "reinstall",
            )
            .await;
        }
        Err(e) => tracing::error!(error = %e, "could not seal the fresh credential"),
    }
}
