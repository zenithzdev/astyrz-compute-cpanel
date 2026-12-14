//! Discord identity: the profile behind an access token, and linking it to an Astyrz account.

use astyrz_store::discord as store;
use serde::Deserialize;

use crate::api::DiscordApi;
use crate::error::DiscordError;

#[derive(Debug, Clone, Deserialize)]
pub struct DiscordUser {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub discriminator: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub verified: Option<bool>,
}

impl DiscordUser {
    /// CDN URL for the avatar, or `None` when the account has no avatar (the UI falls back to a
    /// generated initial, never to a third-party avatar service).
    pub fn avatar_url(&self) -> Option<String> {
        self.avatar.as_ref().map(|hash| {
            let ext = if hash.starts_with("a_") { "gif" } else { "png" };
            format!(
                "https://cdn.discordapp.com/avatars/{}/{}.{ext}?size=128",
                self.id, hash
            )
        })
    }

    pub fn display_name(&self) -> String {
        self.global_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.username.clone())
    }

    pub fn email_verified(&self) -> bool {
        self.verified.unwrap_or(false)
    }
}

/// Fetches the profile with the user's access token and links it to `user_id`.
///
/// Duplicate linking is rejected by the store with a `Conflict`, which the API maps to a 409 with
/// an actionable message.
pub async fn link(
    api: &dyn DiscordApi,
    pool: &sqlx::PgPool,
    user_id: uuid::Uuid,
    access_token: &str,
) -> Result<store::DiscordAccount, DiscordError> {
    let profile = api.current_user(access_token).await?;

    store::link_account(
        pool,
        store::NewDiscordAccount {
            user_id,
            discord_user_id: &profile.id,
            username: &profile.username,
            global_name: profile.global_name.as_deref(),
            discriminator: profile.discriminator.as_deref(),
            avatar_hash: profile.avatar.as_deref(),
            email: profile.email.as_deref(),
            email_verified: profile.email_verified(),
        },
    )
    .await
    .map_err(|e| match e {
        astyrz_store::StoreError::Conflict(message) => DiscordError::Conflict(message),
        other => {
            tracing::error!(error = %other, "could not link the Discord account");
            DiscordError::Protocol("could not store the Discord account".into())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_and_display_name_fallbacks() {
        let user = DiscordUser {
            id: "123456789012345678".into(),
            username: "astyrz".into(),
            global_name: Some("Astyrz".into()),
            discriminator: Some("0".into()),
            avatar: Some("a_abcdef".into()),
            email: Some("ops@example.com".into()),
            verified: Some(true),
        };
        assert_eq!(
            user.avatar_url().unwrap(),
            "https://cdn.discordapp.com/avatars/123456789012345678/a_abcdef.gif?size=128"
        );
        assert_eq!(user.display_name(), "Astyrz");
        assert!(user.email_verified());

        let bare = DiscordUser {
            global_name: None,
            avatar: None,
            ..user
        };
        assert!(bare.avatar_url().is_none());
        assert_eq!(bare.display_name(), "astyrz");
    }
}
