//! The wire shape promised by `docs/frontend/api-contract.md`.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{TestApp, PASSWORD};
use serde_json::{json, Value};

fn request_id_header(reply: &common::Reply) -> String {
    reply
        .headers
        .get("x-correlation-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn a_success_is_wrapped() {
    let app = TestApp::new();
    let reply = app.get("/api/v1/utils/health-check", None).await;
    assert_eq!(reply.json["code"], "SUCCESS");
    assert_eq!(reply.json["data"], true);
    assert_eq!(reply.json["meta"]["status"], 200);
    assert!(reply.json["meta"]["timestamp"]
        .as_str()
        .unwrap()
        .ends_with('Z'));
    assert_eq!(reply.json["meta"]["request_id"], request_id_header(&reply));
    assert!(reply.json["meta"].get("message").is_none());
}

#[tokio::test]
async fn a_created_answer_keeps_its_status() {
    let app = TestApp::new();
    let user = app.add_regular("alice@example.com").await;
    let reply = app
        .post(
            "/api/v1/sample/notes",
            Some(&app.token_for(&user)),
            json!({ "title": "t" }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert_eq!(reply.json["code"], "SUCCESS");
    assert_eq!(reply.json["meta"]["status"], 201);
    assert_eq!(reply.json["data"]["title"], "t");
}

#[tokio::test]
async fn a_failure_has_the_same_shape_and_null_data() {
    let app = TestApp::new();
    let reply = app.get("/api/v1/nope", None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "NOT_FOUND");
    assert!(reply.json.as_object().unwrap().contains_key("data"));
    assert!(reply.json["data"].is_null());
    assert_eq!(reply.json["meta"]["status"], 404);
    assert_eq!(reply.json["meta"]["message"], "Not Found");
    assert_eq!(reply.json["meta"]["request_id"], request_id_header(&reply));
}

/// The router answers a wrong method itself; it still has to look like ours.
#[tokio::test]
async fn a_framework_failure_is_enveloped_too() {
    let app = TestApp::new();
    let reply = app
        .send("DELETE", "/api/v1/utils/health-check", None, None)
        .await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(reply.code(), "METHOD_NOT_ALLOWED");
    assert!(reply.headers.get("allow").is_some());
}

#[tokio::test]
async fn a_validation_failure_names_the_field() {
    let app = TestApp::new();
    let user = app.add_regular("alice@example.com").await;
    let reply = app
        .post(
            "/api/v1/sample/notes",
            Some(&app.token_for(&user)),
            json!({ "title": "   " }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "VALIDATION_FAILED");
    assert_eq!(reply.json["meta"]["field"], "title");
}

#[tokio::test]
async fn failures_a_client_branches_on_have_their_own_codes() {
    let app = TestApp::new();
    let admin = app.add_admin().await;
    app.add_user("sleepy@example.com", PASSWORD, false, false)
        .await;

    assert_eq!(
        app.login("admin@example.com", "wrong-password")
            .await
            .code(),
        "AUTH_BAD_CREDENTIALS"
    );
    assert_eq!(
        app.login("sleepy@example.com", PASSWORD).await.code(),
        "AUTH_INACTIVE_USER"
    );

    let duplicate = app
        .post(
            "/api/v1/base/users/admin",
            Some(&app.token_for(&admin)),
            json!({ "email": "sleepy@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(duplicate.code(), "USER_EMAIL_TAKEN", "{}", duplicate.text);
}

/// OAuth2 fixes this body, so it is the one JSON success outside the envelope.
#[tokio::test]
async fn the_token_response_is_bare() {
    let app = TestApp::new();
    app.add_regular("alice@example.com").await;
    let reply = app.login("alice@example.com", PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.json["access_token"].is_string());
    assert!(reply.json.get("code").is_none());
}

#[tokio::test]
async fn the_server_picks_the_request_id() {
    let app = TestApp::new();
    let request = Request::builder()
        .uri("/api/v1/utils/health-check")
        .header("x-correlation-id", "chosen-by-the-caller")
        .body(Body::empty())
        .unwrap();
    let first = app.dispatch(request).await;
    let second = app.get("/api/v1/utils/health-check", None).await;
    assert_ne!(request_id_header(&first), "chosen-by-the-caller");
    assert_ne!(request_id_header(&first), request_id_header(&second));
}

#[tokio::test]
async fn the_spec_describes_what_is_on_the_wire() {
    let app = TestApp::new();
    let spec = app.get("/api/v1/openapi.json", None).await.json;
    let schema = |path: &str| {
        spec["paths"][path]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
            .clone()
    };

    let wrapped = schema("/base/login/me");
    assert_eq!(
        wrapped["properties"]["code"]["enum"],
        json!(["SUCCESS"]),
        "{wrapped}"
    );
    assert!(wrapped["properties"]["data"].is_object());
    let meta = wrapped["properties"]["meta"]["$ref"].as_str().unwrap();
    assert!(
        spec.pointer(meta.trim_start_matches('#')).is_some(),
        "{meta} does not resolve"
    );

    let token = &spec["paths"]["/base/login/access-token"]["post"]["responses"]["200"]["content"]
        ["application/json"]["schema"];
    assert!(token["properties"].get("meta").is_none(), "{token}");
    assert_ne!(token, &Value::Null);
}

#[tokio::test]
async fn the_docs_are_not_published_in_production() {
    let app = TestApp::with_environment("production");
    for path in ["/docs", "/sdoc", "/api/v1/openapi.json"] {
        assert_eq!(
            app.get(path, None).await.status,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
}
