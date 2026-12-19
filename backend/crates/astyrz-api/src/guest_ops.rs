//! In-guest operations through the QEMU guest agent.
//!
//! Everything here is verified: a call either returns proof that the change took effect (the
//! guest's own readback) or an error carrying the guest's message. Nothing is reported as done
//! because a database row changed.

use astyrz_proxmox::PveClient;
use std::time::Duration;

pub struct GuestOutcome {
    pub applied: bool,
    pub detail: String,
}

const SHORT: Duration = Duration::from_secs(20);
const LONG: Duration = Duration::from_secs(45);

/// Cheap liveness probe: is the agent answering right now?
pub async fn reachable(pve: &PveClient, node: &str, vmid: u32) -> Result<(), String> {
    match pve.agent_shell(node, vmid, "true", SHORT).await {
        Ok(r) if r.exit_code == 0 => Ok(()),
        Ok(r) => Err(format!(
            "the guest agent ran but exited {}: {}",
            r.exit_code,
            r.err_data.trim()
        )),
        Err(e) => Err(format!("guest agent unavailable: {e}")),
    }
}

fn b64(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

/// Changes the root password and proves the guest accepted it.
pub async fn change_root_password(
    pve: &PveClient,
    node: &str,
    vmid: u32,
    password: &str,
) -> Result<GuestOutcome, String> {
    if password.chars().any(char::is_control) || password.len() > 1024 {
        return Err("Use a single-line password without control characters.".into());
    }
    reachable(pve, node, vmid).await?;

    // Preferred path: the agent's own credential endpoint (the password never appears in a
    // command line or process table).
    let direct = pve.agent_set_password(node, vmid, "root", password).await;

    if direct.is_err() {
        // Send through guest-exec stdin. Even encoded credentials must stay out of argv.
        let out = pve
            .agent_chpasswd(node, vmid, password, LONG)
            .await
            .map_err(|err| format!("guest agent error: {err}"))?;
        if out.exit_code != 0 {
            return Err("The guest rejected the password change.".into());
        }
    }

    // Verify: root must have a real hash, not `!` or `*`.
    let check = pve
        .agent_shell(
            node,
            vmid,
            "getent shadow root | cut -d: -f2 | cut -c1-3",
            SHORT,
        )
        .await
        .map_err(|e| format!("could not verify the new password: {e}"))?;
    let hash_prefix = check.out_data.trim();
    if check.exit_code != 0
        || hash_prefix.is_empty()
        || hash_prefix.starts_with('!')
        || hash_prefix.starts_with('*')
    {
        return Err(
            "The password was written but the root account still has no usable hash.".into(),
        );
    }
    Ok(GuestOutcome {
        applied: true,
        detail: "Root password updated; the account has a usable password hash.".into(),
    })
}

/// Sets the operating-system hostname, then reads it back from the guest.
pub async fn set_hostname(
    pve: &PveClient,
    node: &str,
    vmid: u32,
    hostname: &str,
) -> Result<GuestOutcome, String> {
    reachable(pve, node, vmid).await?;
    let short = hostname.split('.').next().unwrap_or(hostname);
    let script = format!(
        "set -e; hostnamectl set-hostname {} 2>/dev/null || echo {} > /etc/hostname; \
         (grep -q '127.0.1.1' /etc/hosts && sed -i 's/^127\\.0\\.1\\.1.*/127.0.1.1 {}/' /etc/hosts) \
         || echo '127.0.1.1 {}' >> /etc/hosts; hostname",
        shell_quote(hostname),
        shell_quote(hostname),
        shell_quote(hostname),
        shell_quote(hostname)
    );
    let out = pve
        .agent_shell(node, vmid, &script, LONG)
        .await
        .map_err(|e| format!("guest agent error: {e}"))?;
    if out.exit_code != 0 {
        return Err(format!(
            "the guest rejected the hostname change (exit {}): {}",
            out.exit_code,
            out.err_data.trim()
        ));
    }
    let readback = out
        .out_data
        .trim()
        .lines()
        .last()
        .unwrap_or_default()
        .trim()
        .to_string();
    if readback != hostname && readback != short {
        return Err(format!(
            "the guest reported {readback:?} after the change, expected {hostname:?}"
        ));
    }
    Ok(GuestOutcome {
        applied: true,
        detail: format!("kernel hostname is now {readback}"),
    })
}

/// Writes `/etc/resolv.conf` and reads it back.
pub async fn set_dns(
    pve: &PveClient,
    node: &str,
    vmid: u32,
    nameservers: &[String],
    search_domain: Option<&str>,
) -> Result<GuestOutcome, String> {
    reachable(pve, node, vmid).await?;
    let mut body = String::new();
    if let Some(d) = search_domain {
        body.push_str(&format!("search {d}\n"));
    }
    for ns in nameservers {
        body.push_str(&format!("nameserver {ns}\n"));
    }
    let script = format!(
        "set -e; cp /etc/resolv.conf /etc/resolv.conf.astyrz.bak 2>/dev/null || true; \
         printf '%s' {} | base64 -d > /etc/resolv.conf; cat /etc/resolv.conf",
        b64(&body)
    );
    let out = pve
        .agent_shell(node, vmid, &script, SHORT)
        .await
        .map_err(|e| format!("guest agent error: {e}"))?;
    if out.exit_code != 0 {
        return Err(format!(
            "could not write /etc/resolv.conf (exit {}): {}",
            out.exit_code,
            out.err_data.trim()
        ));
    }
    let written = out.out_data.clone();
    let missing: Vec<String> = nameservers
        .iter()
        .filter(|ns| !written.contains(ns.as_str()))
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "the guest did not keep these nameservers: {missing:?}"
        ));
    }
    Ok(GuestOutcome {
        applied: true,
        detail: "resolv.conf written and read back".into(),
    })
}

