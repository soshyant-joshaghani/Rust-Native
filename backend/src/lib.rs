//! FoxG Rust/Axum backend library. The `api` and `worker` binaries and the
//! integration tests in `../tests/backend` all use this crate.
#![recursion_limit = "256"]

pub mod core;
pub mod modules;

use std::any::Any;

use aide::axum::ApiRouter;
use axum::extract::Request;
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use axum::Router;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer};
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tower_http::LatencyUnit;
use tracing::{Level, Span};

use crate::core::config::Settings;
use crate::core::error::ApiError;
use crate::core::state::AppState;
use crate::core::{request_id, response};

async fn not_found() -> ApiError {
    ApiError::not_found("Not Found")
}

/// A handler that panicked answers like any other server error, instead of dropping the connection.
fn on_panic(panic: Box<dyn Any + Send + 'static>) -> Response {
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown panic");
    ApiError::internal(format!("handler panicked: {message}")).into_response()
}

fn cors_layer(settings: &Settings) -> CorsLayer {
    let origins: Vec<HeaderValue> = settings
        .all_cors_origins()
        .iter()
        .filter_map(|o| HeaderValue::from_str(o).ok())
        .collect();
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_credentials(true)
        .allow_methods(AllowMethods::mirror_request())
        .allow_headers(AllowHeaders::mirror_request())
        .expose_headers([request_id::HEADER])
}

/// Every route, documented from its handler (core::api); the spec is never hand-written.
fn api_routes(settings: &Settings) -> ApiRouter<AppState> {
    ApiRouter::new()
        .merge(modules::system::router::router(settings))
        .merge(modules::base::router())
        .merge(modules::apps::router())
}

/// The OpenAPI document of the routes these settings expose. It needs no database, Redis or
/// socket: `api --openapi <file>` writes it for `__ctrl__ api types`.
pub fn openapi_document(settings: &Settings) -> serde_json::Value {
    let (_, doc) = crate::core::openapi::finish(api_routes(settings), settings);
    (*doc).clone()
}

/// Build the full application router from a prepared [`AppState`].
pub fn build_router(state: AppState) -> Router {
    let settings = state.config.clone();
    let (api, doc) = crate::core::openapi::finish(api_routes(&settings), &settings);

    let prefix = settings.api_v1_str.clone();
    let app: Router<AppState> = Router::new()
        // Everything under the prefix answers in the envelope (core::response).
        .nest(
            &prefix,
            api.layer(axum::middleware::from_fn(response::envelope)),
        )
        .merge(crate::core::openapi::router::<AppState>(&settings, doc))
        .fallback(not_found);

    // One INFO line per request: id, method, path, status, latency.
    // Quiet it with `RUST_LOG=info,tower_http=warn`.
    let access_log = TraceLayer::new_for_http()
        .make_span_with(request_span)
        .on_response(
            DefaultOnResponse::new()
                .level(Level::INFO)
                .latency_unit(LatencyUnit::Millis),
        );

    // The last layer added runs first: the request id exists before anything can log or answer.
    app.layer(CatchPanicLayer::custom(on_panic))
        .layer(cors_layer(&settings))
        .layer(access_log)
        .layer(axum::middleware::from_fn(request_id::assign))
        .with_state(state)
}

/// The query string is left out of the log, because it can carry a token.
fn request_span(request: &Request) -> Span {
    let id = request_id::current()
        .map(|id| id.to_string())
        .unwrap_or_default();
    tracing::info_span!(
        "request",
        request_id = %id,
        method = %request.method(),
        path = %request.uri().path(),
    )
}
