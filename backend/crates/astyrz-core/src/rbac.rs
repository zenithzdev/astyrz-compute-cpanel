//! Role-based access control and the tenant guard.
//!
//! Two rules matter more than everything else in this file:
//!
//! 1. A customer principal may only ever act on a VM whose `customer_id` equals its own.
//!    `Principal::may_touch_vm` is the single place that decides this; every handler that
//!    takes a VM path parameter must call it.
//! 2. A customer may never hold an admin-only permission, no matter what the database says.
//!    `Role::grants` is exhaustive and denies by default.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Customer,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Customer => "customer",
            Role::Admin => "admin",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "customer" | "client" | "user" => Some(Role::Customer),
            "admin" | "root_admin" | "staff" => Some(Role::Admin),
            _ => None,
        }
    }

    /// Exhaustive grant table. Add a permission here or it does not exist.
    pub fn grants(self, perm: Permission) -> bool {
        use Permission::*;
        match self {
            Role::Admin => true,
            Role::Customer => matches!(
                perm,
                VmRead
                    | VmCredentials
                    | VmPower
                    | VmConsole
                    | VmSnapshot
                    | VmBackup
                    | VmReinstall
                    | VmNetworkRead
                    | VmNetworkWrite
                    | IpRequestWrite
                    | VmStorageRead
                    | AccountRead
                    | AccountWrite
                    | ApiTokenManage
                    | SshKeyManage
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    VmRead,
    VmCredentials,
    VmPower,
    VmConsole,
    VmSnapshot,
    VmBackup,
    VmReinstall,
    VmResize,
    VmClone,
    VmCreate,
    VmDelete,
    VmMigrate,
    VmNetworkRead,
    VmNetworkWrite,
    IpRequestWrite,
    VmStorageRead,
    VmStorageWrite,
    AccountRead,
    AccountWrite,
    ApiTokenManage,
    SshKeyManage,
    NodeRead,
    NodeWrite,
    CustomerAdmin,
    PlanAdmin,
    AuditRead,
}

impl Permission {
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::VmRead => "vm:read",
            Permission::VmCredentials => "vm:credentials",
            Permission::VmPower => "vm:power",
            Permission::VmConsole => "vm:console",
            Permission::VmSnapshot => "vm:snapshot",
            Permission::VmBackup => "vm:backup",
            Permission::VmReinstall => "vm:reinstall",
            Permission::VmResize => "vm:resize",
            Permission::VmClone => "vm:clone",
            Permission::VmCreate => "vm:create",
            Permission::VmDelete => "vm:delete",
            Permission::VmMigrate => "vm:migrate",
            Permission::VmNetworkRead => "vm:network:read",
            Permission::VmNetworkWrite => "vm:network:write",
            Permission::IpRequestWrite => "ip:request:write",
            Permission::VmStorageRead => "vm:storage:read",
            Permission::VmStorageWrite => "vm:storage:write",
            Permission::AccountRead => "account:read",
            Permission::AccountWrite => "account:write",
            Permission::ApiTokenManage => "token:manage",
            Permission::SshKeyManage => "sshkey:manage",
            Permission::NodeRead => "node:read",
            Permission::NodeWrite => "node:write",
            Permission::CustomerAdmin => "customer:admin",
            Permission::PlanAdmin => "plan:admin",
            Permission::AuditRead => "audit:read",
        }
    }
}

/// Who is making this request.
#[derive(Debug, Clone)]
pub struct Principal {
    pub user_id: Uuid,
    pub role: Role,
    /// Set for API-token requests; narrows permissions further.
    pub scopes: Option<Vec<String>>,
    pub session_id: Option<Uuid>,
}

impl Principal {
    pub fn admin(user_id: Uuid) -> Self {
        Self {
            user_id,
            role: Role::Admin,
            scopes: None,
            session_id: None,
        }
    }

    pub fn customer(user_id: Uuid) -> Self {
        Self {
            user_id,
            role: Role::Customer,
            scopes: None,
            session_id: None,
        }
    }

    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }

    /// Role grant AND (if the request is token-scoped) an explicit scope.
    /// A token can never widen a role, only narrow it.
    pub fn can(&self, perm: Permission) -> bool {
        if !self.role.grants(perm) {
            return false;
        }
        match &self.scopes {
            None => true,
            Some(scopes) => scopes.iter().any(|s| s == perm.as_str() || s == "*"),
        }
    }

    /// The tenant guard. `owner` is the VM's `customer_id` (None = unassigned).
    pub fn may_touch_vm(&self, owner: Option<Uuid>) -> bool {
        if self.is_admin() {
            return true;
        }
        matches!(owner, Some(o) if o == self.user_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn customers_cannot_get_admin_permissions() {
        let p = Permission::NodeWrite;
        assert!(!Role::Customer.grants(p));
        assert!(Role::Admin.grants(p));
        assert!(!Role::Customer.grants(Permission::VmCreate));
        assert!(!Role::Customer.grants(Permission::CustomerAdmin));
        assert!(!Role::Customer.grants(Permission::AuditRead));
    }

    #[test]
    fn customers_can_use_their_own_vm_surface() {
        for p in [
            Permission::VmRead,
            Permission::VmPower,
            Permission::VmConsole,
            Permission::VmSnapshot,
        ] {
            assert!(
                Role::Customer.grants(p),
                "{p:?} should be granted to customers"
            );
        }
    }

    #[test]
    fn tenant_guard_blocks_cross_tenant() {
        let me = Uuid::new_v4();
        let other = Uuid::new_v4();
        let c = Principal::customer(me);
        assert!(c.may_touch_vm(Some(me)));
        assert!(!c.may_touch_vm(Some(other)));
        assert!(!c.may_touch_vm(None), "unassigned VMs are admin-only");
        assert!(Principal::admin(me).may_touch_vm(Some(other)));
    }

    #[test]
    fn token_scopes_only_narrow() {
        let uid = Uuid::new_v4();
        let mut p = Principal::customer(uid);
        p.scopes = Some(vec!["vm:read".into()]);
        assert!(p.can(Permission::VmRead));
        assert!(!p.can(Permission::VmPower));

        // An admin token without the scope is still denied for that scope.
        let mut a = Principal::admin(uid);
        a.scopes = Some(vec!["vm:read".into()]);
        assert!(a.can(Permission::VmRead));
        assert!(!a.can(Permission::NodeWrite));

        // ...but a wildcard token is allowed.
        a.scopes = Some(vec!["*".into()]);
        assert!(a.can(Permission::NodeWrite));
    }

    #[test]
    fn role_parsing_is_conservative() {
        assert_eq!(Role::parse("admin"), Some(Role::Admin));
        assert_eq!(Role::parse("root_admin"), Some(Role::Admin));
        assert_eq!(Role::parse("customer"), Some(Role::Customer));
        assert_eq!(Role::parse("superuser"), None);
        assert_eq!(Role::parse(""), None);
    }
}
