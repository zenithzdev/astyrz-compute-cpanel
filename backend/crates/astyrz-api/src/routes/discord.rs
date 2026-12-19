//! Discord Member Pull routes.
//!
//! Customer routes (`/me/discord/*`) manage linking, consent and revocation. Administrator routes
//! (`/admin/discord/*`) drive recovery. The OAuth callback is the only public route; it is
//! protected by the single-use state row rather than by a session, because the browser may not
//! have SameSite-stable cookies across the Discord redirect.
//!
//! Tokens never appear in a response body. The status endpoint returns metadata (scopes, expiry,
//! revocation timestamp) only.

use std::time::Duration;

use astyrz_core::rbac::Permission;
use astyrz_discord::{
    audit as discord_audit, identity, membership, oauth, recovery, tokens, DiscordError,
};
use astyrz_store::discord as store;
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Path, Query, State, WebSocketUpgrade};
use axum::http::{header, HeaderMap};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::{client_ip_from_headers, AdminUser, AuthUser};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        // customer
        .route("/me/discord", get(me_discord).delete(disconnect))
        .route("/me/discord/oauth/start", post(start_oauth))
        .route("/me/discord/refresh", post(refresh))
        .route("/me/discord/revoke", post(revoke))
        .route("/me/discord/consent", post(set_consent))
        // public callback (state-protected)
        .route("/discord/oauth/callback", get(callback))
        // admin
        .route("/admin/discord/overview", get(admin_overview))
        .route("/admin/discord/stats", get(admin_stats))
        .route("/admin/discord/accounts", get(admin_accounts))
        .route("/admin/discord/jobs", get(admin_jobs).post(admin_start))
        .route("/admin/discord/active", get(admin_active))
        .route("/admin/discord/jobs/{id}", get(admin_job))
        .route("/admin/discord/jobs/{id}/action", post(admin_action))
        .route("/admin/discord/jobs/{id}/results", get(admin_job_results))
        .route("/admin/discord/jobs/{id}/report.csv", get(admin_report))
        .route("/admin/discord/check", post(admin_check))
        .route("/admin/discord/invite", post(admin_invite))
        .route(
            "/admin/discord/destinations",
            get(admin_destinations).post(admin_destination_upsert),
        )
        .route(
            "/admin/discord/destinations/{guild_id}",
            delete(admin_destination_delete),
        )
        .route("/admin/discord/audit", get(admin_audit))
        .route("/admin/discord/ws", get(admin_ws))
}

// ---------------------------------------------------------------- helpers

fn token_error(e: tokens::TokenError) -> ApiError {
    match e {
        tokens::TokenError::Revoked | tokens::TokenError::Expired => ApiError::new(
            axum::http::StatusCode::UNAUTHORIZED,
            "DISCORD_REAUTHORIZE",
            "Discord authorization is no longer valid. Reconnect your Discord account.",
        ),
        tokens::TokenError::Refresh(e) => e.into(),
        tokens::TokenError::Crypto | tokens::TokenError::Storage => {
            ApiError::internal("discord token", e)
        }
    }
}

fn validate_guild(guild_id: &str) -> ApiResult<()> {
    membership::validate_snowflake(guild_id)
        .map_err(|message| ApiError::validation_one("guild_id", message))
}

fn avatar_url(user_id: &str, hash: Option<&str>) -> Option<String> {
    hash.map(|hash| {
        let ext = if hash.starts_with("a_") { "gif" } else { "png" };
        format!("https://cdn.discordapp.com/avatars/{user_id}/{hash}.{ext}?size=128")
    })
}

fn authorization_status(auth: &store::DiscordAuthorization) -> &'static str {
    if auth.revoked_at.is_some() {
        "revoked"
    } else if auth
        .refresh_expires_at
        .map(|e| e <= chrono::Utc::now())
        .unwrap_or(false)
    {
        "expired"
    } else {
        "active"
    }
}

fn authorization_view(auth: Option<&store::DiscordAuthorization>) -> Value {
    match auth {
        None => json!({ "status": "missing" }),
        Some(auth) => json!({
            "status": authorization_status(auth),
            "scopes": auth.scopes,
            "guilds_join": auth.guilds_join,
            "consented_at": auth.consented_at,
            "access_expires_at": auth.access_expires_at,
            "refresh_expires_at": auth.refresh_expires_at,
            "last_refreshed_at": auth.last_refreshed_at,
            "revoked_at": auth.revoked_at,
            "revoke_reason": auth.revoke_reason,
        }),
    }
}

