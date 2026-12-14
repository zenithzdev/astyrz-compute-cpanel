//! Quota arithmetic. Enforced on the backend for every mutating path — the frontend
//! checks are cosmetic and are never trusted.

use serde::{Deserialize, Serialize};

/// Limits granted by a plan. `None` means unlimited for that dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanLimits {
    pub max_vms: Option<u32>,
    pub max_cores: Option<u16>,
    pub max_ram_mib: Option<u32>,
    pub max_disk_gib: Option<u32>,
    pub max_snapshots: Option<u32>,
    pub max_backups: Option<u32>,
    pub ipv4_count: Option<u32>,
    pub ipv6_count: Option<u32>,
    pub bandwidth_mbps: Option<u32>,
}

impl PlanLimits {
    /// A plan with no limits at all (used by admin-created VMs).
    pub const UNLIMITED: PlanLimits = PlanLimits {
        max_vms: None,
        max_cores: None,
        max_ram_mib: None,
        max_disk_gib: None,
        max_snapshots: None,
        max_backups: None,
        ipv4_count: None,
        ipv6_count: None,
        bandwidth_mbps: None,
    };

    pub fn unlimited() -> Self {
        Self::UNLIMITED
    }
}

/// What the tenant is using right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Usage {
    pub vms: u32,
    pub cores: u32,
    pub ram_mib: u32,
    pub disk_gib: u32,
    pub snapshots: u32,
    pub backups: u32,
    pub ipv4: u32,
    pub ipv6: u32,
}

/// What a new or resized resource would add (or remove, with unsigned saturation guarded
/// by the caller).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct QuotaRequest {
    pub vms: u32,
    pub cores: u32,
    pub ram_mib: u32,
    pub disk_gib: u32,
    pub snapshots: u32,
    pub backups: u32,
    pub ipv4: u32,
    pub ipv6: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuotaViolation {
    Vms {
        current: u32,
        adding: u32,
        limit: u32,
    },
    Cores {
        current: u32,
        adding: u32,
        limit: u32,
    },
    Ram {
        current: u32,
        adding: u32,
        limit: u32,
    },
    Disk {
        current: u32,
        adding: u32,
        limit: u32,
    },
    Snapshots {
        current: u32,
        adding: u32,
        limit: u32,
    },
    Backups {
        current: u32,
        adding: u32,
        limit: u32,
    },
    Ipv4 {
        current: u32,
        adding: u32,
        limit: u32,
    },
    Ipv6 {
        current: u32,
        adding: u32,
        limit: u32,
    },
}

impl QuotaViolation {
    /// Stable machine code for the API error body.
    pub fn code(&self) -> &'static str {
        match self {
            QuotaViolation::Vms { .. } => "QUOTA_VMS",
            QuotaViolation::Cores { .. } => "QUOTA_CORES",
            QuotaViolation::Ram { .. } => "QUOTA_RAM",
            QuotaViolation::Disk { .. } => "QUOTA_DISK",
            QuotaViolation::Snapshots { .. } => "QUOTA_SNAPSHOTS",
            QuotaViolation::Backups { .. } => "QUOTA_BACKUPS",
            QuotaViolation::Ipv4 { .. } => "QUOTA_IPV4",
            QuotaViolation::Ipv6 { .. } => "QUOTA_IPV6",
        }
    }

    pub fn message(&self) -> String {
        let (what, current, adding, limit) = match self {
            QuotaViolation::Vms {
                current,
                adding,
                limit,
            } => ("VM count", current, adding, limit),
            QuotaViolation::Cores {
                current,
                adding,
                limit,
            } => ("CPU cores", current, adding, limit),
            QuotaViolation::Ram {
                current,
                adding,
                limit,
            } => ("RAM (MiB)", current, adding, limit),
            QuotaViolation::Disk {
                current,
                adding,
                limit,
            } => ("disk (GiB)", current, adding, limit),
            QuotaViolation::Snapshots {
                current,
                adding,
                limit,
            } => ("snapshots", current, adding, limit),
            QuotaViolation::Backups {
                current,
                adding,
                limit,
            } => ("backups", current, adding, limit),
            QuotaViolation::Ipv4 {
                current,
                adding,
                limit,
            } => ("IPv4 addresses", current, adding, limit),
            QuotaViolation::Ipv6 {
                current,
                adding,
                limit,
            } => ("IPv6 addresses", current, adding, limit),
        };
        format!("This plan allows {limit} {what}; you use {current} and requested {adding} more.")
    }
}

fn over(current: u32, adding: u32, limit: Option<u32>) -> bool {
    match limit {
        None => false,
        Some(l) => current.saturating_add(adding) > l,
    }
}

