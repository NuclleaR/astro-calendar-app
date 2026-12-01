//! T055: the pending-change queue the app writes to (data-model.md PendingChange, FR-014,
//! FR-015, FR-018).

mod common;

use astro_core::model::{
    ChangeOp, ChangeScope, ChangeState, EventDraft, EventKind, EventSnapshot, EventSyncState,
    EventTime, NewEvent, Repeat, Response,
};
use astro_core::store::{Store, StoreError};
use common::{calendar, ms_account, open_temp};
use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

fn draft(title: &str) -> EventDraft {
    EventDraft {
        title: title.to_owned(),
        all_day: false,
        start: at("2026-12-03T09:00:00Z"),
        end: at("2026-12-03T10:00:00Z"),
        time_zone: Some("Europe/Kyiv".to_owned()),
        location: "Room 1".to_owned(),
        description: "Notes".to_owned(),
        repeat: None,
        attendees: Vec::new(),
    }
}

/// One account with a writable and a read-only calendar and one synced event in each.
struct Fixture {
    store: Store,
    account: i64,
    writable: i64,
    read_only: i64,
    event: i64,
    foreign: i64,
}

fn fixture() -> Fixture {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let writable = store.upsert_calendar(account, &calendar("mine")).unwrap();
    let mut shared = calendar("shared");
    shared.writable = false;
    let read_only = store.upsert_calendar(account, &shared).unwrap();
    let mut synced = NewEvent::timed(
        Some("r1".to_owned()),
        EventKind::Single,
        "Standup",
        at("2026-12-02T09:00:00Z"),
        at("2026-12-02T09:15:00Z"),
    );
    synced.etag = Some("etag-1".to_owned());
    let event = store.upsert_event(writable, &synced).unwrap();
    let foreign = store
        .upsert_event(
            read_only,
            &NewEvent::timed(
                Some("r2".to_owned()),
                EventKind::Single,
                "Holiday",
                at("2026-12-02T09:00:00Z"),
                at("2026-12-02T10:00:00Z"),
            ),
        )
        .unwrap();
    Fixture {
        store,
        account,
        writable,
        read_only,
        event,
        foreign,
    }
}

#[test]
fn create_inserts_a_pending_event_without_remote_id_and_a_queued_change() {
    let f = fixture();
    let (event_id, change_id) = f.store.queue_create(f.writable, &draft("Lunch")).unwrap();

    let event = f.store.event(event_id).unwrap().unwrap();
    assert_eq!(event.remote_id, None);
    assert_eq!(event.kind, EventKind::Single);
    assert_eq!(event.title, "Lunch");
    assert_eq!(event.location, "Room 1");
    assert_eq!(event.time_zone.as_deref(), Some("Europe/Kyiv"));
    assert_eq!(event.sync_state, EventSyncState::Pending);
    assert_eq!(event.my_response, Response::Organizer);

    let change = f.store.pending_change(change_id).unwrap().unwrap();
    assert_eq!(change.account_id, f.account);
    assert_eq!(change.event_id, event_id);
    assert_eq!(change.op, ChangeOp::Create);
    assert_eq!(change.scope, ChangeScope::None);
    assert_eq!(change.state, ChangeState::Queued);
    assert_eq!(change.draft(), Some(draft("Lunch")));
    assert_eq!(change.base_snapshot, None);
    assert_eq!(change.base_etag, None);
    assert_eq!(change.error, None);
}

#[test]
fn update_stores_the_new_fields_and_the_synced_version_as_base() {
    let f = fixture();
    let before = f.store.event(f.event).unwrap().unwrap();
    let change_id = f
        .store
        .queue_update(f.event, ChangeScope::None, &draft("Standup, moved"))
        .unwrap();

    let change = f.store.pending_change(change_id).unwrap().unwrap();
    assert_eq!(change.op, ChangeOp::Update);
    assert_eq!(change.scope, ChangeScope::None);
    assert_eq!(change.state, ChangeState::Queued);
    assert_eq!(change.draft(), Some(draft("Standup, moved")));
    assert_eq!(change.base_etag.as_deref(), Some("etag-1"));
    let base: EventSnapshot = change.base().expect("a base snapshot");
    assert_eq!(base.event.title, "Standup");
    assert_eq!(base.event.start, before.start);

    // The local row shows the edit at once, marked as not sent (FR-032).
    let event = f.store.event(f.event).unwrap().unwrap();
    assert_eq!(event.title, "Standup, moved");
    assert_eq!(event.start, at("2026-12-03T09:00:00Z"));
    assert_eq!(event.sync_state, EventSyncState::Pending);
}

