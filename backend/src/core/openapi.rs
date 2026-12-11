//! The OpenAPI document, generated from the routes (see `core::api`: never written by hand),
//! plus Swagger UI (`/docs`) and Scalar (`/sdoc`) over it. All three exist only when
//! `ENVIRONMENT=local` or `EXPOSE_API_DOCS=true`.

use std::sync::Arc;

use aide::axum::ApiRouter;
use aide::openapi::{Info, OAuth2Flow, OAuth2Flows, OpenApi, SecurityScheme, Server};
use axum::response::Html;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::core::api::BEARER;
use crate::core::config::Settings;
use crate::core::state::AppState;

/// Paths whose success body is not the envelope (`core::response::Raw`).
pub const BARE_PATHS: [&str; 1] = ["/base/login/access-token"];

/// Turns the documented API routes into a plain router, and the document they describe.
/// Paths in the document are relative to the API prefix (the `servers` entry).
pub fn finish(api: ApiRouter<AppState>, settings: &Settings) -> (Router<AppState>, Arc<Value>) {
    let mut doc = OpenApi {
        info: Info {
            title: settings.project_name.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: Some(
                "Generated from the routes (never written by hand). Every JSON answer is \
                 `{code, data, meta}`: branch on `code`, read `data` on success and \
                 `meta.message` on failure."
                    .into(),
            ),
            ..Info::default()
        },
        servers: vec![Server {
            url: settings.api_v1_str.clone(),
            ..Server::default()
        }],
        ..OpenApi::default()
    };
    let token_url = format!("{}/base/login/access-token", settings.api_v1_str);
    let router = api.finish_api_with(&mut doc, |api| {
        api.security_scheme(
            BEARER,
            SecurityScheme::OAuth2 {
                flows: OAuth2Flows {
                    password: Some(OAuth2Flow::Password {
                        refresh_url: None,
                        token_url,
                        scopes: Default::default(),
                    }),
                    ..OAuth2Flows::default()
                },
                description: None,
                extensions: Default::default(),
            },
        )
    });
    // axum's catch-all `{*path}` is an ordinary `{path}` parameter in OpenAPI.
    if let Some(paths) = doc.paths.as_mut() {
        paths.paths = std::mem::take(&mut paths.paths)
            .into_iter()
            .map(|(path, item)| (path.replace("{*", "{"), item))
            .collect();
    }
    let mut doc = serde_json::to_value(&doc).expect("the OpenAPI document is plain JSON");
    wrap_success_schemas(&mut doc);
    mark_raw_responses(&mut doc);
    publish_codes(&mut doc);
    (router, Arc::new(doc))
}

/// Operations that answer outside the envelope say so, for the generated endpoint index.
fn mark_raw_responses(doc: &mut Value) {
    let Some(paths) = doc.get_mut("paths").and_then(Value::as_object_mut) else {
        return;
    };
    for path in BARE_PATHS {
        let Some(item) = paths.get_mut(path).and_then(Value::as_object_mut) else {
            continue;
        };
        for operation in item.values_mut().filter_map(Value::as_object_mut) {
            operation.insert("x-raw-response".to_string(), Value::Bool(true));
        }
    }
}

/// The whole catalogue of `code` values: `x-shared-response-codes` come from the status alone,
/// `x-response-codes` is those plus every module's business code.
fn publish_codes(doc: &mut Value) {
    let shared = crate::core::response::status_codes();
    let mut all: Vec<&str> = shared.clone();
    all.extend(crate::modules::business_codes());
    all.sort_unstable();
    all.dedup();
    // The failure envelope's `code` is a closed set, so a generated client can switch on it.
    if let Some(code) = doc.pointer_mut("/components/schemas/ErrorEnvelope/properties/code") {
        if let Some(code) = code.as_object_mut() {
            code.insert("enum".to_string(), json!(all));
        }
    }
    if let Some(root) = doc.as_object_mut() {
        root.insert("x-response-codes".to_string(), json!(all));
        root.insert("x-shared-response-codes".to_string(), json!(shared));
    }
}

/// Handlers document their DTOs; the wire carries each inside the envelope. Saying so here, once,
/// keeps generated clients right without every handler declaring a wrapper type.
fn wrap_success_schemas(doc: &mut Value) {
    let Some(paths) = doc.get_mut("paths").and_then(Value::as_object_mut) else {
        return;
    };
    let operations = paths
        .iter_mut()
        .filter(|(path, _)| !BARE_PATHS.contains(&path.as_str()))
        .filter_map(|(_, item)| item.as_object_mut())
        .flat_map(|item| item.values_mut());
    for operation in operations {
        let Some(responses) = operation
            .get_mut("responses")
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        for (status, response) in responses.iter_mut() {
            if !status.starts_with('2') {
                continue;
            }
            let Some(schema) = response.pointer_mut("/content/application~1json/schema") else {
                continue;
            };
            let data = schema.take();
            *schema = json!({
                "type": "object",
                "required": ["code", "data", "meta"],
                "properties": {
                    "code": { "type": "string", "enum": ["SUCCESS"] },
                    "data": data,
                    "meta": { "$ref": "#/components/schemas/ResponseMeta" }
                }
            });
        }
    }
}

fn swagger_html(title: &str, spec_url: &str) -> String {
    format!(
        r##"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<title>{title} - Swagger UI</title>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui.css">
</head>
<body>
<div id="swagger-ui"></div>
<script src="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
<script>
window.ui = SwaggerUIBundle({{ url: "{spec_url}", dom_id: "#swagger-ui", persistAuthorization: true }});
</script>
</body>
</html>"##,
        title = title,
        spec_url = spec_url
    )
}

fn scalar_html(title: &str, spec_url: &str) -> String {
    let configuration = json!({
        "theme": "elysiajs",
        "layout": "modern",
        "persistAuth": true,
        "authentication": { "preferredSecurityScheme": BEARER }
    })
    .to_string();
    format!(
        r##"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<title>{title} - Scalar</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
</head>
<body>
<script id="api-reference" data-url="{spec_url}" data-configuration='{configuration}'></script>
<script src="https://cdn.jsdelivr.net/npm/@scalar/api-reference"></script>
</body>
</html>"##,
        title = title,
        spec_url = spec_url,
        configuration = configuration
    )
}

/// `/docs`, `/sdoc` and `<api prefix>/openapi.json`, or nothing when they are switched off.
pub fn router<S>(settings: &Settings, doc: Arc<Value>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    if !settings.api_docs_enabled() {
        return Router::new();
    }
    let spec_url = format!("{}/openapi.json", settings.api_v1_str);
    let swagger = swagger_html(&settings.project_name, &spec_url);
    let scalar = scalar_html(&settings.project_name, &spec_url);

    Router::new()
        .route(
            "/docs",
            get(move || {
                let page = swagger.clone();
                async move { Html(page) }
            }),
        )
        .route(
            "/sdoc",
            get(move || {
                let page = scalar.clone();
                async move { Html(page) }
            }),
        )
        .route(
            &spec_url,
            get(move || {
                let doc = doc.clone();
                async move { Json(doc) }
            }),
        )
}
