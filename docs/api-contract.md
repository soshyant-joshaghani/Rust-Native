# API responses

Every JSON answer under `/api/v1` is `{code, data, meta}`. The wire rules (the codes, the `meta` fields, what stays bare) are in [CONTRACT.md](../../../../CONTRACT.md#response-shape). This page is how to write code that follows them.

## Backend

A handler returns its DTO and never builds the envelope:

```rust
async fn read_note(/* … */) -> ApiResult<Json<NotePublic>> {
    let note = NoteService::new(&state).get(&user, id).await?;
    Ok(Json(note))
}
```

`core::response::envelope` wraps the success, and an `ApiError` renders the failure.

| You want | Write |
|----------|-------|
| A failure whose status says enough | `ApiError::not_found("Note not found")` |
| A failure a client has to tell apart | `.with_code(codes::EMAIL_TAKEN)`, the constant in the module's `codes.rs` |
| To name the bad input | `.with_field("title")` |
| To add facts | `.with_details(json!({ "retry_after": 30 }))` |
| An answer whose body an outside standard fixes | return `Raw<T>`, add the path to `BARE_PATHS` in `core/openapi.rs` and to CONTRACT.md |

A new business code is `MODULE_WHAT_HAPPENED`, lives in that module's `codes.rs` and in the table in CONTRACT.md. Never rename one: clients compare it.

An unexpected error goes through `ApiError::internal(err)`, which logs it and answers a plain 500. Nothing internal belongs in a message.

## Finding a request in the logs

Every answer carries `X-Correlation-Id`, the same value as `meta.request_id`, and every log line of that request has it as `request_id`.

## Client

The Svelte client reads every answer through `$lib/modules/base/utils/api.ts`: it hands back `data`, and turns a failure into an `ApiError` with the message, status, `code` and request id. It also accepts a bare body with `{"detail"}` errors, which keeps the client usable over Fast, Elysia and Hono.
