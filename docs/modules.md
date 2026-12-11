# Modules

| Group | Role |
|-------|------|
| `apps/sample` | Canonical notes example |
| `base/auth`, `base/users` | Login, session, user records |
| `system` | Health and private dev routes |

Paths: `backend/src/modules/{apps,base,system}`, `backend/src/core`, and `backend/src/bin/{api,worker}.rs`.

## What `core` gives every module

Use these; do not write a second copy.

| File | What it is for |
|------|----------------|
| `error.rs` | `ApiError`: `bad_request`, `forbidden`, `not_found`, `conflict`, `invalid`, `too_many_requests`, each chaining `.with_code(..)`, `.with_field(..)`, `.with_details(..)`, and `.with_retry_after(..)` for a `429` |
| `validation.rs` | `check_len`, `check_email`, `person_name`: the one place that decides what a valid e-mail or name is |
| `client_ip.rs` | `ClientIp` extractor: the caller's address from the socket and `TRUSTED_PROXY_HOPS`. Never read `X-Forwarded-For` anywhere else |
| `ratelimit.rs` | Fixed-window counters (one Lua script). Check with `peek`, count with `hit`; `None` means Redis is down and the request goes through |
| `security.rs` | bcrypt, and access tokens that carry the user's security stamp; the signing key is an HKDF subkey of `SECRET_KEY` |
| `cache.rs` | Soft-degrading cache; `get_json` treats a value that does not parse as a miss |
| `health.rs` | The readiness probe behind `/utils/ready` |
| `db.rs` | The pool and the migration runner (drift rule: [database.md](database.md)) |
| `api.rs` | Documented routing: `post_with_errors(handler, &[ErrorDoc::new(status, code, "when")])` publishes a route's business codes in the specification |

A module's business codes are constants in its `codes.rs` and are listed in `modules::business_codes()`; a test fails when a route declares a code that is not listed.

```bat
__ctrl__\rust-native-ctrl.bat app create myfeature
```

Merge the generated router in `backend/src/modules/apps/mod.rs`. Then copy the depth of `sample` before adding rules.

1. Copy `backend/src/modules/apps/sample/` to `backend/src/modules/apps/<name>/` (router, service, repository, schemas).
2. Merge the new router in `backend/src/modules/apps/mod.rs`.
3. Add `backend/migrations/NNNN_<name>.sql` when tables change.
4. Add `frontend/src/lib/modules/apps/<name>/api.ts` and a route under `frontend/src/routes/(dashboard)/`.
5. Add tests in `tests/backend/`.
