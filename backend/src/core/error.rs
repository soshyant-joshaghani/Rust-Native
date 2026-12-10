use std::fmt;

use axum::body::Bytes;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

use crate::core::response::{self, ErrorEnvelope};

/// Every route's errors are documented as the default response: the failure envelope.
impl aide::operation::OperationOutput for ApiError {
    type Inner = ErrorEnvelope;

    fn operation_response(
        ctx: &mut aide::generate::GenContext,
        operation: &mut aide::openapi::Operation,
    ) -> Option<aide::openapi::Response> {
        let mut response = Json::<ErrorEnvelope>::operation_response(ctx, operation)?;
        response.description = "Error: `{code, data: null, meta: {message, ...}}`".into();
        Some(response)
    }

    fn inferred_responses(
        ctx: &mut aide::generate::GenContext,
        operation: &mut aide::openapi::Operation,
    ) -> Vec<(Option<u16>, aide::openapi::Response)> {
        Self::operation_response(ctx, operation)
            .map(|res| vec![(None, res)])
            .unwrap_or_default()
    }
}

/// Every deliberate failure, answered as the envelope: `code` to branch on, `meta.message` for a human.
///
/// A code is optional: without one the status gives it (`NOT_FOUND`). Name one, from the module's
/// `codes.rs`, when a client should be able to tell this failure from its neighbours.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub detail: String,
    pub bearer: bool,
    pub code: Option<&'static str>,
    pub field: Option<String>,
    pub details: Option<Value>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, detail: impl Into<String>) -> Self {
        ApiError {
            status,
            detail: detail.into(),
            bearer: false,
            code: None,
            field: None,
            details: None,
        }
    }

    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, detail)
    }

    pub fn not_authenticated() -> Self {
        ApiError {
            bearer: true,
            ..Self::new(StatusCode::UNAUTHORIZED, "Not authenticated")
        }
    }

    pub fn invalid_credentials() -> Self {
        ApiError {
            bearer: true,
            ..Self::new(StatusCode::UNAUTHORIZED, "Could not validate credentials")
        }
    }

    pub fn forbidden(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, detail)
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, detail)
    }

    pub fn conflict(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, detail)
    }

    pub fn validation(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, detail)
    }

    pub fn too_many_requests(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, detail)
    }

    pub fn unavailable(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, detail)
    }

    /// Log the real error, answer with a generic 500.
    pub fn internal<E: fmt::Display>(err: E) -> Self {
        tracing::error!("internal error: {}", err);
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error")
    }

    /// A business code the client can branch on.
    pub fn with_code(mut self, code: &'static str) -> Self {
        self.code = Some(code);
        self
    }

    /// The input field at fault, as it is spelled on the wire.
    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    /// Extra facts for the caller (`meta.details`).
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// What the client is told: the given code, else the one the status implies.
    pub fn resolved_code(&self) -> &'static str {
        self.code.unwrap_or_else(|| response::code_for(self.status))
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.status.as_u16(), self.detail)
    }
}

impl std::error::Error for ApiError {}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let code = self.resolved_code();
        let mut out = response::failure(self.status, code, self.detail, self.field, self.details);
        if self.bearer {
            out.headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        out
    }
}

/// Parse a JSON body; failures become a `422`.
pub fn parse_json<T: DeserializeOwned>(body: &Bytes) -> ApiResult<T> {
    serde_json::from_slice::<T>(body.as_ref())
        .map_err(|e| ApiError::validation(format!("Invalid request body: {}", e)))
}

/// Parse an `application/x-www-form-urlencoded` body.
pub fn parse_form<T: DeserializeOwned>(body: &Bytes) -> ApiResult<T> {
    serde_urlencoded::from_bytes::<T>(body.as_ref())
        .map_err(|e| ApiError::validation(format!("Invalid form body: {}", e)))
}

/// Parse a raw query string into a struct.
pub fn parse_query<T: DeserializeOwned>(raw: &Option<String>) -> ApiResult<T> {
    let text = raw.as_deref().unwrap_or("");
    serde_urlencoded::from_str::<T>(text)
        .map_err(|e| ApiError::validation(format!("Invalid query parameters: {}", e)))
}

pub fn parse_uuid(raw: &str) -> ApiResult<Uuid> {
    Uuid::parse_str(raw).map_err(|_| ApiError::validation(format!("Invalid UUID: {}", raw)))
}

/// Length check in characters, like pydantic `min_length` / `max_length`.
pub fn check_len(field: &str, value: &str, min: usize, max: usize) -> ApiResult<()> {
    let len = value.chars().count();
    if len < min {
        return Err(ApiError::validation(format!(
            "{}: must have at least {} character(s)",
            field, min
        ))
        .with_field(field));
    }
    if len > max {
        return Err(ApiError::validation(format!(
            "{}: must have at most {} characters",
            field, max
        ))
        .with_field(field));
    }
    Ok(())
}

/// Light e-mail shape check (`a@b`, no whitespace) plus the 255 char limit.
pub fn check_email(field: &str, value: &str) -> ApiResult<()> {
    check_len(field, value, 3, 255)?;
    let ok = match value.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && !value.chars().any(|c| c.is_whitespace())
        }
        None => false,
    };
    if !ok {
        return Err(ApiError::validation(format!(
            "{}: value is not a valid email address",
            field
        ))
        .with_field(field));
    }
    Ok(())
}