async fn audit(
    state: &AppState,
    actor_id: Option<Uuid>,
    actor_role: &str,
    action: &str,
    job_id: Option<Uuid>,
    account_id: Option<Uuid>,
    guild_id: Option<&str>,
    discord_user_id: Option<&str>,
    ip: Option<&str>,
    metadata: Value,
) {
    discord_audit::best_effort(
        state.db.pool(),
        discord_audit::Event {
            actor_id,
            actor_role: Some(actor_role),
            action,
            job_id,
            discord_account_id: account_id,
            guild_id,
            discord_user_id,
            ip,
            metadata,
        },
    )
    .await;
}

// ---------------------------------------------------------------- customer status

pub async fn me_discord(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountRead)?;
    state.discord()?;
    let account = store::find_account_by_user(state.db.pool(), auth.id()).await?;
    let destinations = store::list_destinations(state.db.pool()).await?;

    let Some(account) = account else {
        return Ok(Json(json!({
            "connected": false,
            "account": null,
            "authorization": authorization_view(None),
            "destinations": destinations.into_iter().filter(|d| d.enabled).map(|d| json!({
                "guild_id": d.guild_id,
                "name": d.name,
                "consented": false,
            })).collect::<Vec<_>>(),
        })));
    };

    let authorization = store::find_authorization(state.db.pool(), account.id).await?;
    let consents = store::list_consents(state.db.pool(), account.id).await?;
    let consented: std::collections::HashSet<&str> =
        consents.iter().map(|c| c.guild_id.as_str()).collect();

    Ok(Json(json!({
        "connected": true,
        "account": {
            "id": account.id,
            "discord_user_id": account.discord_user_id,
            "username": account.username,
            "global_name": account.global_name,
            "avatar_url": avatar_url(&account.discord_user_id, account.avatar_hash.as_deref()),
            "email": account.email,
            "email_verified": account.email_verified,
            "linked_at": account.created_at,
        },
        "authorization": authorization_view(authorization.as_ref()),
        "destinations": destinations.into_iter().filter(|d| d.enabled).map(|d| json!({
            "guild_id": d.guild_id,
            "name": d.name,
            "consented": consented.contains(d.guild_id.as_str()),
        })).collect::<Vec<_>>(),
    })))
}

// ---------------------------------------------------------------- OAuth

#[derive(Debug, Deserialize)]
pub struct StartBody {
    #[serde(default)]
    pub consent: bool,
    pub return_path: Option<String>,
}

/// Starts the authorization-code + PKCE flow.
///
/// `consent: true` is mandatory and is stored with the state row. A callback whose state does not
/// carry that flag will link the identity but will not record guild-join consent, so the pull
/// engine can never treat it as permission to add the user to a guild.
pub async fn start_oauth(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Json(body): Json<StartBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountWrite)?;
    if !body.consent {
        return Err(ApiError::new(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "CONSENT_REQUIRED",
            "Tick the consent box before connecting Discord.",
        ));
    }
    let rt = state.discord()?;

    let pkce = oauth::new_pkce();
    let state_token = oauth::new_state();
    let sealed_verifier = state
        .secrets
        .seal(pkce.verifier.as_bytes())
        .map_err(|e| ApiError::internal("seal pkce verifier", e))?;
    let return_path = oauth::safe_return_path(body.return_path.as_deref());

    store::create_oauth_state(
        state.db.pool(),
        store::NewOAuthState {
            user_id: auth.id(),
            state_hash: &oauth::state_hash(&state_token),
            pkce_verifier_enc: &sealed_verifier,
            return_path: &return_path,
            consent_granted: true,
        },
    )
    .await?;

    let url = oauth::authorize_url(&rt.cfg, &state_token, &pkce.challenge)
        .map_err(|e| ApiError::internal("build Discord authorize URL", e))?;

    let ip = client_ip_from_headers(&headers, state.cfg.behind_proxy);
    audit(
        &state,
        Some(auth.id()),
        auth.user.role.as_str(),
        "discord.oauth.start",
        None,
        None,
        None,
        None,
        ip.as_deref(),
        json!({ "return_path": return_path }),
    )
    .await;

    Ok(Json(json!({ "url": url, "expires_in": 600 })))
}

#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