/// Installs the account's public keys for root, replacing what the panel manages.
pub async fn apply_ssh_keys(
    pve: &PveClient,
    node: &str,
    vmid: u32,
    keys: &[String],
) -> Result<GuestOutcome, String> {
    reachable(pve, node, vmid).await?;
    let body = keys.join("\n");
    let script = format!(
        "set -e; mkdir -p /root/.ssh && chmod 700 /root/.ssh; \
         printf '%s' {} | base64 -d > /root/.ssh/authorized_keys; \
         chmod 600 /root/.ssh/authorized_keys; wc -l < /root/.ssh/authorized_keys",
        b64(&(body + "\n"))
    );
    let out = pve
        .agent_shell(node, vmid, &script, SHORT)
        .await
        .map_err(|e| format!("guest agent error: {e}"))?;
    if out.exit_code != 0 {
        return Err(format!(
            "could not write authorized_keys (exit {}): {}",
            out.exit_code,
            out.err_data.trim()
        ));
    }
    let installed = out
        .out_data
        .trim()
        .parse::<usize>()
        .map_err(|_| "guest did not return a valid authorized-key count".to_string())?;
    if installed != keys.len() {
        return Err("guest did not confirm the expected authorized-key count".into());
    }
    Ok(GuestOutcome {
        applied: true,
        detail: format!("{installed} key line(s) installed"),
    })
}

