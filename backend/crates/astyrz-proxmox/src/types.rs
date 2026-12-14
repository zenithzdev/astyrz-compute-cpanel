//! Wire types for the Proxmox VE API.
//!
//! Only the fields the panel actually uses are modelled; everything else is ignored by
//! serde. Proxmox returns numbers as strings in some places (`maxmem`, `cores`) and as
//! numbers in others, so the deserialisers here are deliberately tolerant.

use astyrz_core::power::VmState;
use serde::{Deserialize, Deserializer, Serialize};

fn de_u64_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| match v {
        serde_json::Value::Number(n) => n.as_u64().or_else(|| n.as_f64().map(|f| f as u64)),
        serde_json::Value::String(s) => s.parse().ok(),
        _ => None,
    }))
}

fn de_u32_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Ok(de_u64_opt(d)?.map(|v| v.min(u64::from(u32::MAX)) as u32))
}

fn de_f64_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.parse().ok(),
        _ => None,
    }))
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionInfo {
    pub version: String,
    #[serde(default)]
    pub release: Option<String>,
    #[serde(default)]
    pub repoid: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NodeStatus {
    pub status: String,
    #[serde(default)]
    pub node: String,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxcpu: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxmem: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub mem: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxdisk: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub disk: Option<u64>,
    #[serde(default, deserialize_with = "de_f64_opt")]
    pub cpu: Option<f64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub uptime: Option<u64>,
    #[serde(default)]
    pub pveversion: Option<String>,
}

impl NodeStatus {
    pub fn cores(&self) -> u16 {
        self.maxcpu.unwrap_or(0).min(u64::from(u16::MAX)) as u16
    }
}

/// `/nodes/{node}/status` — the detailed view, which is shaped differently from the list
/// endpoint (`memory` and `cpuinfo` are nested objects here).
#[derive(Debug, Clone, Deserialize)]
pub struct NodeStatusDetail {
    #[serde(default, deserialize_with = "de_f64_opt")]
    pub cpu: Option<f64>,
    #[serde(default)]
    pub memory: Option<MemoryInfo>,
    #[serde(default)]
    pub swap: Option<MemoryInfo>,
    #[serde(default)]
    pub rootfs: Option<MemoryInfo>,
    #[serde(default)]
    pub cpuinfo: Option<CpuInfo>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub uptime: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub idle: Option<u64>,
    #[serde(default)]
    pub pveversion: Option<String>,
    #[serde(default)]
    pub loadavg: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MemoryInfo {
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub total: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub used: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub free: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub available: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CpuInfo {
    #[serde(default, deserialize_with = "de_u32_opt")]
    pub cores: Option<u32>,
    #[serde(default, deserialize_with = "de_u32_opt")]
    pub cpus: Option<u32>,
    #[serde(default, deserialize_with = "de_u32_opt")]
    pub sockets: Option<u32>,
    #[serde(default)]
    pub model: Option<String>,
}

impl NodeStatusDetail {
    pub fn cores(&self) -> u16 {
        self.cpuinfo
            .as_ref()
            .and_then(|c| c.cpus.or(c.cores))
            .unwrap_or(0)
            .min(u32::from(u16::MAX)) as u16
    }
    pub fn mem_total(&self) -> u64 {
        self.memory.as_ref().and_then(|m| m.total).unwrap_or(0)
    }
    pub fn mem_used(&self) -> u64 {
        self.memory.as_ref().and_then(|m| m.used).unwrap_or(0)
    }
    pub fn disk_total(&self) -> u64 {
        self.rootfs.as_ref().and_then(|m| m.total).unwrap_or(0)
    }
    pub fn disk_used(&self) -> u64 {
        self.rootfs.as_ref().and_then(|m| m.used).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct StorageInfo {
    pub storage: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub total: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub used: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub avail: Option<u64>,
    #[serde(default)]
    pub active: Option<u8>,
    #[serde(default)]
    pub shared: Option<u8>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default, rename = "type")]
    pub storage_type: Option<String>,
}

impl StorageInfo {
    pub fn supports(&self, what: &str) -> bool {
        self.content
            .as_deref()
            .map(|c| c.split(',').any(|p| p == what))
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GuestSummary {
    pub vmid: u32,
    #[serde(default)]
    pub name: Option<String>,
    pub status: String,
    #[serde(default, deserialize_with = "de_u32_opt")]
    pub maxcpu: Option<u32>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxmem: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxdisk: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub uptime: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub mem: Option<u64>,
    #[serde(default, deserialize_with = "de_f64_opt")]
    pub cpu: Option<f64>,
    #[serde(default)]
    pub template: Option<u8>,
    /// PVE marks a guest that is being cloned/migrated/locked here.
    #[serde(default)]
    pub lock: Option<String>,
}

impl GuestSummary {
    pub fn is_template(&self) -> bool {
        self.template.unwrap_or(0) == 1
    }
    pub fn state(&self) -> VmState {
        match self.status.as_str() {
            "running" => VmState::Running,
            "stopped" => VmState::Stopped,
            _ => VmState::Unknown,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GuestStatus {
    pub status: String,
    #[serde(default)]
    pub qmpstatus: Option<String>,
    #[serde(default)]
    pub vmid: Option<u32>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub lock: Option<String>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub uptime: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxmem: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub mem: Option<u64>,
    #[serde(default, deserialize_with = "de_u32_opt")]
    pub cpus: Option<u32>,
    #[serde(default, deserialize_with = "de_f64_opt")]
    pub cpu: Option<f64>,
    /// Present when the guest was suspended to disk (`qm suspend --todisk`).
    #[serde(default)]
    pub suspended: Option<u8>,
}

impl GuestStatus {
    pub fn state(&self) -> VmState {
        if self.suspended.unwrap_or(0) == 1 {
            return VmState::Suspended;
        }
        match self.status.as_str() {
            "running" => {
                if self.qmpstatus.as_deref() == Some("paused") {
                    VmState::Paused
                } else {
                    VmState::Running
                }
            }
            "stopped" => VmState::Stopped,
            _ => VmState::Unknown,
        }
    }
}

/// The subset of `qemu/{vmid}/config` the panel reads. Proxmox returns a flat map with
/// string values (disk sizes are like `"50G"`), so parsing is explicit.
#[derive(Debug, Clone, Default, Serialize)]
pub struct GuestConfig {
    pub name: Option<String>,
    pub cores: Option<u32>,
    pub sockets: Option<u32>,
    pub memory: Option<u32>,
    pub balloon: Option<u32>,
    pub ostype: Option<String>,
    pub boot: Option<String>,
    pub onboot: Option<bool>,
    pub agent: Option<bool>,
    pub scsihw: Option<String>,
    pub net0: Option<String>,
    pub locks: Option<String>,
    /// disk key -> size string as Proxmox reports it (e.g. `scsi0` -> `50G`).
    pub disks: Vec<(String, String)>,
    pub raw: serde_json::Value,
}

impl GuestConfig {
    pub fn total_vcpus(&self) -> u32 {
        self.cores.unwrap_or(1) * self.sockets.unwrap_or(1)
    }
    pub fn memory_gib(&self) -> u32 {
        self.memory.unwrap_or(0) / 1024
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TaskStatus {
    pub status: String,
    #[serde(default)]
    pub exitstatus: Option<String>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub starttime: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub endtime: Option<u64>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub upid: Option<String>,
}

impl TaskStatus {
    pub fn is_finished(&self) -> bool {
        self.status == "stopped"
    }
    pub fn succeeded(&self) -> bool {
        self.exitstatus.as_deref() == Some("OK")
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SnapshotInfo {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub snaptime: Option<u64>,
    #[serde(default)]
    pub parent: Option<String>,
    /// `current` marks the live state row that Proxmox returns alongside real snapshots.
    #[serde(skip)]
    pub is_current: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BackupVolume {
    pub volid: String,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub size: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub ctime: Option<u64>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub vmid: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RrdPoint {
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub time: Option<u64>,
    #[serde(default, deserialize_with = "de_f64_opt")]
    pub cpu: Option<f64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub mem: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxmem: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub netin: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub netout: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub diskread: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub diskwrite: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxcpu: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub disk: Option<u64>,
    #[serde(default, deserialize_with = "de_u64_opt")]
    pub maxdisk: Option<u64>,
}

/// Console credentials. `ticket` is a Proxmox VNC ticket — it is bound to one VM and expires
/// on its own; it is never exposed to a customer, only held by the proxy.
#[derive(Debug, Clone)]
pub struct ConsoleTicket {
    pub ticket: String,
    /// VNC protocol password for this session (Proxmox only returns it with `websocket=1`).
    pub password: Option<String>,
    pub port: String,
    pub user: String,
    pub node: String,
    pub vmid: u32,
    /// WebSocket path + query for `wss://<node>:8006/...`.
    pub websocket_path: String,
}

impl ConsoleTicket {
    /// Never let a ticket reach a log line intact.
    pub fn redacted(&self) -> String {
        let head: String = self.ticket.chars().take(12).collect();
        format!(
            "{}…({} chars) node={} vmid={} port={}",
            head,
            self.ticket.len(),
            self.node,
            self.vmid,
            self.port
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_maxcpu_parses_from_string_or_number() {
        let a: NodeStatus = serde_json::from_str(r#"{"status":"online","maxcpu":20}"#).unwrap();
        assert_eq!(a.cores(), 20);
        let b: NodeStatus = serde_json::from_str(r#"{"status":"online","maxcpu":"20"}"#).unwrap();
        assert_eq!(b.cores(), 20);
        let c: NodeStatus = serde_json::from_str(r#"{"status":"online"}"#).unwrap();
        assert_eq!(c.cores(), 0);
    }

    #[test]
    fn guest_status_maps_to_domain_state() {
        let run: GuestStatus =
            serde_json::from_str(r#"{"status":"running","qmpstatus":"running"}"#).unwrap();
        assert_eq!(run.state(), VmState::Running);

        let paused: GuestStatus =
            serde_json::from_str(r#"{"status":"running","qmpstatus":"paused"}"#).unwrap();
        assert_eq!(paused.state(), VmState::Paused);

        let stopped: GuestStatus = serde_json::from_str(r#"{"status":"stopped"}"#).unwrap();
        assert_eq!(stopped.state(), VmState::Stopped);

        let suspended: GuestStatus =
            serde_json::from_str(r#"{"status":"stopped","suspended":1}"#).unwrap();
        assert_eq!(suspended.state(), VmState::Suspended);

        let weird: GuestStatus = serde_json::from_str(r#"{"status":"unknownish"}"#).unwrap();
        assert_eq!(weird.state(), VmState::Unknown);
    }

    #[test]
    fn storage_content_is_parsed_as_a_set() {
        let s: StorageInfo = serde_json::from_str(
            r#"{"storage":"local-lvm","content":"images,rootdir","total":100,"used":50}"#,
        )
        .unwrap();
        assert!(s.supports("images"));
        assert!(s.supports("rootdir"));
        assert!(!s.supports("backup"));
    }

    #[test]
    fn task_status_recognises_completion() {
        let t: TaskStatus =
            serde_json::from_str(r#"{"status":"stopped","exitstatus":"OK"}"#).unwrap();
        assert!(t.is_finished());
        assert!(t.succeeded());

        let f: TaskStatus = serde_json::from_str(
            r#"{"status":"stopped","exitstatus":"cannot start VM 999 - not running"}"#,
        )
        .unwrap();
        assert!(f.is_finished());
        assert!(!f.succeeded());
    }

    #[test]
    fn console_ticket_redacts() {
        let t = ConsoleTicket {
            ticket: "PVEVC:0123456789abcdef".into(),
            password: Some("vnc-pass".into()),
            port: "5900".into(),
            user: "root@pam".into(),
            node: "zenith".into(),
            vmid: 102,
            websocket_path: "/x".into(),
        };
        let r = t.redacted();
        assert!(r.contains("PVEVC:0123"));
        assert!(!r.contains("0123456789abcdef"));
    }

    #[test]
    fn upid_parsing() {
        let upid = "UPID:zenith:0009C1A2:01234567:6755ABCD:qmstart:102:root@pam:";
        let h = crate::TaskHandle {
            upid: upid.to_string(),
            node: "zenith".into(),
        };
        assert_eq!(h.vmid(), Some(102));
        assert_eq!(h.kind(), Some("qmstart"));
    }
}
