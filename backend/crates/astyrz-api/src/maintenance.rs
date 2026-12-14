//! Fleet maintenance that can run from the API (admin button) or the CLI (timer).

use serde_json::{json, Value};

use crate::state::AppState;

/// Result of sweeping one node.
pub struct Sweep {
    pub node: String,
    pub checked: usize,
    pub repaired: Vec<Value>,
    pub failed: Vec<Value>,
}

/// Fixes the two configuration combinations that make PVE refuse to start a guest:
/// `hotplug` with memory/cpu while NUMA is off, and RAM that is not a multiple of 512 MiB
/// while memory hotplug is on. Idempotent; both fixes are config-only and safe on running
/// guests (they take effect on the next boot).
pub async fn repair_node_guests(
    state: &AppState,
    node: &astyrz_store::Node,
) -> Result<Sweep, String> {
    let provider = state
        .provider_for(node)
        .await
        .map_err(|e| e.message.clone())?;
    let guests = astyrz_proxmox::Hypervisor::list_guests(provider.as_ref(), &node.name)
        .await
        .map_err(|e| e.to_string())?;

    let mut sweep = Sweep {
        node: node.name.clone(),
        checked: 0,
        repaired: Vec::new(),
        failed: Vec::new(),
    };

    for g in guests {
        let vmid = g.vmid;
        let cfg = match provider.guest_config_json(&node.name, vmid).await {
            Ok(c) => c,
            Err(e) => {
                sweep.failed.push(json!({ "vmid": vmid, "error": e.to_string() }));
                continue;
            }
        };
        if cfg.get("template").and_then(|v| v.as_i64()) == Some(1) {
            continue; // templates are images, not guests customers boot
        }
        sweep.checked += 1;
        let mut fixes: Vec<String> = Vec::new();

        if let Some((from, to)) = crate::guest_ops::misaligned_memory(&cfg) {
            let form = [("memory", to.to_string()), ("balloon", to.to_string())];
            match provider.set_guest_config(&node.name, vmid, &form).await {
                Ok(_) => fixes.push(format!("memory {from}->{to}")),
                Err(e) => sweep
                    .failed
                    .push(json!({ "vmid": vmid, "error": e.to_string() })),
            }
        }
        if crate::guest_ops::hotplug_must_drop_memory(&cfg) {
            let hp = crate::guest_ops::hotplug_without_memory(&cfg);
            match provider
                .set_guest_config(&node.name, vmid, &[("hotplug", hp.clone())])
                .await
            {
                Ok(_) => fixes.push(format!("hotplug={hp}")),
                Err(e) => sweep
                    .failed
                    .push(json!({ "vmid": vmid, "error": e.to_string() })),
            }
        }
        if crate::guest_ops::config_needs_numa(&cfg)
            && provider
                .set_guest_config(&node.name, vmid, &[("numa", "1".to_string())])
                .await
                .is_ok()
        {
            fixes.push("numa=1".to_string());
        }

        if !fixes.is_empty() {
            sweep
                .repaired
                .push(json!({ "vmid": vmid, "fixes": fixes }));
        }
    }

    Ok(sweep)
}

/// Keeps the node's own fail2ban from banning a customer whose server allowlists them.
///
/// `jail.local` is read after `jail.d/*.conf`, so the ignore list must be written there to win.
/// The first run keeps a `.pre-astyrz` copy of the file.
pub async fn sync_node_allowlist(
    pool: &sqlx::PgPool,
    node_id: uuid::Uuid,
) -> Result<Vec<String>, String> {
    let entries = astyrz_store::allowlist::all_on_node(pool, node_id)
        .await
        .map_err(|e| e.to_string())?;

    let path = "/etc/fail2ban/jail.local";
    let sidecar = "/etc/fail2ban/jail.local.astyrz-managed";
    let original = std::fs::read_to_string(path).unwrap_or_default();
    if original.is_empty() {
        return Ok(entries); // fail2ban not configured here: nothing to keep in step
    }
    if !std::path::Path::new("/etc/fail2ban/jail.local.pre-astyrz").exists() {
        let _ = std::fs::copy(path, "/etc/fail2ban/jail.local.pre-astyrz");
    }

    // Tokens this panel added last time are removed before re-adding, so an allowlist entry that
    // was deleted in the UI disappears here too — while hand-written operator IPs survive.
    let previously_managed: Vec<String> = std::fs::read_to_string(sidecar)
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_string)
        .collect();

    let mut base: Vec<String> = Vec::new();
    for line in original.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("ignoreip") {
            let rest = rest.trim_start().trim_start_matches('=').trim_start();
            for tok in rest.split_whitespace() {
                let tok = tok.to_string();
                if !previously_managed.contains(&tok) && !base.contains(&tok) {
                    base.push(tok);
                }
            }
        }
    }
    if base.is_empty() {
        base.push("127.0.0.1/8".into());
        base.push("::1".into());
    }

    let mut all = base.clone();
    for e in &entries {
        if !all.contains(e) {
            all.push(e.clone());
        }
    }
    let managed = format!("ignoreip = {}", all.join(" "));

    let mut out = String::new();
    let mut replaced = false;
    for line in original.lines() {
        if line.trim_start().starts_with("ignoreip") {
            out.push_str(&managed);
            out.push('\n');
            replaced = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !replaced {
        out = out.replacen("[DEFAULT]", &format!("[DEFAULT]\n{managed}"), 1);
    }

    if out != original {
        std::fs::write(path, out).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::write(sidecar, entries.join("\n") + "\n");
    let _ = std::process::Command::new("fail2ban-client")
        .arg("reload")
        .output();
    Ok(entries)
}
