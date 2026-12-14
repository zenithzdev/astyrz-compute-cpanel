//! Typed identifiers and the VM identity pair.
//!
//! A VMID is only unique *within a node*, so anything that addresses a VM must carry both.
//! `VmRef` makes that impossible to forget.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! uuid_id {
    ($name:ident) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
            pub fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ok(Self(Uuid::parse_str(s)?))
            }
        }

        impl From<Uuid> for $name {
            fn from(v: Uuid) -> Self {
                Self(v)
            }
        }
    };
}

uuid_id!(UserId);
uuid_id!(VmId);
uuid_id!(NodeId);
uuid_id!(PlanId);
uuid_id!(OperationId);
uuid_id!(BackupId);
uuid_id!(SessionId);
uuid_id!(IpAssignmentId);

/// Proxmox VMID. Valid range enforced at construction, not at use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Vmid(pub u32);

impl Vmid {
    /// Proxmox reserves 100..=999_999_999 for guests; everything below 100 is invalid.
    pub const MIN: u32 = 100;
    pub const MAX: u32 = 999_999_999;

    pub fn new(v: u32) -> Result<Self, crate::validation::ValidationError> {
        if !(Self::MIN..=Self::MAX).contains(&v) {
            return Err(crate::validation::ValidationError::new(
                "vmid",
                format!("VMID must be between {} and {}", Self::MIN, Self::MAX),
            ));
        }
        Ok(Self(v))
    }
}

impl std::fmt::Display for Vmid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A VM addressed on a specific node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VmRef {
    pub node: NodeId,
    pub vmid: Vmid,
}

impl VmRef {
    pub fn new(node: NodeId, vmid: Vmid) -> Self {
        Self { node, vmid }
    }
}

/// Validated snapshot / backup name (Proxmox accepts `[A-Za-z][A-Za-z0-9_-]{0,39}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SnapshotName(String);

impl SnapshotName {
    pub fn new(raw: &str) -> Result<Self, crate::validation::ValidationError> {
        let ok_len = (1..=40).contains(&raw.len());
        let mut chars = raw.chars();
        let first_ok = chars
            .next()
            .map(|c| c.is_ascii_alphabetic())
            .unwrap_or(false);
        let rest_ok = raw
            .chars()
            .skip(1)
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !ok_len || !first_ok || !rest_ok {
            return Err(crate::validation::ValidationError::new(
                "name",
                "Snapshot names must start with a letter and contain only letters, digits, '-' or '_' (max 40)",
            ));
        }
        Ok(Self(raw.to_string()))
    }

    /// Build a deterministic, valid snapshot name from a prefix and a timestamp.
    pub fn timestamped(prefix: &str, ts: chrono::DateTime<chrono::Utc>) -> Self {
        let safe: String = prefix
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let safe = if safe
            .chars()
            .next()
            .map(|c| c.is_ascii_alphabetic())
            .unwrap_or(false)
        {
            safe
        } else {
            format!("snap{safe}")
        };
        let name = format!(
            "{}-{}",
            &safe[..safe.len().min(20)],
            ts.format("%Y%m%d%H%M%S")
        );
        Self(name)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SnapshotName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vmid_range_is_enforced() {
        assert!(Vmid::new(99).is_err());
        assert!(Vmid::new(100).is_ok());
        assert_eq!(Vmid::new(103).unwrap().0, 103);
        assert!(Vmid::new(1_000_000_000).is_err());
    }

    #[test]
    fn snapshot_name_validation() {
        assert!(SnapshotName::new("before-upgrade").is_ok());
        assert!(SnapshotName::new("snap_01").is_ok());
        assert!(SnapshotName::new("").is_err());
        assert!(SnapshotName::new("1abc").is_err()); // must start with a letter
        assert!(SnapshotName::new("bad name").is_err());
        assert!(SnapshotName::new(&"a".repeat(41)).is_err());
    }

    #[test]
    fn timestamped_names_are_valid_and_deterministic() {
        let ts = chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        let n = SnapshotName::timestamped("pre reinstall", ts);
        assert_eq!(n.as_str(), "prereinstall-20231114221320");
        assert!(SnapshotName::new(n.as_str()).is_ok());
    }
}
