//! Astyrz Discord Member Pull.
//!
//! This crate implements the only sanctioned way to bring community members into an Astyrz guild:
//! the OAuth2 authorization-code flow with the `guilds.join` scope, followed by the documented
//! Add Guild Member endpoint. There is no self-bot, no user-token gateway connection and no
//! scraping anywhere in the crate.
//!
//! Modules:
//!   * [`oauth`] — PKCE, state and the authorize URL,
//!   * [`identity`] — `/users/@me` and account linking,
//!   * [`tokens`] — encrypted token storage, refresh and revocation,
//!   * [`membership`] — member lookup, Add Guild Member and invites,
//!   * [`member_pull`] — the durable recovery engine,
//!   * [`recovery`] — dashboard overview, membership checks and CSV reports,
//!   * [`audit`] — the Discord audit trail.

pub mod api;
pub mod audit;
pub mod config;
pub mod error;
pub mod identity;
pub mod member_pull;
pub mod membership;
pub mod oauth;
pub mod recovery;
pub mod tokens;

use std::sync::Arc;

pub use api::{DiscordApi, HttpDiscordApi, TokenSet};
pub use config::DiscordConfig;
pub use error::DiscordError;
pub use member_pull::PullEngine;
pub use recovery::Overview;

/// Everything a handler or background loop needs to talk to Discord.
#[derive(Clone)]
pub struct DiscordRuntime {
    pub cfg: DiscordConfig,
    pub api: Arc<dyn DiscordApi>,
}

impl std::fmt::Debug for DiscordRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordRuntime")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl DiscordRuntime {
    pub fn from_env() -> Result<Option<Self>, String> {
        let Some(cfg) = DiscordConfig::from_env()? else {
            return Ok(None);
        };
        let api = HttpDiscordApi::new(cfg.clone())
            .map_err(|_| "could not build the Discord HTTP client".to_string())?;
        Ok(Some(Self {
            cfg,
            api: Arc::new(api),
        }))
    }

    /// Injects an alternate transport. Used by tests and by deployments with an egress proxy.
    pub fn with_api(cfg: DiscordConfig, api: Arc<dyn DiscordApi>) -> Self {
        Self { cfg, api }
    }

    pub fn engine(&self, pool: sqlx::PgPool, secrets: astyrz_auth::SecretBox) -> PullEngine {
        PullEngine::new(pool, secrets, self.api.clone(), self.cfg.max_attempts)
    }
}
