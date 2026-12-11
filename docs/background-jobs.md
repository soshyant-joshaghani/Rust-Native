# Background jobs

Jobs are Redis lists and a worker (`backend/src/bin/worker.rs`). The protocol is in [CONTRACT.md](../../../../CONTRACT.md). There is no second queue library.

- Enqueue from a service after the database write succeeds. Do not run long work inside the request.
- Add a task as an arm of `run_task` in `backend/src/core/jobs.rs`. `ping` is the example.
- **A task must be safe to run twice.** A job is removed only once it has finished, so one that a dying worker held is run again.
- A task that fails is retried after 5, 25 and 125 seconds, then kept in `foxg:jobs:dead`. Look there when something did not happen: `redis-cli lrange foxg:jobs:dead 0 -1`.
- `POST /api/v1/private/jobs/ping?message=hi` enqueues a ping (local only). A missing Redis returns 503.

The full profile starts Redis and the worker. Slim mode omits both. Production always includes the worker.

## One request, one search

A job carries `request_id`: the `X-Correlation-Id` of the HTTP request that enqueued it (when there was one). The worker opens a `job` span with `job_id`, `task` and `request_id`, so every log line a task writes has all three, and one search for the id of a request shows the request and the work it started. A retry keeps the original `request_id`.

## Redis connections and the heartbeat

Three kinds of connection, so that nothing blocks anything else:

| Connection | Used for | Where |
|------------|----------|-------|
| Shared pool (`RedisPool`) | cache, rate limiter, `LPUSH` when enqueuing, readiness probe | the API |
| The consumer's own | the blocking `BLMOVE` that claims a job, and settling it | the worker's `serve` |
| The heartbeat's own | `SET foxg:worker:heartbeat <time> EX 30` every 10 s | the worker's `heartbeat` task |

The API's `GET /utils/ready` reports `worker: down` when the heartbeat key is gone, so a stopped worker is visible without looking at logs. `GET /utils/health-check` stays `true` regardless (liveness). Readiness is not a container health check: a worker that is down must not restart the API.
