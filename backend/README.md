# Backend (Rust / Axum)

Implements the FoxG wire contract (`CONTRACT.md`). Layers: Router -> Service -> Repository -> Postgres.

```text
src/core/      config, db + migrations, cache, jobs, security, errors, validation, client_ip, ratelimit, health, state, openapi
src/modules/   apps/sample, base/{auth,users}, system
src/bin/       api (HTTP server), worker (Redis list worker)
migrations/    plain SQL, applied at startup in name order
../tests/backend/  integration tests (in-memory fakes, no Postgres/Redis needed)
```

## Commands

```sh
cd backend
# Cargo.lock is committed; `cargo generate-lockfile` recreates it
cargo test                # integration tests from ../tests/backend
cargo run --bin api       # listens on APP_HOST:APP_PORT (default 0.0.0.0:8000)
cargo run --bin worker    # runs the jobs queued in Redis
```

Configuration is read from the environment, then `.env` in `.`, `..`, `../..`. Migrations come from
`MIGRATIONS_DIR`, `./migrations` or `../migrations`. Docs: `/docs` (Swagger), `/sdoc` (Scalar),
`/api/v1/openapi.json`. Optional extra env: `BCRYPT_COST` (default 12, allowed 10 to 16), `TRUSTED_PROXY_HOPS`,
`LOGIN_MAX_FAILURES_PER_IDENTITY`, `LOGIN_MAX_FAILURES_PER_IP`, `LOGIN_FAILURE_WINDOW_SECONDS`,
`DB_RESET_ON_MIGRATION_CHANGE` (see `.env.example`).

`cargo run --bin api -- --openapi <file>` writes the OpenAPI document and exits (no database or Redis needed): that is
how `__ctrl__ust-svelte-ctrl.bat api types` makes `docs/frontend/api-endpoints.md` and `frontend/src/lib/api/schema.ts`.
Before pushing: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

Docker: `docker build -f backend/Dockerfile .` from the kit root. The image runs `/app/api`; the worker is `/app/worker`.
