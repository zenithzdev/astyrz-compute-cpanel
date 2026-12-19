//! Background job loop.
//!
//! Two responsibilities:
//!   1. Follow every operation that carries a Proxmox UPID to completion and record the
//!      outcome (this is what turns "task started" into "state changed / backup ready").
//!   2. Keep cached VM states honest, and expire operations the provider never answered for.
//!
//! The loop is deliberately the only writer of `operations.state` transitions after the API
//! has queued the row, so there is exactly one place that can mark something succeeded.

use futures::StreamExt;
use std::time::Duration;

use astyrz_core::power::VmState;
use astyrz_proxmox::{Hypervisor, TaskOutcome};
use astyrz_store::{operations, vms as store_vms};

use crate::state::AppState;

const TICK: Duration = Duration::from_secs(3);

pub async fn run(state: AppState) {
    tracing::info!("background job loop started");
    let inventory = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = refresh_states(&inventory).await {
                tracing::warn!(error = %e, "state refresh failed");
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });

    loop {
        if let Err(e) = tick(&state).await {
            tracing::error!(error = %e, "job tick failed");
        }
        tokio::time::sleep(TICK).await;
    }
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
        "update operations set next_attempt_at=now() + interval '5 seconds'
         where id in (select id from operations
            where state in ('queued','running') and pve_upid is not null and node_id is not null
              and next_attempt_at<=now() order by next_attempt_at, id limit 32 for update skip locked)
         returning id, kind, vm_id, node_id, customer_id, state, attempts, max_attempts,
                idempotency_key, pve_upid, payload, result, error_code, error_message,
                created_at, started_at, finished_at",
    )
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| e.to_string())?;

    futures::stream::iter(running)
        .for_each_concurrent(4, |op| async move {
            if let Err(e) = follow(state, op).await {
                tracing::warn!(error = %e, "could not follow operation");
            }
        })
        .await;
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
        Err(e) => return Err(e.public_message().to_string()),
    };

    match outcome {
        TaskOutcome::Ok => {
            let mut result = serde_json::json!({"upid":upid});
            if op.kind.as_str() == "backup.create" {
                let vm_id = op.vm_id.ok_or("backup has no server")?;
                let storage = op
                    .payload
                    .get("storage")
                    .and_then(|v| v.as_str())
                    .ok_or("backup has no storage")?;
                let vm = store_vms::find_by_id(state.db.pool(), vm_id)
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or("server missing")?;
                let volumes = provider
                    .list_backup_volumes(&node.name, storage)
                    .await
                    .map_err(|e| e.public_message().to_string())?;
                // Never bind an older or ambiguous volume. Storage can lag the UPID;
                // keep following until a unique match appears or the operation expires.
                let Some(volume) =
                    matching_archive(&volumes, vm.vmid as u32, op.created_at.timestamp())
                else {
                    return Ok(());
                };
                result["volid"] = serde_json::json!(&volume.volid);
                result["size_bytes"] = serde_json::json!(volume.size);
            }

            operations::succeed(state.db.pool(), op.id, Some(result))
                .await
                .map_err(|e| e.to_string())?;
            if let Some(vm_id) = op.vm_id {
                refresh_one(state, vm_id).await;
            }
        }
        TaskOutcome::Failed(_) => {
            let message =
                "The hypervisor reported a failed task. Review the node task log.".to_string();
            operations::fail(
                state.db.pool(),
                op.id,
                "PROVIDER_TASK_FAILED",
                &message,
                false,
            )
            .await
            .map_err(|e| e.to_string())?;
            tracing::warn!(operation = %op.id, kind = %op.kind, %message, "provider task failed");
        }
        TaskOutcome::TimedOut => {}
        TaskOutcome::Unknown => {
            // A readable guest proves nothing about a backup, migration or restore.
            // Retry until the operation deadline instead of reporting false success.
            tracing::debug!(operation = %op.id, "provider task status unavailable");
        }
    }
    Ok(())
}

