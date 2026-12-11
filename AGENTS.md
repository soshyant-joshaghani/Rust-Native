# AGENTS.md

Rust-Native is the multi-client Rust foundation. The API is Rust and follows [CONTRACT.md](../../../CONTRACT.md). The only installable client today is the Svelte web client.

`__ctrl__/clients.json` is the single client registry. `web use` installs an enabled client into `frontend/web`. `android` and `windows` are reserved. Do not add a second registry, and do not invent WinUI or Compose apps until a client is enabled.

Do not reshape the API as FastAPI, Hono, Elysia, or Go. Backend layout: `backend/src/modules/{apps,base,system}`, `backend/src/core`, and `backend/src/bin/{api,worker}.rs`. Layers: Route (Axum handler) → Service → Repository (trait, SQLx) → PostgreSQL. Migrations are plain SQL in `backend/migrations`; a file that has run on a server is not edited. Every response is `{code, data, meta}`: a handler returns its DTO and fails with `ApiError`, never building the envelope by hand ([docs/frontend/api-contract.md](docs/frontend/api-contract.md)). A queued task must be safe to run twice. Run `__ctrl__\rust-native-ctrl.bat test backend` before calling a stage done.

Shared mechanisms live in `backend/src/core` and are used, not copied: `client_ip` (the caller's address from `TRUSTED_PROXY_HOPS`; never read `X-Forwarded-For` anywhere else), `ratelimit` (one Lua script, fails open), `security` (bcrypt, tokens with a security stamp), `validation` (e-mail and name checks), `health` (readiness), `cache::get_json` (a value that does not parse is a miss). A business outcome a client branches on gets a code in that module's `codes.rs`, is added to `modules::business_codes()` and declared on the route (`post_with_errors(.., &[ErrorDoc::new(..)])`). In development migrations are edited in place; a server refuses an edited file unless `DB_RESET_ON_MIGRATION_CHANGE` names its database ([docs/database.md](docs/database.md)). Before calling a stage done: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `test backend` pass (CI runs the same).

## Docs stay current

Update the docs **in the same change** as the code, not afterwards. A task is not done while the docs describe an older stage.

**[`docs/frontend/`](docs/frontend/README.md) is the frontend developer's documentation, and it is not optional.** A client developer reads only that folder, never a Rust file, so **every** change to the API surface updates it in the same commit: a route added, removed or renamed, a request or response struct changed, a status or an error code changed, a rule a client depends on changed. Two of its three files are generated (`__ctrl__ust-svelte-ctrl.bat api types` writes them in under a minute and needs no database), so a stale one is unfinished work, not a follow-up.

| When you... | Update |
|-------------|--------|
| add or change a table or column | `backend/migrations` and [docs/database.md](docs/database.md) |
| add or change a module, endpoint or rule | [docs/modules.md](docs/modules.md) (and [docs/architecture.md](docs/architecture.md) if the shape changed) |
| **add, remove or rename a route** | run `__ctrl__ust-svelte-ctrl.bat api types` and commit [docs/frontend/api-endpoints.md](docs/frontend/api-endpoints.md) (and `frontend/web/src/lib/api/schema.ts` when the Svelte site is installed) |
| add or change a request or response struct | the same: `api types`, then commit both generated files |
| add an error a client should branch on | a constant in that module's `codes.rs`, the list in `modules::business_codes()`, `post_with_errors(.., &[ErrorDoc::new(..)])` on the route, then `api types` |
| change a status, an audience, a header, or an exception to the envelope | [docs/frontend/api-contract.md](docs/frontend/api-contract.md) by hand: nothing generates it |
| add a setting or environment variable | `.env.example`, `compose.yml`, `backend/src/core/config.rs` and the doc that explains it |
| add a worker task or change the queue | [docs/background-jobs.md](docs/background-jobs.md) |
| finish, start or change a stage | [`__plans__/PROGRESS.md`](__plans__/PROGRESS.md) |

[`docs/frontend/`](docs/frontend/README.md) is the frontend developer's documentation and is part of the definition of done for any change to the API surface.
