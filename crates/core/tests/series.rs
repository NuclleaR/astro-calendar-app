//! T056: FR-037, a "this and following" or "entire series" change on a series whose later
//! occurrences were changed individually needs the user's confirmation.

mod common;

use astro_core::model::{ChangeScope, EventKind, EventTime, NewEvent};
use astro_core::store::Store;
use common::{calendar, ms_account, open_temp};
use jiff::Timestamp;

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

fn member(store: &Store, cal: i64, remote_id: &str, kind: EventKind, day: u8) -> i64 {
    let start = format!("2026-12-{day:02}T09:00:00Z");
    let end = format!("2026-12-{day:02}T10:00:00Z");
    let mut event = NewEvent::timed(
        Some(remote_id.to_owned()),
        kind,
        "Weekly",
        at(&start),
        at(&end),
    );
    if kind != EventKind::Master {
        event.series_remote_id = Some("series".to_owned());
        event.original_start = Some(at(&start));
    }
    store.upsert_event(cal, &event).unwrap()
}

/// A weekly series: master, occurrences on the 1st, 8th and 22nd, and an exception on the
/// 15th. Returns (store, occurrence ids by day).
fn series_with_exception_on_15th() -> (Store, [i64; 4]) {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let cal = store.upsert_calendar(account, &calendar("c")).unwrap();
    member(&store, cal, "series", EventKind::Master, 1);
    let first = member(&store, cal, "o1", EventKind::Occurrence, 1);
    let second = member(&store, cal, "o8", EventKind::Occurrence, 8);
    let changed = member(&store, cal, "o15", EventKind::Exception, 15);
    let last = member(&store, cal, "o22", EventKind::Occurrence, 22);
    (store, [first, second, changed, last])
}

#[test]
fn following_before_a_changed_occurrence_needs_confirmation() {
    let (store, [first, second, _, _]) = series_with_exception_on_15th();
    assert!(
        store
            .needs_series_confirmation(first, ChangeScope::Following)
            .unwrap()
    );
    assert!(
        store
            .needs_series_confirmation(second, ChangeScope::Following)
            .unwrap()
    );
}

#[test]
fn entire_series_with_a_changed_occurrence_needs_confirmation() {
    let (store, [_, _, _, last]) = series_with_exception_on_15th();
    // Replacing the whole series drops the changed occurrence even when it lies earlier.
    assert!(
        store
            .needs_series_confirmation(last, ChangeScope::Series)
            .unwrap()
    );
}

#[test]
fn following_after_the_last_changed_occurrence_needs_none() {
    let (store, [_, _, changed, last]) = series_with_exception_on_15th();
    assert!(
        !store
            .needs_series_confirmation(last, ChangeScope::Following)
            .unwrap()
    );
    // The changed occurrence itself is the one being edited: nothing else is lost.
    assert!(
        !store
            .needs_series_confirmation(changed, ChangeScope::Following)
            .unwrap()
    );
}

#[test]
fn this_occurrence_never_needs_confirmation() {
    let (store, [first, ..]) = series_with_exception_on_15th();
    assert!(
        !store
            .needs_series_confirmation(first, ChangeScope::This)
            .unwrap()
    );
}

#[test]
fn a_series_without_changed_occurrences_needs_none() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let cal = store.upsert_calendar(account, &calendar("c")).unwrap();
    member(&store, cal, "series", EventKind::Master, 1);
    let first = member(&store, cal, "o1", EventKind::Occurrence, 1);
    member(&store, cal, "o8", EventKind::Occurrence, 8);
    for scope in [ChangeScope::Following, ChangeScope::Series] {
        assert!(!store.needs_series_confirmation(first, scope).unwrap());
    }
}

#[test]
fn exceptions_of_other_series_do_not_count() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let cal = store.upsert_calendar(account, &calendar("c")).unwrap();
    let first = member(&store, cal, "o1", EventKind::Occurrence, 1);
    let mut other = NewEvent::timed(
        Some("x15".to_owned()),
        EventKind::Exception,
        "Other",
        at("2026-12-15T09:00:00Z"),
        at("2026-12-15T10:00:00Z"),
    );
    other.series_remote_id = Some("other-series".to_owned());
    store.upsert_event(cal, &other).unwrap();
    assert!(
        !store
            .needs_series_confirmation(first, ChangeScope::Series)
            .unwrap()
    );
}
