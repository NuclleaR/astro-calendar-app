//! T010: schema, migrations, WAL, cascades and unique keys (data-model.md).

mod common;

use astro_core::model::{EventKind, EventTime, NewEvent};
use astro_core::store::{LATEST_SCHEMA_VERSION, Store};
use common::{calendar, ms_account, open_temp};
use jiff::Timestamp;

fn timed_event(remote_id: &str) -> NewEvent {
    NewEvent::timed(
        Some(remote_id.to_owned()),
        EventKind::Single,
        "Standup",
        EventTime::At("2026-12-01T09:00:00Z".parse::<Timestamp>().unwrap()),
        EventTime::At("2026-12-01T09:15:00Z".parse::<Timestamp>().unwrap()),
    )
}

fn count(store: &Store, table: &str) -> i64 {
    store
        .conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn fresh_database_has_every_table() {
    let (store, _) = open_temp();
    for table in [
        "account",
        "calendar",
        "event",
        "attendee",
        "pending_change",
        "conflict",
        "sync_state",
        "delivered_reminder",
        "setting",
    ] {
        let exists: i64 = store
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "missing table {table}");
    }
}

#[test]
fn user_version_wal_and_foreign_keys() {
    let (store, _) = open_temp();
    let version: i64 = store
        .conn()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, LATEST_SCHEMA_VERSION);
    let mode: String = store
        .conn()
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
    let fk: i64 = store
        .conn()
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 1);
}

#[test]
fn reopening_keeps_data() {
    let (store, path) = open_temp();
    store.insert_account(&ms_account("u1")).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.accounts().unwrap().len(), 1);
}

#[test]
fn deleting_an_account_cascades_to_every_dependent_row() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let cal = store.upsert_calendar(account, &calendar("c1")).unwrap();
    let event = store.upsert_event(cal, &timed_event("e1")).unwrap();
    let conn = store.conn();
    conn.execute(
        "INSERT INTO attendee (event_id, email, response) VALUES (?1, 'a@b.c', 'none')",
        [event],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO pending_change (account_id, event_id, op, scope, payload, state, created_at)
         VALUES (?1, ?2, 'update', 'none', '{}', 'conflict', '2026-12-01T00:00:00Z')",
        [account, event],
    )
    .unwrap();
    let change = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO conflict (pending_change_id, detected_at) VALUES (?1, '2026-12-01T00:00:00Z')",
        [change],
    )
    .unwrap();
    conn.execute("INSERT INTO sync_state (account_id) VALUES (?1)", [account])
        .unwrap();
    conn.execute(
        "INSERT INTO delivered_reminder (event_id, fire_at) VALUES (?1, '2026-12-01T08:45:00Z')",
        [event],
    )
    .unwrap();

    store.delete_account(account).unwrap();

    for table in [
        "account",
        "calendar",
        "event",
        "attendee",
        "pending_change",
        "conflict",
        "sync_state",
        "delivered_reminder",
    ] {
        assert_eq!(count(&store, table), 0, "rows left in {table}");
    }
}

#[test]
fn unique_keys_hold() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    // Account.remote_user_id + Account.provider
    assert!(store.insert_account(&ms_account("u1")).is_err());

    // Calendar.remote_id + Calendar.account_id: upsert keeps one row and the same id
    let c1 = store.upsert_calendar(account, &calendar("c1")).unwrap();
    let c1_again = store.upsert_calendar(account, &calendar("c1")).unwrap();
    assert_eq!(c1, c1_again);
    assert_eq!(count(&store, "calendar"), 1);

    let event = store.upsert_event(c1, &timed_event("e1")).unwrap();
    let conn = store.conn();
    // Attendee.email + Attendee.event_id
    conn.execute(
        "INSERT INTO attendee (event_id, email, response) VALUES (?1, 'a@b.c', 'none')",
        [event],
    )
    .unwrap();
    assert!(
        conn.execute(
            "INSERT INTO attendee (event_id, email, response) VALUES (?1, 'a@b.c', 'none')",
            [event],
        )
        .is_err()
    );
    // DeliveredReminder.fire_at + DeliveredReminder.event_id
    conn.execute(
        "INSERT INTO delivered_reminder (event_id, fire_at) VALUES (?1, '2026-12-01T08:45:00Z')",
        [event],
    )
    .unwrap();
    assert!(
        conn.execute(
            "INSERT INTO delivered_reminder (event_id, fire_at) VALUES (?1, '2026-12-01T08:45:00Z')",
            [event],
        )
        .is_err()
    );
    // Conflict.pending_change_id
    conn.execute(
        "INSERT INTO pending_change (account_id, event_id, op, scope, payload, state, created_at)
         VALUES (?1, ?2, 'update', 'none', '{}', 'conflict', '2026-12-01T00:00:00Z')",
        [account, event],
    )
    .unwrap();
    let change = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO conflict (pending_change_id, detected_at) VALUES (?1, 'x')",
        [change],
    )
    .unwrap();
    assert!(
        conn.execute(
            "INSERT INTO conflict (pending_change_id, detected_at) VALUES (?1, 'x')",
            [change],
        )
        .is_err()
    );
}

#[test]
fn upsert_event_keeps_the_local_id() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let cal = store.upsert_calendar(account, &calendar("c1")).unwrap();
    let first = store.upsert_event(cal, &timed_event("e1")).unwrap();
    let mut changed = timed_event("e1");
    changed.title = "Renamed".to_owned();
    let second = store.upsert_event(cal, &changed).unwrap();
    assert_eq!(first, second);
    assert_eq!(count(&store, "event"), 1);
}
