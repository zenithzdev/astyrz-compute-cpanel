//! Encrypted token storage and refresh.
//!
//! Access and refresh tokens are AES-256-GCM sealed with the panel's master key before they reach
//! PostgreSQL. This module is the only place that decrypts them, and the plaintext lives in a
//! `Zeroizing` buffer for the shortest possible time. No token value is ever returned by an API
//! handler or written to a log.

use astyrz_auth::SecretBox;
use astyrz_store::discord as store;
use chrono::{DateTime, Duration, Utc};
use sqlx::PgPool;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::api::{DiscordApi, TokenSet};
use crate::error::DiscordError;

/// Refresh this many seconds before the access token actually expires.
const REFRESH_SKEW_SECS: i64 = 120;

#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("the Discord authorization was revoked")]
    Revoked,
    #[error("the Discord authorization expired")]
    Expired,
    #[error("could not refresh the Discord token: {0}")]
    Refresh(#[from] DiscordError),
    #[error("could not encrypt or decrypt the Discord token")]
    Crypto,
    #[error("could not store the Discord token")]
    Storage,
}

pub struct SealedTokens {
    pub access_token_enc: Vec<u8>,
    pub refresh_token_enc: Option<Vec<u8>>,
    pub access_expires_at: DateTime<Utc>,
    pub refresh_expires_at: DateTime<Utc>,
}

impl SealedTokens {
    pub fn new(
        secrets: &SecretBox,
        tokens: &TokenSet,
        now: DateTime<Utc>,
    ) -> Result<Self, TokenError> {
        let access_token_enc = secrets.seal(tokens.access_token.as_bytes()).map_err(|e| {
            tracing::error!(error = %e, "could not seal the Discord access token");
            TokenError::Crypto
        })?;
        let refresh_token_enc = match tokens.refresh_token.as_deref() {
            Some(token) => Some(secrets.seal(token.as_bytes()).map_err(|e| {
                tracing::error!(error = %e, "could not seal the Discord refresh token");
                TokenError::Crypto
            })?),
            None => None,
        };
        Ok(Self {
            access_token_enc,
            refresh_token_enc,
            access_expires_at: tokens.access_expires_at(now),
            refresh_expires_at: tokens.refresh_expires_at(now),
        })
    }
}

/// A decrypted access token. `Debug` is intentionally absent so it cannot be logged by accident.
pub struct AccessToken(Zeroizing<String>);

