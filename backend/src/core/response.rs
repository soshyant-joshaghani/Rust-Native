//! The one shape of every JSON answer under the API prefix: `{ code, data, meta }`.
//! The contract, exceptions included, is `docs/frontend/api-contract.md`.
//!
//! A handler keeps returning its DTO: [`envelope`] wraps a success and
//! [`ApiError`](crate::core::error::ApiError) renders a failure, so no route builds the envelope by hand.

use aide::generate::GenContext;
use aide::openapi::Operation;
use aide::operation::OperationOutput;
use axum::body::{to_bytes, Body};
use axum::extract::Request;
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{SecondsFormat, Utc};
use serde::Serialize;
use serde_json::Value;

use crate::core::error::ApiError;
use crate::core::request_id;

/// Every 2xx answer carries this code; no endpoint invents its own success code.
pub const SUCCESS: &str = "SUCCESS";

/// The code of a failure that named none: derived from the status, so `code` is never missing.
pub fn code_for(status: StatusCode) -> &'static str {
    match status.as_u16() {
        400 => "BAD_REQUEST",
        401 => "UNAUTHORIZED",
        402 => "PAYMENT_REQUIRED",
        403 => "FORBIDDEN",
        404 => "NOT_FOUND",
        405 => "METHOD_NOT_ALLOWED",
        406 => "NOT_ACCEPTABLE",
        408 => "REQUEST_TIMEOUT",
        409 => "CONFLICT",
        410 => "GONE",
        413 => "PAYLOAD_TOO_LARGE",
        415 => "UNSUPPORTED_MEDIA_TYPE",
        422 => "VALIDATION_FAILED",
        423 => "LOCKED",
        429 => "TOO_MANY_REQUESTS",
        501 => "NOT_IMPLEMENTED",
        502 => "BAD_GATEWAY",
        503 => "SERVICE_UNAVAILABLE",
        504 => "GATEWAY_TIMEOUT",
        500.. => "INTERNAL_SERVER_ERROR",
        _ => "BAD_REQUEST",
    }
}

/// The statuses `code_for` names, so the specification can list the status-derived codes.
const NAMED_STATUSES: [u16; 20] = [
    400, 401, 402, 403, 404, 405, 406, 408, 409, 410, 413, 415, 422, 423, 429, 500, 501, 502, 503,
    504,
];

/// Every status-derived code (`NOT_FOUND`, `TOO_MANY_REQUESTS`, ...), for the specification.
pub fn status_codes() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = NAMED_STATUSES
        .iter()
        .filter_map(|s| StatusCode::from_u16(*s).ok())
        .map(code_for)
        .collect();
    out.push(SUCCESS);
    out
}

/// Facts about the answer rather than in it.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ResponseMeta {
    /// Also in the `X-Correlation-Id` header and on every log line of the request: quote it in a bug report.
    pub request_id: Option<String>,
    /// When the answer was written (UTC, ISO 8601).
    pub timestamp: String,
    /// The HTTP status, repeated so a stored body still says what it was.
    pub status: u16,
    /// Errors only: one English sentence. Branch on `code`, never on this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Validation errors: the input field at fault.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Extra facts, documented with the code that carries them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl ResponseMeta {
    pub fn new(status: StatusCode) -> Self {
        ResponseMeta {
            request_id: request_id::current().map(|id| id.to_string()),
            timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            status: status.as_u16(),
            message: None,
            field: None,
            details: None,
        }
    }
}

/// The body of every failure.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ErrorEnvelope {
    pub code: String,
    /// Always `null` on a failure.
    pub data: Option<()>,
    pub meta: ResponseMeta,
}

/// Response marker: the body leaves as it is.
#[derive(Clone, Copy)]
struct Bare;

/// Response marker: the body is already an envelope.
#[derive(Clone, Copy)]
struct Enveloped;

/// An answer that stays outside the envelope, because an outside standard dictates its body (the
/// OAuth2 token response). Add its path to `core::openapi::BARE_PATHS` and to `docs/frontend/api-contract.md`.
pub struct Raw<T>(pub T);

impl<T: IntoResponse> IntoResponse for Raw<T> {
    fn into_response(self) -> Response {
        let mut response = self.0.into_response();
        response.extensions_mut().insert(Bare);
        response
    }
}

impl<T: OperationOutput> OperationOutput for Raw<T> {
    type Inner = T::Inner;

    fn operation_response(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Option<aide::openapi::Response> {
        T::operation_response(ctx, operation)
    }

    fn inferred_responses(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Vec<(Option<u16>, aide::openapi::Response)> {
        T::inferred_responses(ctx, operation)
    }
}

/// The failure envelope as a response. Handlers produce one by returning an `ApiError`.
pub fn failure(
    status: StatusCode,
    code: &str,
    message: String,
    field: Option<String>,
    details: Option<Value>,
) -> Response {
    let mut meta = ResponseMeta::new(status);
    meta.message = Some(message);
    meta.field = field;
    meta.details = details;
    let body = ErrorEnvelope {
        code: code.to_string(),
        data: None,
        meta,
    };
    let mut response = (status, Json(body)).into_response();
    response.extensions_mut().insert(Enveloped);
    response
}

/// Layer on the API router: wraps every JSON success, and gives the failures the framework produces
/// on its own (405, 413, an extractor rejection) the same shape. Files, redirects, `204` and [`Raw`]
/// pass through.
pub async fn envelope(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    let extensions = response.extensions();
    if extensions.get::<Enveloped>().is_some() || extensions.get::<Bare>().is_some() {
        return response;
    }
    let status = response.status();
    if status.is_client_error() || status.is_server_error() {
        reshape_failure(response).await
    } else if status.is_success()
        && status != StatusCode::NO_CONTENT
        && content_type(response.headers()).starts_with("application/json")
    {
        wrap_success(response).await
    } else {
        response
    }
}

fn content_type(headers: &HeaderMap) -> &str {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

/// The handler's JSON is already valid, so it is spliced in rather than parsed and written again.
async fn wrap_success(response: Response) -> Response {
    let (mut parts, body) = response.into_parts();
    let data = match to_bytes(body, usize::MAX).await {
        Ok(bytes) => bytes,
        Err(err) => return ApiError::internal(err).into_response(),
    };
    let meta = match serde_json::to_vec(&ResponseMeta::new(parts.status)) {
        Ok(meta) => meta,
        Err(err) => return ApiError::internal(err).into_response(),
    };
    let mut out = Vec::with_capacity(data.len() + meta.len() + 40);
    out.extend_from_slice(br#"{"code":"SUCCESS","data":"#);
    out.extend_from_slice(if data.is_empty() { b"null" } else { &data });
    out.extend_from_slice(br#","meta":"#);
    out.extend_from_slice(&meta);
    out.push(b'}');
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(out))
}

async fn reshape_failure(response: Response) -> Response {
    let (parts, body) = response.into_parts();
    let status = parts.status;
    let bytes = to_bytes(body, 64 * 1024).await.unwrap_or_default();
    let text = std::str::from_utf8(&bytes).unwrap_or("").trim();
    // A framework rejection says what was wrong in plain text. A 5xx never passes its text on.
    let message = if !status.is_server_error()
        && !text.is_empty()
        && content_type(&parts.headers).starts_with("text/plain")
    {
        text.to_string()
    } else {
        status.canonical_reason().unwrap_or("Error").to_string()
    };
    let mut out = failure(status, code_for(status), message, None, None);
    for (name, value) in &parts.headers {
        if name != header::CONTENT_TYPE && name != header::CONTENT_LENGTH {
            out.headers_mut().append(name.clone(), value.clone());
        }
    }
    out
}
