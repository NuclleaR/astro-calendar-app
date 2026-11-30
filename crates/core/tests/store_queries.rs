//! T014: read queries, settings and sync state (data-model.md Event, Setting, SyncState).

mod common;

use astro_core::model::{EventKind, EventTime, NewEvent};
use astro_core::store::StoreError;
use common::{calendar, ms_account, open_temp};
use jiff::civil::date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

fn timed(remote_id: &str, kind: EventKind, start: &str, end: &str) -> NewEvent {
    NewEvent::timed(
        Some(remote_id.to_owned()),
        kind,
        remote_id,
        EventTime::At(start.parse::<Timestamp>().unwrap()),
        EventTime::At(end.parse::<Timestamp>().unwrap()),
    )
}

#[test]
fn period_query_returns_visible_non_master_events_that_intersect() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let shown = store.upsert_calendar(account, &calendar("shown")).unwrap();
    let hidden = store.upsert_calendar(account, &calendar("hidden")).unwrap();
    store.set_calendar_visible(hidden, false).unwrap();

    store
        .upsert_event(
            shown,
            &timed(
                "in",
                EventKind::Single,
                "2026-12-01T09:00:00Z",
                "2026-12-01T10:00:00Z",
            ),
        )
        .unwrap();
    store
        .upsert_event(
            shown,
            &timed(
                "master",
                EventKind::Master,
                "2026-12-01T09:00:00Z",
                "2026-12-01T10:00:00Z",
            ),
        )
        .unwrap();
    store
        .upsert_event(
            shown,
            &timed(
                "before",
                EventKind::Single,
                "2026-11-30T09:00:00Z",
                "2026-11-30T10:00:00Z",
            ),
        )
        .unwrap();
    store
        .upsert_event(
            hidden,
            &timed(
                "hidden",
                EventKind::Single,
                "2026-12-01T09:00:00Z",
                "2026-12-01T10:00:00Z",
            ),
        )
        .unwrap();
    store
        .upsert_event(
            shown,
            &NewEvent::all_day(
                Some("allday".to_owned()),
                EventKind::Single,
                "allday",
                date(2026, 12, 1),
                date(2026, 12, 2),
            ),
        )
        .unwrap();

    let events = store
        .events_in_period(date(2026, 12, 1), date(2026, 12, 2), &TimeZone::UTC)
        .unwrap();
    let mut titles: Vec<_> = events.iter().map(|e| e.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, vec!["allday", "in"]);
}

#[test]
fn period_query_uses_the_given_time_zone() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let cal = store.upsert_calendar(account, &calendar("c")).unwrap();
    // 23:30 UTC on Nov 30 is Dec 1 in Kyiv (UTC+2).
    store
        .upsert_event(
            cal,
            &timed(
                "late",
                EventKind::Single,
                "2026-11-30T23:30:00Z",
                "2026-11-30T23:45:00Z",
            ),
        )
        .unwrap();
    let kyiv = TimeZone::get("Europe/Kyiv").unwrap();
    let events = store
        .events_in_period(date(2026, 12, 1), date(2026, 12, 2), &kyiv)
        .unwrap();
    assert_eq!(events.len(), 1);
    let events = store
        .events_in_period(date(2026, 12, 1), date(2026, 12, 2), &TimeZone::UTC)
        .unwrap();
    assert!(events.is_empty());
}

#[test]
fn sync_interval_defaults_to_15_and_rejects_zero() {
    let (store, _) = open_temp();
    assert_eq!(store.sync_interval_minutes().unwrap(), 15);
    store.set_sync_interval_minutes(30).unwrap();
    assert_eq!(store.sync_interval_minutes().unwrap(), 30);
    assert!(matches!(
        store.set_sync_interval_minutes(0),
        Err(StoreError::InvalidSetting(_))
    ));
    assert_eq!(store.sync_interval_minutes().unwrap(), 30);
}

#[test]
fn sync_state_reads_and_writes() {
    let (store, _) = open_temp();
    let account = store.insert_account(&ms_account("u1")).unwrap();
    let state = store.sync_state(account).unwrap();
    assert!(!state.in_progress);
    assert_eq!(state.last_success_at, None);

    let now = Timestamp::from_second(1_800_000_000).unwrap();
    store.mark_sync_started(account, now).unwrap();
    assert!(store.sync_state(account).unwrap().in_progress);

    store
        .mark_sync_finished(account, now + 5.seconds(), Ok(()))
        .unwrap();
    let state = store.sync_state(account).unwrap();
    assert!(!state.in_progress);
    assert_eq!(state.last_success_at, Some(now + 5.seconds()));
    assert_eq!(state.last_error, None);

    store
        .mark_sync_finished(account, now + 10.seconds(), Err("offline"))
        .unwrap();
    let state = store.sync_state(account).unwrap();
    assert_eq!(state.last_success_at, Some(now + 5.seconds()));
    assert_eq!(state.last_error.as_deref(), Some("offline"));
}
