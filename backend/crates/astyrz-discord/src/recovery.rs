//! Reporting and read-side queries for the recovery dashboard.

use astyrz_store::discord as store;
use serde::Serialize;
use sqlx::PgPool;

use crate::api::DiscordApi;
use crate::error::DiscordError;
use crate::membership::{self, MembershipState};

#[derive(Debug, Clone, Serialize)]
pub struct JobSummary {
    pub job: store::RecoveryJob,
    pub counts: store::ResultCounts,
}

#[derive(Debug, Clone, Serialize)]
pub struct DestinationView {
    #[serde(flatten)]
    pub destination: store::DiscordDestination,
    pub consented: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub global: store::GlobalStats,
    pub job: Option<JobSummary>,
    pub latest_job: Option<JobSummary>,
    pub destinations: Vec<DestinationView>,
    pub generated_at: chrono::DateTime<chrono::Utc>,
}

pub async fn overview(
    pool: &PgPool,
    guild_id: Option<&str>,
) -> Result<Overview, astyrz_store::StoreError> {
    let global = store::global_stats(pool).await?;
    let latest = store::latest_job(pool, None).await?;

    let selected = match guild_id {
        Some(guild) => match store::active_job(pool, guild).await? {
            Some(job) => Some(job),
            None => store::latest_job(pool, Some(guild)).await?,
        },
        None => latest.clone(),
    };

    let job = match selected {
        Some(job) => Some(JobSummary {
            counts: store::result_counts(pool, job.id).await?,
            job,
        }),
        None => None,
    };
    let latest_job = match latest {
        Some(job) => Some(JobSummary {
            counts: store::result_counts(pool, job.id).await?,
            job,
        }),
        None => None,
    };

    let counts = store::consent_counts(pool).await?;
    let destinations = store::list_destinations(pool)
        .await?
        .into_iter()
        .map(|destination| DestinationView {
            consented: counts
                .iter()
                .find(|c| c.guild_id == destination.guild_id)
                .map(|c| c.consented)
                .unwrap_or(0),
            destination,
        })
        .collect();

    Ok(Overview {
        global,
        job,
        latest_job,
        destinations,
        generated_at: chrono::Utc::now(),
    })
}

pub async fn job_detail(
    pool: &PgPool,
    id: uuid::Uuid,
) -> Result<Option<JobSummary>, astyrz_store::StoreError> {
    let Some(job) = store::get_job(pool, id).await? else {
        return Ok(None);
    };
    let counts = store::result_counts(pool, id).await?;
    Ok(Some(JobSummary { job, counts }))
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    pub guild_id: String,
    pub checked: u32,
    pub present: u32,
    pub absent: u32,
    pub failed: u32,
    pub truncated: bool,
    pub rate_limited: bool,
    pub retry_after_ms: Option<u64>,
}

/// Reads membership for already-authorized accounts. This never adds anybody; it exists so an
/// administrator can reconcile the panel with the live guild before starting a pull.
pub async fn check_guild(
    api: &dyn DiscordApi,
    pool: &PgPool,
    guild_id: &str,
    limit: i64,
) -> Result<CheckReport, DiscordError> {
    membership::validate_snowflake(guild_id).map_err(DiscordError::Protocol)?;
    let candidates = store::check_candidates(pool, limit)
        .await
        .map_err(DiscordError::from)?;

    let mut report = CheckReport {
        guild_id: guild_id.to_string(),
        checked: 0,
        present: 0,
        absent: 0,
        failed: 0,
        truncated: candidates.len() as i64 >= limit.clamp(1, 500),
        rate_limited: false,
        retry_after_ms: None,
    };

    for candidate in candidates {
        match membership::check(api, guild_id, &candidate.discord_user_id).await {
            Ok(MembershipState::Present) => {
                report.checked += 1;
                report.present += 1;
                let _ =
                    store::record_membership(pool, candidate.account_id, guild_id, "present", None)
                        .await;
            }
            Ok(MembershipState::Absent) => {
                report.checked += 1;
                report.absent += 1;
                let _ =
                    store::record_membership(pool, candidate.account_id, guild_id, "absent", None)
                        .await;
            }
            Err(DiscordError::RateLimited { retry_after_ms, .. }) => {
                report.rate_limited = true;
                report.retry_after_ms = Some(retry_after_ms);
                break;
            }
            Err(e) => {
                report.checked += 1;
                report.failed += 1;
                let _ = store::record_membership(
                    pool,
                    candidate.account_id,
                    guild_id,
                    "failed",
                    Some(&e.safe_message()),
                )
                .await;
            }
        }
    }

    Ok(report)
}

#[derive(Debug, Clone, Serialize)]
pub struct InviteLink {
    pub guild_id: String,
    pub url: String,
}

pub async fn generate_invite(
    api: &dyn DiscordApi,
    pool: &PgPool,
    guild_id: &str,
) -> Result<InviteLink, DiscordError> {
    let destination = store::find_destination(pool, guild_id)
        .await
        .map_err(DiscordError::from)?
        .ok_or(DiscordError::NotFound)?;
    if !destination.enabled {
        return Err(DiscordError::Forbidden(
            "that destination guild is disabled".into(),
        ));
    }
    let url = membership::invite(api, guild_id, destination.invite_channel_id.as_deref()).await?;
    Ok(InviteLink {
        guild_id: guild_id.to_string(),
        url,
    })
}

/// RFC 4180 escaping with spreadsheet-formula neutralisation.
fn csv_field(value: &str) -> String {
    let neutral = if value.starts_with(['=', '+', '-', '@']) {
        format!("'{value}")
    } else {
        value.to_string()
    };
    format!("\"{}\"", neutral.replace('"', "\"\""))
}

pub fn report_csv(job: &store::RecoveryJob, rows: &[store::ReportRow]) -> String {
    let mut out = String::with_capacity(rows.len() * 96 + 256);
    out.push_str("job_id,guild_id,status,discord_user_id,username,astyrz_email,result,error_code,error_message,attempts,processed_at\n");
    for row in rows {
        out.push_str(
            &[
                job.id.to_string(),
                job.guild_id.clone(),
                job.status.clone(),
                row.discord_user_id.clone(),
                row.username.clone().unwrap_or_default(),
                row.user_email.clone().unwrap_or_default(),
                row.status.clone(),
                row.error_code.clone().unwrap_or_default(),
                row.error_message.clone().unwrap_or_default(),
                row.attempts.to_string(),
                row.processed_at.map(|t| t.to_rfc3339()).unwrap_or_default(),
            ]
            .into_iter()
            .map(|v| csv_field(&v))
            .collect::<Vec<_>>()
            .join(","),
        );
        out.push('\n');
    }
    out
}

pub async fn report(
    pool: &PgPool,
    job_id: uuid::Uuid,
) -> Result<Option<(store::RecoveryJob, String)>, astyrz_store::StoreError> {
    let Some(job) = store::get_job(pool, job_id).await? else {
        return Ok(None);
    };
    let rows = store::report_rows(pool, job_id).await?;
    let csv = report_csv(&job, &rows);
    Ok(Some((job, csv)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_escapes_quotes_and_formula_prefixes() {
        assert_eq!(csv_field("plain"), "\"plain\"");
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_field("=cmd|calc"), "\"'=cmd|calc\"");
        assert_eq!(csv_field("+1"), "\"'+1\"");
        assert_eq!(csv_field("@x"), "\"'@x\"");
    }
}
