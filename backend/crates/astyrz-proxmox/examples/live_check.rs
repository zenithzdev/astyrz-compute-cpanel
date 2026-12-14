//! Live read-only check against a real Proxmox VE node.
//!
//! Run with:
//!   PVE_URL=https://127.0.0.1:8006 PVE_TOKEN_ID='root@pam!tok' PVE_TOKEN_SECRET=... \
//!   cargo run -p astyrz-proxmox --example live_check
//!
//! It only issues GET requests and one `vncproxy` POST for the console-ticket path (which
//! does not modify the guest). It never starts, stops or reconfigures anything.

use astyrz_core::power::{PowerAction, VmState};
use astyrz_proxmox::{Hypervisor, PveClient};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("PVE_URL").unwrap_or_else(|_| "https://127.0.0.1:8006".into());
    let token_id = std::env::var("PVE_TOKEN_ID")?;
    let token_secret = std::env::var("PVE_TOKEN_SECRET")?;

    let c = PveClient::new(&url, &token_id, &token_secret, false)?;

    let v = c.version().await?;
    println!("version      : {} (release {:?})", v.version, v.release);

    let nodes = c.nodes().await?;
    for n in &nodes {
        println!(
            "node         : {} status={} cores={} mem={}GiB",
            n.node,
            n.status,
            n.cores(),
            n.maxmem.unwrap_or(0) / 1024 / 1024 / 1024
        );
    }
    let node = nodes
        .first()
        .map(|n| n.node.clone())
        .unwrap_or_else(|| "zenith".to_string());

    let st = c.node_status(&node).await?;
    println!(
        "node status  : cpu={:.1}% mem={}GiB/{}GiB disk={}GiB/{}GiB pve={:?} cores={}",
        st.cpu.unwrap_or(0.0) * 100.0,
        st.mem_used() / 1024 / 1024 / 1024,
        st.mem_total() / 1024 / 1024 / 1024,
        st.disk_used() / 1024 / 1024 / 1024,
        st.disk_total() / 1024 / 1024 / 1024,
        st.pveversion,
        st.cores()
    );

    let storages = c.storages(&node).await?;
    for s in &storages {
        println!(
            "storage      : {} type={:?} content={:?} used={}GiB/{}GiB",
            s.storage,
            s.storage_type,
            s.content,
            s.used.unwrap_or(0) / 1024 / 1024 / 1024,
            s.total.unwrap_or(0) / 1024 / 1024 / 1024
        );
    }

    let guests = c.list_guests(&node).await?;
    println!("\n{} guests on {node}", guests.len());
    for g in &guests {
        let cfg = c.guest_config(&node, g.vmid).await.ok();
        let status = c.guest_status(&node, g.vmid).await.ok();
        println!(
            "  {:>5} {:<24} {:<8} vcpu={:<3} ram={:<6} disk={:<4} template={} state={:?}",
            g.vmid,
            g.name.clone().unwrap_or_default(),
            g.status,
            cfg.as_ref().map(|c| c.total_vcpus()).unwrap_or(0),
            cfg.as_ref()
                .map(|c| format!("{}M", c.memory.unwrap_or(0)))
                .unwrap_or_default(),
            cfg.as_ref()
                .and_then(|c| c
                    .disks
                    .iter()
                    .find(|(k, _)| k == "scsi0")
                    .map(|(_, s)| s.clone()))
                .unwrap_or_default(),
            g.is_template(),
            status.map(|s| s.state()).unwrap_or(VmState::Unknown)
        );
    }

    // Power-state machine must agree with reality for every guest.
    println!("\npower decisions (read-only):");
    for g in guests.iter().filter(|g| !g.is_template()).take(4) {
        for action in [
            PowerAction::Start,
            PowerAction::Shutdown,
            PowerAction::Reboot,
        ] {
            let st = c.guest_status(&node, g.vmid).await?.state();
            println!(
                "  vmid {} {:>8}: {:?}",
                g.vmid,
                action.as_str(),
                action.decide(st)
            );
        }
    }

    // RRD history for one guest, to prove the graphs have a real source.
    if let Some(g) = guests.iter().find(|g| !g.is_template()) {
        let pts = c.rrd(&node, g.vmid, "hour").await?;
        println!("\nrrd vmid {} : {:?} points", g.vmid, pts.len());
        if let Some(p) = pts.last() {
            println!(
                "  last: t={:?} cpu={:?} mem={:?} maxmem={:?} netin={:?} netout={:?}",
                p.time, p.cpu, p.mem, p.maxmem, p.netin, p.netout
            );
        }
    }

    // Console ticket: proves the noVNC path can mint credentials. Does not open a session.
    if let Some(g) = guests
        .iter()
        .find(|g| g.status == "running" && !g.is_template())
    {
        match c.vnc_ticket(&node, g.vmid).await {
            Ok(t) => println!("\nconsole ticket for {}: {}", g.vmid, t.redacted()),
            Err(e) => println!("\nconsole ticket for {} failed: {e}", g.vmid),
        }
    }

    // Task list round trip (read a task we just caused nothing of).
    let _ = c.list_snapshots(&node, guests[0].vmid).await;
    println!(
        "\nwait_for_task sanity: {:?}",
        c.task_status(&node, "UPID:none").await.is_err()
    );

    println!("\nlive check complete (read-only, nothing modified)");
    Ok(())
}
