//! T077: sync on open and on the Sync button, the sync status, and the interval setting
//! (FR-023, FR-025 … FR-027).

mod support;

use std::path::PathBuf;

use astro_core::ipc::Command;
use astro_core::model::{AccountKind, NewAccount, Provider};
use astro_core::store::Store;
use gpui_kit::TestAppContext;
use jiff::Timestamp;
use support::{click, fake_daemon, open, received, shown, unique_dir, wait_connected};

fn fixture() -> (PathBuf, i64) {
    let path = unique_dir().join("astro.db");
    let store = Store::open(&path).unwrap();
    let account = store
        .insert_account(&NewAccount {
            provider: Provider::Microsoft,
            kind: Some(AccountKind::Work),
            remote_user_id: "u1".to_owned(),
            email: "me@example.com".to_owned(),
            display_name: "Me".to_owned(),
        })
        .unwrap();
    (path, account)
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

#[gpui_kit::test]
fn opening_the_window_starts_a_sync(cx: &mut TestAppContext) {
    let (path, _) = fixture();
    let (socket, commands) = fake_daemon();
    let (_window, app) = open(cx, &path, socket);
    wait_connected(cx, &app);
    assert!(received(&commands, &Command::SyncNow));
}

#[gpui_kit::test]
fn the_sync_button_starts_a_sync(cx: &mut TestAppContext) {
    let (path, _) = fixture();
    let (socket, commands) = fake_daemon();
    let (window, app) = open(cx, &path, socket);
    wait_connected(cx, &app);
    assert!(received(&commands, &Command::SyncNow));
    commands.lock().unwrap().clear();
    click(cx, window, "sync-now");
    assert!(received(&commands, &Command::SyncNow));
}

#[gpui_kit::test]
fn a_running_sync_is_shown(cx: &mut TestAppContext) {
    let (path, account) = fixture();
    Store::open(&path)
        .unwrap()
        .mark_sync_started(account, at("2026-12-01T07:59:00Z"))
        .unwrap();
    let (socket, _commands) = fake_daemon();
    let (window, _app) = open(cx, &path, socket);
    assert!(shown(cx, window, "sync-in-progress"));
    assert!(!shown(cx, window, "sync-last-success"));
}

#[gpui_kit::test]
fn the_last_success_and_account_errors_are_shown(cx: &mut TestAppContext) {
    let (path, account) = fixture();
    let store = Store::open(&path).unwrap();
    store
        .mark_sync_started(account, at("2026-12-01T07:00:00Z"))
        .unwrap();
    store
        .mark_sync_finished(account, at("2026-12-01T07:01:00Z"), Ok(()))
        .unwrap();
    store
        .mark_sync_started(account, at("2026-12-01T07:30:00Z"))
        .unwrap();
    store
        .mark_sync_finished(account, at("2026-12-01T07:31:00Z"), Err("offline"))
        .unwrap();
    let (socket, _commands) = fake_daemon();
    let (window, _app) = open(cx, &path, socket);
    assert!(shown(cx, window, "sync-last-success"));
    assert!(!shown(cx, window, "sync-in-progress"));
    assert!(shown(cx, window, &format!("sync-error-{account}")));
}

#[gpui_kit::test]
fn the_settings_change_the_interval_and_tell_the_daemon(cx: &mut TestAppContext) {
    let (path, _) = fixture();
    let (socket, commands) = fake_daemon();
    let (window, app) = open(cx, &path, socket);
    wait_connected(cx, &app);
    click(cx, window, "open-settings");
    click(cx, window, "settings-interval-30");
    assert_eq!(
        Store::open(&path).unwrap().sync_interval_minutes().unwrap(),
        30
    );
    assert!(received(&commands, &Command::SettingsChanged));
}
