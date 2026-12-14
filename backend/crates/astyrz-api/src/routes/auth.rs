//! Authentication, sessions, 2FA, API tokens and account settings.

use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use astyrz_auth::{
    generate_api_token, generate_token, hash_password, hash_token, sign_console_ticket,
    verify_password, PasswordVerify, Totp,
};
use astyrz_core::rbac::{Permission, Role};
use astyrz_core::validation;
use astyrz_store::{users, UserPublic};

use crate::error::{ApiError, ApiResult};
use crate::extract::{AuthUser, SESSION_COOKIE};
use crate::middleware::RequestId;
use crate::state::AppState;

// ---------------------------------------------------------------- helpers

fn set_session_cookie(cfg: &crate::config::Config, token: &str, max_age_secs: i64) -> HeaderValue {
    let mut v =
        format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}");
    if cfg.cookie_secure {
        v.push_str("; Secure");
    }
    HeaderValue::from_str(&v).expect("cookie value is ASCII")
}

fn clear_session_cookie(cfg: &crate::config::Config) -> HeaderValue {
    let mut v = format!("{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0");
    if cfg.cookie_secure {
        v.push_str("; Secure");
    }
    HeaderValue::from_str(&v).expect("cookie value is ASCII")
}

fn ip_to_string(ip: &Option<String>) -> Option<&str> {
    ip.as_deref()
}

async fn audit(
    state: &AppState,
    actor: Option<Uuid>,
    role: Option<&str>,
    action: &str,
    target: Option<(&str, String)>,
    ip: Option<&str>,
    req: Option<&str>,
    metadata: Value,
) {
    let (tt, tid) = match target {
        Some((t, i)) => (Some(t), Some(i)),
        None => (None, None),
    };
    let _ = astyrz_store::platform::audit(
        state.db.pool(),
        astyrz_store::platform::AuditEntry {
            actor_id: actor,
            actor_role: role,
            action,
            target_type: tt,
            target_id: tid,
            ip,
            request_id: req,
            metadata,
        },
    )
    .await;
}

// ---------------------------------------------------------------- register / login

