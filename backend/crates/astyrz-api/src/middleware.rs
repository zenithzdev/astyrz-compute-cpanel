//! Cross-cutting HTTP middleware: request ids, security headers, and the CSRF guard.

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use std::time::Duration;

use astyrz_auth::hash_token;
use astyrz_auth::token::hashes_equal;
use astyrz_store::users;

use crate::error::ApiError;
use crate::extract::{client_ip_from_headers, CSRF_HEADER, SESSION_COOKIE};
use crate::state::AppState;

pub fn new_request_id() -> String {
    format!("req_{}", uuid::Uuid::new_v4().simple())
}

#[derive(Clone)]
pub struct ClientIp(pub Option<String>);

fn add_request_id_to_error(body: &[u8], request_id: &str) -> Option<Vec<u8>> {
    let mut value: Value = serde_json::from_slice(body).ok()?;
    let error = value.get_mut("error")?.as_object_mut()?;
    error.insert(
        "request_id".to_string(),
        Value::String(request_id.to_string()),
    );
    serde_json::to_vec(&value).ok()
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
    let status = res.status();
    let json_response = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|kind| kind.trim() == "application/json")
        });
    if (status.is_client_error() || status.is_server_error()) && json_response {
        // ApiError is rendered before this middleware sees the response, so this is the one
        // place that can make the body and the header carry the same request id. API error
        // bodies are deliberately small; the limit also prevents a malformed response from
        // turning this observability aid into an allocation sink.
        let body = std::mem::replace(res.body_mut(), Body::empty());
        match to_bytes(body, 64 * 1024).await {
            Ok(bytes) => {
                if let Some(updated) = add_request_id_to_error(&bytes, &id) {
                    res.headers_mut().remove(header::CONTENT_LENGTH);
                    *res.body_mut() = Body::from(updated);
                } else {
                    *res.body_mut() = Body::from(bytes);
                }
            }
            Err(e) => {
                tracing::warn!(request_id = %id, error = %e, "could not annotate error response");
                let fallback = serde_json::json!({
                    "error": {
                        "code": "INTERNAL",
                        "message": "Something went wrong on our side.",
                        "request_id": id,
                    }
                });
                res.headers_mut().remove(header::CONTENT_LENGTH);
                *res.body_mut() = Body::from(fallback.to_string());
            }
        }
    }
    if let Ok(v) = HeaderValue::from_str(&id) {
        res.headers_mut().insert("x-request-id", v);
    }
    // No API response may be cached by a proxy or the browser.
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));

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
fn request_is_secure(req: &Request, behind_proxy: bool) -> bool {
    if behind_proxy {
        let mut values = req.headers().get_all("x-forwarded-proto").iter();
        let Some(value) = values.next().and_then(|v| v.to_str().ok()) else {
            return false;
        };
        return values.next().is_none() && value.eq_ignore_ascii_case("https");
    }
    req.uri()
        .scheme_str()
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https"))
}

pub async fn security_headers(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let secure = request_is_secure(&req, state.cfg.behind_proxy);
    let asset = path.strip_prefix("/assets/");
    let immutable = asset
        .and_then(|name| name.rsplit_once('.'))
        // Vite uses URL-safe hashes; a hyphen may be part of the hash itself.
        .and_then(|(name, _)| name.as_bytes().last_chunk::<9>())
        .is_some_and(|suffix| {
            suffix[0] == b'-'
                && suffix[1..]
                    .iter()
                    .copied()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        });
    let mut res = next.run(req).await;
    let cache = if immutable && res.status().is_success() {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let h = res.headers_mut();
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static(cache));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; \
             script-src 'self' 'sha256-Ifr1xFRqXKvm99dnRCbjV3EAV0WioHcFEFrlIrBzD0s='; connect-src 'self'; frame-ancestors 'none'; \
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
        HeaderValue::from_static("no-referrer"),
    );
    if secure {
        h.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    } else {
        // Do not teach browsers to force HTTPS when the panel is intentionally running over
        // plain HTTP (local development and the installer's pre-TLS bootstrap are valid cases).
        h.remove(header::STRICT_TRANSPORT_SECURITY);
    }
    h.insert(
        header::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("geolocation=(), microphone=(), camera=()"),
    );
    res
}

#[cfg(test)]
mod tests {
    use super::{add_request_id_to_error, request_is_secure};
    use axum::body::Body;
    use axum::http::Request;

    #[test]
    fn error_body_gets_the_same_request_id_as_the_header() {
        let body = br#"{"error":{"code":"NOT_FOUND","message":"Nope"}}"#;
        let updated = add_request_id_to_error(body, "req_test").expect("error body");
        let value: serde_json::Value = serde_json::from_slice(&updated).expect("json");
        assert_eq!(value["error"]["request_id"], "req_test");
    }

    #[test]
    fn non_api_json_is_not_rewritten() {
        let body = br#"{"status":"degraded"}"#;
        assert!(add_request_id_to_error(body, "req_test").is_none());
    }

    #[test]
    fn hsts_requires_a_trusted_https_request() {
        let request = Request::builder()
            .uri("/api/v1/health")
            .header("x-forwarded-proto", "https")
            .body(Body::empty())
            .unwrap();
        assert!(request_is_secure(&request, true));
        assert!(!request_is_secure(&request, false));

        let plain = Request::builder()
            .uri("/api/v1/health")
            .body(Body::empty())
            .unwrap();
        assert!(!request_is_secure(&plain, true));
    }
}

/// Per-client-address request budget.
///
/// Two buckets: `/api/v1/auth/*` (sign-in, TOTP, reset) gets a small one because those routes
/// are the brute-force surface; everything else under `/api/v1` shares a larger one. Static
/// assets are not metered — a single page load is dozens of files and they are immutable.
///
/// The counters live in Redis when configured and fall back to an in-process map otherwise; an
/// outage therefore degrades to per-instance limits rather than removing the limit entirely.
pub async fn rate_limit(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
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

    let address = client_ip_from_headers(req.headers(), state.cfg.behind_proxy).or_else(|| {
        req.extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|ci| ci.0.ip().to_canonical().to_string())
    });
    req.extensions_mut().insert(ClientIp(address.clone()));
    let ip = address.as_deref().unwrap_or("unknown");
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

fn same_origin(headers: &axum::http::HeaderMap, public: &str) -> bool {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(origin) = origins.next() else {
        return true;
    }; // native API clients
    if origins.next().is_some() {
        return false;
    }
    let Ok(expected) = url::Url::parse(public) else {
        return false;
    };
    origin
        .to_str()
        .is_ok_and(|s| s == expected.origin().ascii_serialization())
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

pub async fn csrf_guard(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let safe_method = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);

    if (!safe_method || req.headers().contains_key(header::UPGRADE))
        && !same_origin(req.headers(), &state.cfg.public_url)
    {
        return ApiError::forbidden().into_response();
    }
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
                req.extensions_mut().insert(session);
                next.run(req).await
            } else {
                tracing::warn!(
                    ip = ?req.extensions().get::<ClientIp>().and_then(|v| v.0.as_deref()),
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
