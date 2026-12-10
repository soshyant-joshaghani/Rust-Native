//! One id per request, made by the server: in the `X-Correlation-Id` header, in `meta.request_id`
//! and on every log line of the request, so one value joins an answer to its logs.

use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use uuid::Uuid;

pub const HEADER: HeaderName = HeaderName::from_static("x-correlation-id");

tokio::task_local! {
    static CURRENT: Uuid;
}

/// The id of the running request, or `None` outside one.
pub fn current() -> Option<Uuid> {
    CURRENT.try_with(|id| *id).ok()
}

/// Outermost layer. A caller cannot choose the id: the header is only ever written.
pub async fn assign(request: Request, next: Next) -> Response {
    let id = Uuid::new_v4();
    let mut response = CURRENT.scope(id, next.run(request)).await;
    if let Ok(value) = HeaderValue::from_str(&id.to_string()) {
        response.headers_mut().insert(HEADER, value);
    }
    response
}
