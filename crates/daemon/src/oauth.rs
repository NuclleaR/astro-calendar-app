//! Authorization code flow with PKCE (S256) and a loopback redirect (research R6).
//!
//! SHA-256 and randomness come from `ring`; nothing cryptographic is hand-written.

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::Value;

use crate::http::Http;

/// How a provider's OAuth endpoints are reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAuth {
    pub authorize_url: String,
    pub token_url: String,
    pub client_id: String,
    /// Google desktop clients have a non-secret secret; Microsoft public clients have none.
    pub client_secret: Option<String>,
    pub scopes: Vec<String>,
    /// Provider-specific authorize parameters (Google needs `access_type=offline`).
    pub extra_authorize_params: Vec<(String, String)>,
}

/// Tokens from the token endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TokenSet {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<u64>,
    pub scope: Option<String>,
    pub id_token: Option<String>,
}

/// OAuth failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthError {
    /// The redirect carried a different `state`.
    StateMismatch,
    /// No redirect arrived in time.
    TimedOut,
    /// The provider returned `error` on the redirect (for example consent required).
    Denied { error: String, description: String },
    /// The token endpoint rejected the refresh token (`invalid_grant`).
    AuthExpired,
    /// The token endpoint returned another error.
    Rejected { error: String, description: String },
    /// Network or local I/O failure.
    Io(String),
    /// The response could not be understood.
    BadResponse(String),
}

impl fmt::Display for OAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OAuthError::StateMismatch => f.write_str("sign-in answer did not match the request"),
            OAuthError::TimedOut => f.write_str("sign-in timed out"),
            OAuthError::Denied { error, description } => write!(f, "{error}: {description}"),
            OAuthError::AuthExpired => f.write_str("sign-in expired"),
            OAuthError::Rejected { error, description } => write!(f, "{error}: {description}"),
            OAuthError::Io(e) => write!(f, "network error: {e}"),
            OAuthError::BadResponse(e) => write!(f, "unexpected answer: {e}"),
        }
    }
}

impl std::error::Error for OAuthError {}

impl From<io::Error> for OAuthError {
    fn from(e: io::Error) -> Self {
        OAuthError::Io(e.to_string())
    }
}

const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64url without padding (RFC 4648 §5).
pub fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let chars = chunk.len() + 1;
        for i in 0..chars {
            let index = (n >> (18 - 6 * i)) & 0x3f;
            out.push(BASE64URL[index as usize] as char);
        }
    }
    out
}

