//! The official Discord HTTP API surface used by Member Pull.
//!
//! Only three kinds of call are made:
//!   * OAuth2 token exchange / refresh / revocation (authorization-code grant, PKCE),
//!   * `GET /users/@me` to identify the linked account,
//!   * bot calls: guild member lookup, Add Guild Member, invite creation and guild metadata.
//!
//! No user token is ever used for anything except `Identify`, token refresh and the documented
//! `guilds.join` Add Guild Member call. Self-bots, message scraping and gateway user connections
//! are not implemented anywhere in this crate.

use async_trait::async_trait;
use reqwest::{Response, StatusCode};
use serde::Deserialize;
use std::time::Duration;

use crate::config::DiscordConfig;
use crate::error::DiscordError;
use crate::identity::DiscordUser;
use crate::membership::{AddMember, DiscordMember, GuildInfo};

#[derive(Debug, Clone, Deserialize)]
pub struct TokenSet {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: i64,
    #[serde(default)]
    pub scope: String,
    #[serde(default = "default_token_type")]
    pub token_type: String,
}

fn default_token_type() -> String {
    "Bearer".into()
}

impl TokenSet {
    pub fn scopes(&self) -> Vec<String> {
        self.scope
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    }

    pub fn has_guilds_join(&self) -> bool {
        self.scopes().iter().any(|s| s == "guilds.join")
    }

