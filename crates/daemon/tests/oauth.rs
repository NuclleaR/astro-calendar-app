//! T022: own OAuth code — PKCE, encoding, loopback redirect, token exchange (research R6).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use astro_daemon::http::Http;
use astro_daemon::oauth::{
    LoopbackListener, OAuthError, ProviderAuth, authorize_url, base64url, challenge_for,
    exchange_code, new_state, new_verifier, percent_encode, refresh,
};
use mockito::Matcher;

fn auth(token_url: &str) -> ProviderAuth {
    ProviderAuth {
        authorize_url: "https://login.example.com/authorize".to_owned(),
        token_url: token_url.to_owned(),
        client_id: "client-1".to_owned(),
        client_secret: None,
        scopes: vec!["openid".to_owned(), "Calendars.ReadWrite".to_owned()],
        extra_authorize_params: vec![("access_type".to_owned(), "offline".to_owned())],
    }
}

#[test]
fn pkce_challenge_matches_rfc7636_appendix_b() {
    assert_eq!(
        challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn base64url_has_no_padding_and_url_safe_alphabet() {
    assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    assert_eq!(base64url(b"any carnal pleas"), "YW55IGNhcm5hbCBwbGVhcw");
    assert_eq!(base64url(b""), "");
}

#[test]
fn percent_encoding_keeps_only_unreserved_characters() {
    assert_eq!(
        percent_encode("a b&c=d/é~._-"),
        "a%20b%26c%3Dd%2F%C3%A9~._-"
    );
}

#[test]
fn verifier_and_state_are_random_and_url_safe() {
    let a = new_verifier().unwrap();
    let b = new_verifier().unwrap();
    assert_ne!(a, b);
    assert!(a.len() >= 43 && a.len() <= 128);
    assert!(
        a.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    );
    assert_ne!(new_state().unwrap(), new_state().unwrap());
}

#[test]
fn authorize_url_carries_the_required_parameters() {
    let url = authorize_url(&auth("https://t"), "http://127.0.0.1:5555", "st", "ch");
    assert!(url.starts_with("https://login.example.com/authorize?"));
    for part in [
        "client_id=client-1",
        "response_type=code",
        "redirect_uri=http%3A%2F%2F127.0.0.1%3A5555",
        "code_challenge=ch",
        "code_challenge_method=S256",
        "state=st",
        "scope=openid%20Calendars.ReadWrite",
        "access_type=offline",
    ] {
        assert!(url.contains(part), "{url} lacks {part}");
    }
}

fn browser_request(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

#[test]
fn loopback_listener_binds_only_loopback() {
    let listener = LoopbackListener::bind().unwrap();
    assert!(listener.redirect_uri().starts_with("http://127.0.0.1:"));
    assert!(listener.local_addr().ip().is_loopback());
}

#[test]
fn loopback_listener_returns_the_code_and_ignores_other_paths() {
    let listener = LoopbackListener::bind().unwrap();
    let port = listener.local_addr().port();
    let browser = std::thread::spawn(move || {
        let favicon = browser_request(port, "/favicon.ico");
        let done = browser_request(port, "/?code=abc%2F1&state=xyz");
        (favicon, done)
    });
    let code = listener
        .wait_for_code("xyz", Duration::from_secs(10))
        .unwrap();
    assert_eq!(code, "abc/1");
    let (favicon, done) = browser.join().unwrap();
    assert!(favicon.starts_with("HTTP/1.1 404"));
    assert!(done.starts_with("HTTP/1.1 200"));
    assert!(
        done.contains(astro_core::APP_NAME),
        "the page names the app"
    );
}

#[test]
fn loopback_listener_rejects_a_wrong_state() {
    let listener = LoopbackListener::bind().unwrap();
    let port = listener.local_addr().port();
    let browser = std::thread::spawn(move || browser_request(port, "/?code=abc&state=evil"));
    let result = listener.wait_for_code("xyz", Duration::from_secs(10));
    assert_eq!(result, Err(OAuthError::StateMismatch));
    browser.join().unwrap();
}

#[test]
fn loopback_listener_reports_a_provider_error() {
    let listener = LoopbackListener::bind().unwrap();
    let port = listener.local_addr().port();
    let browser = std::thread::spawn(move || {
        browser_request(
            port,
            "/?error=consent_required&error_description=AADSTS65001%3A+admin&state=xyz",
        )
    });
    let result = listener.wait_for_code("xyz", Duration::from_secs(10));
    assert_eq!(
        result,
        Err(OAuthError::Denied {
            error: "consent_required".to_owned(),
            description: "AADSTS65001: admin".to_owned(),
        })
    );
    browser.join().unwrap();
}

#[test]
fn loopback_listener_times_out() {
    let listener = LoopbackListener::bind().unwrap();
    let result = listener.wait_for_code("xyz", Duration::from_millis(200));
    assert_eq!(result, Err(OAuthError::TimedOut));
}

#[test]
fn code_exchange_posts_the_pkce_form() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("POST", "/token")
        .match_header("content-type", "application/x-www-form-urlencoded")
        .match_body(Matcher::AllOf(vec![
            Matcher::UrlEncoded("grant_type".into(), "authorization_code".into()),
            Matcher::UrlEncoded("code".into(), "the-code".into()),
            Matcher::UrlEncoded("code_verifier".into(), "ver".into()),
            Matcher::UrlEncoded("redirect_uri".into(), "http://127.0.0.1:5555".into()),
            Matcher::UrlEncoded("client_id".into(), "client-1".into()),
        ]))
        .with_status(200)
        .with_body(
            r#"{"access_token":"at","refresh_token":"rt","expires_in":3600,
                "scope":"openid Calendars.ReadWrite","id_token":"x.y.z"}"#,
        )
        .create();
    let tokens = exchange_code(
        &Http::new(),
        &auth(&format!("{}/token", server.url())),
        "the-code",
        "ver",
        "http://127.0.0.1:5555",
    )
    .unwrap();
    mock.assert();
    assert_eq!(tokens.access_token, "at");
    assert_eq!(tokens.refresh_token.as_deref(), Some("rt"));
    assert_eq!(tokens.expires_in, Some(3600));
    assert_eq!(tokens.scope.as_deref(), Some("openid Calendars.ReadWrite"));
    assert_eq!(tokens.id_token.as_deref(), Some("x.y.z"));
}

#[test]
fn client_secret_is_sent_when_configured() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("POST", "/token")
        .match_body(Matcher::UrlEncoded("client_secret".into(), "s3".into()))
        .with_status(200)
        .with_body(r#"{"access_token":"at"}"#)
        .create();
    let mut google = auth(&format!("{}/token", server.url()));
    google.client_secret = Some("s3".to_owned());
    exchange_code(&Http::new(), &google, "c", "v", "http://127.0.0.1:1").unwrap();
    mock.assert();
}

#[test]
fn refresh_returns_a_rotated_refresh_token() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("POST", "/token")
        .match_body(Matcher::AllOf(vec![
            Matcher::UrlEncoded("grant_type".into(), "refresh_token".into()),
            Matcher::UrlEncoded("refresh_token".into(), "old".into()),
            Matcher::UrlEncoded("client_id".into(), "client-1".into()),
        ]))
        .with_status(200)
        .with_body(r#"{"access_token":"at2","refresh_token":"new","expires_in":3600}"#)
        .create();
    let tokens = refresh(
        &Http::new(),
        &auth(&format!("{}/token", server.url())),
        "old",
    )
    .unwrap();
    mock.assert();
    assert_eq!(tokens.access_token, "at2");
    assert_eq!(tokens.refresh_token.as_deref(), Some("new"));
}

#[test]
fn invalid_grant_means_auth_expired() {
    let mut server = mockito::Server::new();
    let _mock = server
        .mock("POST", "/token")
        .with_status(400)
        .with_body(r#"{"error":"invalid_grant","error_description":"expired"}"#)
        .create();
    let result = refresh(
        &Http::new(),
        &auth(&format!("{}/token", server.url())),
        "old",
    );
    assert_eq!(result.unwrap_err(), OAuthError::AuthExpired);
}
