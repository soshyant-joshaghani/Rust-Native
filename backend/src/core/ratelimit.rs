//! Fixed-window counters in Redis, for limits such as "5 wrong passwords per e-mail in 15 minutes".
//!
//! It **fails open**: when Redis cannot be reached every call answers `None` ("unknown") and the
//! caller lets the request through, so a Redis outage never locks anybody out. This is the same
//! soft degradation as the cache. The first failure and the recovery are logged once each.
//!
//! Callers check first ([`RateLimiter::peek`]) and count afterwards ([`RateLimiter::hit`]), so only
//! the events that deserve it (a wrong guess) use up the budget.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;

use crate::core::cache::RedisPool;

/// One counter: how many events so far, and how long until its window ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub count: u32,
    pub resets_in_secs: u64,
}

#[async_trait]
pub trait RateLimiter: Send + Sync {
    /// The counter as it stands, `Window { count: 0, .. }` when there is none, `None` when the
    /// limiter is unavailable.
    async fn peek(&self, key: &str) -> Option<Window>;

    /// Add one event, opening the window when needed, and return the counter after it.
    async fn hit(&self, key: &str, window_secs: u64) -> Option<Window>;
}

/// The whole of "count one event" as one script, so it is atomic.
///
/// `INCR` followed by a separate `EXPIRE` used to be two commands: anything that interrupted the
/// pair (a timeout, a dropped connection, a restart) left a counter with no expiry, which never
/// rolls over, and that identity was locked out for good. One script makes the pair atomic in a
/// single round trip, and the `TTL` check repairs a counter that is already stuck without one.
pub const HIT_SCRIPT: &str = r#"
local n = redis.call('INCR', KEYS[1])
local ttl = redis.call('TTL', KEYS[1])
if n == 1 or ttl < 0 then
  redis.call('EXPIRE', KEYS[1], ARGV[1])
  ttl = tonumber(ARGV[1])
end
return {n, ttl}
"#;

const KEY_PREFIX: &str = "foxg:rl:";

pub struct RedisRateLimiter {
    pool: Arc<RedisPool>,
    script: redis::Script,
    unavailable: AtomicBool,
}

impl RedisRateLimiter {
    pub fn new(pool: Arc<RedisPool>) -> Self {
        RedisRateLimiter {
            pool,
            script: redis::Script::new(HIT_SCRIPT),
            unavailable: AtomicBool::new(false),
        }
    }

    fn failed(&self, what: &str, err: &str) {
        if !self.unavailable.swap(true, Ordering::Relaxed) {
            tracing::warn!("rate limiter unavailable ({what}: {err}); letting requests through");
        }
    }

    fn worked(&self) {
        if self.unavailable.swap(false, Ordering::Relaxed) {
            tracing::info!("rate limiter available again");
        }
    }
}

#[async_trait]
impl RateLimiter for RedisRateLimiter {
    async fn peek(&self, key: &str) -> Option<Window> {
        let mut conn = match self.pool.connection().await {
            Ok(conn) => conn,
            Err(err) => {
                self.failed("connect", &err);
                return None;
            }
        };
        let full = format!("{KEY_PREFIX}{key}");
        let result: redis::RedisResult<(Option<u32>, i64)> = redis::pipe()
            .cmd("GET")
            .arg(&full)
            .cmd("TTL")
            .arg(&full)
            .query_async(&mut conn)
            .await;
        match result {
            Ok((count, ttl)) => {
                self.worked();
                Some(Window {
                    count: count.unwrap_or(0),
                    resets_in_secs: ttl.max(0) as u64,
                })
            }
            Err(err) => {
                self.failed("peek", &err.to_string());
                None
            }
        }
    }

    async fn hit(&self, key: &str, window_secs: u64) -> Option<Window> {
        let mut conn = match self.pool.connection().await {
            Ok(conn) => conn,
            Err(err) => {
                self.failed("connect", &err);
                return None;
            }
        };
        let result: redis::RedisResult<(u32, i64)> = self
            .script
            .key(format!("{KEY_PREFIX}{key}"))
            .arg(window_secs)
            .invoke_async(&mut conn)
            .await;
        match result {
            Ok((count, ttl)) => {
                self.worked();
                Some(Window {
                    count,
                    resets_in_secs: ttl.max(0) as u64,
                })
            }
            Err(err) => {
                self.failed("hit", &err.to_string());
                None
            }
        }
    }
}

/// Counts nothing and limits nothing: what the state uses until a real limiter is given.
pub struct NoopRateLimiter;

#[async_trait]
impl RateLimiter for NoopRateLimiter {
    async fn peek(&self, _key: &str) -> Option<Window> {
        None
    }
    async fn hit(&self, _key: &str, _window_secs: u64) -> Option<Window> {
        None
    }
}

/// In-memory limiter for tests (and for running a single process without Redis).
#[derive(Default)]
pub struct InMemoryRateLimiter {
    windows: Mutex<HashMap<String, (u32, Instant)>>,
    unavailable: AtomicBool,
}

impl InMemoryRateLimiter {
    pub fn new() -> Self {
        InMemoryRateLimiter::default()
    }

    /// Simulate Redis being down: every call answers `None`.
    pub fn set_unavailable(&self, down: bool) {
        self.unavailable.store(down, Ordering::Relaxed);
    }

    /// End every window now.
    pub fn clear(&self) {
        self.windows.lock().unwrap().clear();
    }
}

#[async_trait]
impl RateLimiter for InMemoryRateLimiter {
    async fn peek(&self, key: &str) -> Option<Window> {
        if self.unavailable.load(Ordering::Relaxed) {
            return None;
        }
        let now = Instant::now();
        let guard = self.windows.lock().unwrap();
        Some(match guard.get(key) {
            Some((count, until)) if *until > now => Window {
                count: *count,
                resets_in_secs: until.duration_since(now).as_secs().max(1),
            },
            _ => Window {
                count: 0,
                resets_in_secs: 0,
            },
        })
    }

    async fn hit(&self, key: &str, window_secs: u64) -> Option<Window> {
        if self.unavailable.load(Ordering::Relaxed) {
            return None;
        }
        let now = Instant::now();
        let mut guard = self.windows.lock().unwrap();
        let entry = guard
            .entry(key.to_string())
            .and_modify(|(count, until)| {
                if *until > now {
                    *count += 1;
                } else {
                    *count = 1;
                    *until = now + Duration::from_secs(window_secs);
                }
            })
            .or_insert((1, now + Duration::from_secs(window_secs)));
        Some(Window {
            count: entry.0,
            resets_in_secs: entry.1.duration_since(now).as_secs().max(1),
        })
    }
}