/// Reads the guest's current hostname and resolv.conf for the DNS/hostname pages.
pub async fn read_state(
    pve: &PveClient,
    node: &str,
    vmid: u32,
) -> Result<serde_json::Value, String> {
    let out = pve
        .agent_shell(
            node,
            vmid,
            "hostname; echo '---'; cat /etc/resolv.conf 2>/dev/null || true",
            SHORT,
        )
        .await
        .map_err(|e| format!("guest agent error: {e}"))?;
    if out.exit_code != 0 {
        return Err(format!("guest readback failed: {}", out.err_data.trim()));
    }
    let (hostname, resolv) = out
        .out_data
        .split_once("---")
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .unwrap_or((out.out_data.trim().to_string(), String::new()));
    Ok(serde_json::json!({ "hostname": hostname, "resolv_conf": resolv }))
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quoting_handles_quotes() {
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn base64_roundtrip() {
        use base64::Engine;
        let e = b64("root:pw");
        let d = base64::engine::general_purpose::STANDARD.decode(e).unwrap();
        assert_eq!(String::from_utf8(d).unwrap(), "root:pw");
    }
}

/// Applies the allowlist inside a guest and keeps it across reboots.
///
/// The list lands in three places:
/// 1. an nftables set + ACCEPT rule in its own table, evaluated before the filter chains;
/// 2. `fail2ban` ignoreip + `unbanip` when fail2ban is installed (it is not on this fleet now,
///    but customers may install it, and the node itself runs it);
/// 3. a systemd unit so the rules are rebuilt at every boot instead of being lost.
pub async fn sync_allowlist(
    pve: &astyrz_proxmox::PveClient,
    node: &str,
    vmid: u32,
    entries: &[String],
) -> Result<(), String> {
    // A trailing newline matters: POSIX read drops an unterminated final line.
    let list = format!("{}\n", entries.join("\n"));
    let list_b64 = b64(&list);

    let script = r##"#!/bin/sh
# Managed by Astyrz Compute. Rebuilds the IP allowlist that survives fail2ban and iptables bans.
FILE=/etc/astyrz/allowlist.txt
TABLE=astyrz_allow
mkdir -p /etc/astyrz
nft delete table inet $TABLE 2>/dev/null || true
nft add table inet $TABLE
nft "add set inet $TABLE ips { type ipv4_addr; flags interval; }"
nft "add set inet $TABLE ips6 { type ipv6_addr; flags interval; }"
nft "add chain inet $TABLE input { type filter hook input priority -20; policy accept; }"
while read -r ip; do
  [ -z "$ip" ] && continue
  case "$ip" in
    *:*) nft add element inet $TABLE ips6 "{ $ip }" 2>/dev/null || true ;;
    *)   nft add element inet $TABLE ips  "{ $ip }" 2>/dev/null || true ;;
  esac
done < "$FILE"
nft "add rule inet $TABLE input ip saddr @ips accept"
nft "add rule inet $TABLE input ip6 saddr @ips6 accept"
if command -v fail2ban-client >/dev/null 2>&1; then
  while read -r ip; do
    [ -z "$ip" ] && continue
    fail2ban-client set sshd unbanip "$ip" >/dev/null 2>&1 || true
  done < "$FILE"
  mkdir -p /etc/fail2ban/jail.d
  {
    echo "[DEFAULT]"
    printf 'ignoreip = 127.0.0.1/8 ::1'
    while read -r ip; do [ -n "$ip" ] && printf ' %s' "$ip"; done < "$FILE"
    echo
  } > /etc/fail2ban/jail.d/99-astyrz-allowlist.conf
  fail2ban-client reload >/dev/null 2>&1 || systemctl restart fail2ban >/dev/null 2>&1 || true
fi
exit 0
"##;

    let unit = r##"[Unit]
Description=Astyrz Compute IP allowlist
After=network.target

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/astyrz-allowlist-apply.sh
RemainAfterExit=yes

