//! Row types. These mirror the schema in `migrations/`; `sqlx::FromRow` maps them from
//! runtime queries, so nothing here needs a live database at compile time.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub email_verified_at: Option<DateTime<Utc>>,
    pub password_hash: String,
    pub role: String,
    pub status: String,
    pub display_name: Option<String>,
    pub company: Option<String>,
    pub plan_id: Option<Uuid>,
    pub totp_secret_enc: Option<Vec<u8>>,
    pub totp_enabled: bool,
    pub failed_logins: i32,
    pub locked_until: Option<DateTime<Utc>>,
    pub last_login_at: Option<DateTime<Utc>>,
    pub timezone: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl User {
    pub fn is_active(&self) -> bool {
        self.status == "active"
    }
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

/// A user row without the secrets, for anything that leaves the process.
#[derive(Debug, Clone, Serialize)]
pub struct UserPublic {
    pub id: Uuid,
    pub email: String,
    pub role: String,
    pub status: String,
    pub display_name: Option<String>,
    pub company: Option<String>,
    pub plan_id: Option<Uuid>,
    pub totp_enabled: bool,
    pub email_verified: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl From<&User> for UserPublic {
    fn from(u: &User) -> Self {
        Self {
            id: u.id,
            email: u.email.clone(),
            role: u.role.clone(),
            status: u.status.clone(),
            display_name: u.display_name.clone(),
            company: u.company.clone(),
            plan_id: u.plan_id,
            totp_enabled: u.totp_enabled,
            email_verified: u.email_verified_at.is_some(),
            last_login_at: u.last_login_at,
            created_at: u.created_at,
        }
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct SessionRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub csrf_token: String,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub role: String,
    pub status: String,
}

#[derive(Debug, Clone, FromRow)]
pub struct ApiTokenRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub role: String,
    pub status: String,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct SshKeyRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub public_key: String,
    pub fingerprint: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct LoginEventRow {
    pub id: i64,
    pub email: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub success: bool,
    pub reason: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct Node {
    pub id: Uuid,
    pub name: String,
    pub api_url: String,
    pub api_token_id: String,
    pub api_token_secret: Vec<u8>,
    pub tls_verify: bool,
    pub enabled: bool,
    pub status: String,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub pve_version: Option<String>,
    pub cpu_cores: Option<i32>,
    pub memory_bytes: Option<i64>,
    pub storage_bytes: Option<i64>,
    pub storage_used_bytes: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Node as shown to the API — no secret, no token id.
#[derive(Debug, Clone, Serialize)]
pub struct NodePublic {
    pub id: Uuid,
    pub name: String,
    pub api_url: String,
    pub tls_verify: bool,
    pub enabled: bool,
    pub status: String,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub pve_version: Option<String>,
    pub cpu_cores: Option<i32>,
    pub memory_bytes: Option<i64>,
    pub storage_bytes: Option<i64>,
    pub storage_used_bytes: Option<i64>,
}

impl From<&Node> for NodePublic {
    fn from(n: &Node) -> Self {
        Self {
            id: n.id,
            name: n.name.clone(),
            api_url: n.api_url.clone(),
            tls_verify: n.tls_verify,
            enabled: n.enabled,
            status: n.status.clone(),
            last_seen_at: n.last_seen_at,
            pve_version: n.pve_version.clone(),
            cpu_cores: n.cpu_cores,
            memory_bytes: n.memory_bytes,
            storage_bytes: n.storage_bytes,
            storage_used_bytes: n.storage_used_bytes,
        }
    }
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Vm {
    pub id: Uuid,
    pub node_id: Uuid,
    pub vmid: i32,
    pub customer_id: Option<Uuid>,
    pub plan_id: Option<Uuid>,
    pub name: String,
    pub hostname: Option<String>,
    pub state: String,
    pub last_status_at: Option<DateTime<Utc>>,
    pub vcpus: i32,
    pub memory_mib: i32,
    pub disk_gib: i32,
    pub ostemplate: Option<String>,
    pub imported_from: Option<String>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Joined from `nodes`, convenient for constructing provider calls.
    pub node_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VmPublic {
    pub id: Uuid,
    pub vmid: i32,
    pub node_id: Uuid,
    pub node_name: Option<String>,
    pub name: String,
    pub hostname: Option<String>,
    pub state: String,
    pub vcpus: i32,
    pub memory_mib: i32,
    pub disk_gib: i32,
    pub ostemplate: Option<String>,
    pub customer_id: Option<Uuid>,
    pub last_status_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl From<&Vm> for VmPublic {
    fn from(v: &Vm) -> Self {
        Self {
            id: v.id,
            vmid: v.vmid,
            node_id: v.node_id,
            node_name: v.node_name.clone(),
            name: v.name.clone(),
            hostname: v.hostname.clone(),
            state: v.state.clone(),
            vcpus: v.vcpus,
            memory_mib: v.memory_mib,
            disk_gib: v.disk_gib,
            ostemplate: v.ostemplate.clone(),
            customer_id: v.customer_id,
            last_status_at: v.last_status_at,
            created_at: v.created_at,
        }
    }
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct VmIp {
    pub id: Uuid,
    pub vm_id: Uuid,
    pub address: String,
    pub prefix_len: i16,
    pub family: i16,
    pub is_primary: bool,
    pub gateway: Option<String>,
    pub rdns: Option<String>,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Plan {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub cpu_cores: Option<i32>,
    pub ram_mib: Option<i32>,
    pub disk_gib: Option<i32>,
    pub bandwidth_mbps: Option<i32>,
    pub ipv4_count: Option<i32>,
    pub ipv6_count: Option<i32>,
    pub max_vms: Option<i32>,
    pub snapshot_limit: Option<i32>,
    pub backup_limit: Option<i32>,
    pub price_cents: i32,
    pub currency: String,
    pub is_active: bool,
}

impl Plan {
    pub fn limits(&self) -> astyrz_core::quota::PlanLimits {
        astyrz_core::quota::PlanLimits {
            max_vms: self.max_vms.map(|v| v.max(0) as u32),
            max_cores: self.cpu_cores.map(|v| v.max(0) as u16),
            max_ram_mib: self.ram_mib.map(|v| v.max(0) as u32),
            max_disk_gib: self.disk_gib.map(|v| v.max(0) as u32),
            max_snapshots: self.snapshot_limit.map(|v| v.max(0) as u32),
            max_backups: self.backup_limit.map(|v| v.max(0) as u32),
            ipv4_count: self.ipv4_count.map(|v| v.max(0) as u32),
            ipv6_count: self.ipv6_count.map(|v| v.max(0) as u32),
            bandwidth_mbps: self.bandwidth_mbps.map(|v| v.max(0) as u32),
        }
    }
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct OperationRow {
    pub id: Uuid,
    pub kind: String,
    pub vm_id: Option<Uuid>,
    pub node_id: Option<Uuid>,
    pub customer_id: Option<Uuid>,
    pub state: String,
    pub attempts: i32,
    pub max_attempts: i32,
    pub idempotency_key: Option<String>,
    pub pve_upid: Option<String>,
    pub payload: serde_json::Value,
    pub result: Option<serde_json::Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct SnapshotRow {
    pub id: Uuid,
    pub vm_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub snaptime: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct BackupRow {
    pub id: Uuid,
    pub vm_id: Uuid,
    pub storage: String,
    pub volid: Option<String>,
    pub size_bytes: Option<i64>,
    pub status: String,
    pub kind: String,
    pub operation_id: Option<Uuid>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct AuditRow {
    pub id: i64,
    pub actor_id: Option<Uuid>,
    pub actor_role: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub ip: Option<String>,
    pub request_id: Option<String>,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Announcement {
    pub id: Uuid,
    pub title: String,
    pub body: String,
    pub level: String,
    pub published_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct OsTemplate {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub family: String,
    pub pve_vmid: Option<i32>,
    pub node_id: Option<Uuid>,
    pub requires_cloudinit: bool,
    pub min_disk_gib: i32,
    pub is_active: bool,
    pub sort_order: i32,
    pub notes: Option<String>,
    /// linux | windows | bsd — drives how the executor configures the guest.
    pub os_type: String,
    pub arch: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageSummary {
    pub vms: u32,
    pub cores: u32,
    pub ram_mib: u32,
    pub disk_gib: u32,
    pub snapshots: u32,
    pub backups: u32,
    pub ipv4: u32,
    pub ipv6: u32,
}

impl UsageSummary {
    pub fn to_quota_usage(&self) -> astyrz_core::quota::Usage {
        astyrz_core::quota::Usage {
            vms: self.vms,
            cores: self.cores,
            ram_mib: self.ram_mib,
            disk_gib: self.disk_gib,
            snapshots: self.snapshots,
            backups: self.backups,
            ipv4: self.ipv4,
            ipv6: self.ipv6,
        }
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AllowlistEntry {
    pub id: Uuid,
    pub vm_id: Uuid,
    /// Rendered as text so both bare IPs and CIDR ranges round-trip unchanged.
    pub cidr: String,
    pub note: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}
