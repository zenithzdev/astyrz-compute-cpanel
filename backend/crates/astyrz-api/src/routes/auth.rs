//! Authentication, sessions, 2FA, API tokens and account settings.

use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use astyrz_auth::{generate_api_token, generate_token, hash_token, PasswordVerify, Totp};
use astyrz_core::rbac::{Permission, Role};
use astyrz_core::validation;
use astyrz_store::{users, UserPublic};

use crate::error::{ApiError, ApiResult};
use crate::extract::{AuthUser, SESSION_COOKIE};
use crate::middleware::{ClientIp, RequestId};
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

// Argon2 uses ~19 MiB per verification. Never block Tokio or queue unbounded jobs.
async fn password_work<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> ApiResult<T> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let permit = tokio::time::timeout(std::time::Duration::from_secs(3), SLOTS.acquire())
        .await
        .map_err(|_| ApiError::rate_limited(3))?
        .map_err(|_| ApiError::rate_limited(3))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(|e| ApiError::internal("password worker", e))
}

pub(super) async fn hash_password(plain: &str) -> ApiResult<String> {
    let plain = zeroize::Zeroizing::new(plain.to_owned());
    password_work(move || astyrz_auth::hash_password(&plain))
        .await?
        .map_err(|e| ApiError::internal("password hash", e))
}

async fn verify_password(plain: &str, stored: &str) -> ApiResult<PasswordVerify> {
    if plain.len() > 1024 {
        return Ok(PasswordVerify::Wrong);
    }
    let plain = zeroize::Zeroizing::new(plain.to_owned());
    let stored = stored.to_owned();
    password_work(move || astyrz_auth::verify_password(&plain, &stored)).await
}

async fn security_budget(state: &AppState, auth: &AuthUser) -> ApiResult<()> {
    auth.require_session()?;
    let d = state
        .limiter
        .check(
            &format!("security:{}", auth.id()),
            10,
            std::time::Duration::from_secs(300),
        )
        .await;
    if !d.allowed {
        return Err(ApiError::rate_limited(d.retry_after_secs));
    }
    Ok(())
}

fn recovery_hashes(codes: &[String]) -> Vec<String> {
    codes
        .iter()
        .map(|c| hex::encode(hash_token(c.trim())))
        .collect()
}

