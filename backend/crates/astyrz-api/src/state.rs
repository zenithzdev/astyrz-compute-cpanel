//! Shared application state and the provider cache.
//!
//! The provider cache matters: building a `reqwest::Client` per request would throw away the
//! connection pool and TLS sessions, and would mean holding a decrypted Proxmox token in
//! memory for every in-flight request. Instead one client per node is cached, keyed by the
//! node's `updated_at` so that rotating credentials invalidates it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use astyrz_auth::SecretBox;
use astyrz_discord::DiscordRuntime;
use astyrz_proxmox::{Hypervisor, NodeStatusDetail, PveClient};
use astyrz_store::{Db, Node};
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

use crate::config::Config;
use crate::error::{ApiError, ApiResult};

/// Cheap to clone: everything shared sits behind an `Arc`, so handlers and background tasks
/// (the console proxy) can hold their own handle.
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub cfg: Config,
    pub secrets: SecretBox,
    pub limiter: Arc<astyrz_auth::RateLimiter>,
    pub started: Instant,
    pub version: &'static str,
    pub console_key: [u8; 32],
    /// `None` when no Discord credentials are configured; Discord routes answer 503.
    pub discord: Option<Arc<DiscordRuntime>>,
    providers: Arc<RwLock<HashMap<Uuid, CachedProvider>>>,
    pub uptimes: Arc<RwLock<Uptimes>>,
    /// Console sessions that were minted but have not been attached to a WebSocket yet.
    /// The node-side ticket, port and VNC password live here and never enter the browser's
    /// URL (where they would end up in access logs); the client only holds our own HMAC
    /// ticket plus the one VNC password it needs to authenticate.
    pub pending_consoles: Arc<Mutex<HashMap<String, PendingConsole>>>,
}

#[derive(Clone)]
pub struct PendingConsole {
    pub expires_at: i64,
    pub vm_id: Uuid,
    pub path: String,
}

type Uptimes = HashMap<(Uuid, i32), (Instant, u64)>;

struct CachedProvider {
    stamp: chrono::DateTime<chrono::Utc>,
    client: Arc<PveClient>,
    status: Arc<Mutex<Option<StatusSample>>>,
}

struct StatusSample {
    at: Instant,
    value: Option<NodeStatusDetail>,
}

impl AppState {
    pub fn new(
        db: Db,
        cfg: Config,
        secrets: SecretBox,
        limiter: astyrz_auth::RateLimiter,
        console_key: [u8; 32],
        discord: Option<Arc<DiscordRuntime>>,
    ) -> Self {
        Self {
            db,
            cfg,
            secrets,
            limiter: Arc::new(limiter),
            started: Instant::now(),
            version: env!("CARGO_PKG_VERSION"),
            console_key,
            discord,
            providers: Arc::new(RwLock::new(HashMap::new())),
            uptimes: Arc::new(RwLock::new(HashMap::new())),
            pending_consoles: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Discord integration, or the standard 503 used by every Discord route when it is absent.
    pub fn discord(&self) -> ApiResult<&Arc<DiscordRuntime>> {
        self.discord.as_ref().ok_or_else(|| {
            ApiError::new(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "DISCORD_NOT_CONFIGURED",
                "Discord integration is not configured on this panel.",
            )
        })
    }

    /// Returns a provider for this node, (re)building it if the credentials changed.
    pub async fn provider_for(&self, node: &Node) -> ApiResult<Arc<PveClient>> {
        if !node.enabled {
            return Err(ApiError::new(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "NODE_DISABLED",
                "That node is disabled.",
            ));
        }

        {
            let cache = self.providers.read().await;
            if let Some(p) = cache.get(&node.id) {
                if p.stamp == node.updated_at {
                    return Ok(p.client.clone());
                }
            }
        }

        let secret = self
            .secrets
            .open_string(&node.api_token_secret)
            .map_err(|e| ApiError::internal("node secret decrypt", e))?;
        let client = PveClient::new(
            &node.api_url,
            &node.api_token_id,
            secret.as_str(),
            node.tls_verify,
        )
        .map_err(ApiError::from)?;
        let client = Arc::new(client);

        let mut cache = self.providers.write().await;
        if let Some(p) = cache.get(&node.id) {
            if p.stamp == node.updated_at {
                return Ok(p.client.clone());
            }
            if p.stamp > node.updated_at {
                return Err(ApiError::conflict("Node settings changed."));
            }
        }
        cache.insert(
            node.id,
            CachedProvider {
                stamp: node.updated_at,
                client: client.clone(),
                status: Arc::new(Mutex::new(None)),
            },
        );
        Ok(client)
    }

    /// Collapse simultaneous overview, worker and socket reads into one request
    /// per node. The cache is discarded with the provider on credential rotation.
    pub async fn node_status(&self, node: &Node) -> ApiResult<NodeStatusDetail> {
        let client = self.provider_for(node).await?;
        let slot = self
            .providers
            .read()
            .await
            .get(&node.id)
            .filter(|entry| Arc::ptr_eq(&entry.client, &client))
            .map(|entry| entry.status.clone())
            .ok_or_else(|| ApiError::conflict("Node settings changed."))?;
        let timed_out = || {
            ApiError::new(
                axum::http::StatusCode::GATEWAY_TIMEOUT,
                "NODE_TIMEOUT",
                "Node status unavailable.",
            )
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
        let mut current = tokio::time::timeout_at(deadline, slot.lock())
            .await
            .map_err(|_| timed_out())?;
        if let Some(sample) = current.as_ref() {
            // Briefly cache failed probes too, so a disconnected node never causes
            // every waiter to start a fresh four-second request.
            let ttl = if sample.value.is_some() { 10 } else { 3 };
            if sample.at.elapsed().as_secs() < ttl {
                return sample.value.clone().ok_or_else(|| {
                    ApiError::new(
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        "NODE_UNAVAILABLE",
                        "Node status unavailable.",
                    )
                });
            }
        }
        let result = match tokio::time::timeout_at(deadline, client.node_status(&node.name)).await {
            Ok(response) => response.map_err(ApiError::from),
            Err(_) => Err(timed_out()),
        };
        *current = Some(StatusSample {
            at: Instant::now(),
            value: result.as_ref().ok().cloned(),
        });
        result
    }

    /// Used by the admin page after credential rotation.
    pub async fn invalidate_provider(&self, node_id: Uuid) {
        self.providers.write().await.remove(&node_id);
    }

    pub async fn node_by_id(&self, id: Uuid) -> ApiResult<Node> {
        astyrz_store::nodes::find_by_id(self.db.pool(), id)
            .await?
            .ok_or_else(ApiError::not_found)
    }
}
