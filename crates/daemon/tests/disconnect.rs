//! T048: disconnecting an account (FR-007; data-model.md Account cascade).

mod support;

use std::sync::Arc;

use astro_core::ipc::Notice;
use astro_core::model::{AccountKind, EventKind, EventTime, NewAccount, NewEvent, Provider};
use astro_core::store::Store;
use astro_daemon::accounts::Accounts;
use astro_daemon::http::Http;
use astro_daemon::secrets::{MemorySecretStore, SecretStore};
use jiff::Timestamp;
use support::Notices;
use support::fake_provider::cal;

struct Setup {
    path: std::path::PathBuf,
    secrets: Arc<MemorySecretStore>,
    gone: i64,
    kept: i64,
}

/// Two accounts, each with a calendar, an event and a refresh token.
fn setup(secrets: MemorySecretStore) -> Setup {
    let path = support::temp_dir().join("astro.db");
    let store = Store::open(&path).unwrap();
    let secrets = Arc::new(secrets);
    let mut ids = Vec::new();
    for user in ["gone", "kept"] {
        let id = store
            .insert_account(&NewAccount {
                provider: Provider::Google,
                kind: None::<AccountKind>,
                remote_user_id: format!("{user}@gmail.com"),
                email: format!("{user}@gmail.com"),
                display_name: user.to_owned(),
            })
            .unwrap();
        let calendar = store.upsert_calendar(id, &cal(user)).unwrap();
        let at = |t: &str| EventTime::At(t.parse::<Timestamp>().unwrap());
        store
            .upsert_event(
                calendar,
                &NewEvent::timed(
                    Some(format!("{user}-event")),
                    EventKind::Single,
                    user,
                    at("2026-12-15T09:00:00Z"),
                    at("2026-12-15T10:00:00Z"),
                ),
            )
            .unwrap();
        secrets.save(id, &format!("rt-{user}")).ok();
        ids.push(id);
    }
    Setup {
        path,
        secrets,
        gone: ids[0],
        kept: ids[1],
    }
}

fn accounts(s: &Setup) -> Accounts {
    Accounts::new(
        s.path.clone(),
        Http::new(),
        s.secrets.clone(),
        Arc::new(|_| None),
    )
}

fn count(store: &Store, table: &str) -> i64 {
    store
        .conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn disconnect_removes_the_account_its_data_and_its_token() {
    let s = setup(MemorySecretStore::default());
    let notices = Notices::default();
    accounts(&s).disconnect(s.gone, &notices.sink()).unwrap();

    let store = Store::open(&s.path).unwrap();
    assert!(store.account(s.gone).unwrap().is_none());
    assert_eq!(count(&store, "calendar"), 1);
    assert_eq!(count(&store, "event"), 1);
    assert_eq!(s.secrets.load(s.gone).unwrap(), None);
    assert_eq!(
        notices.take(),
        vec![Notice::AccountRemoved { account_id: s.gone }]
    );
}

#[test]
fn other_accounts_stay_untouched() {
    let s = setup(MemorySecretStore::default());
    accounts(&s)
        .disconnect(s.gone, &Notices::default().sink())
        .unwrap();
    let store = Store::open(&s.path).unwrap();
    assert!(store.account(s.kept).unwrap().is_some());
    assert_eq!(s.secrets.load(s.kept).unwrap().as_deref(), Some("rt-kept"));
}

#[test]
fn a_secret_store_failure_keeps_the_account_so_the_user_can_retry() {
    let s = setup(MemorySecretStore::unavailable());
    let notices = Notices::default();
    assert!(accounts(&s).disconnect(s.gone, &notices.sink()).is_err());
    let store = Store::open(&s.path).unwrap();
    assert!(store.account(s.gone).unwrap().is_some());
    assert!(notices.take().is_empty());
}