impl AccessToken {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub fn needs_refresh(access_expires_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    access_expires_at - now <= Duration::seconds(REFRESH_SKEW_SECS)
}

/// Returns a usable access token, refreshing it in place when it is near expiry.
pub async fn ensure_access_token(
    api: &dyn DiscordApi,
    secrets: &SecretBox,
    pool: &PgPool,
    account_id: Uuid,
    now: DateTime<Utc>,
) -> Result<AccessToken, TokenError> {
    let auth = store::find_authorization(pool, account_id)
        .await
        .map_err(|_| TokenError::Storage)?
        .ok_or(TokenError::Revoked)?;

    if auth.revoked_at.is_some() {
        return Err(TokenError::Revoked);
    }
    if let Some(expiry) = auth.refresh_expires_at {
        if expiry <= now {
            return Err(TokenError::Expired);
        }
    }

    if !needs_refresh(auth.access_expires_at, now) {
        if let Ok(token) = secrets.open_string(&auth.access_token_enc) {
            return Ok(AccessToken(token));
        }
        // A decryption failure after a master-key rotation is recoverable with a refresh.
        tracing::warn!(account = %account_id, "stored Discord access token could not be opened; refreshing");
    }

    let Some(sealed_refresh) = auth.refresh_token_enc.as_deref() else {
        return Err(TokenError::Expired);
    };
    let refresh = secrets
        .open_string(sealed_refresh)
        .map_err(|_| TokenError::Crypto)?;

    match api.refresh_token(refresh.as_str()).await {
        Ok(tokens) => {
            let sealed = SealedTokens::new(secrets, &tokens, now)?;
            store::update_tokens(
                pool,
                account_id,
                store::RefreshedTokens {
                    access_token_enc: &sealed.access_token_enc,
                    refresh_token_enc: sealed.refresh_token_enc.as_deref(),
                    access_expires_at: sealed.access_expires_at,
                    refresh_expires_at: Some(sealed.refresh_expires_at),
                },
            )
            .await
            .map_err(|_| TokenError::Storage)?;
            Ok(AccessToken(Zeroizing::new(tokens.access_token)))
        }
        Err(DiscordError::InvalidGrant) | Err(DiscordError::Unauthorized) => {
            let _ = store::mark_revoked(pool, account_id, "refresh_rejected").await;
            Err(TokenError::Revoked)
        }
        Err(e) => Err(TokenError::Refresh(e)),
    }
}

/// Forces a refresh regardless of the current expiry. Used when Discord answers 401 to a token
/// that looked valid locally (clock skew or server-side invalidation).
pub async fn force_refresh(
    api: &dyn DiscordApi,
    secrets: &SecretBox,
    pool: &PgPool,
    account_id: Uuid,
    now: DateTime<Utc>,
) -> Result<AccessToken, TokenError> {
    let auth = store::find_authorization(pool, account_id)
        .await
        .map_err(|_| TokenError::Storage)?
        .ok_or(TokenError::Revoked)?;
    if auth.revoked_at.is_some() {
        return Err(TokenError::Revoked);
    }
    let Some(sealed_refresh) = auth.refresh_token_enc.as_deref() else {
        return Err(TokenError::Expired);
    };
    let refresh = secrets
        .open_string(sealed_refresh)
        .map_err(|_| TokenError::Crypto)?;
    match api.refresh_token(refresh.as_str()).await {
        Ok(tokens) => {
            let sealed = SealedTokens::new(secrets, &tokens, now)?;
            store::update_tokens(
                pool,
                account_id,
                store::RefreshedTokens {
                    access_token_enc: &sealed.access_token_enc,
                    refresh_token_enc: sealed.refresh_token_enc.as_deref(),
                    access_expires_at: sealed.access_expires_at,
                    refresh_expires_at: Some(sealed.refresh_expires_at),
                },
            )
            .await
            .map_err(|_| TokenError::Storage)?;
            Ok(AccessToken(Zeroizing::new(tokens.access_token)))
        }
        Err(DiscordError::InvalidGrant) | Err(DiscordError::Unauthorized) => {
            let _ = store::mark_revoked(pool, account_id, "refresh_rejected").await;
            Err(TokenError::Revoked)
        }
        Err(e) => Err(TokenError::Refresh(e)),
    }
}

/// Best-effort revocation at Discord, then a mandatory local tombstone.
///
/// Even if Discord is unreachable, the local authorization is marked revoked: the user has asked
/// us to stop, and a later refresh will fail against the dead token anyway.
pub async fn revoke(
    api: &dyn DiscordApi,
    secrets: &SecretBox,
    pool: &PgPool,
    account_id: Uuid,
    reason: &str,
) -> Result<(), TokenError> {
    if let Ok(Some(auth)) = store::find_authorization(pool, account_id).await {
        if let Ok(access) = secrets.open_string(&auth.access_token_enc) {
            if let Err(e) = api.revoke_token(access.as_str()).await {
                tracing::warn!(error = %e, account = %account_id, "Discord token revocation failed; revoking locally anyway");
            }
        }
        if let Some(sealed) = auth.refresh_token_enc.as_deref() {
            if let Ok(refresh) = secrets.open_string(sealed) {
                let _ = api.revoke_token(refresh.as_str()).await;
            }
        }
    }
    store::mark_revoked(pool, account_id, reason)
        .await
        .map_err(|_| TokenError::Storage)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets() -> SecretBox {
        SecretBox::from_key_bytes(&[7u8; 32]).unwrap()
    }

    #[test]
    fn tokens_are_sealed_and_round_trip() {
        let now = Utc::now();
        let tokens = TokenSet {
            access_token: "ACCESS_TOKEN_FIXTURE".into(),
            refresh_token: Some("REFRESH_TOKEN_FIXTURE".into()),
            expires_in: 3600,
            scope: "identify guilds.join".into(),
            token_type: "Bearer".into(),
        };
        let sealed = SealedTokens::new(&secrets(), &tokens, now).unwrap();
        assert_ne!(sealed.access_token_enc, b"access-secret");
        assert_eq!(
            secrets()
                .open_string(&sealed.access_token_enc)
                .unwrap()
                .as_str(),
            "ACCESS_TOKEN_FIXTURE"
        );
        assert_eq!(
            secrets()
                .open_string(sealed.refresh_token_enc.as_deref().unwrap())
                .unwrap()
                .as_str(),
            "REFRESH_TOKEN_FIXTURE"
        );
        assert!(sealed.access_expires_at > now);
    }

    #[test]
    fn refresh_skew_is_two_minutes() {
        let now = Utc::now();
        assert!(needs_refresh(now + Duration::seconds(30), now));
        assert!(!needs_refresh(now + Duration::seconds(600), now));
    }
}
