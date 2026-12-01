//! T084: conflicts between unsent changes and changes in the provider (FR-033, research R10).

mod support;

use std::sync::{Arc, Mutex};

use astro_core::ipc::Keep;
use astro_core::model::{
    ChangeScope, ChangeState, EventDraft, EventKind, EventSyncState, EventTime, NewEvent,
    Provider as ProviderKind,
};
use astro_core::store::Store;
use astro_daemon::provider::{ProviderError, RemoteEvent, Write};
use astro_daemon::sync::Engine;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use support::fake_provider::{FakeProvider, batch, cal};
use support::{Notices, StaticTokens, db_with_account};

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

struct Setup {
    engine: Engine,
    fake: Arc<FakeProvider>,
    store: Store,
    account: i64,
    /// A synced event `r1` "Standup" with etag `v0`.
    event: i64,
}

fn standup(title: &str, etag: &str) -> RemoteEvent {
    let mut event = NewEvent::timed(
        Some("r1".to_owned()),
        EventKind::Single,
        title,
        at("2026-12-16T09:00:00Z"),
        at("2026-12-16T09:15:00Z"),
    );
    event.etag = Some(etag.to_owned());
    RemoteEvent {
        event,
        attendees: Vec::new(),
    }
}

fn setup() -> Setup {
    let (path, account) = db_with_account(ProviderKind::Microsoft);
    let store = Store::open(&path).unwrap();
    let calendar = store.upsert_calendar(account, &cal("work")).unwrap();
    let synced = standup("Standup", "v0");
    let event = store
        .apply_remote_event(calendar, &synced.event, &[])
        .unwrap()
        .unwrap();
    let fake = Arc::new(FakeProvider::with_calendars(vec![cal("work")]));
    let now = Arc::new(Mutex::new(
        "2026-12-15T10:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let engine = Engine::new(path, Arc::new(StaticTokens), Notices::default().sink())
        .with_provider(ProviderKind::Microsoft, fake.clone())
        .with_clock(Arc::new(move || *now.lock().unwrap()), TimeZone::UTC);
    Setup {
        engine,
        fake,
        store,
        account,
        event,
    }
}

fn moved() -> EventDraft {
    EventDraft {
        title: "Standup".to_owned(),
        all_day: false,
        start: at("2026-12-16T10:00:00Z"),
        end: at("2026-12-16T10:15:00Z"),
        time_zone: None,
        location: String::new(),
        description: String::new(),
        repeat: None,
        attendees: Vec::new(),
    }
}

fn sent_etags(fake: &FakeProvider) -> Vec<Option<String>> {
    fake.writes()
        .iter()
        .map(|w| match w {
            Write::Update { target, .. } | Write::Delete { target, .. } => target.etag.clone(),
            _ => None,
        })
        .collect()
}

#[test]
fn the_same_etag_means_the_change_is_sent() {
    let s = setup();
    s.fake.set_event("r1", Some(standup("Standup", "v0")));
    s.store
        .queue_update(s.event, ChangeScope::None, &moved())
        .unwrap();
    assert_eq!(s.engine.push_account(s.account), Ok(1));
    assert_eq!(sent_etags(&s.fake), vec![Some("v0".to_owned())]);
}

#[test]
fn a_new_etag_with_the_same_fields_is_sent_on_the_new_version() {
    let s = setup();
    // Graph changes etags without user-visible changes.
    s.fake.set_event("r1", Some(standup("Standup", "v7")));
    s.store
        .queue_update(s.event, ChangeScope::None, &moved())
        .unwrap();
    assert_eq!(s.engine.push_account(s.account), Ok(1));
    assert_eq!(sent_etags(&s.fake), vec![Some("v7".to_owned())]);
}

#[test]
fn different_fields_make_a_conflict_and_nothing_is_sent() {
    let s = setup();
    s.fake
        .set_event("r1", Some(standup("Standup (moved by boss)", "v7")));
    let change = s
        .store
        .queue_update(s.event, ChangeScope::None, &moved())
        .unwrap();
    assert_eq!(s.engine.push_account(s.account), Ok(0));
    assert!(s.fake.writes().is_empty());

    let stored = s.store.pending_change(change).unwrap().unwrap();
    assert_eq!(stored.state, ChangeState::Conflict);
    let conflict = s.store.conflict(change).unwrap().unwrap();
    assert_eq!(conflict.remote_etag.as_deref(), Some("v7"));
    assert_eq!(
        conflict.remote().unwrap().event.title,
        "Standup (moved by boss)"
    );
    let event = s.store.event(s.event).unwrap().unwrap();
    assert_eq!(event.sync_state, EventSyncState::Conflict);
    assert_eq!(
        event.start,
        at("2026-12-16T10:00:00Z"),
        "the user's version stays"
    );
}

#[test]
fn a_deletion_in_the_provider_is_a_conflict_without_a_remote_version() {
    let s = setup();
    s.fake.set_event("r1", None);
    let change = s
        .store
        .queue_update(s.event, ChangeScope::None, &moved())
        .unwrap();
    s.engine.push_account(s.account).unwrap();
    let conflict = s.store.conflict(change).unwrap().unwrap();
    assert_eq!(conflict.remote_snapshot, None);
    assert_eq!(conflict.remote_etag, None);
}

#[test]
fn deleting_what_the_provider_deleted_is_no_conflict() {
    let s = setup();
    s.fake.set_event("r1", None);
    s.store.queue_delete(s.event, ChangeScope::None).unwrap();
    assert_eq!(s.engine.push_account(s.account), Ok(1));
    assert_eq!(s.store.event(s.event).unwrap(), None);
    assert!(s.store.pending_changes(s.account).unwrap().is_empty());
}

#[test]
fn a_412_triggers_fetch_and_compare() {
    let s = setup();
    // The etag still matches, but the event changed when the write arrives.
    s.fake
        .set_event("r1", Some(standup("Renamed meanwhile", "v0")));
    s.fake.push_write(Err(ProviderError::PreconditionFailed));
    let change = s
        .store
        .queue_update(s.event, ChangeScope::None, &moved())
        .unwrap();
    s.engine.push_account(s.account).unwrap();
    assert_eq!(
        s.store.pending_change(change).unwrap().unwrap().state,
        ChangeState::Conflict
    );
}

#[test]
fn keep_mine_rebases_and_sends_the_change() {
    let s = setup();
    s.fake
        .set_event("r1", Some(standup("Standup (moved by boss)", "v7")));
    let change = s
        .store
        .queue_update(s.event, ChangeScope::None, &moved())
        .unwrap();
    s.engine.push_account(s.account).unwrap();

    s.engine.resolve_conflict(change, Keep::Mine).unwrap();
    let stored = s.store.pending_change(change).unwrap();
    // Either still queued on the new base, or already sent on it.
    if let Some(stored) = stored {
        assert_eq!(stored.state, ChangeState::Queued);
        assert_eq!(stored.base_etag.as_deref(), Some("v7"));
        s.engine.push_account(s.account).unwrap();
    }
    assert_eq!(sent_etags(&s.fake), vec![Some("v7".to_owned())]);
    assert!(s.store.pending_changes(s.account).unwrap().is_empty());
    assert_eq!(s.store.conflict(change).unwrap(), None);
}

#[test]
fn keep_theirs_drops_the_change_and_shows_the_provider_version() {
    let s = setup();
    s.fake
        .set_event("r1", Some(standup("Standup (moved by boss)", "v7")));
    let change = s
        .store
        .queue_update(s.event, ChangeScope::None, &moved())
        .unwrap();
    s.engine.push_account(s.account).unwrap();

    s.engine.resolve_conflict(change, Keep::Theirs).unwrap();
    assert!(s.store.pending_changes(s.account).unwrap().is_empty());
    let event = s.store.event(s.event).unwrap().unwrap();
    assert_eq!(event.title, "Standup (moved by boss)");
    assert_eq!(event.start, at("2026-12-16T09:00:00Z"));
    assert_eq!(event.sync_state, EventSyncState::Synced);
    assert!(s.fake.writes().is_empty());
}

#[test]
fn nothing_is_overwritten_before_the_user_chooses() {
    let s = setup();
    s.fake
        .set_event("r1", Some(standup("Standup (moved by boss)", "v7")));
    let change = s
        .store
        .queue_update(s.event, ChangeScope::None, &moved())
        .unwrap();
    s.engine.push_account(s.account).unwrap();
    // The next pull brings the provider's version; the local edit and the change stay.
    s.fake.push(
        "work",
        Ok(batch(
            vec![standup("Standup (moved by boss)", "v7")],
            &[],
            "c1",
            true,
        )),
    );
    s.engine.sync_account(s.account).unwrap();
    let event = s.store.event(s.event).unwrap().unwrap();
    assert_eq!(event.start, at("2026-12-16T10:00:00Z"));
    assert_eq!(event.sync_state, EventSyncState::Conflict);
    assert_eq!(
        s.store.pending_change(change).unwrap().unwrap().state,
        ChangeState::Conflict
    );
    assert!(s.fake.writes().is_empty());
}
