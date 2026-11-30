//! Connect, reconnect and disconnect accounts (FR-001 to FR-007).

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use astro_core::ipc::{AccountErrorReason, Notice};
use astro_core::model::{AccountKind, NewAccount, Provider as ProviderKind};
use astro_core::store::Store;
use serde_json::Value;

use crate::config::GOOGLE_CALENDAR_SCOPES;
use crate::http::{Http, Method};
use crate::oauth::{self, OAuthError, TokenSet, jwt_claims};
use crate::provider::msgraph::GRAPH_BASE;
use crate::secrets::SecretStore;
use crate::sync::NoticeSink;
use crate::tokens::{AuthConfig, is_consent_error};

/// The Microsoft tenant of personal accounts (Outlook.com, Hotmail, Live).
pub const CONSUMER_TENANT: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";

/// How long the daemon waits for the browser redirect.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// Why connecting failed, for `AccountError` (contracts/ipc.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    pub reason: AccountErrorReason,
    pub detail: String,
}

impl ConnectError {
    fn other(detail: impl Into<String>) -> ConnectError {
        ConnectError {
            reason: AccountErrorReason::Other,
            detail: detail.into(),
        }
    }
}

/// Maps an OAuth failure to an `AccountError` reason (spec US1 scenario 3).
pub fn connect_error_from_oauth(error: &OAuthError) -> ConnectError {
    let reason = match error {
        OAuthError::Denied { error, description } if is_consent_error(error, description) => {
            AccountErrorReason::ConsentRequired
        }
        OAuthError::Denied { .. } | OAuthError::TimedOut => AccountErrorReason::Cancelled,
        OAuthError::Io(_) => AccountErrorReason::Network,
        _ => AccountErrorReason::Other,
    };
    ConnectError {
        reason,
        detail: error.to_string(),
    }
}

/// A Google account from the ID token; every calendar scope must be granted (research R6).
fn google_profile(tokens: &TokenSet) -> Result<NewAccount, ConnectError> {
    if let Some(granted) = tokens.scope.as_deref() {
        let granted: Vec<&str> = granted.split_whitespace().collect();
        let missing: Vec<&str> = GOOGLE_CALENDAR_SCOPES
            .into_iter()
            .filter(|scope| !granted.contains(scope))
            .collect();
        if !missing.is_empty() {
            return Err(ConnectError {
                reason: AccountErrorReason::MissingScopes,
                detail: format!("not granted: {}", missing.join(" ")),
            });
        }
    }
    let claims = tokens
        .id_token
        .as_deref()
        .and_then(jwt_claims)
        .ok_or_else(|| ConnectError::other("Google returned no ID token"))?;
    let text = |key: &str| claims.get(key).and_then(Value::as_str).map(str::to_owned);
    let email = text("email").ok_or_else(|| ConnectError::other("the ID token has no email"))?;
    Ok(NewAccount {
        provider: ProviderKind::Google,
        kind: None,
        remote_user_id: email.clone(),
        display_name: text("name").unwrap_or_else(|| email.clone()),
        email,
    })
}

/// Account management in the daemon.
pub struct Accounts {
    db_path: PathBuf,
    http: Http,
    secrets: Arc<dyn SecretStore>,
    auth_for: AuthConfig,
    graph_base: String,
}

impl Accounts {
    pub fn new(
        db_path: PathBuf,
        http: Http,
        secrets: Arc<dyn SecretStore>,
        auth_for: AuthConfig,
    ) -> Accounts {
        Accounts {
            db_path,
            http,
            secrets,
            auth_for,
            graph_base: GRAPH_BASE.to_owned(),
        }
    }

    /// For tests: a different Graph base URL.
    pub fn with_graph_base(mut self, base: &str) -> Accounts {
        self.graph_base = base.trim_end_matches('/').to_owned();
        self
    }

    fn open(&self) -> Result<Store, ConnectError> {
        Store::open(&self.db_path).map_err(|e| ConnectError::other(e.to_string()))
    }

    /// Runs the browser sign-in and stores the account. Returns the account id.
    pub fn connect(
        &self,
        provider: ProviderKind,
        open_browser: impl FnOnce(&str) -> io::Result<()>,
    ) -> Result<i64, ConnectError> {
        let auth = (self.auth_for)(provider).ok_or_else(|| ConnectError {
            reason: AccountErrorReason::NotConfigured,
            detail: format!("this build has no {provider} client ID"),
        })?;
        let tokens = oauth::sign_in(&self.http, &auth, open_browser, SIGN_IN_TIMEOUT)
            .map_err(|e| connect_error_from_oauth(&e))?;
        self.complete_sign_in(provider, &tokens)
    }

    /// Reads the profile, stores the account and its refresh token.
    pub fn complete_sign_in(
        &self,
        provider: ProviderKind,
        tokens: &TokenSet,
    ) -> Result<i64, ConnectError> {
        let account = match provider {
            ProviderKind::Microsoft => self.microsoft_profile(tokens)?,
            ProviderKind::Google => google_profile(tokens)?,
        };
        let refresh_token = tokens
            .refresh_token
            .as_deref()
            .ok_or_else(|| ConnectError::other("the provider returned no refresh token"))?;
        let id = self
            .open()?
            .upsert_account(&account)
            .map_err(|e| ConnectError::other(e.to_string()))?;
        self.secrets
            .save(id, refresh_token)
            .map_err(|e| ConnectError::other(e.to_string()))?;
        Ok(id)
    }

    /// Removes an account, all its local data and its refresh token (FR-007), then announces
    /// `AccountRemoved`. The token goes first: if the secret store fails, the account stays so
    /// that the user can try again.
    pub fn disconnect(&self, account_id: i64, notify: &NoticeSink) -> Result<(), ConnectError> {
        self.secrets
            .delete(account_id)
            .map_err(|e| ConnectError::other(e.to_string()))?;
        self.open()?
            .delete_account(account_id)
            .map_err(|e| ConnectError::other(e.to_string()))?;
        notify(Notice::AccountRemoved { account_id });
        Ok(())
    }

    fn microsoft_profile(&self, tokens: &TokenSet) -> Result<NewAccount, ConnectError> {
        let me = self
            .http
            .request(
                Method::Get,
                &format!("{}/me", self.graph_base),
                &tokens.access_token,
                &[],
                None,
            )
            .map_err(|e| ConnectError {
                reason: AccountErrorReason::Network,
                detail: e.to_string(),
            })?
            .body;
        let text = |key: &str| me.get(key).and_then(Value::as_str).map(str::to_owned);
        let tenant = tokens
            .id_token
            .as_deref()
            .and_then(jwt_claims)
            .and_then(|claims| claims.get("tid").and_then(Value::as_str).map(str::to_owned));
        let kind = match tenant.as_deref() {
            Some(CONSUMER_TENANT) => AccountKind::Personal,
            _ => AccountKind::Work,
        };
        Ok(NewAccount {
            provider: ProviderKind::Microsoft,
            kind: Some(kind),
            remote_user_id: text("id").ok_or_else(|| ConnectError::other("profile has no id"))?,
            email: text("mail")
                .or_else(|| text("userPrincipalName"))
                .unwrap_or_default(),
            display_name: text("displayName").unwrap_or_default(),
        })
    }
}