/// Returns every violation, not just the first, so the UI can show all of them at once.
pub fn check(limits: PlanLimits, usage: Usage, req: QuotaRequest) -> Vec<QuotaViolation> {
    let mut v = Vec::new();
    if over(usage.vms, req.vms, limits.max_vms) {
        v.push(QuotaViolation::Vms {
            current: usage.vms,
            adding: req.vms,
            limit: limits.max_vms.unwrap_or(0),
        });
    }
    if over(usage.cores, req.cores, limits.max_cores.map(u32::from)) {
        v.push(QuotaViolation::Cores {
            current: usage.cores,
            adding: req.cores,
            limit: u32::from(limits.max_cores.unwrap_or(0)),
        });
    }
    if over(usage.ram_mib, req.ram_mib, limits.max_ram_mib) {
        v.push(QuotaViolation::Ram {
            current: usage.ram_mib,
            adding: req.ram_mib,
            limit: limits.max_ram_mib.unwrap_or(0),
        });
    }
    if over(usage.disk_gib, req.disk_gib, limits.max_disk_gib) {
        v.push(QuotaViolation::Disk {
            current: usage.disk_gib,
            adding: req.disk_gib,
            limit: limits.max_disk_gib.unwrap_or(0),
        });
    }
    if over(usage.snapshots, req.snapshots, limits.max_snapshots) {
        v.push(QuotaViolation::Snapshots {
            current: usage.snapshots,
            adding: req.snapshots,
            limit: limits.max_snapshots.unwrap_or(0),
        });
    }
    if over(usage.backups, req.backups, limits.max_backups) {
        v.push(QuotaViolation::Backups {
            current: usage.backups,
            adding: req.backups,
            limit: limits.max_backups.unwrap_or(0),
        });
    }
    if over(usage.ipv4, req.ipv4, limits.ipv4_count) {
        v.push(QuotaViolation::Ipv4 {
            current: usage.ipv4,
            adding: req.ipv4,
            limit: limits.ipv4_count.unwrap_or(0),
        });
    }
    if over(usage.ipv6, req.ipv6, limits.ipv6_count) {
        v.push(QuotaViolation::Ipv6 {
            current: usage.ipv6,
            adding: req.ipv6,
            limit: limits.ipv6_count.unwrap_or(0),
        });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> PlanLimits {
        PlanLimits {
            max_vms: Some(2),
            max_cores: Some(8),
            max_ram_mib: Some(16_000),
            max_disk_gib: Some(200),
            max_snapshots: Some(3),
            max_backups: Some(2),
            ipv4_count: Some(1),
            ipv6_count: Some(8),
            bandwidth_mbps: Some(1000),
        }
    }

    #[test]
    fn under_limit_passes() {
        let u = Usage {
            vms: 1,
            cores: 4,
            ram_mib: 8_000,
            disk_gib: 100,
            ..Default::default()
        };
        let r = QuotaRequest {
            vms: 1,
            cores: 4,
            ram_mib: 8_000,
            disk_gib: 100,
            ..Default::default()
        };
        assert!(check(plan(), u, r).is_empty());
    }

    #[test]
    fn exactly_at_limit_passes() {
        let u = Usage {
            vms: 1,
            cores: 4,
            ram_mib: 8_000,
            disk_gib: 100,
            ..Default::default()
        };
        let r = QuotaRequest {
            vms: 1,
            cores: 4,
            ram_mib: 8_000,
            disk_gib: 100,
            ..Default::default()
        };
        assert!(
            check(plan(), u, r).is_empty(),
            "2/2 VMs and 8/8 cores must be allowed"
        );
    }

    #[test]
    fn one_over_fails() {
        let u = Usage {
            vms: 2,
            cores: 4,
            ram_mib: 0,
            disk_gib: 0,
            ..Default::default()
        };
        let r = QuotaRequest {
            vms: 1,
            ..Default::default()
        };
        assert_eq!(check(plan(), u, r).len(), 1);
    }

    #[test]
    fn reports_every_violation_not_just_the_first() {
        let u = Usage {
            vms: 5,
            cores: 32,
            ram_mib: 64_000,
            disk_gib: 400,
            ..Default::default()
        };
        let r = QuotaRequest {
            vms: 1,
            cores: 1,
            ram_mib: 1,
            disk_gib: 1,
            ..Default::default()
        };
        assert_eq!(check(plan(), u, r).len(), 4);
    }

    #[test]
    fn unlimited_plan_never_violates() {
        let u = Usage {
            vms: 9999,
            cores: 9999,
            ram_mib: u32::MAX,
            disk_gib: 9999,
            ..Default::default()
        };
        let r = QuotaRequest {
            vms: 9999,
            cores: 9999,
            ram_mib: u32::MAX,
            disk_gib: 9999,
            ..Default::default()
        };
        assert!(check(PlanLimits::unlimited(), u, r).is_empty());
    }

    #[test]
    fn violation_messages_are_readable() {
        let v = QuotaViolation::Ram {
            current: 8_000,
            adding: 8_000,
            limit: 16_000,
        };
        assert_eq!(v.code(), "QUOTA_RAM");
        assert!(v.message().contains("16000"));
    }
}
