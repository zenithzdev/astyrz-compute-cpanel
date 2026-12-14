//! Astyrz Compute domain layer.
//!
//! No HTTP, no SQL, no async, no clock access. Everything here is a pure function of
//! its inputs so it can be unit-tested and reused by the API, the worker and any future
//! provider (Proxmox today, something else later).
//!
//! Storage convention inherited from the live install: `servers.memory` and `servers.disk`
//! are MiB. The domain speaks bytes only; conversion happens once, in the store.

pub mod ids;
pub mod power;
pub mod quota;
pub mod rbac;
pub mod resources;
pub mod validation;

pub use ids::{NodeId, PlanId, SnapshotName, UserId, VmId, VmRef, Vmid};
pub use power::{PowerAction, PowerIntent, VmState};
pub use quota::{QuotaRequest, QuotaViolation};
pub use rbac::{Permission, Principal, Role};
pub use resources::{mib_to_bytes, Allocation, Bytes, Millicores};
pub use validation::ValidationError;
