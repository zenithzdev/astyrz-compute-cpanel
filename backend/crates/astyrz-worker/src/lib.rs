//! Scheduling policy for background work.
//!
//! These are the decisions the API's job loop makes, kept pure so they can be tested without a
//! database or a hypervisor. Persistence and execution live in `astyrz-api::jobs`; the numbers
//! that decide *when* and *whether* to retry live here.

use std::time::Duration;

/// Exponential backoff with a hard ceiling: 5s, 20s, 45s, 80s, … capped at 15 minutes.
///
/// `attempt` is 1 for the first retry. The store's SQL uses the same curve
/// (`attempts * attempts * 5` seconds) so a requeued row and an in-process decision agree.
pub fn backoff(attempt: u32) -> Duration {
    let secs = u64::from(attempt.max(1)).pow(2) * 5;
    Duration::from_secs(secs.min(900))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    RetryAfter(Duration),
    GiveUp,
}

/// Whether a failed operation should be requeued.
///
/// `retryable` is decided by the caller from the error class (transport/timeout/5xx yes;
/// "the guest is already running" no — retrying that would be a loop).
pub fn decide_retry(attempts_done: u32, max_attempts: u32, retryable: bool) -> RetryDecision {
    if !retryable || attempts_done >= max_attempts {
        return RetryDecision::GiveUp;
    }
    RetryDecision::RetryAfter(backoff(attempts_done))
}

/// A backup/retention row is due for deletion when it is older than the policy allows.
/// `age_days` is computed by the caller; keeping the comparison here makes it testable.
pub fn retention_expired(age_days: i64, retention_days: i64) -> bool {
    retention_days > 0 && age_days >= retention_days
}

/// How long to wait before the next poll of a running Proxmox task.
///
/// Fast at first (tasks usually finish in a second), then slower so a 40-minute backup does not
/// cost 2 400 requests.
pub fn poll_interval(elapsed: Duration) -> Duration {
    if elapsed < Duration::from_secs(20) {
        Duration::from_millis(500)
    } else if elapsed < Duration::from_secs(120) {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(5)
    }
}

/// Pick the storage for a new backup: prefer one that accepts backups, then the one with the
/// most free space. Returns `None` when nothing can take it, which the caller turns into a 503
/// rather than guessing.
pub fn choose_backup_storage<'a, I>(candidates: I) -> Option<String>
where
    I: IntoIterator<Item = (&'a str, bool, Option<u64>)>,
{
    candidates
        .into_iter()
        .filter(|(_, accepts_backup, _)| *accepts_backup)
        .max_by_key(|(_, _, free)| free.unwrap_or(0))
        .map(|(name, _, _)| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_then_caps() {
        assert_eq!(backoff(1), Duration::from_secs(5));
        assert_eq!(backoff(2), Duration::from_secs(20));
        assert_eq!(backoff(3), Duration::from_secs(45));
        assert_eq!(backoff(4), Duration::from_secs(80));
        assert_eq!(
            backoff(100),
            Duration::from_secs(900),
            "ceiling is 15 minutes"
        );
        assert_eq!(
            backoff(0),
            backoff(1),
            "attempt 0 is treated as the first retry"
        );
    }

    #[test]
    fn retry_only_when_retryable_and_under_the_limit() {
        assert_eq!(
            decide_retry(0, 3, true),
            RetryDecision::RetryAfter(Duration::from_secs(5))
        );
        assert_eq!(
            decide_retry(1, 3, true),
            RetryDecision::RetryAfter(Duration::from_secs(5))
        );
        // attempts_done counts completed attempts: with max_attempts = 3 the third failure is final.
        assert_eq!(
            decide_retry(2, 3, true),
            RetryDecision::RetryAfter(Duration::from_secs(20))
        );
        assert_eq!(
            decide_retry(3, 3, true),
            RetryDecision::GiveUp,
            "attempts exhausted"
        );
        assert_eq!(
            decide_retry(0, 3, false),
            RetryDecision::GiveUp,
            "non-retryable"
        );
        assert_eq!(
            decide_retry(0, 0, true),
            RetryDecision::GiveUp,
            "no attempts allowed"
        );
    }

    #[test]
    fn retention_boundaries() {
        assert!(retention_expired(7, 7));
        assert!(retention_expired(8, 7));
        assert!(!retention_expired(6, 7));
        assert!(!retention_expired(999, 0), "0 days means keep forever");
        assert!(!retention_expired(999, -1));
    }

    #[test]
    fn poll_interval_relaxes_over_time() {
        assert_eq!(
            poll_interval(Duration::from_secs(0)),
            Duration::from_millis(500)
        );
        assert_eq!(
            poll_interval(Duration::from_secs(19)),
            Duration::from_millis(500)
        );
        assert_eq!(
            poll_interval(Duration::from_secs(21)),
            Duration::from_secs(2)
        );
        assert_eq!(
            poll_interval(Duration::from_secs(200)),
            Duration::from_secs(5)
        );
    }

    #[test]
    fn backup_storage_prefers_backup_capable_and_roomiest() {
        let picked = choose_backup_storage(vec![
            ("local-lvm", false, Some(500)),
            ("local", true, Some(27)),
            ("remote-nfs", true, Some(900)),
        ]);
        assert_eq!(picked.as_deref(), Some("remote-nfs"));

        let none = choose_backup_storage(vec![("local-lvm", false, Some(500))]);
        assert!(
            none.is_none(),
            "must not silently pick a storage that cannot hold backups"
        );
    }
}