fn matching_archive(
    volumes: &[astyrz_proxmox::BackupVolume],
    vmid: u32,
    since: i64,
) -> Option<&astyrz_proxmox::BackupVolume> {
    let prefix = format!("vzdump-qemu-{vmid}-");
    let mut found = volumes.iter().filter(|v| {
        let filename = v.volid.rsplit('/').next().unwrap_or("");
        v.ctime.is_some_and(|t| t >= since.max(0) as u64)
            && v.vmid.is_none_or(|id| id == vmid)
            && (filename.starts_with(&prefix) || v.volid.contains(&format!(":backup/vm/{vmid}/")))
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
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
                tracing::warn!(
                    node = %node.name,
                    error = e.public_message(),
                    "could not refresh node inventory"
                );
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
        if let Ok(st) = state.node_status(&node).await {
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

        let (ids, statuses): (Vec<_>, Vec<_>) = guests
            .iter()
            .filter(|g| !g.is_template())
            .filter(|g| {
                matches!(
                    g.status.as_str(),
                    "running" | "stopped" | "paused" | "suspended"
                )
            })
            .map(|g| (g.vmid as i32, g.status.clone()))
            .unzip();
        if let Err(e) = store_vms::sync_states(state.db.pool(), node.id, &ids, &statuses).await {
            tracing::warn!(node = %node.id, error = %e, "inventory update failed");
        }
        let now = std::time::Instant::now();
        let mut cache = state.uptimes.write().await;
        cache.retain(|(id, _), (at, _)| *id != node.id && at.elapsed().as_secs() < 45);
        cache.extend(
            guests
                .iter()
                .filter(|g| !g.is_template() && g.status == "running")
                .filter_map(|g| Some(((node.id, g.vmid as i32), (now, g.uptime?)))),
        );
    }
    Ok(())
}

// ---------------------------------------------------------------- reinstall executor

/// One step of the reinstall chain: fire a provider task, wait for its conclusion, and
/// return a safe provider message on failure. Every step is a real hypervisor task.
async fn reinstall_step(
    provider: &std::sync::Arc<astyrz_proxmox::PveClient>,
    _node_name: &str,
    desc: &str,
    fut: impl std::future::Future<
        Output = Result<astyrz_proxmox::TaskHandle, astyrz_proxmox::ProviderError>,
    >,
) -> Result<(), String> {
    let task = fut
        .await
        .map_err(|e| format!("{desc}: {}", provider_error_text(&e)))?;
    match provider
        .wait_for_task(&task.node, &task.upid, Duration::from_secs(900))
        .await
    {
        Ok(TaskOutcome::Ok) => Ok(()),
        Ok(TaskOutcome::Failed(_)) => Err(format!("{desc}: the provider task failed")),
        Ok(TaskOutcome::TimedOut) => Err(format!("{desc}: timed out")),
        Ok(TaskOutcome::Unknown) => Err(format!("{desc}: the node lost the task log")),
        Err(e) => Err(format!("{desc}: {}", provider_error_text(&e))),
    }
}

fn provider_error_text(e: &astyrz_proxmox::ProviderError) -> String {
    e.public_message().to_string()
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
    if vm.customer_id != op.customer_id
        || Some(vm.node_id) != op.node_id
        || std::env::var("ASTYRZ_ALLOW_REINSTALL").as_deref() != Ok("1")
    {
        fail(
            "REINSTALL_BLOCKED",
            "The assignment, node or deployment policy changed.".into(),
        )
        .await;
        return;
    }
    let slug = match op.payload.get("template").and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => {
            fail(
                "REINSTALL_BROKEN",
                "reinstall operation carries no template".into(),
            )
            .await;
            return;
        }
    };
    let template = match astyrz_store::nodes::find_template(state.db.pool(), &slug).await {
        Ok(Some(t)) if t.is_active && t.pve_vmid.is_some() && t.pve_vmid != Some(vm.vmid) => t,
        Ok(_) => {
            fail(
                "TEMPLATE_MISSING",
                format!("template {slug} is not provisioned on any node"),
            )
            .await;
            return;
        }
        Err(_) => {
            fail("STORE_ERROR", "Template lookup failed.".into()).await;
            return;
        }
    };
    if let Some(t_node) = template.node_id {
        if t_node != vm.node_id {
            fail(
                "TEMPLATE_WRONG_NODE",
                format!("template {slug} is provisioned on a different node"),
            )
            .await;
            return;
        }
    }

    let Ok(node) = state.node_by_id(vm.node_id).await else {
        fail("NODE_MISSING", "the node no longer exists".into()).await;
        return;
    };
    let provider = match state.provider_for(&node).await {
        Ok(p) => p,
        Err(_) => {
            fail(
                "PROVIDER_ERROR",
                "The node provider is unavailable.".to_string(),
            )
            .await;
            return;
        }
    };
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());
    let vmid = vm.vmid as u32;

    // The step is informational. Never replay a destructive chain after a crash.
    let mut step: i64 = op.payload.get("step").and_then(|v| v.as_i64()).unwrap_or(0);
    let save_step = |n: i64| {
        let pool = state.db.pool().clone();
        let op_id = op.id;
        async move {
            let saved = operations::checkpoint_reinstall(&pool, op_id, n).await;
            if !matches!(saved, Ok(true)) {
                tracing::error!(operation=%op_id,"Reinstall lost its reservation; reconcile the node");
                return false;
            }
            true
        }
    };
    if step != 0 || op.attempts > 1 {
        fail(
            "INTERRUPTED",
            "Interrupted reinstall requires operator reconciliation.".into(),
        )
        .await;
        return;
    }
    let Some(template_id) = template.pve_vmid.map(|id| id as u32) else {
        fail(
            "TEMPLATE_MISSING",
            "The approved template has no provider VM ID.".into(),
        )
        .await;
        return;
    };
    if template.min_disk_gib > vm.disk_gib
        || op.payload.get("template_vmid").and_then(|v| v.as_u64()) != Some(template_id as u64)
        || !matches!(provider.guest_config_json(&node_name, template_id).await,
            Ok(ref c) if c.get("template").and_then(|v|v.as_i64())==Some(1) && c.get("lock").is_none())
    {
        fail(
            "TEMPLATE_UNAVAILABLE",
            "The approved template changed or is unavailable.".into(),
        )
        .await;
        return;
    }

    // Capture what must survive the reinstall: shape (cores/memory/disk) and identity
    // (MAC/bridge). Data does not survive — that is what a reinstall is.
    let cfg = match provider.guest_config_json(&node_name, vmid).await {
        Ok(c) => c,
        Err(e) => {
            fail(
                "PROVIDER_ERROR",
                format!(
                    "Could not read the VM configuration: {}",
                    provider_error_text(&e)
                ),
            )
            .await;
            return;
        }
    };
    let net0 = cfg.get("net0").and_then(|v| v.as_str()).map(str::to_string);
    if cfg.get("lock").is_some() || cfg.get("template").and_then(|v| v.as_i64()) == Some(1) {
        fail(
            "REINSTALL_BLOCKED",
            "Guest is locked or is a template.".into(),
        )
        .await;
        return;
    }
    let cores = vm.vcpus.max(1);
    let memory_mib = vm.memory_mib;
    let disk_gib = vm.disk_gib;
    let mut ssh_keys = Vec::new();
    if let (true, Some(owner)) = (template.requires_cloudinit, vm.customer_id) {
        let Ok(keys) = astyrz_store::users::list_ssh_keys(state.db.pool(), owner).await else {
            fail(
                "KEYS_UNAVAILABLE",
                "Could not load the owner's SSH keys.".into(),
            )
            .await;
            return;
        };
        let selected = op.payload["ssh_key_ids"].as_array();
        ssh_keys = keys
            .into_iter()
            .filter(|k| selected.is_none_or(|ids| ids.contains(&serde_json::json!(k.id))))
            .map(|k| k.public_key)
            .collect();
        if selected.is_some_and(|ids| ids.len() != ssh_keys.len()) {
            fail(
                "KEYS_CHANGED",
                "The selected SSH keys are no longer available.".into(),
            )
            .await;
            return;
        }
    }
    let live = match provider.guest_status(&node_name, vmid).await {
        Ok(s) if matches!(s.state(), VmState::Running | VmState::Stopped) => s.state(),
        _ => {
            fail(
                "REINSTALL_BLOCKED",
                "The guest must be running or stopped with confirmed status.".into(),
            )
            .await;
            return;
        }
    };
    if !save_step(0).await {
        return;
    }

    // 1) bring the guest down: graceful first, force stop if ACPI is ignored.
    if step < 1 && live == VmState::Running {
        let shutdown = provider
            .power(
                &node_name,
                vmid,
                astyrz_core::power::PowerAction::Shutdown,
                Some(180),
            )
            .await;
        let down = match shutdown {
            Ok(t) => matches!(
                provider
                    .wait_for_task(&t.node, &t.upid, Duration::from_secs(240))
                    .await,
                Ok(TaskOutcome::Ok)
            ),
            Err(_) => false,
        };
        if !down {
            if !save_step(0).await {
                return;
            }
            match reinstall_step(
                &provider,
                &node_name,
                "force stop",
                provider.power(
                    &node_name,
                    vmid,
                    astyrz_core::power::PowerAction::Stop,
                    None,
                ),
            )
            .await
            {
                Ok(()) => {}
                Err(m) => {
                    fail("PROVIDER_TASK_FAILED", m).await;
                    return;
                }
            }
        }
        let _ = store_vms::set_state(state.db.pool(), vm.id, "stopped").await;
    }
    if !matches!(provider.guest_status(&node_name,vmid).await,Ok(s) if s.state()==VmState::Stopped)
    {
        fail(
            "REINSTALL_BLOCKED",
            "Could not confirm that the guest stopped.".into(),
        )
        .await;
        return;
    }
    step = 1;
    if !save_step(step).await {
        return;
    }

    // 2) destroy the old guest (and its disks) on the same VMID.
    if step < 2 {
        if let Err(m) = reinstall_step(
            &provider,
            &node_name,
            "destroy old guest",
            provider.destroy_guest(&node_name, vmid, true),
        )
        .await
        {
            fail("PROVIDER_TASK_FAILED", m).await;
            return;
        }
        step = 2;
        if !save_step(step).await {
            return;
        }
    }

    // 3) full clone of the template onto the same VMID.
    if step < 3 {
        if let Err(m) = reinstall_step(
            &provider,
            &node_name,
            "deploy template",
            provider.clone_guest(&node_name, template_id, vmid, &vm.name, true),
        )
        .await
        {
            fail("PROVIDER_TASK_FAILED", m).await;
            return;
        }
        step = 3;
        if !save_step(step).await {
            return;
        }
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
    let mut sealed = None;
    if template.requires_cloudinit {
        if let Some(u) = template.notes.as_deref().and_then(|n| {
            n.lines()
                .find_map(|l| l.strip_prefix("ciuser:").map(str::trim))
        }) {
            username = u.to_string();
        }
        form.push(("ciuser", username.clone()));
        let password = astyrz_auth::token::generate_password(24);
        let Ok(encrypted) = state.secrets.seal(password.as_bytes()) else {
            fail(
                "CREDENTIAL_STORAGE",
                "Could not protect the new credential.".into(),
            )
            .await;
            return;
        };
        sealed = Some(encrypted);
        form.push(("cipassword", password));
        // Static network configuration from the panel inventory, if one exists.
        if let Ok(ips) = store_vms::list_ips(state.db.pool(), vm.id).await {
            if let Some(primary) = ips
                .iter()
                .filter(|i| i.family == 4)
                .max_by_key(|i| i.is_primary)
            {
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
        if !ssh_keys.is_empty() {
            let encoded = url::form_urlencoded::byte_serialize(ssh_keys.join("\n").as_bytes())
                .collect::<String>()
                .replace('+', "%20");
            form.push(("sshkeys", encoded));
        }
    }
    if step < 4 {
        match provider.set_guest_config(&node_name, vmid, &form).await {
            Ok(value) if value.is_null() => {}
            Ok(value) if value.as_str().is_some_and(|s| s.starts_with("UPID:")) => {
                if !matches!(
                    provider
                        .wait_for_task(
                            &node_name,
                            value.as_str().unwrap_or_default(),
                            Duration::from_secs(300)
                        )
                        .await,
                    Ok(TaskOutcome::Ok)
                ) {
                    fail(
                        "CONFIG_UNCONFIRMED",
                        "Guest configuration could not be confirmed.".into(),
                    )
                    .await;
                    return;
                }
            }
            _ => {
                fail(
                    "PROVIDER_ERROR",
                    "Could not restore the guest configuration.".into(),
                )
                .await;
                return;
            }
        }
        drop(form);
        step = 4;
        if !save_step(step).await {
            return;
        }
    }

    // 5) grow the boot disk back to the original allocation.
    if step < 5 && disk_gib > template.min_disk_gib {
        if let Err(m) = reinstall_step(
            &provider,
            &node_name,
            "resize boot disk",
            provider.resize_disk(&node_name, vmid, "scsi0", disk_gib as u32),
        )
        .await
        {
            fail("PROVIDER_TASK_FAILED", m).await;
            return;
        }
    }
    step = step.max(5);
    if !save_step(step).await {
        return;
    }

    // 6) boot.
    if step < 6 {
        if let Err(m) = reinstall_step(
            &provider,
            &node_name,
            "start",
            provider.power(
                &node_name,
                vmid,
                astyrz_core::power::PowerAction::Start,
                None,
            ),
        )
        .await
        {
            fail("PROVIDER_TASK_FAILED", m).await;
            return;
        }
        step = 6;
        if !save_step(step).await {
            return;
        }
    }
    // 7) non-cloudinit guests: push the new password into the guest through the agent
    //    once it is up, so the stored credential actually works. Windows images keep the
    //    credentials baked in by sysprep/unattend, so the panel reports that instead of
    //    attempting a Linux password reset that cannot work.
    if !template.requires_cloudinit && template.os_type != "windows" {
        let password = astyrz_auth::token::generate_password(24);
        let Ok(encrypted) = state.secrets.seal(password.as_bytes()) else {
            fail(
                "CREDENTIAL_STORAGE",
                "Could not protect the new credential.".into(),
            )
            .await;
            return;
        };
        let mut pushed = false;
        for _ in 0..5 {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if !save_step(6).await {
                return;
            }
            if crate::guest_ops::change_root_password(&provider, &node_name, vmid, &password)
                .await
                .is_ok()
            {
                pushed = true;
                break;
            }
        }
        if !pushed {
            fail(
                "CREDENTIAL_UNAVAILABLE",
                "Guest deployed, but credential setup needs operator attention.".into(),
            )
            .await;
            return;
        }
        sealed = Some(encrypted);
    }

    let note = if template.os_type == "windows" {
        "fresh Windows image deployed; sign in with the credentials the image was built with"
    } else {
        "fresh operating system deployed; the credential is on the Access credentials page"
    };
    if operations::finish_reinstall(
        state.db.pool(),
        &vm,
        op.id,
        serde_json::json!({
            "template": slug,
            "os_type": template.os_type,
            "username": username,
            "note": note,
        }),
        sealed.as_deref(),
    )
    .await
    .is_err()
    {
        tracing::error!(operation=%op.id, "Could not publish reinstall; reconcile the guest and credentials");
        fail(
            "RECONCILE",
            "Guest deployed; credential and inventory checks require operator attention.".into(),
        )
        .await;
        return;
    }
    tracing::info!(vm = %vm.id, vmid = vm.vmid, template = %slug, "reinstall completed");
}

#[cfg(test)]
mod tests {
    use super::matching_archive;
    use astyrz_proxmox::BackupVolume;
    #[test]
    fn archive_requires_unique_recent_vm_match() {
        let volume = |name: &str, time: u64, vmid: Option<u32>| BackupVolume {
            volid: format!("storage:backup/{name}"),
            format: None,
            size: Some(123),
            ctime: Some(time),
            notes: None,
            vmid,
        };
        let mut volumes = vec![
            volume("vzdump-qemu-12-old", 10, Some(12)),
            volume("vzdump-qemu-120-other", 21, None),
            volume("vzdump-lxc-12-other", 21, Some(12)),
            volume("vzdump-qemu-12-other", 21, Some(120)),
        ];
        assert!(matching_archive(&volumes, 12, 20).is_none());
        volumes.push(volume("vzdump-qemu-12-new", 21, None));
        assert!(matching_archive(&volumes, 12, 20)
            .unwrap()
            .volid
            .ends_with("-new"));
        volumes.push(volume("vm/12/2026-12-18", 22, Some(12)));
        assert!(matching_archive(&volumes, 12, 20).is_none());
    }
}
