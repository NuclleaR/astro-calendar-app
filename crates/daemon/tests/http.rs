//! T020: HTTP helpers and error mapping (contracts/providers.md "Error mapping").

use std::time::Duration;

use astro_daemon::http::{Http, Method};
use astro_daemon::provider::ProviderError;
use serde_json::json;

#[test]
fn get_json_sends_bearer_token_and_parses_body_and_etag() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("GET", "/me")
        .match_header("authorization", "Bearer tok")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_header("etag", "\"v1\"")
        .with_body(r#"{"id":"u1"}"#)
        .create();
    let http = Http::new();
    let response = http
        .request(
            Method::Get,
            &format!("{}/me", server.url()),
            "tok",
            &[],
            None,
        )
        .unwrap();
    mock.assert();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, json!({"id": "u1"}));
    assert_eq!(response.etag.as_deref(), Some("\"v1\""));
}

#[test]
fn methods_with_bodies_and_extra_headers() {
    let mut server = mockito::Server::new();
    let post = server
        .mock("POST", "/e")
        .match_header("content-type", "application/json")
        .match_body(mockito::Matcher::Json(json!({"a": 1})))
        .with_status(201)
        .with_body(r#"{"id":"e1"}"#)
        .create();
    let patch = server
        .mock("PATCH", "/e/1")
        .match_header("if-match", "\"v1\"")
        .with_status(200)
        .with_body("{}")
        .create();
    let put = server
        .mock("PUT", "/e/1")
        .with_status(200)
        .with_body("{}")
        .create();
    let delete = server.mock("DELETE", "/e/1").with_status(204).create();
    let http = Http::new();
    let base = server.url();
    let body = json!({"a": 1});
    assert_eq!(
        http.request(Method::Post, &format!("{base}/e"), "t", &[], Some(&body))
            .unwrap()
            .status,
        201
    );
    http.request(
        Method::Patch,
        &format!("{base}/e/1"),
        "t",
        &[("If-Match", "\"v1\"")],
        Some(&json!({})),
    )
    .unwrap();
    http.request(
        Method::Put,
        &format!("{base}/e/1"),
        "t",
        &[],
        Some(&json!({})),
    )
    .unwrap();
    let deleted = http
        .request(Method::Delete, &format!("{base}/e/1"), "t", &[], None)
        .unwrap();
    assert_eq!(deleted.status, 204);
    assert_eq!(deleted.body, serde_json::Value::Null);
    post.assert();
    patch.assert();
    put.assert();
    delete.assert();
}

fn error_for(status: usize, headers: &[(&str, &str)], body: &str) -> ProviderError {
    let mut server = mockito::Server::new();
    let mut mock = server.mock("GET", "/x").with_status(status).with_body(body);
    for (name, value) in headers {
        mock = mock.with_header(*name, value);
    }
    let _mock = mock.create();
    Http::new()
        .request(Method::Get, &format!("{}/x", server.url()), "t", &[], None)
        .unwrap_err()
}

#[test]
fn status_codes_map_to_provider_errors() {
    assert_eq!(error_for(401, &[], "{}"), ProviderError::AuthExpired);
    assert!(matches!(
        error_for(403, &[], "{}"),
        ProviderError::Forbidden(_)
    ));
    assert_eq!(error_for(404, &[], "{}"), ProviderError::NotFound);
    assert_eq!(error_for(410, &[], "{}"), ProviderError::CursorExpired);
    assert_eq!(error_for(412, &[], "{}"), ProviderError::PreconditionFailed);
    assert_eq!(
        error_for(429, &[("Retry-After", "7")], "{}"),
        ProviderError::Retryable {
            retry_after: Some(Duration::from_secs(7))
        }
    );
    assert_eq!(
        error_for(429, &[], "{}"),
        ProviderError::Retryable { retry_after: None }
    );
    assert_eq!(
        error_for(503, &[], "{}"),
        ProviderError::Retryable { retry_after: None }
    );
}

#[test]
fn google_rate_limit_403_is_retryable() {
    let body = r#"{"error":{"errors":[{"reason":"rateLimitExceeded"}],"code":403}}"#;
    assert_eq!(
        error_for(403, &[], body),
        ProviderError::Retryable { retry_after: None }
    );
    let body = r#"{"error":{"errors":[{"reason":"userRateLimitExceeded"}],"code":403}}"#;
    assert_eq!(
        error_for(403, &[], body),
        ProviderError::Retryable { retry_after: None }
    );
}

#[test]
fn graph_sync_state_not_found_means_cursor_expired() {
    let body = r#"{"error":{"code":"SyncStateNotFound","message":"gone"}}"#;
    assert_eq!(error_for(400, &[], body), ProviderError::CursorExpired);
}

#[test]
fn network_failure_is_offline() {
    // Nothing listens on port 9 (discard) on 127.0.0.1 in test environments.
    let err = Http::new()
        .request(Method::Get, "http://127.0.0.1:9/x", "t", &[], None)
        .unwrap_err();
    assert!(matches!(err, ProviderError::Offline(_)), "got {err:?}");
}
