//! Access tokens from refresh tokens in the secret store (research R5, R6).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use astro_core::model::{Account, Provider as ProviderKind};
use jiff::{Timestamp, ToSpan};

use crate::http::Http;
use crate::oauth::{self, OAuthError, ProviderAuth};
use crate::provider::ProviderError;
use crate::secrets::{SecretError, SecretStore};
use crate::sync::{Clock, TokenSource};

/// Looks up the OAuth configuration of a provider; `None` when the build has no client ID.
pub type AuthConfig = Arc<dyn Fn(ProviderKind) -> Option<ProviderAuth> + Send + Sync>;

/// Maps OAuth failures to provider errors.
pub fn map_oauth_error(error: OAuthError) -> ProviderError {
    match error {
        OAuthError::AuthExpired => ProviderError::AuthExpired,
        OAuthError::Io(e) => ProviderError::Offline(e),
        OAuthError::Denied { error, description } | OAuthError::Rejected { error, description }
            if is_consent_error(&error, &description) =>
        {
            ProviderError::ConsentRequired(description)
        }
        other => ProviderError::Other(other.to_string()),
    }
}

/// Microsoft reports admin-consent problems as AADSTS65001 / AADSTS90094 or `consent_required`.
pub fn is_consent_error(error: &str, description: &str) -> bool {
    error == "consent_required"
        || description.contains("AADSTS65001")
        || description.contains("AADSTS90094")
        || description.contains("AADSTS90095")
}

fn map_secret_error(error: SecretError) -> ProviderError {
    if error.is_retryable() {
        ProviderError::Retryable { retry_after: None }
    } else {
        ProviderError::Other(error.to_string())
    }
}

/// Refreshes and caches access tokens.
pub struct OAuthTokens {
    http: Http,
    secrets: Arc<dyn SecretStore>,
    auth_for: AuthConfig,
    clock: Clock,
    cache: Mutex<HashMap<i64, (String, Timestamp)>>,
}

impl OAuthTokens {
    pub fn new(
        http: Http,
        secrets: Arc<dyn SecretStore>,
        auth_for: AuthConfig,
        clock: Clock,
    ) -> OAuthTokens {
        OAuthTokens {
            http,
            secrets,
            auth_for,
            clock,
            cache: Mutex::default(),
        }
    }

    /// Forgets the cached access token of an account (after disconnect or re-sign-in).
    pub fn forget(&self, account_id: i64) {
        self.cache.lock().expect("lock").remove(&account_id);
    }
}

impl TokenSource for OAuthTokens {
    fn access_token(&self, account: &Account) -> Result<String, ProviderError> {
        let now = (self.clock)();
        if let Some((token, expires_at)) = self.cache.lock().expect("lock").get(&account.id)
            && *expires_at > now
        {
            return Ok(token.clone());
        }
        let refresh_token = self
            .secrets
            .load(account.id)
            .map_err(map_secret_error)?
            .ok_or(ProviderError::AuthExpired)?;
        let auth = (self.auth_for)(account.provider).ok_or_else(|| {
            ProviderError::Other(format!("{} is not configured", account.provider))
        })?;
        let tokens = oauth::refresh(&self.http, &auth, &refresh_token).map_err(map_oauth_error)?;
        if let Some(rotated) = tokens.refresh_token.as_deref() {
            self.secrets
                .save(account.id, rotated)
                .map_err(map_secret_error)?;
        }
        // Renew one minute early.
        let lifetime = tokens.expires_in.unwrap_or(3600).saturating_sub(60) as i64;
        let expires_at = now.checked_add(lifetime.seconds()).unwrap_or(now);
        self.cache
            .lock()
            .expect("lock")
            .insert(account.id, (tokens.access_token.clone(), expires_at));
        Ok(tokens.access_token)
    }
}
