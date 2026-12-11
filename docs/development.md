# Development

```bat
__ctrl__\rust-native-ctrl.bat setup-local
__ctrl__\rust-native-ctrl.bat dev run all
```

| Surface | URL |
|---------|-----|
| Dashboard | http://dashboard.localhost |
| API docs | http://api.localhost/docs |
| Scalar | http://api.localhost/sdoc |
| Direct API | http://localhost:8000/docs |
| Vite | http://localhost:5000 |

The API runs with `cargo run --bin api`; the worker with `cargo run --bin worker`. `dev run all --slim` skips Redis and the worker. Only one Traefik stack can bind port 80: stop the other proxy, or run `dev run apps` and use the direct URLs.

After changing a route, a request or response struct or an error code, run `__ctrl__\rust-native-ctrl.bat api types` and commit what it writes (`docs/frontend/api-endpoints.md`, and `frontend/web/src/lib/api/schema.ts` when the Svelte site is installed). Before pushing: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` in `backend/`.

Running the API on the host (not behind Traefik) keeps `TRUSTED_PROXY_HOPS=0`: the client address is the socket peer. Leave it at 0 unless a proxy really sits in front.

For AI-assisted work point the agent at [AGENTS.md](../AGENTS.md) and the `sample` module.