fn check_label(field: &'static str, value: &str, max: usize) -> ApiResult<()> {
    if value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(ApiError::validation_one(
            field,
            format!("Use up to {max} characters and no control characters."),
        ));
    }
    Ok(())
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
    if astyrz_store::platform::audit(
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
    .await
    .is_err()
    {
        tracing::error!(action, "audit write failed");
    }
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
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(body): Json<RegisterBody>,
) -> ApiResult<Response> {
    if !state.cfg.allow_registration {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "REGISTRATION_CLOSED",
            "Registration is closed. Contact support to get an account.",
        ));
    }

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
        tracing::warn!("sign-up refused: address is not allowlisted");
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "EMAIL_NOT_ALLOWED",
            "This panel is invite-only. Ask an administrator for access.",
        ));
    }

    validation::password(&body.password).map_err(|e| ApiError::validation(vec![e]))?;

    check_label(
        "display_name",
        body.display_name.as_deref().unwrap_or_default(),
        100,
    )?;
    let hash = hash_password(&body.password).await?;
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

    // Only the digest is stored. The link goes directly to the mailer.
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
    queue_verification(&state, &user.email, &verify);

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
    Extension(ClientIp(ip)): Extension<ClientIp>,
    headers: axum::http::HeaderMap,
    Json(body): Json<LoginBody>,
) -> ApiResult<Response> {
    let email = validation::email(&body.email).map_err(|e| ApiError::validation(vec![e]))?;
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(300).collect::<String>());

    // Rate limit by IP *and* by account so one noisy IP cannot lock out everybody, and a
    // distributed attempt on one account still gets throttled.
    let ip_key = format!("login:ip:{}", ip.as_deref().unwrap_or("unknown"));
    let acct_key = format!("login:acct:{}", hex::encode(hash_token(&email)));
    for (key, limit) in [(ip_key.as_str(), 20u32), (acct_key.as_str(), 10u32)] {
        let d = state
            .limiter
            .check(key, limit, std::time::Duration::from_secs(900))
            .await;
        if !d.allowed {
            return Err(ApiError::rate_limited(d.retry_after_secs));
        }
    }

    let user = users::find_by_email(state.db.pool(), &email).await?;

    let Some(user) = user else {
        // Burn comparable time so an attacker cannot enumerate accounts by timing.
        let _ = verify_password(
            &body.password,
            "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaA",
        )
        .await?;
        users::record_login_failure(
            state.db.pool(),
            &email,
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

    match verify_password(&body.password, &user.password_hash).await? {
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

    let mut matched_step = None;
    let mut recovery_hash = None;
    if user.totp_enabled {
        let secret = user
            .totp_secret_enc
            .as_ref()
            .ok_or_else(|| ApiError::internal("2fa", "totp enabled but no secret stored"))?;
        let secret = state
            .secrets
            .open(secret)
            .map_err(|e| ApiError::internal("2fa decrypt", e))?;
        let totp = std::str::from_utf8(&secret)
            .ok()
            .and_then(Totp::from_base32)
            .ok_or_else(|| ApiError::internal("open totp", "bad encoding"))?;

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

        if body.totp_code.is_some() {
            if supplied.len() == 6 && supplied.bytes().all(|c| c.is_ascii_digit()) {
                matched_step = totp.verify_step(&supplied);
            }
        } else if supplied.len() <= 64 && !supplied.trim().is_empty() {
            recovery_hash = Some(hex::encode(hash_token(supplied.trim())));
        }
    }

    let upgraded_hash = if astyrz_auth::password::needs_rehash(&user.password_hash) {
        Some(hash_password(&body.password).await?)
    } else {
        None
    };
    let token = generate_token();
    let csrf = generate_token();
    let Some(session_id) = users::finish_login(
        state.db.pool(),
        users::Login {
            user: &user,
            step: matched_step,
            recovery_hash: recovery_hash.as_deref(),
            upgraded_hash: upgraded_hash.as_deref(),
            token_hash: &hash_token(&token),
            csrf: &csrf,
            ip: ip.as_deref(),
            ua: ua.as_deref(),
            ttl_hours: state.cfg.session_ttl_hours as i32,
        },
    )
    .await?
    else {
        if !user.totp_enabled {
            return Err(ApiError::unauthenticated());
        }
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
            "That two-factor code is invalid or already used.",
        ));
    };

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
    auth.require_session()?;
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
    auth.require(Permission::AccountRead)?;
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
        VmCredentials,
        IpRequestWrite,
        VmCreate,
        VmDelete,
        VmMigrate,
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
    check_label(
        "display_name",
        body.display_name.as_deref().unwrap_or_default(),
        100,
    )?;
    check_label("company", body.company.as_deref().unwrap_or_default(), 150)?;
    check_label("timezone", body.timezone.as_deref().unwrap_or_default(), 64)?;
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
    security_budget(&state, &auth).await?;
    match verify_password(&body.current_password, &auth.user.password_hash).await? {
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
    let hash = hash_password(&body.new_password).await?;
    let revoked = users::replace_password(
        state.db.pool(),
        auth.id(),
        &hash,
        users::PasswordProof::Current {
            hash: &auth.user.password_hash,
            keep: auth.principal.session_id,
            revoke_others: body.revoke_others.unwrap_or(true),
        },
    )
    .await?
    .ok_or_else(ApiError::unauthenticated)?;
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
    auth.require(Permission::AccountRead)?;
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
    auth.require_session()?;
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
    auth.require(Permission::AccountRead)?;
    let rows = users::list_login_events(state.db.pool(), auth.id(), 50, 0).await?;
    Ok(Json(json!({ "events": rows })))
}

pub async fn notifications(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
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
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(body): Json<ResetRequestBody>,
) -> ApiResult<Json<Value>> {
    let email = validation::email(&body.email).map_err(|e| ApiError::validation(vec![e]))?;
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
    let account = state
        .limiter
        .check(
            &format!("reset:acct:{}", hex::encode(hash_token(&email))),
            3,
            std::time::Duration::from_secs(3600),
        )
        .await;
    if let Some(user) = users::find_by_email(state.db.pool(), &email)
        .await?
        .filter(|u| account.allowed && u.status == "active")
    {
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
            "{}/reset-password#token={}",
            state.cfg.public_url.trim_end_matches('/'),
            token
        );
        let email = user.email.clone();
        tokio::spawn(async move {
            if crate::mail::send_password_reset(&email, &link)
                .await
                .is_err()
            {
                tracing::error!("password reset mail could not be queued");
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
    let token = hash_token(&body.token);
    let Some(user_id) = sqlx::query_scalar::<_, Uuid>(
        "select user_id from verification_tokens
        where kind='password_reset' and token_hash=$1 and used_at is null and expires_at>now()",
    )
    .bind(&token)
    .fetch_optional(state.db.pool())
    .await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_TOKEN",
            "That reset link is invalid or has expired.",
        ));
    };
    let hash = hash_password(&body.password).await?;
    let revoked = users::replace_password(
        state.db.pool(),
        user_id,
        &hash,
        users::PasswordProof::Reset(&token),
    )
    .await?
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_TOKEN",
            "That reset link is invalid or has expired.",
        )
    })?;
    audit(
        &state,
        Some(user_id),
        None,
        "account.password_reset",
        None,
        None,
        None,
        json!({"revoked_sessions":revoked}),
    )
    .await;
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
    let Some(user_id) = users::verify_email(state.db.pool(), &hash_token(&body.token)).await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_TOKEN",
            "That link is invalid or has expired.",
        ));
    };
    audit(
        &state,
        Some(user_id),
        None,
        "account.email_verified",
        None,
        None,
        None,
        json!({}),
    )
    .await;
    Ok(Json(json!({ "ok": true })))
}

