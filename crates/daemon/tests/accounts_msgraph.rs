//! T032: connecting Microsoft accounts (FR-001, FR-003, FR-006; data-model.md Account).

mod support;

use std::sync::Arc;

use astro_core::ipc::AccountErrorReason;
use astro_core::model::{Account, AccountKind, AccountStatus, Provider as ProviderKind};
use astro_core::store::Store;
use astro_daemon::accounts::{Accounts, connect_error_from_oauth};
use astro_daemon::http::Http;
use astro_daemon::oauth::{OAuthError, TokenSet, base64url};
use astro_daemon::provider::ProviderError;
use astro_daemon::secrets::{MemorySecretStore, SecretStore};
use astro_daemon::sync::{Engine, TokenSource};
use support::fake_provider::{FakeProvider, cal};

const CONSUMER_TENANT: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";

fn id_token(tid: &str) -> String {
    let header = base64url(br#"{"alg":"none"}"#);
    let payload = base64url(format!(r#"{{"tid":"{tid}","oid":"x"}}"#).as_bytes());
    format!("{header}.{payload}.sig")
}

fn tokens(tid: &str) -> TokenSet {
    TokenSet {
        access_token: "at".to_owned(),
        refresh_token: Some("rt".to_owned()),
        expires_in: Some(3600),
        scope: None,
        id_token: Some(id_token(tid)),
    }
}

struct Setup {
    accounts: Accounts,
    secrets: Arc<MemorySecretStore>,
    db: std::path::PathBuf,
    server: mockito::ServerGuard,
}

fn setup() -> Setup {
    let server = mockito::Server::new();
    let db = support::temp_dir().join("astro.db");
    let secrets = Arc::new(MemorySecretStore::default());
    let accounts = Accounts::new(db.clone(), Http::new(), secrets.clone(), Arc::new(|_| None))
        .with_graph_base(&server.url());
    Setup {
        accounts,
        secrets,
        db,
        server,
    }
}

#[test]
fn sign_in_creates_a_work_account_and_stores_the_refresh_token() {
    let mut s = setup();
    let _me = s
        .server
        .mock("GET", "/me")
        .match_header("authorization", "Bearer at")
        .with_body(r#"{"id":"u-1","mail":"me@contoso.com","userPrincipalName":"me@contoso.com","displayName":"Me"}"#)
        .create();
    let id = s
        .accounts
        .complete_sign_in(ProviderKind::Microsoft, &tokens("tenant-work"))
        .unwrap();
    let store = Store::open(&s.db).unwrap();
    let account = store.account(id).unwrap().unwrap();
    assert_eq!(account.provider, ProviderKind::Microsoft);
    assert_eq!(account.kind, Some(AccountKind::Work));
    assert_eq!(account.remote_user_id, "u-1");
    assert_eq!(account.email, "me@contoso.com");
    assert_eq!(account.display_name, "Me");
    assert_eq!(account.status, AccountStatus::Active);
    assert_eq!(s.secrets.load(id).unwrap().as_deref(), Some("rt"));
}

#[test]
fn consumer_tenant_means_personal_and_upn_is_used_without_mail() {
    let mut s = setup();
    let _me = s
        .server
        .mock("GET", "/me")
        .with_body(
            r#"{"id":"u-2","mail":null,"userPrincipalName":"me@outlook.com","displayName":"Me"}"#,
        )
        .create();
    let id = s
        .accounts
        .complete_sign_in(ProviderKind::Microsoft, &tokens(CONSUMER_TENANT))
        .unwrap();
    let account = Store::open(&s.db).unwrap().account(id).unwrap().unwrap();
    assert_eq!(account.kind, Some(AccountKind::Personal));
    assert_eq!(account.email, "me@outlook.com");
}

#[test]
fn reconnecting_the_same_user_updates_the_row() {
    let mut s = setup();
    let _me = s
        .server
        .mock("GET", "/me")
        .with_body(r#"{"id":"u-1","mail":"me@contoso.com","displayName":"Me"}"#)
        .expect(2)
        .create();
    let first = s
        .accounts
        .complete_sign_in(ProviderKind::Microsoft, &tokens("t"))
        .unwrap();
    let store = Store::open(&s.db).unwrap();
    store
        .set_account_status(first, AccountStatus::ReauthRequired, None)
        .unwrap();
    let second = s
        .accounts
        .complete_sign_in(ProviderKind::Microsoft, &tokens("t"))
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(store.accounts().unwrap().len(), 1);
    assert_eq!(
        store.account(first).unwrap().unwrap().status,
        AccountStatus::Active
    );
}

#[test]
fn oauth_failures_map_to_account_error_reasons() {
    let denied = |error: &str, description: &str| OAuthError::Denied {
        error: error.to_owned(),
        description: description.to_owned(),
    };
    assert_eq!(
        connect_error_from_oauth(&denied("consent_required", "")).reason,
        AccountErrorReason::ConsentRequired
    );
    assert_eq!(
        connect_error_from_oauth(&denied("access_denied", "AADSTS65001: needs admin")).reason,
        AccountErrorReason::ConsentRequired
    );
    assert_eq!(
        connect_error_from_oauth(&denied("access_denied", "user cancelled")).reason,
        AccountErrorReason::Cancelled
    );
    assert_eq!(
        connect_error_from_oauth(&OAuthError::TimedOut).reason,
        AccountErrorReason::Cancelled
    );
    assert_eq!(
        connect_error_from_oauth(&OAuthError::Io("down".to_owned())).reason,
        AccountErrorReason::Network
    );
}

struct ExpiredTokens;

impl TokenSource for ExpiredTokens {
    fn access_token(&self, _account: &Account) -> Result<String, ProviderError> {
        Err(ProviderError::AuthExpired)
    }
}

#[test]
fn invalid_grant_marks_the_account_reauth_required() {
    let (path, account) = support::db_with_account(ProviderKind::Microsoft);
    let engine = Engine::new(
        path.clone(),
        Arc::new(ExpiredTokens),
        support::Notices::default().sink(),
    )
    .with_provider(
        ProviderKind::Microsoft,
        Arc::new(FakeProvider::with_calendars(vec![cal("c")])),
    );
    assert_eq!(
        engine.sync_account(account),
        Err(ProviderError::AuthExpired)
    );
    let status = Store::open(&path)
        .unwrap()
        .account(account)
        .unwrap()
        .unwrap()
        .status;
    assert_eq!(status, AccountStatus::ReauthRequired);
}