    pub fn access_expires_at(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> chrono::DateTime<chrono::Utc> {
        now + chrono::Duration::seconds(self.expires_in.clamp(60, 604_800))
    }

    /// Refresh tokens for Discord are long lived but not eternal. Without an explicit value we
    /// conservatively assume 30 days.
    pub fn refresh_expires_at(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> chrono::DateTime<chrono::Utc> {
        now + chrono::Duration::days(30)
    }
}

#[async_trait]
pub trait DiscordApi: Send + Sync {
    async fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<TokenSet, DiscordError>;
    async fn refresh_token(&self, refresh_token: &str) -> Result<TokenSet, DiscordError>;
    async fn revoke_token(&self, token: &str) -> Result<(), DiscordError>;
    async fn current_user(&self, access_token: &str) -> Result<DiscordUser, DiscordError>;
    async fn get_member(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Option<DiscordMember>, DiscordError>;
    async fn add_member(
        &self,
        guild_id: &str,
        user_id: &str,
        access_token: &str,
    ) -> Result<AddMember, DiscordError>;
    async fn create_invite(
        &self,
        guild_id: &str,
        channel_id: Option<&str>,
    ) -> Result<String, DiscordError>;
    async fn guild_info(&self, guild_id: &str) -> Result<GuildInfo, DiscordError>;
}

#[derive(Clone)]
pub struct HttpDiscordApi {
    cfg: DiscordConfig,
    client: reqwest::Client,
}

impl HttpDiscordApi {
    pub fn new(cfg: DiscordConfig) -> Result<Self, DiscordError> {
        let client = reqwest::Client::builder()
            .timeout(cfg.http_timeout)
            .pool_max_idle_per_host(8)
            .user_agent("Astyrz-Compute/0.1 (+https://astyrz.com)")
            .build()
            .map_err(|_| DiscordError::Transport)?;
        Ok(Self { cfg, client })
    }

    fn token_url(&self) -> String {
        format!("{}/api/oauth2/token", self.cfg.oauth_base)
    }

    fn revoke_url(&self) -> String {
        format!("{}/api/oauth2/token/revoke", self.cfg.oauth_base)
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Response, DiscordError> {
        req.send().await.map_err(|_| DiscordError::Transport)
    }

    async fn token_request(&self, form: &[(&str, &str)]) -> Result<TokenSet, DiscordError> {
        let resp = self
            .send(
                self.client
                    .post(self.token_url())
                    .form(form)
                    .header("Accept", "application/json"),
            )
            .await?;
        if !resp.status().is_success() {
            return Err(error_from(resp, true).await);
        }
        resp.json::<TokenSet>()
            .await
            .map_err(|_| DiscordError::Protocol("invalid token response".into()))
    }
}

#[async_trait]
impl DiscordApi for HttpDiscordApi {
    async fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<TokenSet, DiscordError> {
        self.token_request(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", &self.cfg.client_id),
            ("client_secret", &self.cfg.client_secret),
            ("code_verifier", verifier),
        ])
        .await
    }

    async fn refresh_token(&self, refresh_token: &str) -> Result<TokenSet, DiscordError> {
        self.token_request(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", &self.cfg.client_id),
            ("client_secret", &self.cfg.client_secret),
        ])
        .await
    }

    async fn revoke_token(&self, token: &str) -> Result<(), DiscordError> {
        let resp = self
            .send(
                self.client
                    .post(self.revoke_url())
                    .form(&[
                        ("token", token),
                        ("token_type_hint", "access_token"),
                        ("client_id", &self.cfg.client_id),
                        ("client_secret", &self.cfg.client_secret),
                    ])
                    .header("Accept", "application/json"),
            )
            .await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(error_from(resp, false).await)
        }
    }

    async fn current_user(&self, access_token: &str) -> Result<DiscordUser, DiscordError> {
        let resp = self
            .send(
                self.client
                    .get(self.cfg.api("/users/@me"))
                    .bearer_auth(access_token),
            )
            .await?;
        if !resp.status().is_success() {
            return Err(error_from(resp, false).await);
        }
        resp.json::<DiscordUser>()
            .await
            .map_err(|_| DiscordError::Protocol("invalid user response".into()))
    }

    async fn get_member(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Option<DiscordMember>, DiscordError> {
        let resp = self
            .send(
                self.client
                    .get(
                        self.cfg
                            .api(&format!("/guilds/{guild_id}/members/{user_id}")),
                    )
                    .header("Authorization", format!("Bot {}", self.cfg.bot_token)),
            )
            .await?;
        match resp.status() {
            StatusCode::OK => resp
                .json::<DiscordMember>()
                .await
                .map(Some)
                .map_err(|_| DiscordError::Protocol("invalid member response".into())),
            StatusCode::NOT_FOUND => Ok(None),
            _ => Err(error_from(resp, false).await),
        }
    }

    async fn add_member(
        &self,
        guild_id: &str,
        user_id: &str,
        access_token: &str,
    ) -> Result<AddMember, DiscordError> {
        let resp = self
            .send(
                self.client
                    .put(
                        self.cfg
                            .api(&format!("/guilds/{guild_id}/members/{user_id}")),
                    )
                    .header("Authorization", format!("Bot {}", self.cfg.bot_token))
                    .json(&serde_json::json!({ "access_token": access_token })),
            )
            .await?;
        match resp.status() {
            StatusCode::CREATED => Ok(AddMember::Joined),
            // Discord documents 204 No Content when the user is already a member.
            StatusCode::NO_CONTENT => Ok(AddMember::AlreadyPresent),
            _ => Err(error_from(resp, false).await),
        }
    }

    async fn create_invite(
        &self,
        guild_id: &str,
        channel_id: Option<&str>,
    ) -> Result<String, DiscordError> {
        if let Some(channel_id) = channel_id {
            let resp = self
                .send(
                    self.client
                        .post(self.cfg.api(&format!("/channels/{channel_id}/invites")))
                        .header("Authorization", format!("Bot {}", self.cfg.bot_token))
                        .json(&serde_json::json!({
                            "max_age": 604_800,
                            "max_uses": 0,
                            "unique": true,
                            "temporary": false,
                        })),
                )
                .await?;
            if resp.status().is_success() {
                let body: InviteResponse = resp
                    .json()
                    .await
                    .map_err(|_| DiscordError::Protocol("invalid invite response".into()))?;
                return invite_url(&body.code);
            }
            // A channel-level invite needs MANAGE_CHANNELS; fall through to the guild listing so
            // an administrator with only MANAGE_GUILD still gets an invite.
            if !matches!(resp.status(), StatusCode::FORBIDDEN | StatusCode::NOT_FOUND) {
                return Err(error_from(resp, false).await);
            }
        }

        let resp = self
            .send(
                self.client
                    .get(self.cfg.api(&format!("/guilds/{guild_id}/invites")))
                    .header("Authorization", format!("Bot {}", self.cfg.bot_token)),
            )
            .await?;
        if !resp.status().is_success() {
            return Err(error_from(resp, false).await);
        }
        let invites: Vec<InviteResponse> = resp
            .json()
            .await
            .map_err(|_| DiscordError::Protocol("invalid invite list".into()))?;
        invites
            .into_iter()
            .find_map(|i| invite_url(&i.code).ok())
            .ok_or_else(|| DiscordError::Protocol("the guild has no usable invite".into()))
    }

    async fn guild_info(&self, guild_id: &str) -> Result<GuildInfo, DiscordError> {
        let resp = self
            .send(
                self.client
                    .get(
                        self.cfg
                            .api(&format!("/guilds/{guild_id}?with_counts=true")),
                    )
                    .header("Authorization", format!("Bot {}", self.cfg.bot_token)),
            )
            .await?;
        if !resp.status().is_success() {
            return Err(error_from(resp, false).await);
        }
        resp.json::<GuildInfo>()
            .await
            .map_err(|_| DiscordError::Protocol("invalid guild response".into()))
    }
}

#[derive(Deserialize)]
struct InviteResponse {
    code: String,
}

fn invite_url(code: &str) -> Result<String, DiscordError> {
    if code.is_empty()
        || code.len() > 64
        || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(DiscordError::Protocol("invalid invite code".into()));
    }
    Ok(format!("https://discord.gg/{code}"))
}

/// Parses a Discord rate-limit response. Discord sends `Retry-After` in seconds (possibly a
/// fraction) and the body carries `retry_after` in seconds plus a `global` flag.
fn rate_limit_from(headers: &reqwest::header::HeaderMap, body: &serde_json::Value) -> DiscordError {
    let header_secs = headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<f64>().ok());
    let body_secs = body.get("retry_after").and_then(|v| v.as_f64());
    let secs = body_secs.or(header_secs).unwrap_or(1.0).max(0.0);
    DiscordError::RateLimited {
        retry_after_ms: (secs * 1000.0).ceil() as u64,
        global: body
            .get("global")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    }
}

