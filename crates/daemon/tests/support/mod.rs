//! Shared helpers for daemon integration tests.
#![allow(dead_code)]

pub mod fake_provider;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use astro_core::ipc::Notice;
use astro_core::model::{Account, AccountKind, NewAccount, Provider as ProviderKind};
use astro_core::store::Store;
use astro_daemon::provider::ProviderError;
use astro_daemon::sync::TokenSource;

pub fn temp_dir() -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("astro-d-{}-{nanos}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A temp database with one Microsoft account; returns (path, account id).
pub fn db_with_account(provider: ProviderKind) -> (PathBuf, i64) {
    let path = temp_dir().join("astro.db");
    let store = Store::open(&path).unwrap();
    let id = store
        .insert_account(&NewAccount {
            provider,
            kind: (provider == ProviderKind::Microsoft).then_some(AccountKind::Work),
            remote_user_id: "user-1".to_owned(),
            email: "user@example.com".to_owned(),
            display_name: "User".to_owned(),
        })
        .unwrap();
    (path, id)
}

/// Always hands out the same access token.
pub struct StaticTokens;

impl TokenSource for StaticTokens {
    fn access_token(&self, _account: &Account) -> Result<String, ProviderError> {
        Ok("token".to_owned())
    }
}

/// Collects notices for assertions.
#[derive(Clone, Default)]
pub struct Notices(pub Arc<Mutex<Vec<Notice>>>);

impl Notices {
    pub fn sink(&self) -> Arc<dyn Fn(Notice) + Send + Sync> {
        let inner = Arc::clone(&self.0);
        Arc::new(move |notice| inner.lock().unwrap().push(notice))
    }

    pub fn take(&self) -> Vec<Notice> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}
