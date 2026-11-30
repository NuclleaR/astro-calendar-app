//! T049: calendar color override (FR-012; data-model.md Calendar.color_override).

mod common;

use astro_core::store::{Store, StoreError};
use common::{calendar, ms_account, open_temp};

#[test]
fn an_override_persists_across_reopen() {
    let (store, path) = open_temp();
    let account = store.insert_account(&ms_account("u")).unwrap();
    let id = store.upsert_calendar(account, &calendar("c")).unwrap();
    store.set_calendar_color(id, Some("#AA00cc")).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    let cal = store.calendar(id).unwrap().unwrap();
    assert_eq!(cal.color_override.as_deref(), Some("#aa00cc"));
    assert_eq!(cal.color(), "#aa00cc");
}

#[test]
fn clearing_the_override_falls_back_to_the_provider_color() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u")).unwrap();
    let id = store.upsert_calendar(account, &calendar("c")).unwrap();
    store.set_calendar_color(id, Some("#aa00cc")).unwrap();
    store.set_calendar_color(id, None).unwrap();
    let cal = store.calendar(id).unwrap().unwrap();
    assert_eq!(cal.color_override, None);
    assert_eq!(cal.color(), cal.provider_color);
}

#[test]
fn a_provider_sync_keeps_the_override() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u")).unwrap();
    let id = store.upsert_calendar(account, &calendar("c")).unwrap();
    store.set_calendar_color(id, Some("#aa00cc")).unwrap();
    store.upsert_calendar(account, &calendar("c")).unwrap();
    assert_eq!(
        store
            .calendar(id)
            .unwrap()
            .unwrap()
            .color_override
            .as_deref(),
        Some("#aa00cc")
    );
}

#[test]
fn invalid_colors_are_rejected() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u")).unwrap();
    let id = store.upsert_calendar(account, &calendar("c")).unwrap();
    assert!(matches!(
        store.set_calendar_color(id, Some("red")),
        Err(StoreError::Model(_))
    ));
}

#[test]
fn a_color_change_creates_no_pending_change() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u")).unwrap();
    let id = store.upsert_calendar(account, &calendar("c")).unwrap();
    store.set_calendar_color(id, Some("#aa00cc")).unwrap();
    let pending: i64 = store
        .conn()
        .query_row("SELECT COUNT(*) FROM pending_change", [], |row| row.get(0))
        .unwrap();
    assert_eq!(pending, 0);
}
