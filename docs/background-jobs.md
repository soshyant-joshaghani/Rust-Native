# Background jobs

Jobs are Redis lists and a worker (`backend/src/bin/worker.rs`). The protocol is in [CONTRACT.md](../../../../CONTRACT.md). There is no second queue library.

- Enqueue from a service after the database write succeeds. Do not run long work inside the request.
- Add a task as an arm of `run_task` in `backend/src/core/jobs.rs`. `ping` is the example.
- **A task must be safe to run twice.** A job is removed only once it has finished, so one that a dying worker held is run again.
- A task that fails is retried after 5, 25 and 125 seconds, then kept in `foxg:jobs:dead`. Look there when something did not happen: `redis-cli lrange foxg:jobs:dead 0 -1`.
- `POST /api/v1/private/jobs/ping?message=hi` enqueues a ping (local only). A missing Redis returns 503.

The full profile starts Redis and the worker. Slim mode omits both. Production always includes the worker.