pub async fn callback(
    State(state): State<AppState>,
    Query(query): Query<CallbackQuery>,
) -> Response {
    if let Some(error) = query.error.as_deref() {
        tracing::info!(error, "Discord OAuth was declined");
        return redirect_account(&state, "denied");
    }
    let (Some(code), Some(state_token)) = (query.code.as_deref(), query.state.as_deref()) else {
        return redirect_account(&state, "invalid_request");
    };
    let rt = match state.discord() {
        Ok(rt) => rt.clone(),
        Err(_) => return redirect_account(&state, "not_configured"),
    };

    let Some(oauth_state) =
        store::take_oauth_state(state.db.pool(), &oauth::state_hash(state_token))
            .await
            .unwrap_or(None)
    else {
        return redirect_account(&state, "invalid_state");
    };

    let verifier = match state.secrets.open_string(&oauth_state.pkce_verifier_enc) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(error = %e, "could not open the PKCE verifier");
            return redirect_account(&state, "error");
        }
    };

    let token_set = match rt
        .api
        .exchange_code(code, verifier.as_str(), &rt.cfg.redirect_uri)
        .await
    {
        Ok(tokens) => tokens,
        Err(e) => {
            tracing::warn!(error = %e, "Discord code exchange failed");
            return match e {
                DiscordError::InvalidGrant | DiscordError::Unauthorized => {
                    redirect_account(&state, "denied")
                }
                _ => redirect_account(&state, "error"),
            };
        }
    };

    let account = match identity::link(
        rt.api.as_ref(),
        state.db.pool(),
        oauth_state.user_id,
        &token_set.access_token,
    )
    .await
    {
        Ok(account) => account,
        Err(DiscordError::Conflict(_)) => return redirect_account(&state, "conflict"),
        Err(e) => {
            tracing::warn!(error = %e, "Discord identity link failed");
            return redirect_account(&state, "error");
        }
    };

    let sealed = match tokens::SealedTokens::new(&state.secrets, &token_set, chrono::Utc::now()) {
        Ok(sealed) => sealed,
        Err(e) => {
            tracing::error!(error = %e, "could not seal Discord tokens");
            return redirect_account(&state, "error");
        }
    };

    let guilds_join = token_set.has_guilds_join();
    if let Err(e) = store::upsert_authorization(
        state.db.pool(),
        account.id,
        store::NewAuthorization {
            access_token_enc: &sealed.access_token_enc,
            refresh_token_enc: sealed.refresh_token_enc.as_deref(),
            access_expires_at: sealed.access_expires_at,
            refresh_expires_at: Some(sealed.refresh_expires_at),
            scopes: &token_set.scopes(),
            token_type: &token_set.token_type,
            guilds_join,
            consented: oauth_state.consent_granted && guilds_join,
        },
    )
    .await
    {
        tracing::error!(error = %e, "could not store the Discord authorization");
        return redirect_account(&state, "error");
    }

    audit(
        &state,
        Some(oauth_state.user_id),
        "customer",
        "discord.oauth.link",
        None,
        Some(account.id),
        None,
        Some(&account.discord_user_id),
        None,
        json!({ "guilds_join": guilds_join, "scopes": token_set.scopes() }),
    )
    .await;

    let base = state.cfg.public_url.trim_end_matches('/');
    let separator = if oauth_state.return_path.contains('?') {
        '&'
    } else {
        '?'
    };
    Redirect::to(&format!(
        "{base}{}{}discord=linked",
        oauth_state.return_path, separator
    ))
    .into_response()
}

fn redirect_account(state: &AppState, flag: &str) -> Response {
    let base = state.cfg.public_url.trim_end_matches('/');
    Redirect::to(&format!("{base}/account?discord={flag}")).into_response()
}

// ---------------------------------------------------------------- token lifecycle

pub async fn refresh(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountWrite)?;
    let rt = state.discord()?;
    let account = store::find_account_by_user(state.db.pool(), auth.id())
        .await?
        .ok_or_else(|| {
            ApiError::new(
                axum::http::StatusCode::NOT_FOUND,
                "DISCORD_NOT_LINKED",
                "Connect Discord first.",
            )
        })?;

    tokens::ensure_access_token(
        rt.api.as_ref(),
        &state.secrets,
        state.db.pool(),
        account.id,
        chrono::Utc::now(),
    )
    .await
    .map_err(token_error)?;

    let authorization = store::find_authorization(state.db.pool(), account.id).await?;
    audit(
        &state,
        Some(auth.id()),
        auth.user.role.as_str(),
        "discord.token.refresh",
        None,
        Some(account.id),
        None,
        Some(&account.discord_user_id),
        None,
        json!({}),
    )
    .await;

    Ok(Json(json!({
        "authorization": authorization_view(authorization.as_ref()),
    })))
}

pub async fn revoke(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountWrite)?;
    let rt = state.discord()?;
    let account = store::find_account_by_user(state.db.pool(), auth.id())
        .await?
        .ok_or_else(|| {
            ApiError::new(
                axum::http::StatusCode::NOT_FOUND,
                "DISCORD_NOT_LINKED",
                "Connect Discord first.",
            )
        })?;

    tokens::revoke(
        rt.api.as_ref(),
        &state.secrets,
        state.db.pool(),
        account.id,
        "user_revoked",
    )
    .await
    .map_err(token_error)?;

    audit(
        &state,
        Some(auth.id()),
        auth.user.role.as_str(),
        "discord.oauth.revoke",
        None,
        Some(account.id),
        None,
        Some(&account.discord_user_id),
        None,
        json!({}),
    )
    .await;

    let authorization = store::find_authorization(state.db.pool(), account.id).await?;
    Ok(Json(json!({
        "authorization": authorization_view(authorization.as_ref()),
    })))
}