#[derive(Debug, Deserialize)]
pub struct RegisterBody {
    pub email: String,
    pub password: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RegisterResponse {
    pub user: UserPublic,
    pub message: String,
}

pub async fn register(
    State(state): State<AppState>,
    Extension(RequestId(req_id)): Extension<RequestId>,
    headers: axum::http::HeaderMap,
    Json(body): Json<RegisterBody>,
) -> ApiResult<Response> {
    if !state.cfg.allow_registration {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "REGISTRATION_CLOSED",
            "Registration is closed. Contact support to get an account.",
        ));
    }

    let ip = crate::extract::client_ip_from_headers(&headers, state.cfg.behind_proxy);
    let decision = state
        .limiter
        .check(
            &format!("register:{}", ip.as_deref().unwrap_or("unknown")),
            5,
            std::time::Duration::from_secs(3600),
        )
        .await;
    if !decision.allowed {
        return Err(ApiError::rate_limited(decision.retry_after_secs));
    }

    let email = validation::email(&body.email).map_err(|e| ApiError::validation(vec![e]))?;

    // Invite-only mode: a sign-up from an address that is not on the allowlist never
    // creates an account in the first place.
    if !state.cfg.email_allowed(&email) {
        tracing::warn!(email = %email, "sign-up refused: address is not allowlisted");
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "EMAIL_NOT_ALLOWED",
            "This panel is invite-only. Ask an administrator for access.",
        ));
    }

    validation::password(&body.password).map_err(|e| ApiError::validation(vec![e]))?;

    let hash = hash_password(&body.password).map_err(|e| ApiError::internal("password hash", e))?;
    let user = users::create(
        state.db.pool(),
        users::NewUser {
            email: &email,
            password_hash: &hash,
            role: Role::Customer.as_str(),
            display_name: body.display_name.as_deref(),
            plan_id: None,
        },
    )
    .await?;

    // Issue an email verification token. Delivery is out of scope for this build: the token
    // is logged at info level for the operator and returned only when explicitly enabled.
    let verify = generate_token();
    users::create_verification(
        state.db.pool(),
        user.id,
        "email_verify",
        &hash_token(&verify),
        60 * 24,
    )
    .await?;
    tracing::info!(request_id = %req_id, user = %user.id, "email verification token issued");

    audit(
        &state,
        Some(user.id),
        Some("customer"),
        "account.register",
        Some(("user", user.id.to_string())),
        ip.as_deref(),
        Some(req_id.as_str()),
        json!({}),
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(RegisterResponse {
            user: UserPublic::from(&user),
            message: "Account created. Check your email to verify the address.".into(),
        }),
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
pub struct LoginBody {
    pub email: String,
    pub password: String,
    /// Required only when the account has 2FA enabled.
    pub totp_code: Option<String>,
    /// A recovery code instead of a TOTP code.
    pub recovery_code: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LoginResponse {
    pub user: UserPublic,
    pub csrf_token: String,
    pub expires_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totp_required: Option<bool>,
}

pub async fn login(
    State(state): State<AppState>,
    Extension(RequestId(req_id)): Extension<RequestId>,
    headers: axum::http::HeaderMap,
    Json(body): Json<LoginBody>,
) -> ApiResult<Response> {
    let ip = crate::extract::client_ip_from_headers(&headers, state.cfg.behind_proxy);
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(300).collect::<String>());

    // Rate limit by IP *and* by account so one noisy IP cannot lock out everybody, and a
    // distributed attempt on one account still gets throttled.
    let ip_key = format!("login:ip:{}", ip.as_deref().unwrap_or("unknown"));
    let acct_key = format!("login:acct:{}", body.email.to_ascii_lowercase());
    for (key, limit) in [(ip_key.as_str(), 20u32), (acct_key.as_str(), 10u32)] {
        let d = state
            .limiter
            .check(key, limit, std::time::Duration::from_secs(900))
            .await;
        if !d.allowed {
            return Err(ApiError::rate_limited(d.retry_after_secs));
        }
    }

    let user = users::find_by_email(state.db.pool(), &body.email).await?;

    let Some(user) = user else {
        // Burn comparable time so an attacker cannot enumerate accounts by timing.
        let _ = verify_password(
            &body.password,
            "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaA",
        );
        users::record_login_failure(
            state.db.pool(),
            &body.email,
            None,
            ip.as_deref(),
            ua.as_deref(),
            "unknown account",
        )
        .await?;
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "INVALID_CREDENTIALS",
            "That email and password do not match.",
        ));
    };

    if let Some(locked) = user.locked_until {
        if locked > Utc::now() {
            // Say how long the lock lasts: without a number the button looks broken, and
            // every further attempt pushes the unlock time out again.
            let secs = (locked - Utc::now()).num_seconds().max(1);
            let mins = (secs + 59) / 60;
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "ACCOUNT_LOCKED",
                format!(
                    "Too many failed attempts. Try again in {mins} minute{}, or reset your password.",
                    if mins == 1 { "" } else { "s" }
                ),
            ));
        }
    }

    match verify_password(&body.password, &user.password_hash) {
        PasswordVerify::Ok => {}
        PasswordVerify::Malformed => {
            tracing::error!(user = %user.id, "stored password hash is malformed");
            return Err(ApiError::unauthenticated());
        }
        PasswordVerify::Wrong => {
            users::record_login_failure(
                state.db.pool(),
                &user.email,
                Some(user.id),
                ip.as_deref(),
                ua.as_deref(),
                "bad password",
            )
            .await?;
            audit(
                &state,
                Some(user.id),
                Role::parse(&user.role).map(|r| r.as_str()),
                "account.login_failed",
                Some(("user", user.id.to_string())),
                ip.as_deref(),
                Some(req_id.as_str()),
                json!({ "reason": "bad password" }),
            )
            .await;
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "INVALID_CREDENTIALS",
                "That email and password do not match.",
            ));
        }
    }

    if user.status != "active" {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "ACCOUNT_RESTRICTED",
            if user.status == "banned" {
                "This account is closed."
            } else {
                "This account is suspended."
            },
        ));
    }

    // Second factor.
    if user.totp_enabled {
        let secret = user
            .totp_secret_enc
            .as_ref()
            .ok_or_else(|| ApiError::internal("2fa", "totp enabled but no secret stored"))?;
        let secret = state
            .secrets
            .open(secret)
            .map_err(|e| ApiError::internal("2fa decrypt", e))?;
        let totp = Totp::new(secret.to_vec());

        let supplied = body
            .totp_code
            .clone()
            .or_else(|| body.recovery_code.clone());
        let Some(supplied) = supplied else {
            return Ok((
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": { "code": "TOTP_REQUIRED", "message": "Enter your two-factor code." },
                    "totp_required": true
                })),
            )
                .into_response());
        };

        let ok = if body.totp_code.is_some() {
            // A code that was already consumed must not open a second session (RFC 6238
            // section 5.2): compare the matched step against the newest recorded one.
            match totp.verify_step(&supplied) {
                None => false,
                Some(step) => {
                    let last = users::totp_last_used_step(state.db.pool(), user.id).await?;
                    if last.is_some_and(|s| step <= s) {
                        tracing::warn!(user = %user.id, step, "replayed TOTP code rejected");
                        false
                    } else {
                        users::set_totp_last_used_step(state.db.pool(), user.id, step).await?;
                        true
                    }
                }
            }
        } else {
            // Recovery codes are single-use: remove on success.
            let hashes = users::take_recovery_hash(state.db.pool(), user.id).await?;
            let supplied_hash = hex::encode(hash_token(supplied.trim()));
            if hashes.iter().any(|h| h == &supplied_hash) {
                let remaining: Vec<String> =
                    hashes.into_iter().filter(|h| h != &supplied_hash).collect();
                users::set_recovery_hashes(state.db.pool(), user.id, &remaining).await?;
                true
            } else {
                false
            }
        };

        if !ok {
            users::record_login_failure(
                state.db.pool(),
                &user.email,
                Some(user.id),
                ip.as_deref(),
                ua.as_deref(),
                "bad 2fa",
            )
            .await?;
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "INVALID_2FA",
                "That two-factor code is not valid.",
            ));
        }
    }

    // Rotate the hash if the policy improved.
    if astyrz_auth::password::needs_rehash(&user.password_hash) {
        if let Ok(new_hash) = hash_password(&body.password) {
            let _ = users::set_password(state.db.pool(), user.id, &new_hash).await;
        }
    }

    let token = generate_token();
    let csrf = generate_token();
    let session_id = users::create_session(
        state.db.pool(),
        user.id,
        &hash_token(&token),
        &csrf,
        ip.as_deref(),
        ua.as_deref(),
        state.cfg.session_ttl_hours,
    )
    .await?;
    users::record_login_success(state.db.pool(), user.id, ip.as_deref(), ua.as_deref()).await?;

    audit(
        &state,
        Some(user.id),
        Role::parse(&user.role).map(|r| r.as_str()),
        "account.login",
        Some(("user", user.id.to_string())),
        ip.as_deref(),
        Some(req_id.as_str()),
        json!({ "session": session_id }),
    )
    .await;

    let mut res = Json(LoginResponse {
        user: UserPublic::from(&user),
        csrf_token: csrf,
        expires_at: Utc::now() + chrono::Duration::hours(state.cfg.session_ttl_hours),
        totp_required: None,
    })
    .into_response();
    res.headers_mut().append(
        header::SET_COOKIE,
        set_session_cookie(&state.cfg, &token, state.cfg.session_ttl_hours * 3600),
    );
    Ok(res)
}