#[test]
fn a_second_edit_keeps_the_base_of_the_first() {
    let f = fixture();
    f.store
        .queue_update(f.event, ChangeScope::None, &draft("First"))
        .unwrap();
    let second = f
        .store
        .queue_update(f.event, ChangeScope::None, &draft("Second"))
        .unwrap();
    let change = f.store.pending_change(second).unwrap().unwrap();
    assert_eq!(change.base().unwrap().event.title, "Standup");
    assert_eq!(change.base_etag.as_deref(), Some("etag-1"));
}

#[test]
fn delete_queues_a_change_and_hides_the_event() {
    let f = fixture();
    let change_id = f.store.queue_delete(f.event, ChangeScope::None).unwrap();
    let change = f.store.pending_change(change_id).unwrap().unwrap();
    assert_eq!(change.op, ChangeOp::Delete);
    assert_eq!(change.base_etag.as_deref(), Some("etag-1"));
    assert!(change.base().is_some());
    assert_eq!(
        f.store.event(f.event).unwrap().unwrap().sync_state,
        EventSyncState::Pending
    );
    let shown = f
        .store
        .events_in_period(date(2026, 12, 1), date(2026, 12, 8), &TimeZone::UTC)
        .unwrap();
    assert!(shown.iter().all(|e| e.id != f.event));
}

#[test]
fn ids_keep_the_order_of_the_changes() {
    let f = fixture();
    let first = f
        .store
        .queue_update(f.event, ChangeScope::None, &draft("A"))
        .unwrap();
    let (_, second) = f.store.queue_create(f.writable, &draft("B")).unwrap();
    let third = f.store.queue_delete(f.event, ChangeScope::None).unwrap();
    assert!(first < second && second < third);
    let queued: Vec<i64> = f
        .store
        .pending_changes(f.account)
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(queued, vec![first, second, third]);
}

#[test]
fn writes_to_a_read_only_calendar_are_rejected() {
    let f = fixture();
    assert!(matches!(
        f.store.queue_create(f.read_only, &draft("No")),
        Err(StoreError::ReadOnlyCalendar)
    ));
    assert!(matches!(
        f.store
            .queue_update(f.foreign, ChangeScope::None, &draft("No")),
        Err(StoreError::ReadOnlyCalendar)
    ));
    assert!(matches!(
        f.store.queue_delete(f.foreign, ChangeScope::None),
        Err(StoreError::ReadOnlyCalendar)
    ));
    assert!(f.store.pending_changes(f.account).unwrap().is_empty());
    assert_eq!(
        f.store.event(f.foreign).unwrap().unwrap().sync_state,
        EventSyncState::Synced
    );
}

#[test]
fn invalid_drafts_are_rejected() {
    let f = fixture();
    let mut backwards = draft("Backwards");
    backwards.end = at("2026-12-03T08:00:00Z");
    assert!(matches!(
        f.store.queue_create(f.writable, &backwards),
        Err(StoreError::Model(_))
    ));
    let mut bad_attendee = draft("Bad attendee");
    bad_attendee.attendees = vec!["no-at-sign".to_owned()];
    assert!(matches!(
        f.store.queue_create(f.writable, &bad_attendee),
        Err(StoreError::Model(_))
    ));
    assert!(f.store.pending_changes(f.account).unwrap().is_empty());
}

#[test]
fn recurring_scopes_apply_only_to_recurring_events() {
    let f = fixture();
    // A single event has no scope choice.
    let change = f
        .store
        .queue_update(f.event, ChangeScope::Series, &draft("x"))
        .unwrap();
    assert_eq!(
        f.store.pending_change(change).unwrap().unwrap().scope,
        ChangeScope::None
    );

    let mut occurrence = NewEvent::timed(
        Some("occ".to_owned()),
        EventKind::Occurrence,
        "Weekly",
        at("2026-12-04T09:00:00Z"),
        at("2026-12-04T10:00:00Z"),
    );
    occurrence.series_remote_id = Some("series".to_owned());
    let occurrence = f.store.upsert_event(f.writable, &occurrence).unwrap();
    let change = f
        .store
        .queue_update(occurrence, ChangeScope::Following, &draft("y"))
        .unwrap();
    assert_eq!(
        f.store.pending_change(change).unwrap().unwrap().scope,
        ChangeScope::Following
    );
    // An occurrence without a scope means "this occurrence".
    let change = f.store.queue_delete(occurrence, ChangeScope::None).unwrap();
    assert_eq!(
        f.store.pending_change(change).unwrap().unwrap().scope,
        ChangeScope::This
    );
}

#[test]
fn a_draft_round_trips_as_json() {
    let mut recurring = draft("Weekly sync");
    recurring.repeat = Some(Repeat::Weekly);
    recurring.attendees = vec!["ann@example.com".to_owned()];
    let json = serde_json::to_string(&recurring).unwrap();
    assert_eq!(
        serde_json::from_str::<EventDraft>(&json).unwrap(),
        recurring
    );
}
