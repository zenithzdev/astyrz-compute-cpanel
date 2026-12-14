//! Authentication extractors.
//!
//! Two credential types reach the API:
//!   * a session cookie (`astyrz_session`), which requires a CSRF token on unsafe methods;
//!   * a bearer API token (`ast_...`), which is not cookie-bound and therefore CSRF-exempt.
//!
//! Both resolve to the same [`Principal`], and every handler receives `AuthUser`, so a
//! handler cannot accidentally run without an authenticated caller.

use astyrz_auth::{hash_token, ApiTokenParts};
use astyrz_core::rbac::{Permission, Principal, Role};
use astyrz_store::{SessionRow, User};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::StatusCode;
use uuid::Uuid;

use crate::error::ApiError;
use crate::state::AppState;

pub const SESSION_COOKIE: &str = "astyrz_session";
pub const CSRF_HEADER: &str = "x-csrf-token";

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user: User,
    pub principal: Principal,
    /// Present only for cookie sessions; used by logout / "revoke this device".
    pub session: Option<SessionRow>,
}

impl AuthUser {
    pub fn id(&self) -> Uuid {
        self.user.id
    }
    pub fn is_admin(&self) -> bool {
        self.principal.is_admin()
    }

    /// Permission check that produces the right error instead of a bare bool.
    pub fn require(&self, perm: Permission) -> Result<(), ApiError> {
        if self.principal.can(perm) {
            Ok(())
        } else if !self.principal.role.grants(perm) {
            Err(ApiError::forbidden())
        } else {
            // Role allows it but the API token scope does not.
            Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "SCOPE_REQUIRED",
                format!("This API token needs the {} scope.", perm.as_str()),
            ))
        }
    }

    /// Tenant guard: customers may only touch their own VMs; admins may touch anything.
    pub fn require_vm_access(&self, owner: Option<Uuid>) -> Result<(), ApiError> {
        if self.principal.may_touch_vm(owner) {
            Ok(())
        } else {
            Err(ApiError::not_found())
        }
    }

    pub fn tenant_filter(&self) -> Option<Uuid> {
        if self.is_admin() {
            None
        } else {
            Some(self.user.id)
        }
    }
}

fn cookie_value<'a>(parts: &'a Parts, name: &str) -> Option<&'a str> {
    let header = parts
        .headers
        .get(axum::http::header::COOKIE)?
        .to_str()
        .ok()?;
    header.split(';').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if k.trim() == name {
            Some(v.trim())
        } else {
            None
        }
    })
}

fn bearer(parts: &Parts) -> Option<String> {
    let raw = parts
        .headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    let token = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))?;
    Some(token.trim().to_string())
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        // 1) API token.
        if let Some(token) = bearer(parts) {
            let (prefix, _secret) =
                ApiTokenParts::parse(&token).ok_or_else(ApiError::unauthenticated)?;
            let hash = hash_token(&token);
            let row = astyrz_store::users::find_api_token(state.db.pool(), &hash)
                .await?
                .ok_or_else(ApiError::unauthenticated)?;

            // Prefix must match too: defence against a hash collision or a copy/paste mix-up.
            if row.prefix != prefix {
                return Err(ApiError::unauthenticated());
            }
            if row.status != "active" {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "ACCOUNT_RESTRICTED",
                    "This account is suspended.",
                ));
            }
            let role = Role::parse(&row.role).ok_or_else(ApiError::unauthenticated)?;
            let user = astyrz_store::users::find_by_id(state.db.pool(), row.user_id)
                .await?
                .ok_or_else(ApiError::unauthenticated)?;

            let pool = state.db.pool().clone();
            let id = row.id;
            tokio::spawn(async move {
                let _ = astyrz_store::users::touch_api_token(&pool, id).await;
            });

            return Ok(AuthUser {
                user,
                principal: Principal {
                    user_id: row.user_id,
                    role,
                    scopes: Some(row.scopes.clone()),
                    session_id: None,
                },
                session: None,
            });
        }

        // 2) Session cookie.
        let raw = cookie_value(parts, SESSION_COOKIE).ok_or_else(ApiError::unauthenticated)?;
        let hash = hash_token(raw);
        let session = astyrz_store::users::find_session(state.db.pool(), &hash)
            .await?
            .ok_or_else(ApiError::unauthenticated)?;

        if session.status != "active" {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "ACCOUNT_RESTRICTED",
                "This account is suspended.",
            ));
        }

        let role = Role::parse(&session.role).ok_or_else(ApiError::unauthenticated)?;
        let user = astyrz_store::users::find_by_id(state.db.pool(), session.user_id)
            .await?
            .ok_or_else(ApiError::unauthenticated)?;

        let pool = state.db.pool().clone();
        let sid = session.id;
        tokio::spawn(async move {
            let _ = astyrz_store::users::touch_session(&pool, sid).await;
        });

        Ok(AuthUser {
            principal: Principal {
                user_id: user.id,
                role,
                scopes: None,
                session_id: Some(session.id),
            },
            user,
            session: Some(session),
        })
    }
}

