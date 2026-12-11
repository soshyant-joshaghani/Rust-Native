# API contract

What a client developer needs to know that no endpoint list can say. The endpoints themselves, with their types and
error codes, are in [api-endpoints.md](api-endpoints.md) (generated); the TypeScript for every shape is
`frontend/src/lib/api/schema.ts` (generated). This page is written by hand: **change it in the same commit** as any
change to a status, an audience, a header or an exception to the envelope. The wire rules shared by every FoxG kit are
in [CONTRACT.md](../../../../../CONTRACT.md); this page is how this kit applies them, and how to write code that
follows them.

## 1. The envelope

Every JSON answer under `/api/v1` is `{code, data, meta}`:

| Field | Success | Failure |
|-------|---------|---------|
| `code` | `"SUCCESS"` | a code to branch on (section 2) |
| `data` | the payload | `null` |
| `meta` | `request_id`, `timestamp`, `status` | the same, plus `message` (one English sentence), and when they apply `field` and `details` |

Branch on `code`, never on `meta.message`. Quote `meta.request_id` (also the `X-Correlation-Id` response header) in a bug
report: it is on every log line of the request, and on every log line of a background job the request started.

Stays **outside** the envelope: `204` (no body), files and redirects, the OpenAPI document, everything outside
`/api/v1`, and the OAuth2 token response of `POST /base/login/access-token` (its fields are fixed by the standard, and
Swagger's login button reads them). A *failure* of that route is still the envelope.

## 2. Codes

A failure without a business code carries the one its status implies: `BAD_REQUEST` (400), `UNAUTHORIZED` (401),
`FORBIDDEN` (403), `NOT_FOUND` (404), `CONFLICT` (409), `VALIDATION_FAILED` (422), `TOO_MANY_REQUESTS` (429),
`SERVICE_UNAVAILABLE` (503), `INTERNAL_SERVER_ERROR` (500), and so on. A business code names an outcome a client has to
tell apart from its neighbours: `AUTH_BAD_CREDENTIALS`, `AUTH_INACTIVE_USER`, `AUTH_TOO_MANY_ATTEMPTS`,
`USER_EMAIL_TAKEN`, `SYSTEM_NOT_READY`. The full catalogue is at the end of [api-endpoints.md](api-endpoints.md), and
`ResponseCode` in `schema.ts` is the same list as a closed TypeScript union. A code is never renamed: add a new one.

## 3. Authentication

`Authorization: Bearer <access_token>` from `POST /base/login/access-token` (form `username`, `password`).

| Situation | Answer |
|-----------|--------|
| No header | `401`, message `Not authenticated` |
| Bad, expired or revoked token, or a user that no longer exists | `401`, message `Could not validate credentials`, header `WWW-Authenticate: Bearer` |
| The account is deactivated | `400`, `AUTH_INACTIVE_USER` |
| Signed in, but not allowed | `403` |

**A token dies when the password changes or the account is deactivated.** Each user carries a *security stamp*; a token
carries the stamp it was issued with, and a request whose token has an older stamp is a `401` like any other bad token.
So on a `401` from a token that used to work, discard it and send the user to sign in again. Nothing else rotates the
stamp: editing a name or an e-mail does not sign anybody out.

The token is an HS256 JWT with `sub` (user id), `exp`, `aud` and `stamp`. A client should treat it as opaque: only the
server can verify it, and its claims can change.

## 4. Throttling

Wrong passwords are counted per e-mail address and per client address inside a window (15 minutes by default). Past
the limit, sign-in answers **`429` `AUTH_TOO_MANY_ATTEMPTS`** with a `Retry-After` header (seconds) *even for the right
password*, until the window ends. Show the wait, do not retry in a loop. Correct sign-ins are not counted. The limits
fail open: a Redis outage never locks anybody out.

## 5. Health and readiness

| Route | Answers | Use |
|-------|---------|-----|
| `GET /utils/health-check` | `true` | the process is up (liveness); never depends on anything |
| `GET /utils/ready` | `{ready, checks: [{name, ok, detail?}]}`; `503` `SYSTEM_NOT_READY` with the failing checks in `meta.details.checks` | Postgres, Redis and a live worker; a deploy gate or a monitor, not a container liveness probe |

## 6. Where the client is

The server decides who the caller is from the socket address, or, when it runs behind `TRUSTED_PROXY_HOPS` proxies,
from the entry that many places from the right of `X-Forwarded-For`. A client has nothing to send; whatever it writes
in that header is ignored.

## Writing code that follows it (backend)

A handler returns its DTO and never builds the envelope:

```rust
async fn read_note(/* ... */) -> ApiResult<Json<NotePublic>> {
    let note = NoteService::new(&state).get(&user, id).await?;
    Ok(Json(note))
}
```

`core::response::envelope` wraps the success, and an `ApiError` renders the failure. Every constructor
(`bad_request`, `forbidden`, `not_found`, `conflict`, `invalid`, `too_many_requests`, ...) takes the message and chains
the same optional parts:

| You want | Write |
|----------|-------|
| A failure whose status says enough | `ApiError::not_found("Note not found")` |
| A failure a client has to tell apart | `.with_code(codes::EMAIL_TAKEN)`, the constant in the module's `codes.rs` |
| To name the bad input | `.with_field("title")` |
| To add facts | `.with_details(json!({ "retry_after": 30 }))` |
| A `Retry-After` on a `429` | `.with_retry_after(seconds)` |
| An answer whose body an outside standard fixes | return `Raw<T>`, add the path to `BARE_PATHS` in `core/openapi.rs`, and describe it above |

A new business code is `MODULE_WHAT_HAPPENED`: a constant in that module's `codes.rs`, added to
`modules::business_codes()`, declared on the route with `post_with_errors(handler, &[ErrorDoc::new(status, code, "when")])`
so it reaches the specification, then run `__ctrl__\rust-native-ctrl.bat api types` and commit what it writes. An
unexpected error goes through `ApiError::internal(err)`, which logs it and answers a plain 500: nothing internal
belongs in a message.

## Client

The Svelte client reads every answer through `$lib/modules/base/utils/api.ts`: it hands back `data`, and turns a failure into an `ApiError` with the message, status, `code` and request id. It also accepts a bare body with `{"detail"}` errors, which keeps the client usable over Fast, Elysia and Hono.

Once a Svelte site is installed into `frontend/web` (`web use svelte`), `api types` also writes `frontend/web/src/lib/api/schema.ts`; its types are what the site imports.
