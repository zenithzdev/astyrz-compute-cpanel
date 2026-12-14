//! Rate limiting.
//!
//! Redis fixed-window counters, with an in-process fallback so an outage of Redis degrades
//! throughput instead of disabling brute-force protection. The fallback is per-instance and
//! therefore weaker — it exists to fail *closed-ish*, never to fail open.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use redis::aio::ConnectionManager;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitDecision {
    pub allowed: bool,
    pub remaining: u32,
    pub retry_after_secs: u64,
    /// True when the answer came from the local fallback rather than Redis.
    pub degraded: bool,
}

const LUA: &str = r#"
local current = redis.call('INCR', KEYS[1])
if current == 1 then
  redis.call('PEXPIRE', KEYS[1], ARGV[2])
end
local ttl = redis.call('PTTL', KEYS[1])
return {current, ttl}
"#;

pub struct RateLimiter {
    redis: Option<ConnectionManager>,
    fallback: Mutex<HashMap<String, (u32, Instant)>>,
}

impl RateLimiter {
    pub fn new(redis: Option<ConnectionManager>) -> Self {
        Self {
            redis,
            fallback: Mutex::new(HashMap::new()),
        }
    }

    pub fn without_redis() -> Self {
        Self::new(None)
    }

    pub fn has_redis(&self) -> bool {
        self.redis.is_some()
    }

    /// Counts one hit against `key`. `limit` hits per `window`.
    pub async fn check(&self, key: &str, limit: u32, window: Duration) -> RateLimitDecision {
        if let Some(conn) = &self.redis {
            let mut conn = conn.clone();
            let window_ms = window.as_millis().max(1) as u64;
            let res: Result<(i64, i64), redis::RedisError> = redis::cmd("EVAL")
                .arg(LUA)
                .arg(1)
                .arg(format!("rl:{key}"))
                .arg(limit)
                .arg(window_ms)
                .query_async(&mut conn)
                .await;

            match res {
                Ok((count, ttl_ms)) => {
                    let count = count.max(0) as u32;
                    let retry = if ttl_ms > 0 {
                        (ttl_ms as u64 + 999) / 1000
                    } else {
                        1
                    };
                    return RateLimitDecision {
                        allowed: count <= limit,
                        remaining: limit.saturating_sub(count),
                        retry_after_secs: retry,
                        degraded: false,
                    };
                }
                Err(e) => {
                    tracing::warn!(error = %e, "rate limiter falling back to in-process counters");
                }
            }
        }
        self.check_local(key, limit, window)
    }

    fn check_local(&self, key: &str, limit: u32, window: Duration) -> RateLimitDecision {
        let now = Instant::now();
        let mut map = match self.fallback.lock() {
            Ok(m) => m,
            // A poisoned mutex here must not take the API down; treat as allowed-once.
            Err(poisoned) => poisoned.into_inner(),
        };
        // Opportunistic cleanup so the map cannot grow without bound.
        if map.len() > 10_000 {
            map.retain(|_, (_, start)| now.duration_since(*start) < window);
        }
        let entry = map.entry(key.to_string()).or_insert((0, now));
        if now.duration_since(entry.1) >= window {
            *entry = (0, now);
        }
        entry.0 = entry.0.saturating_add(1);
        let count = entry.0;
        let elapsed = now.duration_since(entry.1);
        RateLimitDecision {
            allowed: count <= limit,
            remaining: limit.saturating_sub(count),
            retry_after_secs: window.saturating_sub(elapsed).as_secs().max(1),
            degraded: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_fallback_counts_and_blocks() {
        let rl = RateLimiter::without_redis();
        for i in 0..3 {
            let d = rl.check("login:1.2.3.4", 3, Duration::from_secs(60)).await;
            assert!(d.allowed, "request {i} should be allowed");
            assert!(d.degraded);
        }
        let d = rl.check("login:1.2.3.4", 3, Duration::from_secs(60)).await;
        assert!(!d.allowed);
        assert_eq!(d.remaining, 0);
        assert!(d.retry_after_secs >= 1);
    }

    #[tokio::test]
    async fn keys_are_independent() {
        let rl = RateLimiter::without_redis();
        for _ in 0..2 {
            rl.check("a", 2, Duration::from_secs(60)).await;
        }
        assert!(!rl.check("a", 2, Duration::from_secs(60)).await.allowed);
        assert!(rl.check("b", 2, Duration::from_secs(60)).await.allowed);
    }

    #[tokio::test]
    async fn window_resets() {
        let rl = RateLimiter::without_redis();
        let w = Duration::from_millis(50);
        assert!(rl.check("k", 1, w).await.allowed);
        assert!(!rl.check("k", 1, w).await.allowed);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(
            rl.check("k", 1, w).await.allowed,
            "counter must reset after the window"
        );
    }
}