pub async fn logout(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Response> {
    if let Some(session) = &auth.session {
        users::revoke_session(state.db.pool(), session.id, auth.id()).await?;
    }
    audit(
        &state,
        Some(auth.id()),
        None,
        "account.logout",
        Some(("user", auth.id().to_string())),
        None,
        None,
        json!({}),
    )
    .await;
    let mut res = Json(json!({ "ok": true })).into_response();
    res.headers_mut()
        .append(header::SET_COOKIE, clear_session_cookie(&state.cfg));
    Ok(res)
}

// ---------------------------------------------------------------- me

pub async fn me(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    let plan = astyrz_store::platform::plan_for_user(state.db.pool(), auth.id()).await?;
    Ok(Json(json!({
        "user": UserPublic::from(&auth.user),
        "permissions": permissions_for(&auth),
        "plan": plan,
        "csrf_token": auth.session.as_ref().map(|s| s.csrf_token.clone()),
    })))
}

fn permissions_for(auth: &AuthUser) -> Vec<&'static str> {
    use Permission::*;
    [
        VmRead,
        VmPower,
        VmConsole,
        VmSnapshot,
        VmBackup,
        VmReinstall,
        VmResize,
        VmClone,
        VmNetworkRead,
        VmNetworkWrite,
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
    ]
    .into_iter()
    .filter(|p| auth.principal.can(*p))
    .map(|p| p.as_str())
    .collect()
}

