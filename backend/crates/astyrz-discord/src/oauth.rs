//! The Discord OAuth2 authorization-code flow with PKCE.
//!
//! This module is deliberately pure: it builds URLs and hashes and never touches the database,
//! so the security-critical parts are unit-testable without a network or a database.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};

use crate::config::DiscordConfig;

/// The scopes we ask for. `guilds.join` is what makes a member pull possible; `identify` and
/// `email` are used only to display the linked account and never for authorization decisions.
pub const SCOPES: &[&str] = &["identify", "email", "guilds.join"];

pub fn scope_string() -> String {
    SCOPES.join(" ")
}

#[derive(Debug, Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

/// RFC 7636 verifier: 64 random bytes encoded base64url without padding (86 chars).
pub fn new_pkce() -> Pkce {
    use rand::RngCore;
    let mut raw = [0u8; 64];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    let verifier = URL_SAFE_NO_PAD.encode(raw);
    let challenge = challenge_for(&verifier);
    Pkce {
        verifier,
        challenge,
    }
}

pub fn challenge_for(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// 32 random bytes. Only the SHA-256 of the state is persisted, exactly like a session token.
pub fn new_state() -> String {
    use rand::RngCore;
    let mut raw = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    URL_SAFE_NO_PAD.encode(raw)
}

pub fn state_hash(state: &str) -> Vec<u8> {
    Sha256::digest(state.as_bytes()).to_vec()
}

/// Builds the URL the browser is sent to.
pub fn authorize_url(cfg: &DiscordConfig, state: &str, challenge: &str) -> Result<String, String> {
    let mut url = url::Url::parse(&cfg.oauth("/oauth2/authorize"))
        .map_err(|_| "invalid Discord OAuth base URL".to_string())?;
    url.query_pairs_mut()
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", &cfg.redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", &scope_string())
        .append_pair("state", state)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        // Always show the consent screen: the user must see that `guilds.join` is requested.
        .append_pair("prompt", "consent");
    Ok(url.into())
}

/// Only same-site absolute paths are accepted as return targets.
pub fn safe_return_path(raw: Option<&str>) -> String {
    let candidate = raw.unwrap_or("/account").trim();
    if candidate.starts_with('/') && !candidate.starts_with("//") && candidate.len() <= 200 {
        candidate.to_string()
    } else {
        "/account".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_known_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            challenge_for(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn pkce_and_state_are_random_and_sized() {
        let a = new_pkce();
        let b = new_pkce();
        assert_ne!(a.verifier, b.verifier);
        assert!((43..=128).contains(&a.verifier.len()));
        assert_eq!(a.challenge, challenge_for(&a.verifier));
        assert_ne!(new_state(), new_state());
    }

    #[test]
    fn state_hash_matches_sha256_and_is_not_the_state() {
        let state = new_state();
        assert_eq!(
            state_hash(&state),
            Sha256::digest(state.as_bytes()).to_vec()
        );
        assert_ne!(state_hash(&state), state.as_bytes());
    }

    #[test]
    fn authorize_url_carries_every_required_parameter() {
        let cfg = DiscordConfig::from_lookup(|key| match key {
            "DISCORD_CLIENT_ID" => Some("123456789012345678".into()),
            "DISCORD_CLIENT_SECRET" => Some("secret".into()),
            "DISCORD_BOT_TOKEN" => Some("bot".into()),
            "DISCORD_REDIRECT_URI" => {
                Some("https://panel.example.com/api/v1/discord/oauth/callback".into())
            }
            _ => None,
        })
        .unwrap()
        .unwrap();

        let url = authorize_url(&cfg, "the-state", "the-challenge").unwrap();
        let parsed = url::Url::parse(&url).unwrap();
        let pairs: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(pairs["client_id"], "123456789012345678");
        assert_eq!(pairs["response_type"], "code");
        assert_eq!(pairs["scope"], "identify email guilds.join");
        assert_eq!(pairs["code_challenge_method"], "S256");
        assert_eq!(pairs["state"], "the-state");
        assert_eq!(pairs["prompt"], "consent");
        assert!(pairs["scope"].contains("guilds.join"));
    }

    #[test]
    fn return_paths_cannot_leave_the_site() {
        assert_eq!(safe_return_path(Some("/account")), "/account");
        assert_eq!(safe_return_path(Some("//evil.example")), "/account");
        assert_eq!(safe_return_path(Some("https://evil.example")), "/account");
        assert_eq!(safe_return_path(None), "/account");
    }
}
