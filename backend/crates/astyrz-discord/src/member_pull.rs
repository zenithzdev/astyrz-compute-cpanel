//! The member pull engine.
//!
//! One tick walks every running job, claims a bounded batch of results and processes them
//! sequentially. Sequential processing is deliberate: Discord's Add Guild Member bucket is small,
//! and a single worker that respects `Retry-After` is faster in practice than a burst that trips
//! the global limit.
//!
//! Every result is claimed with a conditional `UPDATE` (`status = 'pending'`), so the API can run
//! more than one instance without ever adding the same member twice. A rate limit stops the batch
//! and schedules a retry; transport and 5xx failures back off exponentially; permanent Discord
//! answers (403, 404, invalid grant) are recorded immediately.

use std::sync::Arc;
use std::time::Duration;

use astyrz_auth::SecretBox;
use astyrz_store::discord as store;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::api::DiscordApi;
use crate::error::DiscordError;
use crate::membership::{self, AddMember, MembershipState};
use crate::tokens::{self, AccessToken, TokenError};

#[derive(Clone)]
pub struct PullEngine {
    pub pool: PgPool,
    pub secrets: SecretBox,
    pub api: Arc<dyn DiscordApi>,
    pub max_attempts: i32,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TickReport {
    pub jobs_examined: usize,
    pub results_processed: usize,
    pub joined: usize,
    pub already_present: usize,
    pub failed: usize,
    pub retried: usize,
    pub rate_limited: bool,
}

enum PullError {
    Token(TokenError),
    Discord(DiscordError),
}

enum Decision {
    Terminal(store::ResultOutcome, Option<String>, Option<String>),
    Retry {
        code: String,
        message: String,
        at: DateTime<Utc>,
        stop_batch: bool,
    },
}

impl PullEngine {
    pub fn new(
        pool: PgPool,
        secrets: SecretBox,
        api: Arc<dyn DiscordApi>,
        max_attempts: i32,
    ) -> Self {
        Self {
            pool,
            secrets,
            api,
            max_attempts: max_attempts.clamp(1, 10),
        }
    }

    pub async fn tick(&self) -> TickReport {
        let mut report = TickReport::default();
        let jobs = match store::running_jobs(&self.pool, 10).await {
            Ok(jobs) => jobs,
            Err(e) => {
                tracing::error!(error = %e, "could not list running Discord recovery jobs");
                return report;
            }
        };

        for job in jobs {
            report.jobs_examined += 1;
            match self.run_job(&job, &mut report).await {
                Ok(()) => {}
                Err(e) => {
                    tracing::warn!(job = %job.id, error = %e, "Discord recovery job tick failed");
                    let _ = store::set_job_error(&self.pool, job.id, &truncate(&e, 240)).await;
                }
            }
        }
        report
    }

