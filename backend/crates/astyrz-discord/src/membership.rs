//! Guild membership: lookups, the official Add Guild Member call and invites.

use serde::Deserialize;

use crate::api::DiscordApi;
use crate::error::DiscordError;

#[derive(Debug, Clone, Deserialize)]
pub struct DiscordMember {
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub joined_at: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GuildInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub approximate_member_count: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddMember {
    /// `201 Created`
    Joined,
    /// `204 No Content` — Discord's documented answer when the user is already in the guild.
    AlreadyPresent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipState {
    Present,
    Absent,
}

/// Discord snowflakes are 15–25 decimal digits. Rejecting anything else before it reaches a URL
/// prevents path traversal and keeps malformed administrator input a 422 rather than a 404.
pub fn validate_snowflake(value: &str) -> Result<(), String> {
    let value = value.trim();
    if (15..=25).contains(&value.len()) && value.chars().all(|c| c.is_ascii_digit()) {
        Ok(())
    } else {
        Err("expected a Discord snowflake (15 to 25 digits)".into())
    }
}

pub async fn check(
    api: &dyn DiscordApi,
    guild_id: &str,
    user_id: &str,
) -> Result<MembershipState, DiscordError> {
    validate_snowflake(guild_id).map_err(DiscordError::Protocol)?;
    validate_snowflake(user_id).map_err(DiscordError::Protocol)?;
    match api.get_member(guild_id, user_id).await? {
        Some(_) => Ok(MembershipState::Present),
        None => Ok(MembershipState::Absent),
    }
}

pub async fn add(
    api: &dyn DiscordApi,
    guild_id: &str,
    user_id: &str,
    access_token: &str,
) -> Result<AddMember, DiscordError> {
    validate_snowflake(guild_id).map_err(DiscordError::Protocol)?;
    validate_snowflake(user_id).map_err(DiscordError::Protocol)?;
    api.add_member(guild_id, user_id, access_token).await
}

pub async fn invite(
    api: &dyn DiscordApi,
    guild_id: &str,
    channel_id: Option<&str>,
) -> Result<String, DiscordError> {
    validate_snowflake(guild_id).map_err(DiscordError::Protocol)?;
    if let Some(channel) = channel_id {
        validate_snowflake(channel).map_err(DiscordError::Protocol)?;
    }
    api.create_invite(guild_id, channel_id).await
}

pub async fn guild(api: &dyn DiscordApi, guild_id: &str) -> Result<GuildInfo, DiscordError> {
    validate_snowflake(guild_id).map_err(DiscordError::Protocol)?;
    api.guild_info(guild_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snowflake_validation_rejects_path_injection() {
        assert!(validate_snowflake("123456789012345678").is_ok());
        assert!(validate_snowflake("123").is_err());
        assert!(validate_snowflake("../channels/1").is_err());
        assert!(validate_snowflake("12345678901234567x").is_err());
        assert!(validate_snowflake("").is_err());
    }
}