pub async fn disconnect(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountWrite)?;
    let Some(account) = store::find_account_by_user(state.db.pool(), auth.id()).await? else {
        return Ok(Json(json!({ "disconnected": true })));
    };

    if let Ok(rt) = state.discord() {
        let _ = tokens::revoke(
            rt.api.as_ref(),
            &state.secrets,
            state.db.pool(),
            account.id,
            "user_disconnected",
        )
        .await;
    }

    audit(
        &state,
        Some(auth.id()),
        auth.user.role.as_str(),
        "discord.account.disconnect",
        None,
        Some(account.id),
        None,
        Some(&account.discord_user_id),
        None,
        json!({ "discord_user_id": account.discord_user_id }),
    )
    .await;

    store::delete_account(state.db.pool(), account.id).await?;
    Ok(Json(json!({ "disconnected": true })))
}

#[derive(Debug, Deserialize)]
pub struct ConsentBody {
    pub guild_id: String,
    #[serde(default)]
    pub consent: bool,
}

pub async fn set_consent(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<ConsentBody>,
) -> ApiResult<Json<Value>> {
    auth.require(Permission::AccountWrite)?;
    validate_guild(&body.guild_id)?;
    let account = store::find_account_by_user(state.db.pool(), auth.id())
        .await?
        .ok_or_else(|| {
            ApiError::new(
                axum::http::StatusCode::NOT_FOUND,
                "DISCORD_NOT_LINKED",
                "Connect Discord first.",
            )
        })?;
    let destination = store::find_destination(state.db.pool(), &body.guild_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if !destination.enabled {
        return Err(ApiError::conflict("That destination guild is disabled."));
    }

    store::set_consent(state.db.pool(), account.id, &body.guild_id, body.consent).await?;

    audit(
        &state,
        Some(auth.id()),
        auth.user.role.as_str(),
        if body.consent {
            "discord.consent.grant"
        } else {
            "discord.consent.withdraw"
        },
        None,
        Some(account.id),
        Some(&body.guild_id),
        Some(&account.discord_user_id),
        None,
        json!({ "guild_name": destination.name }),
    )
    .await;

    Ok(Json(json!({
        "guild_id": body.guild_id,
        "consented": body.consent,
    })))
}

// ---------------------------------------------------------------- admin: overview

#[derive(Debug, Deserialize)]
pub struct GuildQuery {
    pub guild_id: Option<String>,
}

pub async fn admin_overview(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(query): Query<GuildQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    state.discord()?;
    let overview = recovery::overview(state.db.pool(), query.guild_id.as_deref()).await?;
    Ok(Json(json!(overview)))
}

pub async fn admin_stats(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(query): Query<GuildQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    state.discord()?;
    let overview = recovery::overview(state.db.pool(), query.guild_id.as_deref()).await?;
    Ok(Json(json!({
        "global": overview.global,
        "job": overview.job,
        "latest_job": overview.latest_job,
        "destinations": overview.destinations,
    })))
}

#[derive(Debug, Deserialize)]
pub struct AccountQuery {
    pub q: Option<String>,
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn admin_accounts(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(query): Query<AccountQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    let filter = store::AccountFilter {
        q: query.q.clone(),
        status: query.status.clone(),
    };
    let accounts = store::list_accounts(
        state.db.pool(),
        store::AccountFilter {
            q: query.q.clone(),
            status: query.status.clone(),
        },
        query.limit.unwrap_or(50),
        query.offset.unwrap_or(0),
    )
    .await?;
    let total = store::list_accounts_count(state.db.pool(), filter).await?;
    Ok(Json(json!({ "accounts": accounts, "total": total })))
}

// ---------------------------------------------------------------- admin: jobs

pub async fn admin_jobs(State(state): State<AppState>, admin: AdminUser) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    let jobs = store::list_jobs(state.db.pool(), 50).await?;
    Ok(Json(json!({ "jobs": jobs })))
}

#[derive(Debug, Deserialize)]
pub struct ActiveQuery {
    pub guild_id: String,
}

pub async fn admin_active(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(query): Query<ActiveQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    validate_guild(&query.guild_id)?;
    let selected = match store::active_job(state.db.pool(), &query.guild_id).await? {
        Some(job) => Some(job),
        None => store::latest_job(state.db.pool(), Some(&query.guild_id)).await?,
    };
    let summary = match selected {
        Some(job) => Some(recovery::JobSummary {
            counts: store::result_counts(state.db.pool(), job.id).await?,
            job,
        }),
        None => None,
    };
    Ok(Json(json!({ "job": summary })))
}

pub async fn admin_job(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    let summary = recovery::job_detail(state.db.pool(), id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let audit = store::list_audit(state.db.pool(), Some(id), 100).await?;
    Ok(Json(json!({ "job": summary, "audit": audit })))
}

#[derive(Debug, Deserialize)]
pub struct StartJobBody {
    pub guild_id: String,
    pub guild_name: Option<String>,
    pub invite_channel_id: Option<String>,
    pub batch_size: Option<i32>,
}

pub async fn admin_start(
    State(state): State<AppState>,
    admin: AdminUser,
    headers: HeaderMap,
    Json(body): Json<StartJobBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    validate_guild(&body.guild_id)?;
    let rt = state.discord()?;

    let existing = store::find_destination(state.db.pool(), &body.guild_id).await?;
    if existing.is_none() || body.guild_name.is_some() {
        let name = match body
            .guild_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(name) => name.to_string(),
            None => {
                let info = membership::guild(rt.api.as_ref(), &body.guild_id).await?;
                info.name
            }
        };
        store::upsert_destination(
            state.db.pool(),
            &body.guild_id,
            &name,
            body.invite_channel_id.as_deref(),
            Some(admin.0.id()),
        )
        .await?;
    }

    let job = store::create_job(
        state.db.pool(),
        &body.guild_id,
        Some(admin.0.id()),
        body.batch_size.unwrap_or(rt.cfg.batch_size as i32),
    )
    .await?;

    let ip = client_ip_from_headers(&headers, state.cfg.behind_proxy);
    audit(
        &state,
        Some(admin.0.id()),
        "admin",
        "discord.member_pull.start",
        Some(job.id),
        None,
        Some(&job.guild_id),
        None,
        ip.as_deref(),
        json!({ "total": job.total, "batch_size": job.batch_size }),
    )
    .await;

    let counts = store::result_counts(state.db.pool(), job.id).await?;
    Ok(Json(json!({ "job": job, "counts": counts })))
}

#[derive(Debug, Deserialize)]
pub struct ActionBody {
    pub action: String,
}

pub async fn admin_action(
    State(state): State<AppState>,
    admin: AdminUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<ActionBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    if !matches!(body.action.as_str(), "pause" | "resume" | "cancel") {
        return Err(ApiError::validation_one(
            "action",
            "action must be pause, resume or cancel",
        ));
    }

    let job = store::transition(state.db.pool(), id, &body.action)
        .await?
        .ok_or_else(ApiError::not_found)?;

    let ip = client_ip_from_headers(&headers, state.cfg.behind_proxy);
    audit(
        &state,
        Some(admin.0.id()),
        "admin",
        &format!("discord.member_pull.{}", body.action),
        Some(job.id),
        None,
        Some(&job.guild_id),
        None,
        ip.as_deref(),
        json!({ "status": job.status }),
    )
    .await;

    Ok(Json(json!({ "job": job })))
}

#[derive(Debug, Deserialize)]
pub struct ResultsQuery {
    pub status: Option<String>,
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn admin_job_results(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ResultsQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    if store::get_job(state.db.pool(), id).await?.is_none() {
        return Err(ApiError::not_found());
    }
    let rows = store::job_results(
        state.db.pool(),
        id,
        query.status.as_deref().filter(|s| !s.is_empty()),
        query.q.as_deref().filter(|s| !s.trim().is_empty()),
        query.limit.unwrap_or(50),
        query.offset.unwrap_or(0),
    )
    .await?;
    let total = store::job_results_count(
        state.db.pool(),
        id,
        query.status.as_deref().filter(|s| !s.is_empty()),
        query.q.as_deref().filter(|s| !s.trim().is_empty()),
    )
    .await?;
    Ok(Json(json!({ "results": rows, "total": total })))
}

pub async fn admin_report(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    admin.0.require(Permission::AuditRead)?;
    let Some((_job, csv)) = recovery::report(state.db.pool(), id).await? else {
        return Err(ApiError::not_found());
    };
    let filename = format!("astyrz-discord-recovery-{id}.csv");
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        csv,
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
pub struct CheckBody {
    pub guild_id: String,
    pub limit: Option<i64>,
}

pub async fn admin_check(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(body): Json<CheckBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    validate_guild(&body.guild_id)?;
    let rt = state.discord()?;
    let report = recovery::check_guild(
        rt.api.as_ref(),
        state.db.pool(),
        &body.guild_id,
        body.limit.unwrap_or(50),
    )
    .await?;

    audit(
        &state,
        Some(admin.0.id()),
        "admin",
        "discord.member_pull.check",
        None,
        None,
        Some(&body.guild_id),
        None,
        None,
        json!({
            "checked": report.checked,
            "present": report.present,
            "absent": report.absent,
            "failed": report.failed,
            "rate_limited": report.rate_limited,
        }),
    )
    .await;

    Ok(Json(json!(report)))
}

#[derive(Debug, Deserialize)]
pub struct InviteBody {
    pub guild_id: String,
}

pub async fn admin_invite(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(body): Json<InviteBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    validate_guild(&body.guild_id)?;
    let rt = state.discord()?;
    let link = recovery::generate_invite(rt.api.as_ref(), state.db.pool(), &body.guild_id).await?;

    audit(
        &state,
        Some(admin.0.id()),
        "admin",
        "discord.member_pull.invite",
        None,
        None,
        Some(&body.guild_id),
        None,
        None,
        json!({ "url": link.url }),
    )
    .await;

    Ok(Json(json!(link)))
}

// ---------------------------------------------------------------- admin: destinations

pub async fn admin_destinations(
    State(state): State<AppState>,
    admin: AdminUser,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    let destinations = store::list_destinations(state.db.pool()).await?;
    let counts = store::consent_counts(state.db.pool()).await?;
    Ok(Json(json!({
        "destinations": destinations.into_iter().map(|d| {
            let consented = counts.iter().find(|c| c.guild_id == d.guild_id).map(|c| c.consented).unwrap_or(0);
            json!({ "guild_id": d.guild_id, "name": d.name, "invite_channel_id": d.invite_channel_id, "enabled": d.enabled, "consented": consented, "created_at": d.created_at })
        }).collect::<Vec<_>>()
    })))
}

#[derive(Debug, Deserialize)]
pub struct DestinationBody {
    pub guild_id: String,
    pub name: Option<String>,
    pub invite_channel_id: Option<String>,
    pub enabled: Option<bool>,
}

pub async fn admin_destination_upsert(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(body): Json<DestinationBody>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    validate_guild(&body.guild_id)?;
    let rt = state.discord()?;

    let name = match body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => name.to_string(),
        None => {
            membership::guild(rt.api.as_ref(), &body.guild_id)
                .await?
                .name
        }
    };

    let destination = store::upsert_destination(
        state.db.pool(),
        &body.guild_id,
        &name,
        body.invite_channel_id.as_deref(),
        Some(admin.0.id()),
    )
    .await?;
    if let Some(enabled) = body.enabled {
        store::set_destination_enabled(state.db.pool(), &body.guild_id, enabled).await?;
    }

    audit(
        &state,
        Some(admin.0.id()),
        "admin",
        "discord.destination.upsert",
        None,
        None,
        Some(&body.guild_id),
        None,
        None,
        json!({ "name": destination.name, "enabled": body.enabled }),
    )
    .await;

    Ok(Json(json!({ "destination": destination })))
}

pub async fn admin_destination_delete(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(guild_id): Path<String>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::CustomerAdmin)?;
    validate_guild(&guild_id)?;
    let jobs = store::count_jobs_for_guild(state.db.pool(), &guild_id).await?;
    if jobs > 0 {
        store::set_destination_enabled(state.db.pool(), &guild_id, false).await?;
        return Err(ApiError::conflict(
            "This destination has recovery history and was disabled instead of deleted.",
        ));
    }
    let deleted = store::delete_destination(state.db.pool(), &guild_id).await?;
    if !deleted {
        return Err(ApiError::not_found());
    }
    audit(
        &state,
        Some(admin.0.id()),
        "admin",
        "discord.destination.delete",
        None,
        None,
        Some(&guild_id),
        None,
        None,
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------- admin: audit

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    pub job_id: Option<Uuid>,
    pub limit: Option<i64>,
}

pub async fn admin_audit(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(query): Query<AuditQuery>,
) -> ApiResult<Json<Value>> {
    admin.0.require(Permission::AuditRead)?;
    let rows = store::list_audit(state.db.pool(), query.job_id, query.limit.unwrap_or(100)).await?;
    Ok(Json(json!({ "audit": rows })))
}

// ---------------------------------------------------------------- websocket

pub async fn admin_ws(
    State(state): State<AppState>,
    admin: AdminUser,
    Query(query): Query<GuildQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    if admin.0.require(Permission::AuditRead).is_err() {
        return ApiError::forbidden().into_response();
    }
    ws.max_message_size(4096)
        .max_frame_size(4096)
        .on_upgrade(move |socket| async move {
            admin
                .0
                .supervise(&state, None, ws_loop(state.clone(), query.guild_id, socket))
                .await;
        })
}

async fn ws_loop(state: AppState, guild_id: Option<String>, socket: WebSocket) {
    let (mut tx, mut rx) = socket.split();
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let frame = match recovery::overview(state.db.pool(), guild_id.as_deref()).await {
                    Ok(overview) => json!({ "type": "discord.recovery", "data": overview }),
                    Err(e) => {
                        tracing::warn!(error = %e, "could not build the Discord recovery overview");
                        json!({
                            "type": "error",
                            "message": "The recovery overview is temporarily unavailable."
                        })
                    }
                };
                if tx.send(Message::Text(frame.to_string().into())).await.is_err() {
                    break;
                }
            }
            incoming = rx.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Text(text))) if text.as_str() == "ping" => {
                        let _ = tx.send(Message::Text(json!({"type":"pong"}).to_string().into())).await;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
}

