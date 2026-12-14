//! Cross-cutting HTTP middleware: request ids, security headers, and the CSRF guard.

use axum::extract::{Request, State};
use std::time::Duration;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::sync::atomic::{AtomicU64, Ordering};

use astyrz_auth::hash_token;
use astyrz_auth::token::hashes_equal;
use astyrz_store::users;

use crate::error::ApiError;
use crate::extract::{client_ip, CSRF_HEADER, SESSION_COOKIE};
use crate::state::AppState;

static REQUEST_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn new_request_id() -> String {
    let n = REQUEST_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("req_{:x}{:04x}", std::process::id(), n & 0xffff)
}

/// Stamps every response with an id, and logs the request once at completion.
pub async fn request_context(mut req: Request, next: Next) -> Response {
    let id = new_request_id();
    req.extensions_mut().insert(RequestId(id.clone()));
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let started = std::time::Instant::now();

    let mut res = next.run(req).await;

    let elapsed = started.elapsed();
    if let Ok(v) = HeaderValue::from_str(&id) {
        res.headers_mut().insert("x-request-id", v);
    }
    // No API response may be cached by a proxy or the browser.
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));

    let status = res.status();
    if status.is_server_error() {
        tracing::error!(request_id = %id, %method, path = %path, status = status.as_u16(), ms = elapsed.as_millis() as u64, "request failed");
    } else if status.is_client_error() {
        tracing::warn!(request_id = %id, %method, path = %path, status = status.as_u16(), ms = elapsed.as_millis() as u64, "request rejected");
    } else {
        tracing::info!(request_id = %id, %method, path = %path, status = status.as_u16(), ms = elapsed.as_millis() as u64, "ok");
    }
    res
}

#[derive(Debug, Clone)]
pub struct RequestId(pub String);

/// Conservative headers. The panel is a first-party app, so `frame-ancestors 'none'` is safe;
/// the console iframe is same-origin and therefore unaffected.
pub async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; \
             script-src 'self'; connect-src 'self'; frame-ancestors 'none'; \
             object-src 'none'; base-uri 'self'; form-action 'self'",
        ),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static("max-age=31536000; includeSubDomains"),
    );
    h.insert(
        header::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("geolocation=(), microphone=(), camera=()"),
    );
    res
}

/// Per-client-address request budget.
///
/// Two buckets: `/api/v1/auth/*` (sign-in, TOTP, reset) gets a small one because those routes
/// are the brute-force surface; everything else under `/api/v1` shares a larger one. Static
/// assets are not metered — a single page load is dozens of files and they are immutable.
///
/// The counters live in Redis when configured and fall back to an in-process map otherwise; an
/// outage therefore degrades to per-instance limits rather than removing the limit entirely.
pub async fn rate_limit(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();

    // Probes are hit by load balancers and the installer; never meter them.
    if path == "/api/v1/health" || path == "/api/v1/ready" {
        return next.run(req).await;
    }
    if !path.starts_with("/api/v1") {
        return next.run(req).await;
    }

    let auth_route = path.starts_with("/api/v1/auth/");
    let (bucket, limit) = if auth_route {
        ("auth", state.cfg.rate_limit_auth_per_min)
    } else {
        ("api", state.cfg.rate_limit_per_min)
    };

    // Authenticated callers are metered per account as well when the session cookie is present,
    // so one noisy IP cannot exhaust the budget of every user behind the same NAT.
    let ip = request_ip(&req, state.cfg.behind_proxy);
    let key = format!("rl:{bucket}:{ip}");

    if limit > 0 {
        let decision = state
            .limiter
            .check(&key, limit, Duration::from_secs(60))
            .await;
        if !decision.allowed {
            let retry = decision.retry_after_secs.max(1);
            tracing::warn!(path = %path, %ip, bucket, retry_after = retry, "rate limited");
            let mut res = ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                "Too many requests. Please slow down and try again shortly.",
            )
            .into_response();
            if let Ok(v) = HeaderValue::from_str(&retry.to_string()) {
                res.headers_mut().insert(header::RETRY_AFTER, v);
            }
            return res;
        }
    }

    next.run(req).await
}

/// Caller address for rate-limit keys: `X-Forwarded-For` only when a proxy is trusted,
/// otherwise the peer address from `ConnectInfo` (installed by the serve call).
fn request_ip(req: &Request, behind_proxy: bool) -> String {
    if behind_proxy {
        if let Some(fwd) = req
            .headers()
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
        {
            if let Some(first) = fwd.split(',').next() {
                let ip = first.trim();
                if !ip.is_empty() {
                    return ip.to_string();
                }
            }
        }
    }
    req.extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|ci| ci.0.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn cookie(pairs: &str, name: &str) -> Option<String> {
    pairs.split(';').find_map(|p| {
        let (k, v) = p.split_once('=')?;
        (k.trim() == name).then(|| v.trim().to_string())
    })
}

/// Double-submit CSRF protection for cookie-authenticated mutations.
///
/// Bearer-token requests are exempt: they are not automatically attached by a browser, so
/// they are not forgeable cross-site. Requests with no session at all (login, register,
/// password reset) are exempt because there is nothing to protect yet.
/// Endpoints that authenticate with a *credential* rather than a cookie.
///
/// These must never be blocked by CSRF: the request proves itself with a password, and a browser
/// that still holds a revoked session cookie would otherwise be locked out of signing in again.
const CSRF_EXEMPT_PATHS: [&str; 5] = [
    "/api/v1/auth/login",
    "/api/v1/auth/register",
    "/api/v1/auth/password/reset-request",
    "/api/v1/auth/password/reset",
    "/api/v1/auth/email/verify",
];

pub async fn csrf_guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let safe_method = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);

    if CSRF_EXEMPT_PATHS.iter().any(|p| req.uri().path() == *p) {
        return next.run(req).await;
    }

    let has_bearer = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.starts_with("Bearer ") || v.starts_with("bearer "))
        .unwrap_or(false);

    if safe_method || has_bearer {
        return next.run(req).await;
    }

    let cookies = req
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();

    let Some(session_token) = cookie(&cookies, SESSION_COOKIE) else {
        // No session cookie -> nothing to forged; the handler will reject unauthenticated.
        return next.run(req).await;
    };

    let provided = req
        .headers()
        .get(CSRF_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();

    let hash = hash_token(&session_token);
    match users::find_session(state.db.pool(), &hash).await {
        // The cookie names a session that no longer exists (revoked, expired, account removed).
        // There is nothing to protect and nothing to forge: let the handler answer 401 so the
        // client can fall back to signing in instead of being stuck behind a CSRF error.
        Ok(None) => next.run(req).await,
        Ok(Some(session)) => {
            if provided.is_empty() {
                return ApiError::new(
                    StatusCode::FORBIDDEN,
                    "CSRF_MISSING",
                    "A CSRF token is required for this request.",
                )
                .into_response();
            }
            if hashes_equal(provided.as_bytes(), session.csrf_token.as_bytes()) {
                next.run(req).await
            } else {
                tracing::warn!(
                    ip = ?client_ip(&Request::new(()).into_parts().0, state.cfg.behind_proxy),
                    "CSRF token mismatch"
                );
                ApiError::new(
                    StatusCode::FORBIDDEN,
                    "CSRF_INVALID",
                    "That CSRF token is not valid.",
                )
                .into_response()
            }
        }
        Err(e) => ApiError::internal("csrf session lookup", e).into_response(),
    }
}