    async fn run_job(
        &self,
        job: &store::RecoveryJob,
        report: &mut TickReport,
    ) -> Result<(), String> {
        let due = store::due_results(&self.pool, job.id, job.batch_size as i64)
            .await
            .map_err(|e| e.to_string())?;

        for candidate in due {
            // A pause or cancel that lands mid-batch must take effect before the next member is
            // added. One cheap row read per result is worth the responsiveness.
            match store::get_job(&self.pool, job.id).await {
                Ok(Some(current)) if current.status == "running" => {}
                Ok(Some(_)) => break,
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(job = %job.id, error = %e, "could not re-read the recovery job");
                    break;
                }
            }

            let Some(result) = store::claim_result(&self.pool, candidate.id)
                .await
                .map_err(|e| e.to_string())?
            else {
                continue; // another worker won the claim
            };

            let decision = self.process_one(job, &result).await;
            match &decision {
                Decision::Terminal(kind, code, message) => {
                    store::finish_result(
                        &self.pool,
                        result.id,
                        store::FinishResult {
                            outcome: *kind,
                            error_code: code.as_deref(),
                            error_message: message.as_deref(),
                            next_attempt_at: None,
                        },
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    report.results_processed += 1;
                    match kind {
                        store::ResultOutcome::Joined => report.joined += 1,
                        store::ResultOutcome::AlreadyPresent => report.already_present += 1,
                        store::ResultOutcome::Failed => report.failed += 1,
                        _ => {}
                    }

                    let _ = store::audit(
                        &self.pool,
                        store::DiscordAuditEntry {
                            actor_id: job.created_by,
                            actor_role: Some("system"),
                            action: "discord.member_pull.result",
                            job_id: Some(job.id),
                            discord_account_id: result.discord_account_id,
                            guild_id: Some(&job.guild_id),
                            discord_user_id: Some(&result.discord_user_id),
                            ip: None,
                            metadata: serde_json::json!({
                                "status": terminal_status(*kind),
                                "error_code": code,
                                "attempts": result.attempts,
                            }),
                        },
                    )
                    .await;
                }
                Decision::Retry {
                    code,
                    message,
                    at,
                    stop_batch,
                } => {
                    store::finish_result(
                        &self.pool,
                        result.id,
                        store::FinishResult {
                            outcome: store::ResultOutcome::Retry,
                            error_code: Some(code.as_str()),
                            error_message: Some(message.as_str()),
                            next_attempt_at: Some(*at),
                        },
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    report.retried += 1;
                    if *stop_batch {
                        report.rate_limited = true;
                        break;
                    }
                }
            }
        }

        if let Err(e) = store::complete_if_done(&self.pool, job.id).await {
            tracing::warn!(job = %job.id, error = %e, "could not finish Discord recovery job");
        }
        Ok(())
    }

    async fn process_one(
        &self,
        job: &store::RecoveryJob,
        result: &store::RecoveryResult,
    ) -> Decision {
        let Some(account_id) = result.discord_account_id else {
            return terminal(
                store::ResultOutcome::Skipped,
                "account_disconnected",
                "The Astyrz account was disconnected before the member could be added.",
            );
        };

        let auth = match store::find_authorization(&self.pool, account_id).await {
            Ok(Some(auth)) => auth,
            Ok(None) => {
                return terminal(
                    store::ResultOutcome::Revoked,
                    "authorization_missing",
                    "No Discord authorization is stored for this account.",
                )
            }
            Err(e) => {
                tracing::error!(error = %e, "could not load Discord authorization");
                return self.retry_or_fail(
                    result,
                    "storage_error",
                    "Could not read the authorization.",
                    None,
                );
            }
        };

        if auth.revoked_at.is_some() {
            return terminal(
                store::ResultOutcome::Revoked,
                "authorization_revoked",
                "The user revoked Astyrz's Discord authorization.",
            );
        }
        if auth
            .refresh_expires_at
            .map(|e| e <= Utc::now())
            .unwrap_or(false)
        {
            return terminal(
                store::ResultOutcome::Expired,
                "authorization_expired",
                "The Discord authorization expired. The user must reconnect.",
            );
        }
        if !auth.guilds_join || auth.consented_at.is_none() {
            return terminal(
                store::ResultOutcome::Skipped,
                "authorization_missing",
                "The user has not authorized the guilds.join scope.",
            );
        }

        // Membership is checked with the bot token, which requires no user credential.
        match membership::check(self.api.as_ref(), &job.guild_id, &result.discord_user_id).await {
            Ok(MembershipState::Present) => {
                let _ = store::record_membership(
                    &self.pool,
                    account_id,
                    &job.guild_id,
                    "present",
                    None,
                )
                .await;
                return terminal(
                    store::ResultOutcome::AlreadyPresent,
                    "already_member",
                    "Already a member of the destination guild.",
                );
            }
            Ok(MembershipState::Absent) => {}
            Err(e) => {
                if e.is_retryable() {
                    return self.retry_or_fail(
                        result,
                        e.code(),
                        &e.safe_message(),
                        e.retry_after(),
                    );
                }
                let _ = store::record_membership(
                    &self.pool,
                    account_id,
                    &job.guild_id,
                    "failed",
                    Some(&e.safe_message()),
                )
                .await;
                return terminal(store::ResultOutcome::Failed, e.code(), &e.safe_message());
            }
        }

        match self
            .add_with_refresh(account_id, &job.guild_id, &result.discord_user_id)
            .await
        {
            Ok(AddMember::Joined) => {
                let _ =
                    store::record_membership(&self.pool, account_id, &job.guild_id, "joined", None)
                        .await;
                terminal(
                    store::ResultOutcome::Joined,
                    "joined",
                    "Added to the destination guild.",
                )
            }
            Ok(AddMember::AlreadyPresent) => {
                let _ = store::record_membership(
                    &self.pool,
                    account_id,
                    &job.guild_id,
                    "present",
                    None,
                )
                .await;
                terminal(
                    store::ResultOutcome::AlreadyPresent,
                    "already_member",
                    "Discord reported the user as an existing member.",
                )
            }
            Err(PullError::Token(TokenError::Revoked)) => terminal(
                store::ResultOutcome::Revoked,
                "authorization_revoked",
                "Discord rejected the refresh token.",
            ),
            Err(PullError::Token(TokenError::Expired)) => terminal(
                store::ResultOutcome::Expired,
                "authorization_expired",
                "No usable Discord token remains; the user must reconnect.",
            ),
            Err(PullError::Token(TokenError::Refresh(e))) => {
                self.retry_or_fail(result, e.code(), &e.safe_message(), e.retry_after())
            }
            Err(PullError::Token(TokenError::Crypto))
            | Err(PullError::Token(TokenError::Storage)) => self.retry_or_fail(
                result,
                "token_storage_error",
                "The stored Discord token could not be used.",
                None,
            ),
            Err(PullError::Discord(e)) => {
                let _ = store::record_membership(
                    &self.pool,
                    account_id,
                    &job.guild_id,
                    "failed",
                    Some(&e.safe_message()),
                )
                .await;
                if e.is_retryable() {
                    self.retry_or_fail(result, e.code(), &e.safe_message(), e.retry_after())
                } else {
                    terminal(store::ResultOutcome::Failed, e.code(), &e.safe_message())
                }
            }
        }
    }

    /// Adds the member, refreshing once if Discord answers 401 to a locally valid token.
    async fn add_with_refresh(
        &self,
        account_id: Uuid,
        guild_id: &str,
        user_id: &str,
    ) -> Result<AddMember, PullError> {
        let access: AccessToken = tokens::ensure_access_token(
            self.api.as_ref(),
            &self.secrets,
            &self.pool,
            account_id,
            Utc::now(),
        )
        .await
        .map_err(PullError::Token)?;

        match membership::add(self.api.as_ref(), guild_id, user_id, access.as_str()).await {
            Err(DiscordError::Unauthorized) => {
                let fresh = tokens::force_refresh(
                    self.api.as_ref(),
                    &self.secrets,
                    &self.pool,
                    account_id,
                    Utc::now(),
                )
                .await
                .map_err(PullError::Token)?;
                membership::add(self.api.as_ref(), guild_id, user_id, fresh.as_str())
                    .await
                    .map_err(PullError::Discord)
            }
            other => other.map_err(PullError::Discord),
        }
    }

    fn retry_or_fail(
        &self,
        result: &store::RecoveryResult,
        code: &str,
        message: &str,
        rate_limit: Option<Duration>,
    ) -> Decision {
        if result.attempts >= self.max_attempts {
            return terminal(store::ResultOutcome::Failed, code, message);
        }

        if let Some(wait) = rate_limit {
            // Honour Discord exactly, plus a small safety pad.
            let at = Utc::now() + chrono::Duration::milliseconds(wait.as_millis() as i64 + 250);
            return Decision::Retry {
                code: code.to_string(),
                message: message.to_string(),
                at,
                stop_batch: true,
            };
        }

        Decision::Retry {
            code: code.to_string(),
            message: message.to_string(),
            at: backoff(result.attempts, result.id),
            stop_batch: false,
        }
    }
}

fn terminal(outcome: store::ResultOutcome, code: &str, message: &str) -> Decision {
    Decision::Terminal(outcome, Some(code.to_string()), Some(message.to_string()))
}

fn terminal_status(outcome: store::ResultOutcome) -> &'static str {
    match outcome {
        store::ResultOutcome::Joined => "joined",
        store::ResultOutcome::AlreadyPresent => "already_present",
        store::ResultOutcome::Failed => "failed",
        store::ResultOutcome::Skipped => "skipped",
        store::ResultOutcome::Revoked => "revoked",
        store::ResultOutcome::Expired => "expired",
        store::ResultOutcome::Retry => "pending",
    }
}

/// Exponential backoff: 5 s, 10 s, 20 s … capped at 15 minutes, with deterministic jitter derived
/// from the result id so a batch of failures does not retry in lockstep.
pub fn backoff(attempts: i32, id: Uuid) -> DateTime<Utc> {
    let exponent = (attempts.max(1) - 1).clamp(0, 7) as u32;
    let base = 5i64.saturating_mul(1i64 << exponent).min(900);
    let jitter = (id.as_u128() % 7) as i64;
    Utc::now() + chrono::Duration::seconds((base + jitter).min(900))
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_is_capped() {
        let id = Uuid::nil();
        let now = Utc::now();
        let d1 = (backoff(1, id) - now).num_seconds();
        let d5 = (backoff(5, id) - now).num_seconds();
        let d20 = (backoff(20, id) - now).num_seconds();
        assert!((5..=11).contains(&d1));
        assert!(d5 > d1);
        assert!(d20 <= 907);
    }
}
