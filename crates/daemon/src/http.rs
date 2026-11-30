//! One `ureq` agent and the mapping of HTTP responses to provider errors (research R3).

use std::time::Duration;

use serde_json::Value;
use ureq::Agent;

use crate::provider::ProviderError;

/// HTTP methods the providers use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    Put,
    Delete,
}

/// A successful (2xx) response.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    /// Parsed JSON body; `Null` when the body is empty.
    pub body: Value,
    pub etag: Option<String>,
}

/// A response of any status.
#[derive(Debug, Clone, PartialEq)]
pub struct RawResponse {
    pub status: u16,
    pub body: Value,
    pub etag: Option<String>,
    pub retry_after: Option<Duration>,
}

/// The shared HTTP client.
#[derive(Clone)]
pub struct Http {
    agent: Agent,
}

impl Default for Http {
    fn default() -> Self {
        Http::new()
    }
}

impl Http {
    pub fn new() -> Http {
        let config = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent("astro-calendar")
            .build();
        Http {
            agent: config.into(),
        }
    }

    /// A JSON request with a bearer token. Non-2xx statuses become [`ProviderError`]s.
    pub fn request(
        &self,
        method: Method,
        url: &str,
        token: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Response, ProviderError> {
        let auth = format!("Bearer {token}");
        let mut all_headers: Vec<(&str, &str)> = vec![("Authorization", auth.as_str())];
        all_headers.extend_from_slice(headers);
        let body_text = body.map(|b| b.to_string());
        let raw = self.raw(
            method,
            url,
            &all_headers,
            body_text.as_deref(),
            "application/json",
        )?;
        match map_status(&raw) {
            None => Ok(Response {
                status: raw.status,
                body: raw.body,
                etag: raw.etag,
            }),
            Some(error) => Err(error),
        }
    }

    /// A form POST without bearer token (OAuth token endpoint). Any status is returned.
    pub fn post_form(
        &self,
        url: &str,
        form: &[(&str, &str)],
    ) -> Result<RawResponse, ProviderError> {
        let body = form
            .iter()
            .map(|(k, v)| {
                format!(
                    "{}={}",
                    crate::oauth::percent_encode(k),
                    crate::oauth::percent_encode(v)
                )
            })
            .collect::<Vec<_>>()
            .join("&");
        self.raw(
            Method::Post,
            url,
            &[],
            Some(&body),
            "application/x-www-form-urlencoded",
        )
    }

    fn raw(
        &self,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
        content_type: &str,
    ) -> Result<RawResponse, ProviderError> {
        let result = match method {
            Method::Get | Method::Delete => {
                let mut request = if method == Method::Get {
                    self.agent.get(url)
                } else {
                    self.agent.delete(url)
                };
                for (name, value) in headers {
                    request = request.header(*name, *value);
                }
                request.call()
            }
            Method::Post | Method::Patch | Method::Put => {
                let mut request = match method {
                    Method::Post => self.agent.post(url),
                    Method::Patch => self.agent.patch(url),
                    _ => self.agent.put(url),
                };
                request = request.header("Content-Type", content_type);
                for (name, value) in headers {
                    request = request.header(*name, *value);
                }
                request.send(body.unwrap_or(""))
            }
        };
        let response = result.map_err(|e| ProviderError::Offline(e.to_string()))?;
        let status = response.status().as_u16();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let etag = header("etag");
        let retry_after = header("retry-after")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let text = response
            .into_body()
            .read_to_string()
            .map_err(|e| ProviderError::Offline(e.to_string()))?;
        let body = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        Ok(RawResponse {
            status,
            body,
            etag,
            retry_after,
        })
    }
}

fn error_message(body: &Value) -> String {
    body.pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| body.pointer("/error_description").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned()
}

fn google_reasons(body: &Value) -> Vec<&str> {
    body.pointer("/error/errors")
        .and_then(Value::as_array)
        .map(|errors| {
            errors
                .iter()
                .filter_map(|e| e.get("reason").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default()
}

/// Maps a response to a provider error; `None` for 2xx.
pub fn map_status(raw: &RawResponse) -> Option<ProviderError> {
    let status = raw.status;
    if (200..300).contains(&status) {
        return None;
    }
    let code = raw
        .body
        .pointer("/error/code")
        .and_then(Value::as_str)
        .unwrap_or("");
    if code.eq_ignore_ascii_case("syncStateNotFound") || code.eq_ignore_ascii_case("resyncRequired")
    {
        return Some(ProviderError::CursorExpired);
    }
    Some(match status {
        401 => ProviderError::AuthExpired,
        403 => {
            let reasons = google_reasons(&raw.body);
            if reasons
                .iter()
                .any(|r| *r == "rateLimitExceeded" || *r == "userRateLimitExceeded")
            {
                ProviderError::Retryable {
                    retry_after: raw.retry_after,
                }
            } else {
                ProviderError::Forbidden(error_message(&raw.body))
            }
        }
        404 => ProviderError::NotFound,
        410 => ProviderError::CursorExpired,
        412 => ProviderError::PreconditionFailed,
        429 | 500..=599 => ProviderError::Retryable {
            retry_after: raw.retry_after,
        },
        _ => ProviderError::Other(format!("HTTP {status}: {}", error_message(&raw.body))),
    })
}
