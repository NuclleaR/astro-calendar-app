//! Access tokens from stored refresh tokens (research R6; supports T019/T037).

use std::sync::{Arc, Mutex};

use astro_core::model::{Account, AccountStatus, Provider as ProviderKind};
use astro_daemon::http::Http;
use astro_daemon::oauth::ProviderAuth;
use astro_daemon::provider::ProviderError;
use astro_daemon::secrets::{MemorySecretStore, SecretStore};
use astro_daemon::sync::TokenSource;
use astro_daemon::tokens::OAuthTokens;
use jiff::{Timestamp, ToSpan};

fn account(id: i64) -> Account {
    Account {
        id,
        provider: ProviderKind::Microsoft,
        kind: None,
        remote_user_id: "u".to_owned(),
        email: "u@example.com".to_owned(),
        display_name: String::new(),
        status: AccountStatus::Active,
        status_detail: None,
        created_at: Timestamp::UNIX_EPOCH,
    }
}

struct Setup {
    tokens: OAuthTokens,
    secrets: Arc<MemorySecretStore>,
    now: Arc<Mutex<Timestamp>>,
}

fn setup(token_url: String) -> Setup {
    let secrets = Arc::new(MemorySecretStore::default());
    let now = Arc::new(Mutex::new(Timestamp::from_second(1_800_000_000).unwrap()));
    let clock = Arc::clone(&now);
    let tokens = OAuthTokens::new(
        Http::new(),
        secrets.clone(),
        Arc::new(move |_kind| {
            Some(ProviderAuth {
                authorize_url: "https://unused".to_owned(),
                token_url: token_url.clone(),
                client_id: "cid".to_owned(),
                client_secret: None,
                scopes: vec![],
                extra_authorize_params: vec![],
            })
        }),
        Arc::new(move || *clock.lock().unwrap()),
    );
    Setup {
        tokens,
        secrets,
        now,
    }
}

#[test]
fn refreshes_caches_and_stores_the_rotated_refresh_token() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("POST", "/token")
        .match_body(mockito::Matcher::UrlEncoded(
            "refresh_token".into(),
            "rt-1".into(),
        ))
        .with_status(200)
        .with_body(r#"{"access_token":"at-1","refresh_token":"rt-2","expires_in":3600}"#)
        .expect(1)
        .create();
    let s = setup(format!("{}/token", server.url()));
    s.secrets.save(5, "rt-1").unwrap();

    assert_eq!(s.tokens.access_token(&account(5)).unwrap(), "at-1");
    assert_eq!(s.secrets.load(5).unwrap().as_deref(), Some("rt-2"));
    // Cached while valid: no second request.
    *s.now.lock().unwrap() += 30.minutes();
    assert_eq!(s.tokens.access_token(&account(5)).unwrap(), "at-1");
    mock.assert();
}

#[test]
fn an_expired_access_token_is_refreshed_again() {
    let mut server = mockito::Server::new();
    let first = server
        .mock("POST", "/token")
        .match_body(mockito::Matcher::UrlEncoded(
            "refresh_token".into(),
            "rt-1".into(),
        ))
        .with_status(200)
        .with_body(r#"{"access_token":"at-1","expires_in":3600}"#)
        .create();
    let s = setup(format!("{}/token", server.url()));
    s.secrets.save(5, "rt-1").unwrap();
    s.tokens.access_token(&account(5)).unwrap();
    *s.now.lock().unwrap() += 2.hours();
    let second = server
        .mock("POST", "/token")
        .with_status(200)
        .with_body(r#"{"access_token":"at-2","expires_in":3600}"#)
        .create();
    assert_eq!(s.tokens.access_token(&account(5)).unwrap(), "at-2");
    first.assert();
    second.assert();
}

#[test]
fn missing_or_rejected_refresh_token_means_auth_expired() {
    let mut server = mockito::Server::new();
    let _mock = server
        .mock("POST", "/token")
        .with_status(400)
        .with_body(r#"{"error":"invalid_grant"}"#)
        .create();
    let s = setup(format!("{}/token", server.url()));
    assert_eq!(
        s.tokens.access_token(&account(5)),
        Err(ProviderError::AuthExpired)
    );
    s.secrets.save(5, "bad").unwrap();
    assert_eq!(
        s.tokens.access_token(&account(5)),
        Err(ProviderError::AuthExpired)
    );
}

#[test]
fn an_unavailable_secret_store_is_retryable() {
    let tokens = OAuthTokens::new(
        Http::new(),
        Arc::new(MemorySecretStore::unavailable()),
        Arc::new(|_| None),
        Arc::new(Timestamp::now),
    );
    assert_eq!(
        tokens.access_token(&account(1)),
        Err(ProviderError::Retryable { retry_after: None })
    );
}
