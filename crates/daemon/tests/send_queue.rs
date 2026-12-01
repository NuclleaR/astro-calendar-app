//! T059: the push side of the sync engine against the fake provider (FR-018, FR-031,
//! data-model.md PendingChange state transitions).

mod support;

use std::sync::{Arc, Mutex};

use astro_core::ipc::Notice;
use astro_core::model::{
    ChangeScope, ChangeState, EventDraft, EventKind, EventSyncState, EventTime, NewEvent,
    Provider as ProviderKind,
};
use astro_core::store::Store;
use astro_daemon::provider::{ProviderError, RemoteEvent, Write};
use astro_daemon::sync::Engine;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use support::fake_provider::{FakeProvider, cal};
use support::{Notices, StaticTokens, db_with_account};

struct Setup {
    engine: Engine,
    fake: Arc<FakeProvider>,
    notices: Notices,
    path: std::path::PathBuf,
    account: i64,
    calendar: i64,
    /// A synced event with remote id `r1`.
    event: i64,
}

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

fn setup() -> Setup {
    let (path, account) = db_with_account(ProviderKind::Microsoft);
    let store = Store::open(&path).unwrap();
    let calendar = store.upsert_calendar(account, &cal("work")).unwrap();
    let mut synced = NewEvent::timed(
        Some("r1".to_owned()),
        EventKind::Single,
        "Standup",
        at("2026-12-16T09:00:00Z"),
        at("2026-12-16T09:15:00Z"),
    );
    synced.etag = Some("v0".to_owned());
    let event = store.upsert_event(calendar, &synced).unwrap();
    let fake = Arc::new(FakeProvider::with_calendars(vec![cal("work")]));
    // The provider's own copy, which the conflict check looks at (FR-033).
    fake.set_event(
        "r1",
        Some(RemoteEvent {
            event: synced.clone(),
            attendees: Vec::new(),
        }),
    );
    let notices = Notices::default();
    let now = Arc::new(Mutex::new(
        "2026-12-15T10:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let engine = Engine::new(path.clone(), Arc::new(StaticTokens), notices.sink())
        .with_provider(ProviderKind::Microsoft, fake.clone())
        .with_clock(Arc::new(move || *now.lock().unwrap()), TimeZone::UTC);
    Setup {
        engine,
        fake,
        notices,
        path,
        account,
        calendar,
        event,
    }
}

fn draft(title: &str) -> EventDraft {
    EventDraft {
        title: title.to_owned(),
        all_day: false,
        start: at("2026-12-17T09:00:00Z"),
        end: at("2026-12-17T10:00:00Z"),
        time_zone: None,
        location: String::new(),
        description: String::new(),
        repeat: None,
        attendees: Vec::new(),
    }
}

fn kinds(writes: &[Write]) -> Vec<&'static str> {
    writes
        .iter()
        .map(|w| match w {
            Write::Create { .. } => "create",
            Write::Update { .. } => "update",
            Write::Delete { .. } => "delete",
            Write::Respond { .. } => "respond",
        })
        .collect()
}

#[test]
fn queued_changes_are_sent_in_their_order() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    store
        .queue_update(s.event, ChangeScope::None, &draft("Moved"))
        .unwrap();
    store.queue_create(s.calendar, &draft("New")).unwrap();
    store.queue_delete(s.event, ChangeScope::None).unwrap();

    assert_eq!(s.engine.push_account(s.account), Ok(3));
    assert_eq!(kinds(&s.fake.writes()), vec!["update", "create", "delete"]);
    assert!(store.pending_changes(s.account).unwrap().is_empty());
}

#[test]
fn an_accepted_create_gets_its_remote_id_and_etag() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    let (event_id, _) = store.queue_create(s.calendar, &draft("New")).unwrap();
    s.notices.take();

    s.engine.push_all();

    let event = store.event(event_id).unwrap().unwrap();
    assert_eq!(event.remote_id.as_deref(), Some("new-1"));
    assert_eq!(event.etag.as_deref(), Some("v1"));
    assert_eq!(event.sync_state, EventSyncState::Synced);
    assert!(store.pending_changes(s.account).unwrap().is_empty());
    assert!(s.notices.take().contains(&Notice::DataChanged));
}