async fn error_from(resp: Response, token_endpoint: bool) -> DiscordError {
    let status = resp.status();
    let headers = resp.headers().clone();
    let body: serde_json::Value = resp.json().await.unwrap_or(serde_json::Value::Null);

    if status == StatusCode::TOO_MANY_REQUESTS {
        return rate_limit_from(&headers, &body);
    }

    let code = body.get("code").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
    let message = body
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("Discord request failed")
        .to_string();

    if token_endpoint && (status == StatusCode::BAD_REQUEST || status == StatusCode::UNAUTHORIZED) {
        let error = body.get("error").and_then(|v| v.as_str()).unwrap_or("");
        return if error == "invalid_grant" || status == StatusCode::UNAUTHORIZED {
            DiscordError::InvalidGrant
        } else {
            DiscordError::Api {
                status: status.as_u16(),
                code,
                message,
            }
        };
    }

    match status {
        StatusCode::UNAUTHORIZED => DiscordError::Unauthorized,
        StatusCode::FORBIDDEN => DiscordError::Forbidden(message),
        StatusCode::NOT_FOUND => DiscordError::NotFound,
        _ => DiscordError::Api {
            status: status.as_u16(),
            code,
            message,
        },
    }
}

/// Default poll interval for the engine. Kept here so the API and any worker agree.
pub const TICK_INTERVAL: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_scopes_and_expiry() {
        let now = chrono::Utc::now();
        let t = TokenSet {
            access_token: "a".into(),
            refresh_token: Some("r".into()),
            expires_in: 604_800,
            scope: "identify email guilds.join".into(),
            token_type: "Bearer".into(),
        };
        assert!(t.has_guilds_join());
        assert_eq!(t.scopes().len(), 3);
        assert!(t.access_expires_at(now) > now);
        assert!(t.refresh_expires_at(now) > t.access_expires_at(now));
    }

    #[test]
    fn invite_codes_are_constrained() {
        assert_eq!(invite_url("abc-123").unwrap(), "https://discord.gg/abc-123");
        assert!(invite_url("").is_err());
        assert!(invite_url("bad/code").is_err());
        assert!(invite_url("https://evil").is_err());
    }

    #[test]
    fn rate_limit_uses_body_then_header() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("retry-after", "2.5".parse().unwrap());
        let body = serde_json::json!({ "retry_after": 0.75, "global": true });
        match rate_limit_from(&headers, &body) {
            DiscordError::RateLimited {
                retry_after_ms,
                global,
            } => {
                assert_eq!(retry_after_ms, 750);
                assert!(global);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let empty = serde_json::json!({});
        match rate_limit_from(&headers, &empty) {
            DiscordError::RateLimited { retry_after_ms, .. } => assert_eq!(retry_after_ms, 2500),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn only_retryable_errors_are_retried() {
        assert!(DiscordError::RateLimited {
            retry_after_ms: 1,
            global: false
        }
        .is_retryable());
        assert!(DiscordError::Transport.is_retryable());
        assert!(DiscordError::Api {
            status: 503,
            code: 0,
            message: String::new()
        }
        .is_retryable());
        assert!(!DiscordError::Forbidden("no".into()).is_retryable());
        assert!(!DiscordError::InvalidGrant.is_retryable());
    }
}
