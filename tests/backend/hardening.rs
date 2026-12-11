//! The hardening mechanisms: client address, sign-in throttling, security stamp, readiness,
//! error shapes, validation, cache tolerance, the request id on jobs and the specification.

mod common;

use std::net::IpAddr;

use axum::http::{HeaderMap, HeaderValue, StatusCode};
use chrono::Utc;
use common::{TestApp, PASSWORD};
use rust_native::core::cache::{get_json, Cache, InMemoryCache, RedisCache, RedisPool};
use rust_native::core::client_ip::{client_ip, resolve};
use rust_native::core::config::Settings;
use rust_native::core::error::ApiError;
use rust_native::core::health::ReadyCheck;
use rust_native::core::ratelimit::{InMemoryRateLimiter, RateLimiter, HIT_SCRIPT};
use rust_native::core::security;
use rust_native::core::validation::{check_email, is_email, person_name};
use serde_json::json;

fn forwarded(value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("x-forwarded-for", HeaderValue::from_str(value).unwrap());
    headers
}

fn ip(text: &str) -> Option<IpAddr> {
    Some(text.parse().unwrap())
}

// ---- 1. client address -------------------------------------------------------------------

#[test]
fn zero_hops_ignores_the_header() {
    let headers = forwarded("6.6.6.6");
    assert_eq!(resolve(&headers, ip("10.0.0.9"), 0), ip("10.0.0.9"));
    assert_eq!(client_ip(&headers, None, 0), "unknown");
}

#[test]
fn hops_count_from_the_right_so_a_spoofed_left_entry_is_ignored() {
    // The caller typed 6.6.6.6; Traefik appended the address it actually saw.
    let headers = forwarded("6.6.6.6, 203.0.113.7");
    assert_eq!(resolve(&headers, ip("10.0.0.9"), 1), ip("203.0.113.7"));
    // Two proxies of ours (CDN, then Traefik): the client is the second from the right.
    let headers = forwarded("6.6.6.6, 203.0.113.7, 198.51.100.2");
    assert_eq!(resolve(&headers, ip("10.0.0.9"), 2), ip("203.0.113.7"));
}

#[test]
fn a_short_or_garbled_chain_falls_back_to_the_peer() {
    assert_eq!(
        resolve(&forwarded("203.0.113.7"), ip("10.0.0.9"), 2),
        ip("10.0.0.9")
    );
    assert_eq!(
        resolve(&forwarded("not-an-ip"), ip("10.0.0.9"), 1),
        ip("10.0.0.9")
    );
    assert_eq!(
        resolve(&HeaderMap::new(), ip("10.0.0.9"), 1),
        ip("10.0.0.9")
    );
}

// ---- 2. rate limiter + sign-in throttle ---------------------------------------------------

#[test]
fn the_hit_script_is_one_atomic_script_that_repairs_a_counter_without_expiry() {
    assert!(HIT_SCRIPT.contains("INCR") && HIT_SCRIPT.contains("EXPIRE"));
    assert!(
        HIT_SCRIPT.contains("ttl < 0"),
        "must repair a key with no TTL"
    );
}

#[tokio::test]
async fn the_in_memory_limiter_counts_and_can_fail_open() {
    let limiter = InMemoryRateLimiter::new();
    assert_eq!(limiter.peek("k").await.unwrap().count, 0);
    assert_eq!(limiter.hit("k", 60).await.unwrap().count, 1);
    assert_eq!(limiter.hit("k", 60).await.unwrap().count, 2);
    assert_eq!(limiter.peek("k").await.unwrap().count, 2);
    limiter.set_unavailable(true);
    assert!(limiter.peek("k").await.is_none());
    assert!(limiter.hit("k", 60).await.is_none());
}

