# API endpoints

Generated from the backend's OpenAPI document by `__ctrl__\rust-native-ctrl.bat api types`. Do not edit by hand.

15 endpoints, 4 groups. The response column is what lands in `data`; `—` is an answer
with no body. **Auth** marks the endpoints that need a bearer token. Every path is relative to the API prefix
(`/api/v1`). The local-only `/private/*` routes are not listed: they do not exist outside `ENVIRONMENT=local`.

**Declared errors** are the business codes an endpoint names in its own route registration, for a client that
has to branch. The list is documentation, not a guarantee of completeness: any endpoint can also answer with a
status-derived code (`NOT_FOUND`, `VALIDATION_FAILED`, `FORBIDDEN`, ...), and the full catalogue is at the end
of this page. An endpoint with no entry has no outcome worth branching on beyond those.

The machine-readable version of this page is the specification itself, served at `/api/v1/openapi.json` where
the docs are enabled. The TypeScript for every shape below is `frontend/src/lib/api/schema.ts`.

## Groups

- [\[APPS\] Sample](#apps-sample) - 6 endpoints
- [\[BASE\] Auth](#base-auth) - 2 endpoints
- [\[BASE\] Users](#base-users) - 5 endpoints
- [\[SYSTEM\] System](#system-system) - 2 endpoints

## [APPS] Sample

| Method | Path | Operation | Auth | Response (`data`) | Declared errors |
|--------|------|-----------|------|-------------------|-----------------|
| `GET` | `/sample` | `sample_root` | — | `Message` | — |
| `GET` | `/sample/notes` | `list_notes` | yes | `NotePublic[]` | — |
| `POST` | `/sample/notes` | `create_note` | yes | `NotePublic` | — |
| `DELETE` | `/sample/notes/{id}` | `delete_note` | yes | — | — |
| `GET` | `/sample/notes/{id}` | `read_note` | yes | `NotePublic` | — |
| `PATCH` | `/sample/notes/{id}` | `update_note` | yes | `NotePublic` | — |

## [BASE] Auth

| Method | Path | Operation | Auth | Response (`data`) | Declared errors |
|--------|------|-----------|------|-------------------|-----------------|
| `POST` | `/base/login/access-token` | `login_access_token` | — | `Token` *(not enveloped)* | `AUTH_BAD_CREDENTIALS` (400) - wrong e-mail or password<br>`AUTH_INACTIVE_USER` (400) - the account is deactivated<br>`AUTH_TOO_MANY_ATTEMPTS` (429) - too many wrong passwords for this e-mail or from this address; wait `Retry-After` seconds |
| `GET` | `/base/login/me` | `read_users_me` | yes | `UserPublic` | — |

## [BASE] Users

| Method | Path | Operation | Auth | Response (`data`) | Declared errors |
|--------|------|-----------|------|-------------------|-----------------|
| `GET` | `/base/users/admin` | `read_users` | yes | `UsersPublic` | — |
| `POST` | `/base/users/admin` | `create_user` | yes | `UserPublic` | `USER_EMAIL_TAKEN` (400) - a user with this e-mail already exists |
| `DELETE` | `/base/users/{id}/admin` | `delete_user` | yes | `Message` | — |
| `GET` | `/base/users/{id}/admin` | `read_user_by_id` | yes | `UserPublic` | — |
| `PATCH` | `/base/users/{id}/admin` | `update_user` | yes | `UserPublic` | `USER_EMAIL_TAKEN` (409) - another user already has this e-mail |

## [SYSTEM] System

| Method | Path | Operation | Auth | Response (`data`) | Declared errors |
|--------|------|-----------|------|-------------------|-----------------|
| `GET` | `/utils/health-check` | `health_check` | — | `boolean` | — |
| `GET` | `/utils/ready` | `ready` | — | `Readiness` | `SYSTEM_NOT_READY` (503) - Postgres, Redis or the worker is down; `meta.details.checks` lists each check |

## Response codes

Every value `code` can take. The status-derived ones are the fallback for a failure that has no business
code of its own; the module ones name an outcome a client may want to branch on. Neither list is a
message: the human-readable text is `meta.message`.

### Shared

- `BAD_GATEWAY`
- `BAD_REQUEST`
- `CONFLICT`
- `FORBIDDEN`
- `GATEWAY_TIMEOUT`
- `GONE`
- `INTERNAL_SERVER_ERROR`
- `LOCKED`
- `METHOD_NOT_ALLOWED`
- `NOT_ACCEPTABLE`
- `NOT_FOUND`
- `NOT_IMPLEMENTED`
- `PAYLOAD_TOO_LARGE`
- `PAYMENT_REQUIRED`
- `REQUEST_TIMEOUT`
- `SERVICE_UNAVAILABLE`
- `SUCCESS`
- `TOO_MANY_REQUESTS`
- `UNAUTHORIZED`
- `UNSUPPORTED_MEDIA_TYPE`
- `VALIDATION_FAILED`

### Per module

**Auth**

- `AUTH_BAD_CREDENTIALS`
- `AUTH_INACTIVE_USER`
- `AUTH_TOO_MANY_ATTEMPTS`

**System**

- `SYSTEM_NOT_READY`

**User**

- `USER_EMAIL_TAKEN`