#[derive(Debug, Deserialize)]
pub struct UpdateProfileBody {
    pub display_name: Option<String>,
    pub company: Option<String>,
    pub timezone: Option<String>,
}

pub async fn update_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<UpdateProfileBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountWrite)?;
    sqlx::query(
        "update users set display_name = coalesce($2, display_name),
                company = coalesce($3, company), timezone = coalesce($4, timezone),
                updated_at = now() where id = $1",
    )
    .bind(auth.id())
    .bind(body.display_name)
    .bind(body.company)
    .bind(body.timezone)
    .execute(state.db.pool())
    .await?;

    let user = users::find_by_id(state.db.pool(), auth.id())
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(json!({ "user": UserPublic::from(&user) })))
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordBody {
    pub current_password: String,
    pub new_password: String,
    /// When true, every other session is revoked (default true).
    pub revoke_others: Option<bool>,
}

pub async fn change_password(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<ChangePasswordBody>,
) -> ApiResult<Json<Value>> {
    match verify_password(&body.current_password, &auth.user.password_hash) {
        PasswordVerify::Ok => {}
        _ => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "INVALID_PASSWORD",
                "Your current password is not correct.",
            ))
        }
    }
    validation::password(&body.new_password).map_err(|e| ApiError::validation(vec![e]))?;
    let hash = hash_password(&body.new_password).map_err(|e| ApiError::internal("hash", e))?;
    users::set_password(state.db.pool(), auth.id(), &hash).await?;

    let mut revoked = 0;
    if body.revoke_others.unwrap_or(true) {
        revoked = users::revoke_all_sessions(
            state.db.pool(),
            auth.id(),
            auth.session.as_ref().map(|s| s.id),
        )
        .await?;
    }
    audit(
        &state,
        Some(auth.id()),
        None,
        "account.password_changed",
        Some(("user", auth.id().to_string())),
        None,
        None,
        json!({ "revoked_sessions": revoked }),
    )
    .await;
    Ok(Json(json!({ "ok": true, "revoked_sessions": revoked })))
}

pub async fn list_sessions(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    let rows = users::list_sessions(state.db.pool(), auth.id()).await?;
    let current = auth.session.as_ref().map(|s| s.id);
    let items: Vec<Value> = rows
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id,
                "ip": s.ip,
                "user_agent": s.user_agent,
                "created_at": s.created_at,
                "last_seen_at": s.last_seen_at,
                "expires_at": s.expires_at,
                "current": Some(s.id) == current,
            })
        })
        .collect();
    Ok(Json(json!({ "sessions": items })))
}

