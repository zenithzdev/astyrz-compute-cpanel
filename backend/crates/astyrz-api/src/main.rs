//! Binary entry point: configuration, logging, storage, background jobs and the HTTP server.

mod automation;
mod config;
mod error;
mod extract;
mod guest_ops;
mod jobs;
mod mail;
mod maintenance;
mod middleware;
mod pdf;
mod routes;
mod state;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use astyrz_auth::{RateLimiter, SecretBox};
use astyrz_store::Db;
use tokio::net::TcpListener;
use tokio::signal;
use tower_http::services::{ServeDir, ServeFile};

use crate::config::Config;
use crate::state::AppState;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Structured logs. JSON when ASTYRZ_LOG_JSON=1 (production), pretty otherwise.
    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,astyrz_api=debug"));
    if std::env::var("ASTYRZ_LOG_JSON").as_deref() == Ok("1") {
        tracing_subscriber::fmt()
            .json()
            .with_env_filter(env_filter)
            .with_current_span(false)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(env_filter).init();
    }

    let cfg = Config::from_env().map_err(|e| {
        eprintln!("configuration error: {e}");
        e
    })?;

    let key = cfg.secret_key()?;
    let secrets = SecretBox::from_key_bytes(&key)?;

    // The console ticket key is derived from the master key so a single deployment secret is
    // enough, while keeping the two uses cryptographically separate.
    let mut console_key = [0u8; 32];
    {
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        h.update(b"astyrz-console-ticket-v1");
        h.update(key);
        console_key.copy_from_slice(&h.finalize());
    }

    let db = Db::connect(&cfg.database_url, cfg.database_pool).await?;
    db.migrate().await?;
    tracing::info!("database ready, migrations applied");

    let redis = match &cfg.redis_url {
        Some(url) => match redis::Client::open(url.clone()) {
            Ok(client) => match redis::aio::ConnectionManager::new(client).await {
                Ok(mgr) => {
                    tracing::info!("redis connected");
                    Some(mgr)
                }
                Err(e) => {
                    tracing::warn!(error = %e, "redis unavailable; rate limiting falls back to in-process counters");
                    None
                }
            },
            Err(e) => {
                tracing::warn!(error = %e, "invalid REDIS_URL; falling back to in-process counters");
                None
            }
        },
        None => {
            tracing::warn!("REDIS_URL not set; rate limiting uses in-process counters");
            None
        }
    };

    let limiter = RateLimiter::new(redis);

    // Discord is optional. A half-configured client fails here rather than on first click.
    let discord = match astyrz_discord::DiscordRuntime::from_env() {
        Ok(Some(runtime)) => Some(Arc::new(runtime)),
        Ok(None) => {
            tracing::warn!(
                "Discord integration is disabled (DISCORD_CLIENT_ID/SECRET/BOT_TOKEN not set)"
            );
            None
        }
        Err(e) => {
            eprintln!("Discord configuration error: {e}");
            return Err(e.into());
        }
    };

    let state = AppState::new(
        db.clone(),
        cfg.clone(),
        secrets,
        limiter,
        console_key,
        discord,
    );

    // CLI mode used by `installer/install.sh`: create (or repair) the first administrator.
    // Runs before the HTTP server starts, so a fresh installation has a way in without
    // hand-editing the database. Password comes from ASTYRZ_ADMIN_PASSWORD so the installer can
    // pipe it in without it ever appearing in argv or shell history.
    if std::env::args().nth(1).as_deref() == Some("create-admin") {
        let email = std::env::args()
            .nth(2)
            .or_else(|| std::env::var("ASTYRZ_ADMIN_EMAIL").ok())
            .ok_or("usage: astyrzd-api create-admin <email>")?;
        let password = std::env::var("ASTYRZ_ADMIN_PASSWORD").unwrap_or_default();
        if password.chars().count() < 12 {
            return Err("ASTYRZ_ADMIN_PASSWORD must be at least 12 characters".into());
        }
        let hash = astyrz_auth::password::hash_password(&password)?;
        match astyrz_store::users::find_by_email(state.db.pool(), &email).await? {
            Some(existing) => {
                astyrz_store::users::replace_password(
                    state.db.pool(),
                    existing.id,
                    &hash,
                    astyrz_store::users::PasswordProof::BootstrapAdmin,
                )
                .await?
                .ok_or("Account changed")?;
                println!("admin updated: {}", existing.email);
            }
            None => {
                let user = astyrz_store::users::create(
                    state.db.pool(),
                    astyrz_store::users::NewUser {
                        email: &email,
                        password_hash: &hash,
                        role: "admin",
                        display_name: Some("Administrator"),
                        plan_id: None,
                    },
                )
                .await?;
                println!("admin created: {}", user.email);
            }
        }
        return Ok(());
    }

    // CLI mode used by the weekly maintenance timer: sweep every node once and exit.
    // No HTTP, no session: it talks to the database and the provider API directly.
    if std::env::args().nth(1).as_deref() == Some("repair-guests") {
        let nodes = astyrz_store::nodes::list_enabled(state.db.pool())
            .await
            .map_err(|e| e.to_string())?;
        let mut total_repaired = 0usize;
        let mut total_checked = 0usize;
        for node in nodes {
            match maintenance::repair_node_guests(&state, &node).await {
                Ok(sweep) => {
                    total_checked += sweep.checked;
                    total_repaired += sweep.repaired.len();
                    for r in &sweep.repaired {
                        println!("repaired {} {}", sweep.node, r);
                    }
                    for f in &sweep.failed {
                        println!("failed {} {}", sweep.node, f);
                    }
                }
                Err(e) => eprintln!("node {}: {e}", node.name),
            }
        }
        println!("checked {total_checked} guests, repaired {total_repaired}");
        return Ok(());
    }

    // Recover anything left mid-flight by a crash, then start the background loop.
    match astyrz_store::operations::recover_stale(state.db.pool(), 120).await {
        Ok(n) if n > 0 => tracing::warn!(recovered = n, "requeued interrupted operations"),
        Ok(_) => {}
        Err(e) => tracing::error!(error = %e, "could not recover stale operations"),
    }
    // A backup whose task already concluded must not linger as 'running' forever.
    match astyrz_store::backups::reconcile_stuck(state.db.pool(), 7200).await {
        Ok(n) if n > 0 => tracing::warn!(reconciled = n, "closed out stuck backups"),
        Ok(_) => {}
        Err(e) => tracing::error!(error = %e, "could not reconcile stuck backups"),
    }
    let job_state = state.clone();
    tokio::spawn(async move { jobs::run(job_state).await });

    // Discord Member Pull: recover rows left in `processing` by a crash, then run the durable
    // recovery loop. The engine claims each result with a conditional UPDATE, so running several
    // API instances is safe; only one of them can claim a given member.
    match astyrz_store::discord::recover_interrupted(state.db.pool()).await {
        Ok((results, jobs)) if results > 0 || jobs > 0 => {
            tracing::warn!(results, jobs, "recovered interrupted Discord recovery work")
        }
        Ok(_) => {}
        Err(e) => tracing::error!(error = %e, "could not recover Discord recovery work"),
    }
    if let Some(discord) = state.discord.clone() {
        let engine = discord.engine(state.db.pool().clone(), state.secrets.clone());
        tokio::spawn(async move {
            tracing::info!("Discord member pull engine started");
            loop {
                let report = engine.tick().await;
                if report.results_processed > 0 || report.retried > 0 {
                    tracing::info!(
                        jobs = report.jobs_examined,
                        processed = report.results_processed,
                        joined = report.joined,
                        already_present = report.already_present,
                        failed = report.failed,
                        retried = report.retried,
                        rate_limited = report.rate_limited,
                        "discord member pull tick"
                    );
                }
                tokio::time::sleep(astyrz_discord::api::TICK_INTERVAL).await;
            }
        });
    }

    // The automation queue has its own worker loop; it is safe to run alongside the state
    // refresher because claiming is `skip locked`.
    automation::spawn(state.clone());

    // Optional invite-only cleanup. The store rechecks activity under lock.
    if state.cfg.purge_unlisted && !state.cfg.email_allowlist.is_empty() {
        let sweep = state.clone();
        tokio::spawn(async move {
            loop {
                match astyrz_store::users::unused_customers(sweep.db.pool()).await {
                    Ok(rows) => {
                        for (id, email) in rows.into_iter() {
                            if sweep.cfg.email_allowed(&email) {
                                continue;
                            }
                            match astyrz_store::users::delete_unused(sweep.db.pool(), id, &email)
                                .await
                            {
                                Ok(true) => tracing::warn!(
                                    user_id = %id,
                                    "removed an account that is not on the e-mail allowlist"
                                ),
                                Ok(false) => {}
                                Err(e) => {
                                    tracing::error!(error = %e, "allowlist sweep failed to delete")
                                }
                            }
                        }
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "allowlist sweep could not list customers")
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            }
        });
    }

    // Health probes live at the root so a load balancer does not need to know the API prefix.
    let mut app = routes::build(state.clone());

    if let Some(dir) = &cfg.static_dir {
        let index = dir.join("index.html");
        if index.exists() {
            // Static assets are served from disk; anything else that is not /api/* returns
            // index.html so client-side routes survive a hard refresh.
            // Keep a copy for the rare case the file disappears mid-flight, but re-read on
            // every navigation so deploying a new frontend does not require an API restart.
            let index_path = index.clone();
            let index_html = std::fs::read_to_string(&index)?;
            app = app
                .nest_service(
                    "/assets",
                    tower::ServiceBuilder::new()
                        .layer(tower_http::compression::CompressionLayer::new())
                        .service(ServeDir::new(dir.join("assets"))),
                )
                .route_service("/favicon.svg", ServeFile::new(dir.join("favicon.svg")))
                .fallback(move |uri: axum::http::Uri| {
                    use axum::response::{Html, IntoResponse};
                    let path = index_path.clone();
                    let cached = index_html.clone();
                    async move {
                        if uri.path().starts_with("/api/") {
                            return axum::http::StatusCode::NOT_FOUND.into_response();
                        }
                        let html = tokio::fs::read_to_string(&path).await.unwrap_or(cached);
                        Html(html).into_response()
                    }
                });
            tracing::info!(dir = %dir.display(), "serving the built frontend");
        } else {
            tracing::warn!(dir = %dir.display(), "ASTYRZ_STATIC_DIR has no index.html; not serving a frontend");
        }
    }

    // Apply to the HTML fallback and assets as well as API responses.
    let app = app.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        middleware::security_headers,
    ));
    let listener = TcpListener::bind(cfg.bind).await?;
    tracing::info!(addr = %cfg.bind, version = state.version, "Astyrz Compute API listening");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    tracing::info!("shutdown complete");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c().await.expect("ctrl-c handler");
    };
    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => tracing::info!("SIGINT received"),
        _ = terminate => tracing::info!("SIGTERM received"),
    }
}

/// Used by tests to build the router without binding a socket.
#[allow(dead_code)]
pub async fn test_app(state: AppState) -> axum::Router {
    routes::build(state.clone()).layer(axum::middleware::from_fn_with_state(
        state,
        middleware::security_headers,
    ))
}

#[allow(dead_code)]
fn _assert_send<T: Send>(_: T) {}

#[allow(dead_code)]
fn _keep_imports_used(_: Arc<()>, _: Duration) {}