/// An extractor that only admins can satisfy. Used on every `/api/v1/admin/*` route.
pub struct AdminUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = AuthUser::from_request_parts(parts, state).await?;
        if !auth.is_admin() {
            return Err(ApiError::not_found());
        }
        Ok(AdminUser(auth))
    }
}

/// Optional auth, for endpoints that behave differently when signed in (e.g. /health).
pub struct MaybeAuth(pub Option<AuthUser>);

impl FromRequestParts<AppState> for MaybeAuth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match AuthUser::from_request_parts(parts, state).await {
            Ok(a) => Ok(MaybeAuth(Some(a))),
            Err(e) if e.status == StatusCode::UNAUTHORIZED => Ok(MaybeAuth(None)),
            Err(e) => Err(e),
        }
    }
}

/// Client IP and user agent, respecting `X-Forwarded-For` only when configured to.
pub fn client_ip(parts: &Parts, behind_proxy: bool) -> Option<String> {
    if behind_proxy {
        if let Some(fwd) = parts
            .headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
        {
            if let Some(first) = fwd.split(',').next() {
                let ip = first.trim();
                if !ip.is_empty() {
                    return Some(ip.to_string());
                }
            }
        }
    }
    parts
        .extensions
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|ci| ci.0.ip().to_string())
}

/// Same logic as [`client_ip`] but for handlers that only have a `HeaderMap`.
pub fn client_ip_from_headers(
    headers: &axum::http::HeaderMap,
    behind_proxy: bool,
) -> Option<String> {
    if behind_proxy {
        if let Some(fwd) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(first) = fwd.split(',').next() {
                let ip = first.trim();
                if !ip.is_empty() {
                    return Some(ip.to_string());
                }
            }
        }
    }
    None
}

pub fn user_agent(parts: &Parts) -> Option<String> {
    parts
        .headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    fn parts_with(headers: &[(&str, &str)]) -> Parts {
        let mut req = Request::builder().uri("/");
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        req.body(()).unwrap().into_parts().0
    }

    #[test]
    fn cookie_parsing_is_exact() {
        let p = parts_with(&[("cookie", "a=1; astyrz_session=abc123; b=2")]);
        assert_eq!(cookie_value(&p, SESSION_COOKIE), Some("abc123"));
        assert_eq!(cookie_value(&p, "a"), Some("1"));
        assert_eq!(cookie_value(&p, "missing"), None);
        // A cookie whose name merely ends with ours must not match.
        let p2 = parts_with(&[("cookie", "xastyrz_session=evil")]);
        assert_eq!(cookie_value(&p2, SESSION_COOKIE), None);
    }

    #[test]
    fn bearer_parsing() {
        let p = parts_with(&[("authorization", "Bearer ast_abc_def")]);
        assert_eq!(bearer(&p).as_deref(), Some("ast_abc_def"));
        let p2 = parts_with(&[("authorization", "Basic xyz")]);
        assert_eq!(bearer(&p2), None);
        let p3 = parts_with(&[]);
        assert_eq!(bearer(&p3), None);
    }

    #[test]
    fn tenant_guard_is_fail_closed() {
        let me = Uuid::new_v4();
        let other = Uuid::new_v4();
        let user = |id: Uuid, role: Role| AuthUser {
            user: astyrz_store::User {
                id,
                email: "x@y.z".into(),
                email_verified_at: None,
                password_hash: String::new(),
                role: role.as_str().into(),
                status: "active".into(),
                display_name: None,
                company: None,
                plan_id: None,
                totp_secret_enc: None,
                totp_enabled: false,
                failed_logins: 0,
                locked_until: None,
                last_login_at: None,
                timezone: "UTC".into(),
                created_at: chrono::Utc::now(),
                updated_at: chrono::Utc::now(),
            },
            principal: Principal {
                user_id: id,
                role,
                scopes: None,
                session_id: None,
            },
            session: None,
        };

        let customer = user(me, Role::Customer);
        assert!(customer.require_vm_access(Some(me)).is_ok());
        assert!(customer.require_vm_access(Some(other)).is_err());
        assert!(
            customer.require_vm_access(None).is_err(),
            "unassigned VMs are admin-only"
        );

        let admin = user(me, Role::Admin);
        assert!(admin.require_vm_access(Some(other)).is_ok());
        assert!(admin.require_vm_access(None).is_ok());

        // A customer can never satisfy an admin permission, even by calling the API directly.
        assert!(customer.require(Permission::NodeWrite).is_err());
        assert!(customer.require(Permission::VmPower).is_ok());
    }
}