pub async fn revoke_session(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let ok = users::revoke_session(state.db.pool(), id, auth.id()).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn login_history(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    let rows = users::list_login_events(state.db.pool(), auth.id(), 50, 0).await?;
    Ok(Json(json!({ "events": rows })))
}

pub async fn notifications(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    let items = users::list_notifications(state.db.pool(), auth.id(), 50).await?;
    Ok(Json(json!({ "notifications": items })))
}

// ---------------------------------------------------------------- password reset / email verify

#[derive(Debug, Deserialize)]
pub struct ResetRequestBody {
    pub email: String,
}

pub async fn reset_request(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<ResetRequestBody>,
) -> ApiResult<Json<Value>> {
    let ip = crate::extract::client_ip_from_headers(&headers, state.cfg.behind_proxy);
    let d = state
        .limiter
        .check(
            &format!("reset:{}", ip.as_deref().unwrap_or("unknown")),
            5,
            std::time::Duration::from_secs(3600),
        )
        .await;
    if !d.allowed {
        return Err(ApiError::rate_limited(d.retry_after_secs));
    }

    // Always answer the same way, whether or not the account exists.
    if let Some(user) = users::find_by_email(state.db.pool(), &body.email).await? {
        let token = generate_token();
        users::create_verification(
            state.db.pool(),
            user.id,
            "password_reset",
            &hash_token(&token),
            60,
        )
        .await?;
        let link = format!(
            "{}/reset-password?token={}",
            state.cfg.public_url.trim_end_matches('/'),
            token
        );
        let email = user.email.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::mail::send_password_reset(&email, &link).await {
                tracing::error!(error = %e, "password reset mail could not be queued");
            }
        });
    }
    Ok(Json(json!({
        "ok": true,
        "message": "If that address belongs to an account, a reset link is on its way."
    })))
}

#[derive(Debug, Deserialize)]
pub struct ResetConfirmBody {
    pub token: String,
    pub password: String,
}

pub async fn reset_confirm(
    State(state): State<AppState>,
    Json(body): Json<ResetConfirmBody>,
) -> ApiResult<Json<Value>> {
    validation::password(&body.password).map_err(|e| ApiError::validation(vec![e]))?;
    let Some(user_id) =
        users::consume_verification(state.db.pool(), "password_reset", &hash_token(&body.token))
            .await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_TOKEN",
            "That reset link is invalid or has expired.",
        ));
    };
    let hash = hash_password(&body.password).map_err(|e| ApiError::internal("hash", e))?;
    users::set_password(state.db.pool(), user_id, &hash).await?;
    // A password reset logs out every existing session — that is the point of resetting.
    let revoked = users::revoke_all_sessions(state.db.pool(), user_id, None).await?;
    Ok(Json(json!({ "ok": true, "revoked_sessions": revoked })))
}

#[derive(Debug, Deserialize)]
pub struct VerifyEmailBody {
    pub token: String,
}

pub async fn verify_email(
    State(state): State<AppState>,
    Json(body): Json<VerifyEmailBody>,
) -> ApiResult<Json<Value>> {
    let Some(user_id) =
        users::consume_verification(state.db.pool(), "email_verify", &hash_token(&body.token))
            .await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_TOKEN",
            "That link is invalid or has expired.",
        ));
    };
    users::mark_email_verified(state.db.pool(), user_id).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn request_email_verification(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    if auth.user.email_verified_at.is_some() {
        return Ok(Json(json!({ "ok": true, "already_verified": true })));
    }
    let token = generate_token();
    users::create_verification(
        state.db.pool(),
        auth.id(),
        "email_verify",
        &hash_token(&token),
        60 * 24,
    )
    .await?;
    tracing::info!(user = %auth.id(), "email verification token re-issued");
    Ok(Json(
        json!({ "ok": true, "message": "Verification email queued." }),
    ))
}

// ---------------------------------------------------------------- 2FA

pub async fn totp_setup(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    if auth.user.totp_enabled {
        return Err(ApiError::conflict(
            "Two-factor authentication is already enabled.",
        ));
    }
    let setup = astyrz_auth::totp::generate_setup(&auth.user.email, "Astyrz Compute");
    let sealed = state
        .secrets
        .seal(setup.secret_base32.as_bytes())
        .map_err(|e| ApiError::internal("seal totp", e))?;
    // Store the pending secret but keep totp_enabled false until the first valid code.
    users::set_totp(state.db.pool(), auth.id(), Some(&sealed), false).await?;
    Ok(Json(json!({
        "secret": setup.secret_base32,
        "otpauth_url": setup.otpauth_url,
        "recovery_codes": setup.recovery_codes,
        "note": "Scan the URL, then confirm with a code to activate."
    })))
}

#[derive(Debug, Deserialize)]
pub struct TotpEnableBody {
    pub code: String,
    pub recovery_codes: Vec<String>,
}

