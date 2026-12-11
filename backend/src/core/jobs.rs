//! The job queue, as Redis lists, shared by the API (enqueue) and the worker.
//!
//! A job waits in `foxg:jobs`. Claiming it moves it to `foxg:jobs:working` in the same step
//! (`BLMOVE`), and it leaves that list only once it is done, re-queued for another try, or written
//! to `foxg:jobs:dead`. A worker that dies mid-job loses nothing: the next one puts it back. So a
//! job can run twice, and every task has to be safe to repeat.
//!
//! Payload: `{"id","task","args","enqueued_at"}`, `"request_id"` (the id of the HTTP request that
//! enqueued it, when there was one: the worker puts it on every log line of the job, so a request
//! and what it caused can be found with one search) and, on retries, `"attempt"`, `"not_before"`,
//! `"last_error"`.
//!
//! Redis connections: the API enqueues with `LPUSH` on the shared [`RedisPool`]; the consumer's
//! blocking `BLMOVE` has a connection of its own, and the heartbeat has another, so neither can
//! stall the other or the cache.

use std::future::Future;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use redis::aio::MultiplexedConnection;
use serde::{Deserialize, Serialize};
use tracing::Instrument;
use uuid::Uuid;

use crate::core::cache::RedisPool;
use crate::core::request_id;

pub const QUEUE_KEY: &str = "foxg:jobs";
pub const WORKING_KEY: &str = "foxg:jobs:working";
pub const DEAD_KEY: &str = "foxg:jobs:dead";
/// Set by the worker every [`HEARTBEAT_EVERY`] with an expiry of [`HEARTBEAT_TTL_SECS`]: when the key
/// is gone, no worker is alive. The API's readiness check reads it.
pub const HEARTBEAT_KEY: &str = "foxg:worker:heartbeat";
pub const HEARTBEAT_EVERY: Duration = Duration::from_secs(10);
pub const HEARTBEAT_TTL_SECS: u64 = 30;
/// A failed task is tried again at most this many times.
pub const MAX_RETRIES: u32 = 3;
/// The newest dead jobs that are kept, so the list cannot grow for ever.
const DEAD_KEEP: u32 = 200;
const CLAIM_TIMEOUT_SECS: u32 = 5;
/// Pause after claiming a job that is not due, so a queue of waiting retries does not spin.
const NOT_DUE_PAUSE: Duration = Duration::from_millis(500);

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub task: String,
    #[serde(default)]
    pub args: serde_json::Value,
    pub enqueued_at: String,
    /// The `X-Correlation-Id` of the request that enqueued the job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// How many times it has failed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attempt: u32,
    /// Set on a retry: do not run before this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_before: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

impl Job {
    pub fn new(task: &str, args: serde_json::Value) -> Job {
        Job {
            id: Uuid::new_v4().to_string(),
            task: task.to_string(),
            args,
            enqueued_at: Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true),
            request_id: request_id::current().map(|id| id.to_string()),
            attempt: 0,
            not_before: None,
            last_error: None,
        }
    }
}

fn encode(job: &Job) -> String {
    serde_json::to_string(job).expect("a job is plain JSON")
}

#[async_trait]
pub trait JobQueue: Send + Sync {
    /// Enqueue a job and return its id. The error is a human readable message.
    async fn enqueue(&self, task: &str, args: serde_json::Value) -> Result<String, String>;
}

pub struct RedisJobQueue {
    pool: Arc<RedisPool>,
}

impl RedisJobQueue {
    pub fn new(pool: Arc<RedisPool>) -> Self {
        RedisJobQueue { pool }
    }
}

#[async_trait]
impl JobQueue for RedisJobQueue {
    async fn enqueue(&self, task: &str, args: serde_json::Value) -> Result<String, String> {
        let job = Job::new(task, args);
        let mut conn = self.pool.connection().await?;
        let result: redis::RedisResult<()> = redis::cmd("LPUSH")
            .arg(QUEUE_KEY)
            .arg(encode(&job))
            .query_async(&mut conn)
            .await;
        match result {
            Ok(()) => Ok(job.id),
            Err(err) => Err(err.to_string()),
        }
    }
}

/// In-memory queue for tests.
#[derive(Default)]
pub struct InMemoryJobQueue {
    jobs: Mutex<Vec<Job>>,
    fail_with: Mutex<Option<String>>,
}

impl InMemoryJobQueue {
    pub fn new() -> Self {
        InMemoryJobQueue::default()
    }

    /// Make every enqueue fail with this message (simulates Redis down).
    pub fn fail_with(&self, message: &str) {
        *self.fail_with.lock().unwrap() = Some(message.to_string());
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.jobs.lock().unwrap().clone()
    }
}

