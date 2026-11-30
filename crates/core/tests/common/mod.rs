//! Shared helpers for astro-core integration tests.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use astro_core::model::{AccountKind, NewAccount, NewCalendar, Provider};
use astro_core::store::Store;

/// A fresh database path in the system temp directory, unique per call.
pub fn temp_db_path() -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("astro-test-{}-{nanos}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("astro.db")
}

pub fn open_temp() -> (Store, PathBuf) {
    let path = temp_db_path();
    (Store::open(&path).unwrap(), path)
}

pub fn ms_account(remote_user_id: &str) -> NewAccount {
    NewAccount {
        provider: Provider::Microsoft,
        kind: Some(AccountKind::Work),
        remote_user_id: remote_user_id.to_owned(),
        email: format!("{remote_user_id}@example.com"),
        display_name: "Test".to_owned(),
    }
}

pub fn calendar(remote_id: &str) -> NewCalendar {
    NewCalendar {
        remote_id: remote_id.to_owned(),
        name: format!("Calendar {remote_id}"),
        provider_color: "#3366cc".to_owned(),
        writable: true,
        default_reminders: None,
    }
}
