//! T047: connecting Google accounts (FR-002, FR-003; research R6; data-model.md Account).

mod support;

use std::sync::Arc;

use astro_core::ipc::AccountErrorReason;
use astro_core::model::{AccountStatus, Provider as ProviderKind};
use astro_core::store::Store;
use astro_daemon::accounts::Accounts;
use astro_daemon::config::google_auth;
use astro_daemon::http::Http;
use astro_daemon::oauth::{TokenSet, base64url};
use astro_daemon::secrets::{MemorySecretStore, SecretStore};

const ALL_SCOPES: &str = "openid https://www.googleapis.com/auth/userinfo.email \
    https://www.googleapis.com/auth/calendar.calendarlist.readonly \
    https://www.googleapis.com/auth/calendar.events";

fn id_token(claims: &str) -> String {
    let header = base64url(br#"{"alg":"none"}"#);
    let payload = base64url(claims.as_bytes());
    format!("{header}.{payload}.sig")
}

fn tokens(scope: &str) -> TokenSet {
    TokenSet {
        access_token: "at".to_owned(),
        refresh_token: Some("rt".to_owned()),
        expires_in: Some(3600),
        scope: Some(scope.to_owned()),
        id_token: Some(id_token(
            r#"{"sub":"1234","email":"me@gmail.com","email_verified":true}"#,
        )),
    }
}

fn setup() -> (Accounts, Arc<MemorySecretStore>, std::path::PathBuf) {
    let db = support::temp_dir().join("astro.db");
    let secrets = Arc::new(MemorySecretStore::default());
    let accounts = Accounts::new(db.clone(), Http::new(), secrets.clone(), Arc::new(|_| None));
    (accounts, secrets, db)
}

#[test]
fn sign_in_requests_the_four_scopes_and_offline_access() {
    let auth = google_auth("client", Some("secret"));
    assert_eq!(
        auth.scopes,
        [
            "openid",
            "email",
            "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
            "https://www.googleapis.com/auth/calendar.events",
        ]
    );
    assert_eq!(auth.client_secret.as_deref(), Some("secret"));
    assert!(
        auth.extra_authorize_params
            .contains(&("access_type".to_owned(), "offline".to_owned()))
    );
}

#[test]
fn the_id_token_email_identifies_the_account() {
    let (accounts, secrets, db) = setup();
    let id = accounts
        .complete_sign_in(ProviderKind::Google, &tokens(ALL_SCOPES))
        .unwrap();
    let account = Store::open(&db).unwrap().account(id).unwrap().unwrap();
    assert_eq!(account.provider, ProviderKind::Google);
    assert_eq!(account.email, "me@gmail.com");
    assert_eq!(account.remote_user_id, "me@gmail.com");
    assert_eq!(account.kind, None);
    assert_eq!(account.status, AccountStatus::Active);
    assert_eq!(secrets.load(id).unwrap().as_deref(), Some("rt"));
}

#[test]
fn two_google_accounts_sit_side_by_side_and_reconnect_updates_the_row() {
    let (accounts, _secrets, db) = setup();
    let first = accounts
        .complete_sign_in(ProviderKind::Google, &tokens(ALL_SCOPES))
        .unwrap();
    let mut other = tokens(ALL_SCOPES);
    other.id_token = Some(id_token(r#"{"sub":"5678","email":"family@gmail.com"}"#));
    let second = accounts
        .complete_sign_in(ProviderKind::Google, &other)
        .unwrap();
    let again = accounts
        .complete_sign_in(ProviderKind::Google, &tokens(ALL_SCOPES))
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(first, again);
    assert_eq!(Store::open(&db).unwrap().accounts().unwrap().len(), 2);
}

#[test]
fn a_missing_calendar_scope_is_reported_and_nothing_is_stored() {
    let (accounts, secrets, db) = setup();
    let partial = "openid https://www.googleapis.com/auth/userinfo.email \
        https://www.googleapis.com/auth/calendar.calendarlist.readonly";
    let error = accounts
        .complete_sign_in(ProviderKind::Google, &tokens(partial))
        .unwrap_err();
    assert_eq!(error.reason, AccountErrorReason::MissingScopes);
    assert!(error.detail.contains("calendar.events"));
    assert!(Store::open(&db).unwrap().accounts().unwrap().is_empty());
    assert_eq!(secrets.load(1).unwrap(), None);
}