#[async_trait]
impl JobQueue for InMemoryJobQueue {
    async fn enqueue(&self, task: &str, args: serde_json::Value) -> Result<String, String> {
        let failure = self.fail_with.lock().unwrap().clone();
        if let Some(message) = failure {
            return Err(message);
        }
        let job = Job::new(task, args);
        let id = job.id.clone();
        self.jobs.lock().unwrap().push(job);
        Ok(id)
    }
}

// ---------------------------------------------------------------------------
// Worker
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum TaskError {
    Unknown(String),
    Failed(String),
}

/// Run one task by name.
pub async fn run_task(job: &Job) -> Result<(), TaskError> {
    match job.task.as_str() {
        "ping" => {
            let message = job
                .args
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("pong");
            tracing::info!("ping job received: {}", message);
            Ok(())
        }
        other => Err(TaskError::Unknown(other.to_string())),
    }
}

/// What happens to a claimed job.
#[derive(Debug)]
pub enum Outcome {
    Done,
    /// Claimed before its retry time: back on the queue as it was.
    NotDue,
    /// Failed with tries left: this goes back on the queue.
    Retry(Job),
    /// Never going to work: this payload goes on the dead list.
    Dead(String),
}

/// Runs a claimed payload and says what to do with it.
pub async fn process(payload: &str) -> Outcome {
    let job: Job = match serde_json::from_str(payload) {
        Ok(job) => job,
        Err(err) => {
            tracing::error!("unreadable job ({}); moved to {}", err, DEAD_KEY);
            return Outcome::Dead(payload.to_string());
        }
    };
    // Every line the job logs carries its id and the id of the request that enqueued it.
    let span = tracing::info_span!(
        "job",
        job_id = %job.id,
        task = %job.task,
        request_id = %job.request_id.as_deref().unwrap_or("-"),
    );
    process_job(job, payload).instrument(span).await
}

async fn process_job(job: Job, payload: &str) -> Outcome {
    if job.not_before.is_some_and(|due| due > Utc::now()) {
        return Outcome::NotDue;
    }
    // On a task of its own, so a panic fails the job instead of taking the worker down with it.
    let running = job.clone();
    let result = tokio::spawn(async move { run_task(&running).await }.in_current_span())
        .await
        .unwrap_or_else(|err| Err(TaskError::Failed(format!("task panicked: {err}"))));
    match result {
        Ok(()) => {
            tracing::info!("job {} ({}) done", job.id, job.task);
            Outcome::Done
        }
        Err(TaskError::Unknown(name)) => {
            tracing::error!(
                "job {}: unknown task '{}'; moved to {}",
                job.id,
                name,
                DEAD_KEY
            );
            Outcome::Dead(payload.to_string())
        }
        Err(TaskError::Failed(reason)) => after_failure(job, &reason),
    }
}

/// A failed job gets [`MAX_RETRIES`] more tries, 5 s, 25 s and 125 s apart, so that a short outage
/// does not use them all up at once.
pub fn after_failure(mut job: Job, reason: &str) -> Outcome {
    job.attempt += 1;
    job.last_error = Some(reason.chars().take(500).collect());
    if job.attempt > MAX_RETRIES {
        tracing::error!(
            "job {} ({}) failed {} times; moved to {}: {}",
            job.id,
            job.task,
            job.attempt,
            DEAD_KEY,
            reason
        );
        job.not_before = None;
        return Outcome::Dead(encode(&job));
    }
    let wait = 5_i64.pow(job.attempt);
    tracing::warn!(
        "job {} ({}) failed: {}; retry {}/{} in {}s",
        job.id,
        job.task,
        reason,
        job.attempt,
        MAX_RETRIES,
        wait
    );
    job.not_before = Some(Utc::now() + TimeDelta::seconds(wait));
    Outcome::Retry(job)
}

/// Takes the oldest waiting job and records the claim in the same command.
async fn claim(conn: &mut MultiplexedConnection) -> redis::RedisResult<Option<String>> {
    redis::cmd("BLMOVE")
        .arg(QUEUE_KEY)
        .arg(WORKING_KEY)
        .arg("RIGHT")
        .arg("LEFT")
        .arg(CLAIM_TIMEOUT_SECS)
        .query_async(conn)
        .await
}