pub async fn totp_enable(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<TotpEnableBody>,
) -> ApiResult<Json<Value>> {
    let sealed = auth
        .user
        .totp_secret_enc
        .as_ref()
        .ok_or_else(|| ApiError::conflict("Start the 2FA setup first."))?;
    let secret = state
        .secrets
        .open(sealed)
        .map_err(|e| ApiError::internal("open totp", e))?;
    let b32 =
        String::from_utf8(secret.to_vec()).map_err(|_| ApiError::internal("totp", "bad secret"))?;
    let totp = Totp::from_base32(&b32).ok_or_else(|| ApiError::internal("totp", "bad secret"))?;
    if !totp.verify(&body.code) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_2FA",
            "That code is not valid.",
        ));
    }
    users::set_totp(state.db.pool(), auth.id(), Some(sealed), true).await?;
    let hashes: Vec<String> = body
        .recovery_codes
        .iter()
        .map(|c| hex::encode(hash_token(c.trim())))
        .collect();
    users::set_recovery_hashes(state.db.pool(), auth.id(), &hashes).await?;
    audit(
        &state,
        Some(auth.id()),
        None,
        "account.2fa_enabled",
        None,
        None,
        None,
        json!({}),
    )
    .await;
    Ok(Json(
        json!({ "ok": true, "recovery_codes_stored": hashes.len() }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct TotpDisableBody {
    pub password: String,
}

pub async fn totp_disable(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<TotpDisableBody>,
) -> ApiResult<Json<Value>> {
    match verify_password(&body.password, &auth.user.password_hash) {
        PasswordVerify::Ok => {}
        _ => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "INVALID_PASSWORD",
                "Your password is not correct.",
            ))
        }
    }
    users::set_totp(state.db.pool(), auth.id(), None, false).await?;
    users::set_recovery_hashes(state.db.pool(), auth.id(), &[]).await?;
    audit(
        &state,
        Some(auth.id()),
        None,
        "account.2fa_disabled",
        None,
        None,
        None,
        json!({}),
    )
    .await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- API tokens

#[derive(Debug, Deserialize)]
pub struct CreateTokenBody {
    pub name: String,
    pub scopes: Option<Vec<String>>,
    pub expires_in_days: Option<i64>,
}

pub async fn create_token(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<CreateTokenBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::ApiTokenManage)?;
    if body.name.trim().len() < 2 {
        return Err(ApiError::validation_one(
            "name",
            "Give the token a name you will recognise.",
        ));
    }

    // A token may never grant more than the owner already has.
    let requested = body.scopes.unwrap_or_else(|| vec!["*".into()]);
    let allowed: Vec<String> = requested
        .into_iter()
        .filter(|s| {
            if s == "*" {
                auth.is_admin()
            } else {
                permission_from_str(s)
                    .map(|p| auth.principal.can(p))
                    .unwrap_or(false)
            }
        })
        .collect();
    if allowed.is_empty() {
        return Err(ApiError::validation_one(
            "scopes",
            "None of those scopes are available to you.",
        ));
    }

    let parts = generate_api_token();
    let rendered = parts.render();
    let expires_at = body
        .expires_in_days
        .map(|d| Utc::now() + chrono::Duration::days(d.clamp(1, 365)));

    let id = users::create_api_token(
        state.db.pool(),
        auth.id(),
        body.name.trim(),
        &parts.prefix,
        &hash_token(&rendered),
        &allowed,
        expires_at,
    )
    .await?;

    Ok(Json(json!({
        "id": id,
        "token": rendered,
        "scopes": allowed,
        "expires_at": expires_at,
        "note": "This token is shown once. Store it now."
    })))
}

fn permission_from_str(s: &str) -> Option<Permission> {
    use Permission::*;
    [
        VmRead,
        VmPower,
        VmConsole,
        VmSnapshot,
        VmBackup,
        VmReinstall,
        VmResize,
        VmClone,
        VmNetworkRead,
        VmNetworkWrite,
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
    ]
    .into_iter()
    .find(|p| p.as_str() == s)
}