#[test]
fn an_accepted_update_marks_the_event_synced() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    store
        .queue_update(s.event, ChangeScope::None, &draft("Moved"))
        .unwrap();
    s.engine.push_all();
    let event = store.event(s.event).unwrap().unwrap();
    assert_eq!(event.title, "Moved");
    assert_eq!(event.sync_state, EventSyncState::Synced);
    assert_eq!(event.etag.as_deref(), Some("v1"));
    let Write::Update { target, .. } = &s.fake.writes()[0] else {
        panic!("an update")
    };
    assert_eq!(
        target.etag.as_deref(),
        Some("v0"),
        "the base etag goes along"
    );
}

#[test]
fn an_accepted_delete_removes_the_event() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    store.queue_delete(s.event, ChangeScope::None).unwrap();
    s.engine.push_all();
    assert_eq!(store.event(s.event).unwrap(), None);
}

#[test]
fn a_second_edit_is_based_on_the_first_accepted_one() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    store
        .queue_update(s.event, ChangeScope::None, &draft("First"))
        .unwrap();
    store
        .queue_update(s.event, ChangeScope::None, &draft("Second"))
        .unwrap();
    s.engine.push_all();
    let writes = s.fake.writes();
    let Write::Update { target, .. } = &writes[1] else {
        panic!("an update")
    };
    assert_eq!(target.etag.as_deref(), Some("v1"));
    assert_eq!(store.event(s.event).unwrap().unwrap().title, "Second");
}

#[test]
fn a_permanent_error_marks_the_change_failed_and_the_rest_continue() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    let refused = store
        .queue_update(s.event, ChangeScope::None, &draft("Moved"))
        .unwrap();
    store.queue_create(s.calendar, &draft("New")).unwrap();
    s.fake
        .push_write(Err(ProviderError::Forbidden("read-only calendar".into())));

    assert_eq!(s.engine.push_account(s.account), Ok(1));

    let change = store.pending_change(refused).unwrap().unwrap();
    assert_eq!(change.state, ChangeState::Failed);
    assert!(change.error.unwrap().contains("read-only calendar"));
    assert_eq!(
        store.event(s.event).unwrap().unwrap().sync_state,
        EventSyncState::Synced
    );
    assert_eq!(kinds(&s.fake.writes()), vec!["update", "create"]);
}

#[test]
fn a_removed_calendar_marks_the_change_failed() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    let change = store.queue_delete(s.event, ChangeScope::None).unwrap();
    s.fake.push_write(Err(ProviderError::CalendarGone));
    s.engine.push_all();
    let change = store.pending_change(change).unwrap().unwrap();
    assert_eq!(change.state, ChangeState::Failed);
    assert!(change.error.is_some());
    // The event is shown again, since it was not deleted.
    assert!(store.event(s.event).unwrap().is_some());
}

#[test]
fn network_errors_keep_the_row_queued_and_stop_in_order() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    let first = store
        .queue_update(s.event, ChangeScope::None, &draft("Moved"))
        .unwrap();
    let second = store.queue_create(s.calendar, &draft("New")).unwrap().1;
    s.fake
        .push_write(Err(ProviderError::Offline("no route".into())));

    assert!(matches!(
        s.engine.push_account(s.account),
        Err(ProviderError::Offline(_))
    ));
    assert_eq!(s.fake.writes().len(), 1, "later changes wait for the first");
    for id in [first, second] {
        assert_eq!(
            store.pending_change(id).unwrap().unwrap().state,
            ChangeState::Queued
        );
    }
    assert_eq!(
        store.event(s.event).unwrap().unwrap().sync_state,
        EventSyncState::Pending
    );

    // The connection is back: both go out in order.
    assert_eq!(s.engine.push_account(s.account), Ok(2));
    assert_eq!(kinds(&s.fake.writes()), vec!["update", "update", "create"]);
}

#[test]
fn a_change_left_sending_by_a_crash_is_sent_again() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    let change = store
        .queue_update(s.event, ChangeScope::None, &draft("Moved"))
        .unwrap();
    store
        .set_change_state(change, ChangeState::Sending, None)
        .unwrap();
    assert_eq!(s.engine.push_account(s.account), Ok(1));
    assert_eq!(store.pending_change(change).unwrap(), None);
}

#[test]
fn each_sync_sends_after_pulling() {
    let s = setup();
    let store = Store::open(&s.path).unwrap();
    store.queue_create(s.calendar, &draft("New")).unwrap();
    s.engine.sync_account(s.account).unwrap();
    assert_eq!(kinds(&s.fake.writes()), vec!["create"]);
    assert!(store.pending_changes(s.account).unwrap().is_empty());
}