/// Accounts for a claimed job in one transaction, so a crash cannot lose it halfway.
async fn settle(
    conn: &mut MultiplexedConnection,
    claimed: &str,
    outcome: &Outcome,
) -> redis::RedisResult<()> {
    let mut pipe = redis::pipe();
    pipe.atomic();
    match outcome {
        Outcome::Done => {}
        Outcome::NotDue => {
            pipe.cmd("LPUSH").arg(QUEUE_KEY).arg(claimed).ignore();
        }
        Outcome::Retry(next) => {
            pipe.cmd("LPUSH").arg(QUEUE_KEY).arg(encode(next)).ignore();
        }
        Outcome::Dead(payload) => {
            pipe.cmd("LPUSH").arg(DEAD_KEY).arg(payload).ignore();
            pipe.cmd("LTRIM")
                .arg(DEAD_KEY)
                .arg(0)
                .arg(DEAD_KEEP - 1)
                .ignore();
        }
    }
    pipe.cmd("LREM")
        .arg(WORKING_KEY)
        .arg(1)
        .arg(claimed)
        .ignore();
    pipe.query_async(conn).await
}

/// Whatever is still in the working list belongs to a worker that is gone.
async fn reclaim(conn: &mut MultiplexedConnection) -> redis::RedisResult<()> {
    let mut moved = 0;
    loop {
        let back: Option<String> = redis::cmd("LMOVE")
            .arg(WORKING_KEY)
            .arg(QUEUE_KEY)
            .arg("RIGHT")
            .arg("LEFT")
            .query_async(conn)
            .await?;
        if back.is_none() {
            break;
        }
        moved += 1;
    }
    if moved > 0 {
        tracing::warn!(
            "re-queued {} job(s) a previous worker did not finish",
            moved
        );
    }
    Ok(())
}

/// Connects, then claims and runs jobs until told to stop (`Ok`) or Redis fails (`Err`).
/// Only the waiting is interrupted: a job that has started is finished first.
async fn serve(
    client: &redis::Client,
    shutdown: &mut (impl Future<Output = ()> + Unpin),
    reclaimed: &mut bool,
) -> redis::RedisResult<()> {
    let mut conn = tokio::select! {
        _ = &mut *shutdown => return Ok(()),
        conn = client.get_multiplexed_async_connection() => conn?,
    };
    // Once per process: after a reconnect, the working list can hold only what other workers run.
    if !*reclaimed {
        reclaim(&mut conn).await?;
        *reclaimed = true;
    }
    loop {
        let claimed = tokio::select! {
            biased;
            _ = &mut *shutdown => return Ok(()),
            claimed = claim(&mut conn) => claimed?,
        };
        let Some(payload) = claimed else { continue };
        let outcome = process(&payload).await;
        settle(&mut conn, &payload, &outcome).await?;
        if matches!(outcome, Outcome::NotDue) {
            tokio::time::sleep(NOT_DUE_PAUSE).await;
        }
    }
}

/// Says "a worker is alive" in Redis until `stop` resolves. Its own connection, so a consumer that
/// is blocked on `BLMOVE` or busy with a long task cannot make the worker look dead.
async fn heartbeat(redis_url: String, mut stop: tokio::sync::watch::Receiver<bool>) {
    let pool = match RedisPool::new(&redis_url) {
        Ok(pool) => pool,
        Err(err) => {
            tracing::error!("heartbeat disabled, bad Redis URL: {}", err);
            return;
        }
    };
    let mut beating = true;
    loop {
        let sent = match pool.connection().await {
            Ok(mut conn) => {
                let result: redis::RedisResult<()> = redis::cmd("SET")
                    .arg(HEARTBEAT_KEY)
                    .arg(Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true))
                    .arg("EX")
                    .arg(HEARTBEAT_TTL_SECS)
                    .query_async(&mut conn)
                    .await;
                result.map_err(|err| err.to_string())
            }
            Err(err) => Err(err),
        };
        match (sent, beating) {
            (Err(err), true) => {
                tracing::warn!("worker heartbeat failed ({err}); the API will report no worker");
                beating = false;
            }
            (Ok(()), false) => {
                tracing::info!("worker heartbeat is back");
                beating = true;
            }
            _ => {}
        }
        tokio::select! {
            _ = stop.changed() => break,
            _ = tokio::time::sleep(HEARTBEAT_EVERY) => {}
        }
    }
}

/// The worker loop. Returns on Ctrl+C / SIGTERM.
pub async fn run_worker(redis_url: &str) -> anyhow::Result<()> {
    let client = redis::Client::open(redis_url)?;
    let mut shutdown = Box::pin(crate::core::shutdown_signal());
    let mut reclaimed = false;
    let (stop_heartbeat, stopped) = tokio::sync::watch::channel(false);
    let beat = tokio::spawn(heartbeat(redis_url.to_string(), stopped));
    tracing::info!("worker started, waiting for jobs on {}", QUEUE_KEY);

    while let Err(err) = serve(&client, &mut shutdown, &mut reclaimed).await {
        tracing::warn!("redis unavailable ({}); retrying in 2s", err);
        tokio::select! {
            _ = &mut shutdown => break,
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }
    let _ = stop_heartbeat.send(true);
    let _ = beat.await;
    tracing::info!("worker shutting down");
    Ok(())
}
