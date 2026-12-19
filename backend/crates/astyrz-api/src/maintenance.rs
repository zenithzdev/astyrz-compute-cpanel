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
        .map_err(|_| "The node provider is unavailable.".to_string())?;
    let guests = astyrz_proxmox::Hypervisor::list_guests(provider.as_ref(), &node.name)
        .await
        .map_err(|e| e.public_message().to_string())?;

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
                sweep
                    .failed
                    .push(json!({ "vmid": vmid, "error": e.public_message() }));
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
                    .push(json!({ "vmid": vmid, "error": e.public_message() })),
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
                    .push(json!({ "vmid": vmid, "error": e.public_message() })),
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
            sweep.repaired.push(json!({ "vmid": vmid, "fixes": fixes }));
        }
    }

    Ok(sweep)
}