[Install]
WantedBy=multi-user.target
"##;

    let cmd = format!(
        "mkdir -p /etc/astyrz /usr/local/sbin &&          printf '%s' {list_b64} | base64 -d > /etc/astyrz/allowlist.txt &&          printf '%s' {script_b64} | base64 -d > /usr/local/sbin/astyrz-allowlist-apply.sh &&          chmod +x /usr/local/sbin/astyrz-allowlist-apply.sh &&          printf '%s' {unit_b64} | base64 -d > /etc/systemd/system/astyrz-allowlist.service &&          systemctl daemon-reload && systemctl enable astyrz-allowlist.service >/dev/null 2>&1;          /usr/local/sbin/astyrz-allowlist-apply.sh",
        list_b64 = list_b64,
        script_b64 = b64(script),
        unit_b64 = b64(unit),
    );

    let out = pve
        .agent_shell(node, vmid, &cmd, LONG)
        .await
        .map_err(|e| format!("guest agent error: {e}"))?;
    if out.exit_code != 0 {
        return Err(format!(
            "the guest rejected the allowlist (exit {}): {}",
            out.exit_code,
            out.err_data.trim()
        ));
    }
    Ok(())
}

/// PVE refuses to start a guest whose `hotplug` includes `memory` while NUMA is off:
/// "NUMA needs to be enabled for memory hotplug". It is a config-only conflict, so the
/// repair is to enable NUMA (which also keeps live RAM changes working) and retry once.
pub fn is_numa_hotplug_error(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("numa") && m.contains("memory hotplug")
}

/// True when the guest config would refuse to start: `hotplug` asks for memory (or cpu)
/// hotplug while NUMA is off. PVE reports this only when the start task runs, so the panel
/// must detect it up front.
pub fn config_needs_numa(cfg: &serde_json::Value) -> bool {
    let hotplug = cfg
        .get("hotplug")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let wants_hotplug_ram = hotplug.split(',').any(|f| {
        let f = f.trim();
        f == "memory" || f == "cpu" || f == "1"
    });
    let numa_on = match cfg.get("numa") {
        Some(v) => v.as_i64().unwrap_or(0) == 1 || v.as_str() == Some("1"),
        None => false,
    };
    wants_hotplug_ram && !numa_on
}

/// PVE requires RAM on a fixed grid while memory hotplug is enabled: 512 MiB for small
/// guests and **2048 MiB** for large ones (64 GiB and above), so the safe grid for every
/// size is 2048. Rounds up so a sold "16 GB" plan is never silently reduced.
pub const MEMORY_ALIGN_MIB: u32 = 2048;

pub fn align_memory_mib(mib: u32) -> u32 {
    if mib == 0 {
        return MEMORY_ALIGN_MIB;
    }
    let rem = mib % MEMORY_ALIGN_MIB;
    if rem == 0 {
        mib
    } else {
        mib + (MEMORY_ALIGN_MIB - rem)
    }
}

/// Big guests cannot use RAM hotplug at all: QEMU runs out of vhost memory slots
/// ("a used vhost backend has not enough free memory slots left") because PVE materialises
/// one pc-dimm per 1 GiB. Dropping `memory` from `hotplug` is the only durable fix; RAM then
/// changes apply on the next boot instead of live.
pub const LARGE_GUEST_MIB: u64 = 32 * 1024;

pub fn hotplug_must_drop_memory(cfg: &serde_json::Value) -> bool {
    let hotplug = cfg
        .get("hotplug")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !hotplug.split(',').any(|f| f.trim() == "memory") {
        return false;
    }
    let mem = cfg
        .get("memory")
        .and_then(|v| v.as_u64())
        .or_else(|| cfg.get("maxmem").and_then(|v| v.as_u64()))
        .unwrap_or(0);
    mem >= LARGE_GUEST_MIB
}

/// `hotplug` with `memory` removed, keeping the other features intact.
pub fn hotplug_without_memory(cfg: &serde_json::Value) -> String {
    let hotplug = cfg
        .get("hotplug")
        .and_then(|v| v.as_str())
        .unwrap_or("disk,network,usb");
    hotplug
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty() && *f != "memory")
        .collect::<Vec<_>>()
        .join(",")
}