fn queue_verification(state: &AppState, email: &str, token: &str) {
    let link = format!(
        "{}/verify-email#token={token}",
        state.cfg.public_url.trim_end_matches('/')
    );
    let email = email.to_owned();
    tokio::spawn(async move {
        if crate::mail::send_verification(&email, &link).await.is_err() {
            tracing::error!("verification mail could not be queued");
        }
    });
}

pub async fn request_email_verification(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountWrite)?;
    if auth.user.email_verified_at.is_some() {
        return Ok(Json(json!({ "ok": true, "already_verified": true })));
    }
    let d = state
        .limiter
        .check(
            &format!("verify:{}", auth.id()),
            3,
            std::time::Duration::from_secs(3600),
        )
        .await;
    if !d.allowed {
        return Err(ApiError::rate_limited(d.retry_after_secs));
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
    queue_verification(&state, &auth.user.email, &token);
    Ok(Json(
        json!({ "ok": true, "message": "Verification email queued." }),
    ))
}

// ---------------------------------------------------------------- 2FA

pub async fn totp_setup(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    security_budget(&state, &auth).await?;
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
    if !users::stage_totp(
        state.db.pool(),
        &auth.user,
        &sealed,
        &recovery_hashes(&setup.recovery_codes),
    )
    .await?
    {
        return Err(ApiError::conflict(
            "Account security changed. Refresh and try again.",
        ));
    }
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
    security_budget(&state, &auth).await?;
    if auth.user.totp_enabled
        || body.recovery_codes.len() != 10
        || body.recovery_codes.iter().any(|c| c.len() > 64)
    {
        return Err(ApiError::conflict("Restart two-factor setup."));
    }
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
    let Some(step) = totp
        .verify_step(&body.code)
        .filter(|_| body.code.len() == 6)
    else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_2FA",
            "That code is not valid.",
        ));
    };
    let hashes = recovery_hashes(&body.recovery_codes);
    if !users::activate_totp(state.db.pool(), &auth.user, &hashes, step).await? {
        return Err(ApiError::conflict(
            "Setup changed. Start two-factor setup again.",
        ));
    }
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
    security_budget(&state, &auth).await?;
    match verify_password(&body.password, &auth.user.password_hash).await? {
        PasswordVerify::Ok => {}
        _ => {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "INVALID_PASSWORD",
                "Your password is not correct.",
            ))
        }
    }
    if !users::disable_totp(state.db.pool(), &auth.user).await? {
        return Err(ApiError::conflict(
            "Account security changed. Refresh and try again.",
        ));
    }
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
    auth.require_session()?;
    check_label("name", &body.name, 100)?;
    if body.name.trim().len() < 2 {
        return Err(ApiError::validation_one(
            "name",
            "Give the token a name you will recognise.",
        ));
    }

    // A token may never grant more than the owner already has.
    let requested = body.scopes.unwrap_or_else(|| vec!["vm:read".into()]);
    if requested.len() > 32 {
        return Err(ApiError::validation_one("scopes", "Too many scopes."));
    }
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
        auth.session.as_ref().ok_or_else(ApiError::forbidden)?,
        body.name.trim(),
        &parts.prefix,
        &hash_token(&rendered),
        &allowed,
        expires_at,
    )
    .await?
    .ok_or_else(ApiError::unauthenticated)?;

    audit(
        &state,
        Some(auth.id()),
        Some(&auth.user.role),
        "account.token_created",
        Some(("api_token", id.to_string())),
        None,
        None,
        json!({"scopes":allowed,"expires_at":expires_at}),
    )
    .await;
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
        VmCredentials,
        IpRequestWrite,
        VmCreate,
        VmDelete,
        VmMigrate,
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
    auth.require(Permission::ApiTokenManage)?;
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
    auth.require(Permission::ApiTokenManage)?;
    let ok = users::revoke_api_token(state.db.pool(), id, auth.id()).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    audit(
        &state,
        Some(auth.id()),
        Some(&auth.user.role),
        "account.token_revoked",
        Some(("api_token", id.to_string())),
        None,
        None,
        json!({}),
    )
    .await;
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
    check_label("name", &body.name, 100)?;
    let key =
        validation::ssh_public_key(&body.public_key).map_err(|e| ApiError::validation(vec![e]))?;
    // Fingerprint: SHA-256 of the key body, base64 — the same format ssh-keygen shows.
    use base64::Engine;
    let body_part = key.split_whitespace().nth(1).unwrap_or("");
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    use sha2::Digest;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(body_part)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(body_part))
        .map_err(|_| ApiError::validation_one("public_key", "Invalid SSH key encoding."))?;
    let algorithm = key.split_whitespace().next().unwrap_or_default().as_bytes();
    if decoded.len() < 4 + algorithm.len() + 4
        || decoded[..4] != (algorithm.len() as u32).to_be_bytes()
        || &decoded[4..4 + algorithm.len()] != algorithm
    {
        return Err(ApiError::validation_one(
            "public_key",
            "SSH key type does not match its data.",
        ));
    }
    hasher.update(decoded);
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
    auth.require(Permission::SshKeyManage)?;
    let rows = users::list_ssh_keys(state.db.pool(), auth.id()).await?;
    Ok(Json(json!({ "keys": rows })))
}

pub async fn delete_ssh_key(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::SshKeyManage)?;
    let ok = users::delete_ssh_key(state.db.pool(), id, auth.id()).await?;
    if !ok {
        return Err(ApiError::not_found());
    }
    Ok(Json(json!({ "ok": true })))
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