/// The OAuth callback renders a tiny HTML page only when the frontend is not being served; in
/// normal deployments every outcome is a redirect. Keeping an HTML fallback avoids a blank 404
/// while an operator is configuring the panel.
#[allow(dead_code)]
async fn plain(message: &str) -> Response {
    Html(format!(
        "<!doctype html><meta charset=utf-8><title>Astyrz</title>\
         <body style=\"background:#08090b;color:#edeff3;font-family:system-ui;padding:48px\">\
         <h1 style=\"font-size:18px\">Discord verification</h1><p>{message}</p></body>"
    ))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use astyrz_auth::{RateLimiter, SecretBox};
    use astyrz_core::rbac::{Principal, Role};
    use astyrz_store::Db;
    use std::sync::Arc;

    static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    async fn test_state(with_discord: bool) -> Option<(AppState, uuid::Uuid)> {
        let url = std::env::var("TEST_DATABASE_URL").ok()?;
        let db = Db::connect(&url, 4).await.unwrap();
        db.assert_test_database()
            .await
            .expect("test database guard");
        db.migrate().await.unwrap();
        sqlx::query(
            "truncate discord_audit_logs, discord_recovery_jobs, discord_guild_consents,
                      discord_memberships, discord_authorizations, discord_oauth_states,
                      discord_destinations, discord_accounts, users cascade",
        )
        .execute(db.pool())
        .await
        .unwrap();

        let cfg = crate::config::Config {
            bind: "127.0.0.1:0".parse().unwrap(),
            database_url: url.clone(),
            database_pool: 2,
            redis_url: None,
            public_url: "https://panel.example.test".into(),
            cookie_secure: false,
            session_ttl_hours: 1,
            secret_key_file: "/tmp/astyrz-test-key".into(),
            secret_key_b64: None,
            console_ticket_ttl_secs: 60,
            static_dir: None,
            behind_proxy: false,
            allow_registration: true,
            email_allowlist: Vec::new(),
            purge_unlisted: false,
            task_timeout_secs: 60,
            rate_limit_per_min: 600,
            rate_limit_auth_per_min: 30,
        };
        let secrets = SecretBox::from_key_bytes(&[3u8; 32]).unwrap();
        let discord = if with_discord {
            let dcfg = astyrz_discord::DiscordConfig::from_lookup(|key| match key {
                "DISCORD_CLIENT_ID" => Some("123456789012345678".into()),
                "DISCORD_CLIENT_SECRET" => Some("secret".into()),
                "DISCORD_BOT_TOKEN" => Some("bot".into()),
                _ => None,
            })
            .unwrap()
            .unwrap();
            let api = astyrz_discord::HttpDiscordApi::new(dcfg.clone()).unwrap();
            Some(Arc::new(astyrz_discord::DiscordRuntime::with_api(
                dcfg,
                Arc::new(api),
            )))
        } else {
            None
        };
        let state = AppState::new(db, cfg, secrets, RateLimiter::new(None), [5u8; 32], discord);

        let user = astyrz_store::users::create(
            state.db.pool(),
            astyrz_store::users::NewUser {
                email: "route-test@example.test",
                password_hash: "x",
                role: "customer",
                display_name: None,
                plan_id: None,
            },
        )
        .await
        .unwrap();
        Some((state, user.id))
    }

    fn auth_for(user: &astyrz_store::User) -> AuthUser {
        AuthUser {
            user: user.clone(),
            principal: Principal {
                user_id: user.id,
                role: Role::Customer,
                scopes: None,
                session_id: None,
            },
            session: None,
            token_id: None,
        }
    }

    #[tokio::test]
    async fn discord_api_guards_and_redaction() {
        let _guard = TEST_LOCK.lock().await;
        let Some((state, user_id)) = test_state(true).await else {
            eprintln!("skipping: TEST_DATABASE_URL is not set");
            return;
        };
        let user = astyrz_store::users::find_by_id(state.db.pool(), user_id)
            .await
            .unwrap()
            .unwrap();
        let auth = auth_for(&user);

        // A linked account with a recognisable secret in the encrypted column.
        let account = store::link_account(
            state.db.pool(),
            store::NewDiscordAccount {
                user_id,
                discord_user_id: "555555555555555555",
                username: "route-tester",
                global_name: Some("Route Tester"),
                discriminator: Some("0"),
                avatar_hash: None,
                email: Some("route@example.test"),
                email_verified: true,
            },
        )
        .await
        .unwrap();
        store::upsert_authorization(
            state.db.pool(),
            account.id,
            store::NewAuthorization {
                access_token_enc: b"ZZZ_SECRET_TOKEN_ZZZ",
                refresh_token_enc: Some(b"ZZZ_REFRESH_SECRET_ZZZ"),
                access_expires_at: chrono::Utc::now() + chrono::Duration::hours(1),
                refresh_expires_at: Some(chrono::Utc::now() + chrono::Duration::days(1)),
                scopes: &["identify".into(), "guilds.join".into()],
                token_type: "Bearer",
                guilds_join: true,
                consented: true,
            },
        )
        .await
        .unwrap();

        let status = me_discord(State(state.clone()), auth.clone())
            .await
            .unwrap();
        let rendered = serde_json::to_string(&status.0).unwrap();
        assert!(rendered.contains("\"connected\":true"));
        assert!(!rendered.contains("ZZZ_SECRET_TOKEN_ZZZ"));
        assert!(!rendered.contains("ZZZ_REFRESH_SECRET_ZZZ"));
        assert!(!rendered.contains("access_token"));
        assert!(!rendered.contains("refresh_token\""));

        // Consent is mandatory before the flow even starts.
        let missing_consent = start_oauth(
            State(state.clone()),
            auth.clone(),
            HeaderMap::new(),
            Json(StartBody {
                consent: false,
                return_path: None,
            }),
        )
        .await;
        let error = missing_consent.err().expect("consent must be required");
        assert_eq!(error.status, axum::http::StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "CONSENT_REQUIRED");

        // An unknown state is rejected without calling Discord.
        let response = callback(
            State(state.clone()),
            Query(CallbackQuery {
                code: Some("code".into()),
                state: Some("unknown-state".into()),
                error: None,
            }),
        )
        .await;
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        assert!(
            location.ends_with("/account?discord=invalid_state"),
            "{location}"
        );

        // A customer can construct an AdminUser only in a test; the handler's own refusal is what
        // protects `/admin/*` in production in addition to the extractor.
        let refused = admin_overview(
            State(state.clone()),
            AdminUser(auth.clone()),
            Query(GuildQuery { guild_id: None }),
        )
        .await;
        assert!(refused.is_err());
        assert_eq!(
            refused.unwrap_err().status,
            axum::http::StatusCode::FORBIDDEN
        );

        let refused_start = admin_start(
            State(state.clone()),
            AdminUser(auth.clone()),
            HeaderMap::new(),
            Json(StartJobBody {
                guild_id: "123456789012345678".into(),
                guild_name: None,
                invite_channel_id: None,
                batch_size: None,
            }),
        )
        .await;
        assert!(refused_start.is_err());

        // A customer may not use the admin audit feed either.
        let refused_audit = admin_audit(
            State(state.clone()),
            AdminUser(auth),
            Query(AuditQuery {
                job_id: None,
                limit: None,
            }),
        )
        .await;
        assert!(refused_audit.is_err());
    }

    #[tokio::test]
    async fn discord_routes_answer_503_when_not_configured() {
        let _guard = TEST_LOCK.lock().await;
        let Some((state, user_id)) = test_state(false).await else {
            eprintln!("skipping: TEST_DATABASE_URL is not set");
            return;
        };
        let user = astyrz_store::users::find_by_id(state.db.pool(), user_id)
            .await
            .unwrap()
            .unwrap();
        let error = me_discord(State(state.clone()), auth_for(&user))
            .await
            .err()
            .expect("status needs Discord configuration");
        assert_eq!(error.status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error.code, "DISCORD_NOT_CONFIGURED");

        let error = start_oauth(
            State(state),
            auth_for(&user),
            HeaderMap::new(),
            Json(StartBody {
                consent: true,
                return_path: None,
            }),
        )
        .await
        .err()
        .expect("start needs Discord configuration");
        assert_eq!(error.code, "DISCORD_NOT_CONFIGURED");
    }
}
