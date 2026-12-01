//! T083: offline changes survive restarts and a recurring create shows its first occurrence
//! (FR-031, FR-038).

mod common;

use astro_core::model::{
    ChangeOp, ChangeScope, EventDraft, EventKind, EventSyncState, EventTime, NewEvent, Repeat,
};
use astro_core::store::Store;
use common::{calendar, ms_account, open_temp};
use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

fn draft(title: &str, repeat: Option<Repeat>) -> EventDraft {
    EventDraft {
        title: title.to_owned(),
        all_day: false,
        start: at("2026-12-03T09:00:00Z"),
        end: at("2026-12-03T10:00:00Z"),
        time_zone: Some("UTC".to_owned()),
        location: String::new(),
        description: String::new(),
        repeat,
        attendees: Vec::new(),
    }
}

#[test]
fn queued_changes_survive_closing_and_reopening() {
    let (store, path) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let cal = store.upsert_calendar(account, &calendar("c")).unwrap();
    let synced = store
        .upsert_event(
            cal,
            &NewEvent::timed(
                Some("r1".to_owned()),
                EventKind::Single,
                "Standup",
                at("2026-12-02T09:00:00Z"),
                at("2026-12-02T09:15:00Z"),
            ),
        )
        .unwrap();
    let (created, _) = store.queue_create(cal, &draft("New", None)).unwrap();
    store
        .queue_update(synced, ChangeScope::None, &draft("Moved", None))
        .unwrap();
    store.queue_delete(synced, ChangeScope::None).unwrap();
    let before = store.pending_changes(account).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    let after = store.pending_changes(account).unwrap();
    assert_eq!(after, before);
    assert_eq!(
        after.iter().map(|c| c.op).collect::<Vec<_>>(),
        vec![ChangeOp::Create, ChangeOp::Update, ChangeOp::Delete]
    );
    assert_eq!(
        store.event(created).unwrap().unwrap().sync_state,
        EventSyncState::Pending
    );
    assert_eq!(
        store.event(synced).unwrap().unwrap().sync_state,
        EventSyncState::Pending
    );
}

#[test]
fn a_recurring_create_shows_only_its_first_occurrence() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let cal = store.upsert_calendar(account, &calendar("c")).unwrap();
    let (event, change) = store
        .queue_create(cal, &draft("Weekly", Some(Repeat::Weekly)))
        .unwrap();

    let shown = store
        .events_in_period(date(2026, 12, 1), date(2027, 1, 1), &TimeZone::UTC)
        .unwrap();
    assert_eq!(shown.len(), 1, "one row until the provider accepts it");
    assert_eq!(shown[0].id, event);
    assert_eq!(shown[0].kind, EventKind::Single);
    assert_eq!(shown[0].recurrence, None);
    assert_eq!(shown[0].start, at("2026-12-03T09:00:00Z"));
    assert_eq!(shown[0].sync_state, EventSyncState::Pending);
    // The recurrence goes to the provider with the change.
    assert_eq!(
        store
            .pending_change(change)
            .unwrap()
            .unwrap()
            .draft()
            .unwrap()
            .repeat,
        Some(Repeat::Weekly)
    );
}