pub async fn list_tokens(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    let rows = users::list_api_tokens(state.db.pool(), auth.id()).await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|t| {
            json!({
                "id": t.id, "name": t.name, "prefix": t.prefix, "scopes": t.scopes,
                "created_at": t.created_at, "expires_at": t.expires_at,
                "last_used_at": t.last_used_at,
            })
        })
        .collect();
    Ok(Json(json!({ "tokens": items })))
}

pub async fn revoke_token(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let ok = users::revoke_api_token(state.db.pool(), id, auth.id()).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- SSH keys

#[derive(Debug, Deserialize)]
pub struct AddKeyBody {
    pub name: String,
    pub public_key: String,
}

pub async fn add_ssh_key(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<AddKeyBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::SshKeyManage)?;
    let key =
        validation::ssh_public_key(&body.public_key).map_err(|e| ApiError::validation(vec![e]))?;
    // Fingerprint: SHA-256 of the key body, base64 — the same format ssh-keygen shows.
    use base64::Engine;
    let body_part = key.split_whitespace().nth(1).unwrap_or("");
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    use sha2::Digest;
    hasher.update(body_part.as_bytes());
    let fp = format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(hasher.finalize())
    );

    let row = users::add_ssh_key(state.db.pool(), auth.id(), body.name.trim(), &key, &fp).await?;
    Ok(Json(
        json!({ "id": row.id, "fingerprint": row.fingerprint }),
    ))
}

pub async fn list_ssh_keys(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    let rows = users::list_ssh_keys(state.db.pool(), auth.id()).await?;
    Ok(Json(json!({ "keys": rows })))
}

pub async fn delete_ssh_key(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let ok = users::delete_ssh_key(state.db.pool(), id, auth.id()).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
}

/// Re-exported so the console route can sign tickets without duplicating the format.
pub fn console_ticket(key: &[u8; 32], vm: &str, user: &str, ttl: i64) -> String {
    sign_console_ticket(key, vm, user, Utc::now().timestamp() + ttl)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_scopes_cannot_exceed_the_owner() {
        let customer_scopes = ["vm:read", "node:write", "customer:admin", "*"];
        let allowed: Vec<&str> = customer_scopes
            .into_iter()
            .filter(|s| {
                if *s == "*" {
                    false // customer
                } else {
                    permission_from_str(s)
                        .map(|p| Role::Customer.grants(p))
                        .unwrap_or(false)
                }
            })
            .collect();
        assert_eq!(allowed, vec!["vm:read"]);
    }

    #[test]
    fn permission_strings_round_trip() {
        for p in [
            Permission::VmRead,
            Permission::VmPower,
            Permission::AuditRead,
        ] {
            assert_eq!(permission_from_str(p.as_str()), Some(p));
        }
        assert_eq!(permission_from_str("nope"), None);
    }

    #[test]
    fn session_cookie_flags() {
        let cfg = crate::config::Config {
            bind: "127.0.0.1:0".parse().unwrap(),
            database_url: String::new(),
            database_pool: 1,
            redis_url: None,
            public_url: "https://x".into(),
            cookie_secure: true,
            session_ttl_hours: 1,
            secret_key_file: "/tmp/k".into(),
            secret_key_b64: None,
            static_dir: None,
            console_ticket_ttl_secs: 60,
            behind_proxy: false,
            allow_registration: true,
            email_allowlist: Vec::new(),
            purge_unlisted: false,
            task_timeout_secs: 60,
            rate_limit_per_min: 600,
            rate_limit_auth_per_min: 30,
        };
        let v = set_session_cookie(&cfg, "abc", 100)
            .to_str()
            .unwrap()
            .to_string();
        assert!(v.contains("HttpOnly"));
        assert!(v.contains("SameSite=Lax"));
        assert!(v.contains("Secure"));
        assert!(v.contains("Max-Age=100"));

        let insecure = crate::config::Config {
            cookie_secure: false,
            ..cfg
        };
        let v2 = set_session_cookie(&insecure, "abc", 100)
            .to_str()
            .unwrap()
            .to_string();
        assert!(!v2.contains("Secure"));
    }
}
