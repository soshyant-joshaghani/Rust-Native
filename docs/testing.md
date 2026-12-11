# Testing

`test backend` runs `cargo test` in `backend/`.

Integration tests live in `tests/backend/*.rs`. `backend/Cargo.toml` points its `[[test]]` targets there, so the kit keeps the shared `tests/backend` folder.

The tests inject in-memory repositories, cache, and job queue, so they need neither Postgres nor Redis. They cover auth, the superuser routes, notes isolation and caching, and the local-only private routes.

`hardening.rs` covers the shared mechanisms (client address, sign-in throttle, security stamp, readiness, error shapes, validation, the specification); `db_policy.rs` tests the migration drift rule, which needs no database.

Two things only the tests can do, on purpose: `Settings::for_tests()` and a bcrypt cost below 10 exist only in test builds (the `test-support` feature, switched on by the self dev-dependency in `Cargo.toml`), never through an environment variable.

What these tests cannot see: the Redis Lua script, the worker's `BLMOVE`, the Postgres migration runner and the wipe. Run the contract test (`test contract`) against a running stack for the Redis and Postgres paths.

## Gates

CI (`.gitlab-ci.yml`) and the definition of done in [AGENTS.md](../AGENTS.md) are the same four commands, from `backend/`:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo audit        # when installed
```