/// Decodes base64url with or without padding; `None` on invalid input.
pub fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0;
    for byte in text.bytes() {
        let value = BASE64URL.iter().position(|&c| c == byte)? as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The claims of a JWT without verifying it (used only to read `tid` and `email`
/// from an ID token received directly from the token endpoint over TLS).
pub fn jwt_claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    serde_json::from_slice(&base64url_decode(payload)?).ok()
}

/// Percent-encoding that keeps only RFC 3986 unreserved characters.
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Decodes a query value (`+` is a space, `%XX` is a byte).
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(value) => {
                        out.push(value);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn random_bytes<const N: usize>() -> Result<[u8; N], OAuthError> {
    let mut buf = [0u8; N];
    SystemRandom::new()
        .fill(&mut buf)
        .map_err(|_| OAuthError::Io("no system randomness".to_owned()))?;
    Ok(buf)
}

/// A new PKCE code verifier (32 random bytes, 43 characters).
pub fn new_verifier() -> Result<String, OAuthError> {
    Ok(base64url(&random_bytes::<32>()?))
}

/// A new `state` value.
pub fn new_state() -> Result<String, OAuthError> {
    Ok(base64url(&random_bytes::<16>()?))
}

/// The S256 code challenge for a verifier.
pub fn challenge_for(verifier: &str) -> String {
    base64url(digest(&SHA256, verifier.as_bytes()).as_ref())
}

/// The URL that starts sign-in in the browser.
pub fn authorize_url(
    auth: &ProviderAuth,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> String {
    let scope = auth.scopes.join(" ");
    let mut params = vec![
        ("client_id", auth.client_id.as_str()),
        ("response_type", "code"),
        ("redirect_uri", redirect_uri),
        ("scope", scope.as_str()),
        ("state", state),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ];
    params.extend(
        auth.extra_authorize_params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str())),
    );
    let query = params
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{}?{query}", auth.authorize_url)
}

/// Receives the browser redirect on `127.0.0.1` with a random port.
pub struct LoopbackListener {
    listener: TcpListener,
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Astro Calendar</title>\
    <p>Sign-in finished. You can close this window.</p>";
const FAILED_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Astro Calendar</title>\
    <p>Sign-in failed. Return to Astro Calendar for details.</p>";

impl LoopbackListener {
    pub fn bind() -> io::Result<LoopbackListener> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        Ok(LoopbackListener { listener })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.listener
            .local_addr()
            .expect("bound listener has an address")
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}", self.local_addr().port())
    }

    /// Waits for the redirect and returns the `code`. Requests without `code` or `error`
    /// (for example `/favicon.ico`) get a 404 and are ignored.
    pub fn wait_for_code(
        &self,
        expected_state: &str,
        timeout: Duration,
    ) -> Result<String, OAuthError> {
        let deadline = Instant::now() + timeout;
        self.listener.set_nonblocking(true)?;
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(result) = handle_redirect(stream, expected_state)? {
                        return result;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err(OAuthError::TimedOut);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

fn read_request_head(stream: &mut TcpStream) -> io::Result<String> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16 * 1024 {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(&buf[..n]);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

/// `Some(result)` when the request was the redirect, `None` when it should be ignored.
fn handle_redirect(
    mut stream: TcpStream,
    expected_state: &str,
) -> Result<Option<Result<String, OAuthError>>, OAuthError> {
    let head = read_request_head(&mut stream)?;
    let target = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    let params: Vec<(String, String)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect();
    let get = |key: &str| {
        params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    let (code, error) = (get("code"), get("error"));
    if code.is_none() && error.is_none() {
        respond(&mut stream, "404 Not Found", "")?;
        return Ok(None);
    }
    if get("state").as_deref() != Some(expected_state) {
        respond(&mut stream, "400 Bad Request", FAILED_PAGE)?;
        return Ok(Some(Err(OAuthError::StateMismatch)));
    }
    if let Some(error) = error {
        respond(&mut stream, "200 OK", FAILED_PAGE)?;
        return Ok(Some(Err(OAuthError::Denied {
            error,
            description: get("error_description").unwrap_or_default(),
        })));
    }
    respond(&mut stream, "200 OK", DONE_PAGE)?;
    Ok(Some(Ok(code.unwrap_or_default())))
}

fn token_request<'a>(
    http: &Http,
    auth: &'a ProviderAuth,
    mut form: Vec<(&'a str, &'a str)>,
) -> Result<TokenSet, OAuthError> {
    form.push(("client_id", auth.client_id.as_str()));
    if let Some(secret) = auth.client_secret.as_deref() {
        form.push(("client_secret", secret));
    }
    let raw = http
        .post_form(&auth.token_url, &form)
        .map_err(|e| OAuthError::Io(e.to_string()))?;
    if (200..300).contains(&raw.status) {
        return serde_json::from_value(raw.body)
            .map_err(|e| OAuthError::BadResponse(e.to_string()));
    }
    let field = |name: &str| {
        raw.body
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let error = field("error");
    if error == "invalid_grant" {
        return Err(OAuthError::AuthExpired);
    }
    Err(OAuthError::Rejected {
        error: if error.is_empty() {
            format!("HTTP {}", raw.status)
        } else {
            error
        },
        description: field("error_description"),
    })
}

/// Exchanges the authorization code for tokens.
pub fn exchange_code(
    http: &Http,
    auth: &ProviderAuth,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<TokenSet, OAuthError> {
    let form = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect_uri),
    ];
    token_request(http, auth, form)
}

/// Gets a new access token. Microsoft rotates the refresh token: store the new one.
pub fn refresh(
    http: &Http,
    auth: &ProviderAuth,
    refresh_token: &str,
) -> Result<TokenSet, OAuthError> {
    let form = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    token_request(http, auth, form)
}

/// The full interactive flow: open the browser, wait for the redirect, exchange the code.
pub fn sign_in(
    http: &Http,
    auth: &ProviderAuth,
    open_browser: impl FnOnce(&str) -> io::Result<()>,
    timeout: Duration,
) -> Result<TokenSet, OAuthError> {
    let verifier = new_verifier()?;
    let state = new_state()?;
    let listener = LoopbackListener::bind()?;
    let redirect_uri = listener.redirect_uri();
    let url = authorize_url(auth, &redirect_uri, &state, &challenge_for(&verifier));
    open_browser(&url)?;
    let code = listener.wait_for_code(&state, timeout)?;
    exchange_code(http, auth, &code, &verifier, &redirect_uri)
}