#[tokio::test]
async fn wrong_passwords_per_email_end_in_429_with_a_code_and_retry_after() {
    let app = TestApp::new();
    app.add_regular("alice@example.com").await;
    let max = app.settings.login_max_failures_per_identity;
    for _ in 0..max {
        let reply = app.login("alice@example.com", "wrong-password").await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
    // Even the right password is refused while the window is full.
    let reply = app.login("alice@example.com", PASSWORD).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.code(), "AUTH_TOO_MANY_ATTEMPTS");
    assert!(reply.headers.get("retry-after").is_some());
    // The same e-mail written differently is the same identity.
    let reply = app.login(" Alice@Example.com ", PASSWORD).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    // Somebody else is not affected.
    app.add_regular("bob@example.com").await;
    assert_eq!(
        app.login("bob@example.com", PASSWORD).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn correct_logins_do_not_use_up_the_budget() {
    let app = TestApp::new();
    app.add_regular("alice@example.com").await;
    for _ in 0..(app.settings.login_max_failures_per_identity + 3) {
        assert_eq!(
            app.login("alice@example.com", PASSWORD).await.status,
            StatusCode::OK
        );
    }
}

#[tokio::test]
async fn one_address_trying_many_accounts_is_limited_by_the_trusted_forwarded_entry() {
    let mut settings = Settings::for_tests();
    settings.trusted_proxy_hops = 1;
    settings.login_max_failures_per_ip = 2;
    let app = TestApp::with_settings(settings);
    let from_a = [("x-forwarded-for", "9.9.9.9, 203.0.113.7")];
    for name in ["a", "b"] {
        let email = format!("{name}@example.com");
        let reply = app.login_with_headers(&email, "wrong", &from_a).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
    // Same trusted address, a new account, and a different spoofed left entry: still blocked.
    let reply = app
        .login_with_headers(
            "c@example.com",
            "wrong",
            &[("x-forwarded-for", "1.2.3.4, 203.0.113.7")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    // Another trusted address is fine.
    let reply = app
        .login_with_headers(
            "c@example.com",
            "wrong",
            &[("x-forwarded-for", "9.9.9.9, 203.0.113.8")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_unreachable_limiter_lets_everyone_through() {
    let app = TestApp::new();
    app.add_regular("alice@example.com").await;
    app.limiter.set_unavailable(true);
    for _ in 0..(app.settings.login_max_failures_per_identity + 3) {
        let reply = app.login("alice@example.com", "wrong").await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(
        app.login("alice@example.com", PASSWORD).await.status,
        StatusCode::OK
    );
}

// ---- 3. security stamp --------------------------------------------------------------------

#[tokio::test]
async fn changing_the_password_kills_the_tokens_issued_before() {
    let app = TestApp::new();
    let admin = app.add_admin().await;
    let admin_token = app.token_for(&admin);
    let alice = app.add_regular("alice@example.com").await;
    let old = app.token_for(&alice);
    assert_eq!(
        app.get("/api/v1/base/login/me", Some(&old)).await.status,
        StatusCode::OK
    );

    let url = format!("/api/v1/base/users/{}/admin", alice.id);
    let reply = app
        .patch(
            &url,
            Some(&admin_token),
            json!({"password": "a-new-password"}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);

    let reply = app.get("/api/v1/base/login/me", Some(&old)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.detail(), "Could not validate credentials");
    // Signing in again gives a token that works.
    let fresh = app.login("alice@example.com", "a-new-password").await;
    let token = fresh.body["access_token"].as_str().unwrap().to_string();
    assert_eq!(
        app.get("/api/v1/base/login/me", Some(&token)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn deactivating_rotates_the_stamp_and_other_edits_do_not() {
    let app = TestApp::new();
    let admin = app.add_admin().await;
    let admin_token = app.token_for(&admin);
    let alice = app.add_regular("alice@example.com").await;
    let token = app.token_for(&alice);
    let url = format!("/api/v1/base/users/{}/admin", alice.id);

    app.patch(&url, Some(&admin_token), json!({"full_name": "Alice"}))
        .await;
    assert_eq!(
        app.get("/api/v1/base/login/me", Some(&token)).await.status,
        StatusCode::OK
    );

    app.patch(&url, Some(&admin_token), json!({"is_active": false}))
        .await;
    app.patch(&url, Some(&admin_token), json!({"is_active": true}))
        .await;
    // Active again, but the token from before the deactivation stays dead.
    assert_eq!(
        app.get("/api/v1/base/login/me", Some(&token)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_token_signed_with_the_raw_secret_or_for_another_audience_is_rejected() {
    use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
    let app = TestApp::new();
    let alice = app.add_regular("alice@example.com").await;
    let exp = Utc::now().timestamp() + 600;

    // What an older build signed: the raw secret, no audience.
    let claims = json!({"sub": alice.id.to_string(), "exp": exp, "stamp": alice.security_stamp});
    let raw = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(app.settings.secret_key.as_bytes()),
    )
    .unwrap();
    assert_eq!(
        app.get("/api/v1/base/login/me", Some(&raw)).await.status,
        StatusCode::UNAUTHORIZED
    );

    // A token with no stamp at all.
    let claims = json!({"sub": alice.id.to_string(), "exp": exp, "aud": security::AUDIENCE});
    let unstamped = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(app.settings.secret_key.as_bytes()),
    )
    .unwrap();
    assert!(security::decode_access_token(&unstamped, &app.settings.secret_key).is_err());
}

// ---- 4. passwords -------------------------------------------------------------------------

#[test]
fn an_empty_or_broken_hash_never_verifies_and_never_panics() {
    assert!(!security::verify_password("anything", ""));
    assert!(!security::verify_password("", ""));
    assert!(!security::verify_password("anything", "$2b$12$short"));
}

#[test]
fn the_dummy_hash_is_a_real_hash_nobody_can_match() {
    let hash = security::dummy_hash(4);
    assert!(hash.starts_with("$2b$"));
    assert!(!security::verify_password("password123", hash));
}

#[tokio::test]
async fn an_unknown_email_answers_exactly_like_a_wrong_password() {
    let app = TestApp::new();
    app.add_regular("alice@example.com").await;
    let unknown = app.login("nobody@example.com", "whatever-pass").await;
    let wrong = app.login("alice@example.com", "whatever-pass").await;
    assert_eq!(unknown.status, wrong.status);
    assert_eq!(unknown.code(), wrong.code());
    assert_eq!(unknown.detail(), wrong.detail());
}

#[test]
fn the_bcrypt_cost_cannot_be_lowered_through_the_environment() {
    use std::collections::HashMap;
    for cost in ["4", "9", "17", "abc"] {
        let mut map = HashMap::new();
        map.insert("BCRYPT_COST".to_string(), cost.to_string());
        assert!(
            Settings::from_map(&map).is_err(),
            "BCRYPT_COST={cost} must be refused"
        );
    }
    let mut map = HashMap::new();
    map.insert("BCRYPT_COST".to_string(), "10".to_string());
    assert_eq!(Settings::from_map(&map).unwrap().bcrypt_cost, 10);
    // The tests' own settings are cheap, because this very build has the test-support feature.
    assert_eq!(Settings::for_tests().bcrypt_cost, 4);
}

#[test]
fn the_new_settings_are_read_from_the_map() {
    use std::collections::HashMap;
    let mut map = HashMap::new();
    map.insert("TRUSTED_PROXY_HOPS".to_string(), "2".to_string());
    map.insert(
        "LOGIN_MAX_FAILURES_PER_IDENTITY".to_string(),
        "7".to_string(),
    );
    map.insert(
        "DB_RESET_ON_MIGRATION_CHANGE".to_string(),
        "app".to_string(),
    );
    let settings = Settings::from_map(&map).unwrap();
    assert_eq!(settings.trusted_proxy_hops, 2);
    assert_eq!(settings.login_max_failures_per_identity, 7);
    assert_eq!(
        settings.db_reset_on_migration_change.as_deref(),
        Some("app")
    );
    let defaults = Settings::from_map(&HashMap::new()).unwrap();
    assert_eq!(defaults.trusted_proxy_hops, 0);
    assert_eq!(defaults.db_reset_on_migration_change, None);
}

// ---- 5. cache ------------------------------------------------------------------------------

#[tokio::test]
async fn a_cached_value_that_does_not_parse_is_a_miss_and_is_dropped() {
    let cache = InMemoryCache::new();
    cache.put_raw("k", "{not json");
    let got: Option<Vec<String>> = get_json(&cache, "k").await;
    assert!(got.is_none());
    assert!(cache.get("k").await.is_none(), "the bad entry is deleted");
    cache.set("k", "[\"a\"]", 60).await;
    let got: Option<Vec<String>> = get_json(&cache, "k").await;
    assert_eq!(got, Some(vec!["a".to_string()]));
}

#[tokio::test]
async fn a_corrupt_cache_entry_does_not_break_a_route() {
    let app = TestApp::new();
    let user = app.add_regular("alice@example.com").await;
    let token = app.token_for(&user);
    app.cache
        .put_raw(&format!("sample:notes:v1:list:{}", user.id), "garbage");
    let reply = app.get("/api/v1/sample/notes", Some(&token)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, json!([]));
}

#[tokio::test]
async fn a_dead_redis_makes_every_cache_call_a_quiet_no_op() {
    let pool = std::sync::Arc::new(RedisPool::new("redis://127.0.0.1:1/0").unwrap());
    let cache = RedisCache::new(pool);
    for _ in 0..3 {
        assert!(cache.get("k").await.is_none());
        cache.set("k", "v", 10).await;
        cache.delete("k").await;
    }
}

// ---- 6. readiness --------------------------------------------------------------------------

#[tokio::test]
async fn readiness_is_separate_from_the_always_true_health_check() {
    let app = TestApp::new();
    let reply = app.get("/api/v1/utils/ready", None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["ready"], true);
    assert_eq!(reply.body["checks"].as_array().unwrap().len(), 3);

    app.health.set(vec![
        ReadyCheck::up("postgres"),
        ReadyCheck::up("redis"),
        ReadyCheck::down("worker", "no heartbeat"),
    ]);
    let reply = app.get("/api/v1/utils/ready", None).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(reply.code(), "SYSTEM_NOT_READY");
    assert!(reply.detail().contains("worker"));
    assert_eq!(reply.json["meta"]["details"]["checks"][2]["ok"], false);

    // Liveness does not care.
    let reply = app.get("/api/v1/utils/health-check", None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, json!(true));
}

// ---- 7. error constructors -----------------------------------------------------------------

#[test]
fn every_constructor_takes_the_same_optional_parts() {
    let made: Vec<(ApiError, StatusCode, &str)> = vec![
        (
            ApiError::bad_request("m"),
            StatusCode::BAD_REQUEST,
            "BAD_REQUEST",
        ),
        (ApiError::forbidden("m"), StatusCode::FORBIDDEN, "FORBIDDEN"),
        (ApiError::not_found("m"), StatusCode::NOT_FOUND, "NOT_FOUND"),
        (ApiError::conflict("m"), StatusCode::CONFLICT, "CONFLICT"),
        (
            ApiError::invalid("m"),
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_FAILED",
        ),
        (
            ApiError::too_many_requests("m"),
            StatusCode::TOO_MANY_REQUESTS,
            "TOO_MANY_REQUESTS",
        ),
    ];
    for (error, status, default_code) in made {
        assert_eq!(error.status, status);
        assert_eq!(error.resolved_code(), default_code);
        let full = error
            .with_code("MODULE_THING")
            .with_field("email")
            .with_details(json!({"k": 1}));
        assert_eq!(full.resolved_code(), "MODULE_THING");
        assert_eq!(full.field.as_deref(), Some("email"));
        assert_eq!(full.details, Some(json!({"k": 1})));
    }
}

#[tokio::test]
async fn a_429_answers_in_the_envelope_with_retry_after() {
    use axum::response::IntoResponse;
    let response = ApiError::too_many_requests("slow down")
        .with_code("X_LIMIT")
        .with_retry_after(42)
        .into_response();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers().get("retry-after").unwrap(), "42");
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["code"], "X_LIMIT");
    assert_eq!(json["meta"]["status"], 429);
    assert_eq!(json["meta"]["message"], "slow down");
}

// ---- 9. validation -------------------------------------------------------------------------

#[test]
fn email_and_name_checks_live_in_one_place() {
    for good in ["a@b.co", "first.last@sub.example.com", "x+tag@example.org"] {
        assert!(is_email(good), "{good}");
        assert!(check_email("email", good).is_ok());
    }
    for bad in [
        "", "plain", "a@b", "a@@b.co", "@b.co", "a@.co", "a@b.", "a b@c.de", "a@b c.de",
    ] {
        assert!(!is_email(bad), "{bad:?}");
        let err = check_email("email", bad).unwrap_err();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.field.as_deref(), Some("email"));
    }
    assert_eq!(
        person_name("full_name", "  Ada Lovelace ")
            .unwrap()
            .as_deref(),
        Some("Ada Lovelace")
    );
    assert_eq!(person_name("full_name", "   ").unwrap(), None);
    assert!(person_name("full_name", &"x".repeat(256)).is_err());
    assert!(person_name("full_name", "bad\u{7}name").is_err());
}

// ---- 11. request id on jobs ----------------------------------------------------------------

#[tokio::test]
async fn the_request_id_travels_in_the_job_message() {
    let app = TestApp::new();
    let reply = app
        .post("/api/v1/private/jobs/ping?message=hi", None, json!({}))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let header = reply
        .headers
        .get("x-correlation-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let jobs = app.jobs.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].request_id.as_deref(), Some(header.as_str()));
    assert!(serde_json::to_string(&jobs[0]).unwrap().contains(&header));
}

// ---- 8. specification ----------------------------------------------------------------------

#[test]
fn the_specification_lists_every_code_and_the_declared_errors_of_a_route() {
    let mut settings = Settings::for_tests();
    settings.environment = "production".to_string();
    let doc = rust_native::openapi_document(&settings);

    let codes: Vec<&str> = doc["x-response-codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    for expected in [
        "SUCCESS",
        "NOT_FOUND",
        "TOO_MANY_REQUESTS",
        "AUTH_TOO_MANY_ATTEMPTS",
        "SYSTEM_NOT_READY",
    ] {
        assert!(
            codes.contains(&expected),
            "{expected} missing from x-response-codes"
        );
    }

    let login = &doc["paths"]["/base/login/access-token"]["post"];
    assert_eq!(login["x-raw-response"], true);
    let declared = login["x-error-codes"].as_array().unwrap();
    assert!(declared
        .iter()
        .any(|e| e["code"] == "AUTH_TOO_MANY_ATTEMPTS" && e["status"] == 429));

    // A route can only declare a code the catalogue knows.
    for item in doc["paths"].as_object().unwrap().values() {
        for operation in item.as_object().unwrap().values() {
            for error in operation["x-error-codes"].as_array().into_iter().flatten() {
                let code = error["code"].as_str().unwrap();
                assert!(
                    codes.contains(&code),
                    "{code} is declared on a route but not catalogued"
                );
            }
        }
    }

    // Production has no private routes; readiness is documented.
    assert!(doc["paths"].get("/private/ping").is_none());
    assert!(doc["paths"].get("/utils/ready").is_some());
}
