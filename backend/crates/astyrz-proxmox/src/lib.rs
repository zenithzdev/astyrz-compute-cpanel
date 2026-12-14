//! Proxmox VE provider.
//!
//! This crate is the only place that speaks to a hypervisor. It is written against the
//! Proxmox VE HTTP API (`/api2/json`) with an API token — never SSH, never `qm`, never a
//! shell. That is a hard rule of the product: a customer action must be visible in the
//! Proxmox task log, and must work when the API node is not the node we run on.
//!
//! `Hypervisor` is the abstraction the rest of the platform depends on. Proxmox is the only
//! implementation today; adding another means writing one more `impl` and nothing else.

pub mod client;
pub mod console;
pub mod error;
pub mod types;

use astyrz_core::power::PowerAction;
use async_trait::async_trait;

pub use client::PveClient;
pub use error::ProviderError;
pub use types::*;

/// A task handle returned by any long-running provider call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskHandle {
    pub upid: String,
    pub node: String,
}

impl TaskHandle {
    pub fn vmid(&self) -> Option<u32> {
        // UPID:node:pid:pstart:starttime:type:id:user:
        let parts: Vec<&str> = self.upid.split(':').collect();
        parts.get(6).and_then(|s| s.parse().ok())
    }
    pub fn kind(&self) -> Option<&str> {
        let parts: Vec<&str> = self.upid.split(':').collect();
        parts.get(5).copied()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskOutcome {
    Ok,
    /// Proxmox reported a failure (`exitstatus` other than OK).
    Failed(String),
    /// We stopped waiting; the task may still be running.
    TimedOut,
    /// The task disappeared (rotation/cleanup).
    Unknown,
}

/// Everything the control plane needs from a hypervisor.
///
/// Every method takes the node name explicitly: a `Hypervisor` handle is cluster-wide, so
/// "which node" is always a parameter and never implicit state.
#[async_trait]
pub trait Hypervisor: Send + Sync {
    async fn version(&self) -> Result<VersionInfo, ProviderError>;
    async fn nodes(&self) -> Result<Vec<NodeStatus>, ProviderError>;
    async fn node_status(&self, node: &str) -> Result<NodeStatusDetail, ProviderError>;
    async fn storages(&self, node: &str) -> Result<Vec<StorageInfo>, ProviderError>;

    async fn list_guests(&self, node: &str) -> Result<Vec<GuestSummary>, ProviderError>;
    async fn guest_status(&self, node: &str, vmid: u32) -> Result<GuestStatus, ProviderError>;
    async fn guest_config(&self, node: &str, vmid: u32) -> Result<GuestConfig, ProviderError>;

    async fn power(
        &self,
        node: &str,
        vmid: u32,
        action: PowerAction,
        timeout_secs: Option<u64>,
    ) -> Result<TaskHandle, ProviderError>;

    async fn set_resources(
        &self,
        node: &str,
        vmid: u32,
        vcpus: Option<u16>,
        memory_mib: Option<u32>,
    ) -> Result<Option<TaskHandle>, ProviderError>;

    async fn resize_disk(
        &self,
        node: &str,
        vmid: u32,
        disk: &str,
        target_gib: u32,
    ) -> Result<TaskHandle, ProviderError>;

    async fn snapshot(
        &self,
        node: &str,
        vmid: u32,
        name: &str,
        description: Option<&str>,
    ) -> Result<TaskHandle, ProviderError>;
    async fn delete_snapshot(
        &self,
        node: &str,
        vmid: u32,
        name: &str,
    ) -> Result<TaskHandle, ProviderError>;
    async fn rollback_snapshot(
        &self,
        node: &str,
        vmid: u32,
        name: &str,
    ) -> Result<TaskHandle, ProviderError>;
    async fn list_snapshots(
        &self,
        node: &str,
        vmid: u32,
    ) -> Result<Vec<SnapshotInfo>, ProviderError>;

    async fn backup(
        &self,
        node: &str,
        vmid: u32,
        storage: &str,
        mode: &str,
    ) -> Result<TaskHandle, ProviderError>;
    async fn list_backup_volumes(
        &self,
        node: &str,
        storage: &str,
    ) -> Result<Vec<BackupVolume>, ProviderError>;

    /// Restores an archive onto the existing VMID (`force` overwrites). The caller must have
    /// stopped the guest and confirmed with the user; this method performs no safety checks.
    async fn restore_backup(
        &self,
        node: &str,
        vmid: u32,
        volid: &str,
        storage: &str,
    ) -> Result<TaskHandle, ProviderError>;

    /// Destroys the guest and (optionally) its unreferenced disks. Used by reinstall,
    /// which rebuilds the guest from a template on the same VMID.
    async fn destroy_guest(
        &self,
        node: &str,
        vmid: u32,
        purge: bool,
    ) -> Result<TaskHandle, ProviderError>;

    async fn clone_guest(
        &self,
        node: &str,
        vmid: u32,
        new_vmid: u32,
        name: &str,
        full: bool,
    ) -> Result<TaskHandle, ProviderError>;

    async fn migrate_guest(
        &self,
        node: &str,
        vmid: u32,
        target: &str,
        online: bool,
    ) -> Result<TaskHandle, ProviderError>;

    async fn task_status(&self, node: &str, upid: &str) -> Result<TaskStatus, ProviderError>;
    async fn task_log(&self, node: &str, upid: &str) -> Result<Vec<String>, ProviderError>;
    async fn wait_for_task(
        &self,
        node: &str,
        upid: &str,
        timeout: std::time::Duration,
    ) -> Result<TaskOutcome, ProviderError>;

    async fn rrd(
        &self,
        node: &str,
        vmid: u32,
        timeframe: &str,
    ) -> Result<Vec<RrdPoint>, ProviderError>;
    async fn node_rrd(&self, node: &str, timeframe: &str) -> Result<Vec<RrdPoint>, ProviderError>;

    /// Short-lived VNC ticket for the browser console.
    async fn vnc_ticket(&self, node: &str, vmid: u32) -> Result<ConsoleTicket, ProviderError>;
}
