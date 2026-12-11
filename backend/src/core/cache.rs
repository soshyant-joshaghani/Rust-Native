//! Soft-degrading cache. When Redis is unreachable every call is a no-op.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use redis::aio::ConnectionManager;

#[async_trait]
pub trait Cache: Send + Sync {
    async fn get(&self, key: &str) -> Option<String>;
    async fn set(&self, key: &str, value: &str, ttl_secs: u64);
    async fn delete(&self, key: &str);
}

struct PoolInner {
    conn: Option<ConnectionManager>,
    last_failure: Option<Instant>,
}

/// Lazily connected, shared Redis connection (used by the cache, the rate limiter, the job queue's
/// producer side and the readiness check). Never used for a blocking command: the worker's
/// consumer has a connection of its own.
pub struct RedisPool {
    client: redis::Client,
    inner: tokio::sync::Mutex<PoolInner>,
}

impl RedisPool {
    pub fn new(url: &str) -> Result<RedisPool, redis::RedisError> {
        let client = redis::Client::open(url)?;
        Ok(RedisPool {
            client,
            inner: tokio::sync::Mutex::new(PoolInner {
                conn: None,
                last_failure: None,
            }),
        })
    }

    /// A cloned connection manager, or an error message when Redis is down.
    /// After a failure, reconnects are not attempted again for a few seconds so
    /// that a dead Redis does not slow every request down.
    pub async fn connection(&self) -> Result<ConnectionManager, String> {
        let mut guard = self.inner.lock().await;
        if let Some(conn) = guard.conn.as_ref() {
            return Ok(conn.clone());
        }
        if let Some(at) = guard.last_failure {
            if at.elapsed() < Duration::from_secs(3) {
                return Err("connection refused (retrying shortly)".to_string());
            }
        }
        let attempt = tokio::time::timeout(
            Duration::from_secs(2),
            ConnectionManager::new(self.client.clone()),
        )
        .await;
        match attempt {
            Ok(Ok(conn)) => {
                guard.conn = Some(conn.clone());
                guard.last_failure = None;
                Ok(conn)
            }
            Ok(Err(err)) => {
                guard.last_failure = Some(Instant::now());
                Err(err.to_string())
            }
            Err(_) => {
                guard.last_failure = Some(Instant::now());
                Err("connection timed out".to_string())
            }
        }
    }
}

pub struct RedisCache {
    pool: std::sync::Arc<RedisPool>,
    /// True between the first failure and the next success, so each is logged once, not per call.
    unavailable: AtomicBool,
}

impl RedisCache {
    pub fn new(pool: std::sync::Arc<RedisPool>) -> Self {
        RedisCache {
            pool,
            unavailable: AtomicBool::new(false),
        }
    }

    fn failed(&self, what: &str, err: &str) {
        if !self.unavailable.swap(true, Ordering::Relaxed) {
            tracing::warn!("cache unavailable ({what}: {err}); requests go on without it");
        }
    }

    fn worked(&self) {
        if self.unavailable.swap(false, Ordering::Relaxed) {
            tracing::info!("cache available again");
        }
    }

    async fn connection(&self, what: &str) -> Option<ConnectionManager> {
        match self.pool.connection().await {
            Ok(conn) => Some(conn),
            Err(err) => {
                self.failed(what, &err);
                None
            }
        }
    }

    fn settle<T>(&self, what: &str, result: redis::RedisResult<T>) -> Option<T> {
        match result {
            Ok(value) => {
                self.worked();
                Some(value)
            }
            Err(err) => {
                self.failed(what, &err.to_string());
                None
            }
        }
    }
}

#[async_trait]
impl Cache for RedisCache {
    async fn get(&self, key: &str) -> Option<String> {
        let mut conn = self.connection("get").await?;
        let result: redis::RedisResult<Option<String>> =
            redis::cmd("GET").arg(key).query_async(&mut conn).await;
        self.settle("get", result).flatten()
    }

    async fn set(&self, key: &str, value: &str, ttl_secs: u64) {
        let Some(mut conn) = self.connection("set").await else {
            return;
        };
        let result: redis::RedisResult<()> = redis::cmd("SET")
            .arg(key)
            .arg(value)
            .arg("EX")
            .arg(ttl_secs)
            .query_async(&mut conn)
            .await;
        self.settle("set", result);
    }

    async fn delete(&self, key: &str) {
        let Some(mut conn) = self.connection("delete").await else {
            return;
        };
        let result: redis::RedisResult<()> =
            redis::cmd("DEL").arg(key).query_async(&mut conn).await;
        self.settle("delete", result);
    }
}

/// A cached JSON value, or `None` for a miss. A value that does not parse as `T` (an older shape
/// of the same key, a half-written entry) is a miss too: it is logged, deleted so it is not
/// parsed again, and the caller goes to the database as it would for any miss.
pub async fn get_json<T: serde::de::DeserializeOwned>(cache: &dyn Cache, key: &str) -> Option<T> {
    let raw = cache.get(key).await?;
    match serde_json::from_str::<T>(&raw) {
        Ok(value) => Some(value),
        Err(err) => {
            tracing::warn!("cache entry {key} does not parse ({err}); treating it as a miss");
            cache.delete(key).await;
            None
        }
    }
}

/// Cache that stores nothing. Used when Redis cannot be configured at all.
pub struct NoopCache;

#[async_trait]
impl Cache for NoopCache {
    async fn get(&self, _key: &str) -> Option<String> {
        None
    }
    async fn set(&self, _key: &str, _value: &str, _ttl_secs: u64) {}
    async fn delete(&self, _key: &str) {}
}

/// In-memory cache for tests. TTLs are recorded, not enforced.
#[derive(Default)]
pub struct InMemoryCache {
    entries: Mutex<HashMap<String, (String, u64)>>,
}

impl InMemoryCache {
    pub fn new() -> Self {
        InMemoryCache::default()
    }

    pub fn keys(&self) -> Vec<String> {
        let guard = self.entries.lock().unwrap();
        let mut keys: Vec<String> = guard.keys().cloned().collect();
        keys.sort();
        keys
    }

    pub fn ttl_of(&self, key: &str) -> Option<u64> {
        let guard = self.entries.lock().unwrap();
        guard.get(key).map(|(_, ttl)| *ttl)
    }

    /// Replace a stored value without going through the trait (to prove cache hits).
    pub fn put_raw(&self, key: &str, value: &str) {
        let mut guard = self.entries.lock().unwrap();
        guard.insert(key.to_string(), (value.to_string(), 60));
    }

    pub fn clear(&self) {
        self.entries.lock().unwrap().clear();
    }
}

#[async_trait]
impl Cache for InMemoryCache {
    async fn get(&self, key: &str) -> Option<String> {
        let guard = self.entries.lock().unwrap();
        guard.get(key).map(|(value, _)| value.clone())
    }

    async fn set(&self, key: &str, value: &str, ttl_secs: u64) {
        let mut guard = self.entries.lock().unwrap();
        guard.insert(key.to_string(), (value.to_string(), ttl_secs));
    }

    async fn delete(&self, key: &str) {
        let mut guard = self.entries.lock().unwrap();
        guard.remove(key);
    }
}