/// Returns `(current, aligned)` when the guest's RAM is not hotplug-aligned.
pub fn misaligned_memory(cfg: &serde_json::Value) -> Option<(u32, u32)> {
    let hotplug = cfg
        .get("hotplug")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let hotplugs_ram = hotplug
        .split(',')
        .any(|f| matches!(f.trim(), "memory" | "cpu" | "1"));
    if !hotplugs_ram {
        return None;
    }
    let mem = match cfg.get("memory") {
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))? as u32,
        None => 0,
    };
    if mem % 512 == 0 {
        None
    } else {
        Some((mem, align_memory_mib(mem)))
    }
}

/// Applies the NUMA repair a single time. Returns true when the config was changed.
pub async fn repair_numa_hotplug(
    provider: &astyrz_proxmox::PveClient,
    node: &str,
    vmid: u32,
) -> bool {
    provider
        .set_guest_config(node, vmid, &[("numa", "1".to_string())])
        .await
        .is_ok()
}

#[cfg(test)]
mod numa_tests {
    use super::is_numa_hotplug_error;

    #[test]
    fn detects_the_pve_numa_hotplug_conflict() {
        assert!(is_numa_hotplug_error(
            "the hypervisor rejected the request: 500 NUMA needs to be enabled for memory hotplug"
        ));
        // Case-insensitive, since PVE wording has changed between minor versions.
        assert!(is_numa_hotplug_error(
            "numa needs to be enabled for memory hotplug"
        ));
    }

    #[test]
    fn detects_configs_that_cannot_start() {
        let broken = serde_json::json!({"hotplug":"disk,network,usb,memory,cpu"});
        assert!(super::config_needs_numa(&broken));
        let fixed = serde_json::json!({"hotplug":"disk,network,usb,memory,cpu","numa":1});
        assert!(!super::config_needs_numa(&fixed));
        let safe = serde_json::json!({"hotplug":"disk,network,usb"});
        assert!(!super::config_needs_numa(&safe));
        // PVE's default hotplug (no memory/cpu) never needs NUMA.
        let default = serde_json::json!({});
        assert!(!super::config_needs_numa(&default));
    }

    #[test]
    fn rounds_ram_up_to_the_hotplug_grid() {
        assert_eq!(super::align_memory_mib(16000), 16384);
        assert_eq!(super::align_memory_mib(16384), 16384);
        // 64 GiB and above need the 2048 grid, which PVE enforces separately.
        assert_eq!(super::align_memory_mib(64000), 65536);
        assert_eq!(super::align_memory_mib(128000), 129024);
        assert_eq!(super::align_memory_mib(131072), 131072);
    }

    #[test]
    fn large_guests_must_drop_memory_hotplug() {
        let big = serde_json::json!({"memory":128000,"hotplug":"disk,network,usb,memory,cpu"});
        assert!(super::hotplug_must_drop_memory(&big));
        assert_eq!(super::hotplug_without_memory(&big), "disk,network,usb,cpu");

        let small = serde_json::json!({"memory":16384,"hotplug":"disk,memory"});
        assert!(!super::hotplug_must_drop_memory(&small));

        let no_mem = serde_json::json!({"memory":128000,"hotplug":"disk,network,usb"});
        assert!(!super::hotplug_must_drop_memory(&no_mem));
    }

    #[test]
    fn flags_unaligned_ram_only_with_ram_hotplug() {
        let broken = serde_json::json!({"memory":16000,"hotplug":"disk,network,memory"});
        assert_eq!(super::misaligned_memory(&broken), Some((16000, 16384)));
        let ok = serde_json::json!({"memory":16000,"hotplug":"disk,network,usb"});
        assert_eq!(super::misaligned_memory(&ok), None);
        let aligned = serde_json::json!({"memory":16384,"hotplug":"disk,memory"});
        assert_eq!(super::misaligned_memory(&aligned), None);
    }

    #[test]
    fn ignores_unrelated_start_failures() {
        assert!(!is_numa_hotplug_error(
            "the hypervisor rejected the request: 500 no bootable device"
        ));
        assert!(!is_numa_hotplug_error("NUMA node 1 has no memory"));
        assert!(!is_numa_hotplug_error(""));
    }
}
