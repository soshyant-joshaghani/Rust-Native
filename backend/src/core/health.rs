//! Readiness: can this instance do its job right now?
//!
//! `/utils/health-check` only says the process answers (it stays `true`, the contract). Readiness,
//! `/utils/ready`, asks the three things the API depends on: Postgres, Redis and a live worker
//! (the worker's heartbeat key, see `core::jobs`). Use it for a deploy gate or a monitor; do not
//! use it as the container's liveness check, because a stopped worker should not restart the API.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::core::cache::RedisPool;
use crate::core::jobs::HEARTBEAT_KEY;

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// The outcome of one dependency check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadyCheck {
    /// `postgres`, `redis` or `worker`.
    pub name: String,
    pub ok: bool,
    /// Why it is not ok. Absent when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ReadyCheck {
    pub fn up(name: &str) -> Self {
        ReadyCheck {
            name: name.to_string(),
            ok: true,
            detail: None,
        }
    }

    pub fn down(name: &str, detail: impl Into<String>) -> Self {
        ReadyCheck {
            name: name.to_string(),
            ok: false,
            detail: Some(detail.into()),
        }
    }
}

/// `GET /utils/ready` on success: every check passed.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Readiness {
    pub ready: bool,
    pub checks: Vec<ReadyCheck>,
}

impl Readiness {
    pub fn from_checks(checks: Vec<ReadyCheck>) -> Self {
        Readiness {
            ready: checks.iter().all(|check| check.ok),
            checks,
        }
    }
}

#[async_trait]
pub trait HealthProbe: Send + Sync {
    async fn checks(&self) -> Vec<ReadyCheck>;
}

/// The real probe: `SELECT 1`, `PING` and the heartbeat key.
pub struct LiveHealth {
    pool: PgPool,
    redis: Arc<RedisPool>,
}

impl LiveHealth {
    pub fn new(pool: PgPool, redis: Arc<RedisPool>) -> Self {
        LiveHealth { pool, redis }
    }

    async fn postgres(&self) -> ReadyCheck {
        let probe = sqlx::query("SELECT 1").execute(&self.pool);
        match tokio::time::timeout(PROBE_TIMEOUT, probe).await {
            Ok(Ok(_)) => ReadyCheck::up("postgres"),
            Ok(Err(err)) => ReadyCheck::down("postgres", err.to_string()),
            Err(_) => ReadyCheck::down("postgres", "timed out"),
        }
    }

    async fn redis(&self) -> (ReadyCheck, ReadyCheck) {
        let mut conn = match self.redis.connection().await {
            Ok(conn) => conn,
            Err(err) => {
                return (
                    ReadyCheck::down("redis", err),
                    ReadyCheck::down("worker", "Redis is down, heartbeat unknown"),
                )
            }
        };
        let ping = redis::cmd("PING");
        let redis_check = match tokio::time::timeout(
            PROBE_TIMEOUT,
            ping.query_async::<String>(&mut conn),
        )
        .await
        {
            Ok(Ok(_)) => ReadyCheck::up("redis"),
            Ok(Err(err)) => ReadyCheck::down("redis", err.to_string()),
            Err(_) => ReadyCheck::down("redis", "timed out"),
        };
        let mut beat = redis::cmd("GET");
        beat.arg(HEARTBEAT_KEY);
        let worker_check = match tokio::time::timeout(
            PROBE_TIMEOUT,
            beat.query_async::<Option<String>>(&mut conn),
        )
        .await
        {
            Ok(Ok(Some(_))) => ReadyCheck::up("worker"),
            Ok(Ok(None)) => ReadyCheck::down("worker", "no heartbeat: is the worker running?"),
            Ok(Err(err)) => ReadyCheck::down("worker", err.to_string()),
            Err(_) => ReadyCheck::down("worker", "timed out"),
        };
        (redis_check, worker_check)
    }
}

#[async_trait]
impl HealthProbe for LiveHealth {
    async fn checks(&self) -> Vec<ReadyCheck> {
        let postgres = self.postgres().await;
        let (redis, worker) = self.redis().await;
        vec![postgres, redis, worker]
    }
}

/// Answers whatever it was told to: the default of `AppState` and the fake of the tests.
pub struct StaticHealth {
    checks: Mutex<Vec<ReadyCheck>>,
}

impl StaticHealth {
    pub fn all_up() -> Self {
        StaticHealth {
            checks: Mutex::new(vec![
                ReadyCheck::up("postgres"),
                ReadyCheck::up("redis"),
                ReadyCheck::up("worker"),
            ]),
        }
    }

    pub fn set(&self, checks: Vec<ReadyCheck>) {
        *self.checks.lock().unwrap() = checks;
    }
}

#[async_trait]
impl HealthProbe for StaticHealth {
    async fn checks(&self) -> Vec<ReadyCheck> {
        self.checks.lock().unwrap().clone()
    }
}
