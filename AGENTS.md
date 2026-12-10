# AGENTS.md

Rust-Native is the multi-client Rust foundation. The API is Rust and follows [CONTRACT.md](../../../CONTRACT.md). The only installable client today is the Svelte web client.

`__ctrl__/clients.json` is the single client registry. `web use` installs an enabled client into `frontend/web`. `android` and `windows` are reserved. Do not add a second registry, and do not invent WinUI or Compose apps until a client is enabled.

Do not reshape the API as FastAPI, Hono, Elysia, or Go. Backend layout: `backend/src/modules/{apps,base,system}`, `backend/src/core`, and `backend/src/bin/{api,worker}.rs`. Layers: Route (Axum handler) → Service → Repository (trait, SQLx) → PostgreSQL. Migrations are plain SQL in `backend/migrations`; a file that has run on a server is not edited. Every response is `{code, data, meta}`: a handler returns its DTO and fails with `ApiError`, never building the envelope by hand ([docs/api-contract.md](docs/api-contract.md)). A queued task must be safe to run twice. Run `__ctrl__\rust-native-ctrl.bat test backend` before calling a stage done.
