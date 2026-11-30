//! T038: events outside the window are fetched on demand (FR-030, contracts/ipc.md FetchRange).

mod support;

use std::sync::Arc;

use astro_core::ipc::Notice;
use astro_core::model::Provider as ProviderKind;
use astro_core::store::Store;
use astro_daemon::provider::ProviderError;
use astro_daemon::sync::Engine;
use jiff::civil::date;
use jiff::tz::TimeZone;
use support::fake_provider::{FakeProvider, cal, remote};
use support::{Notices, StaticTokens, db_with_account};

fn setup() -> (Engine, Arc<FakeProvider>, Notices, std::path::PathBuf) {
    let (path, _account) = db_with_account(ProviderKind::Microsoft);
    let fake = Arc::new(FakeProvider::with_calendars(vec![cal("work")]));
    let notices = Notices::default();
    let engine = Engine::new(path.clone(), Arc::new(StaticTokens), notices.sink())
        .with_provider(ProviderKind::Microsoft, fake.clone())
        .with_clock(
            Arc::new(|| "2026-12-15T10:00:00Z".parse().unwrap()),
            TimeZone::UTC,
        );
    engine.sync_all();
    notices.take();
    (engine, fake, notices, path)
}

#[test]
fn fetched_events_are_stored_and_announced() {
    let (engine, fake, notices, path) = setup();
    *fake.range.lock().unwrap() = Ok(vec![remote(
        "later",
        "Later",
        "2027-06-10T09:00:00Z",
        "2027-06-10T10:00:00Z",
    )]);
    engine.fetch_range(date(2027, 6, 1), date(2027, 7, 1));
    let store = Store::open(&path).unwrap();
    let events = store
        .events_in_period(date(2027, 6, 1), date(2027, 7, 1), &TimeZone::UTC)
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].title, "Later");
    let notices = notices.take();
    assert!(notices.contains(&Notice::DataChanged));
    assert_eq!(
        notices.last(),
        Some(&Notice::RangeReady {
            start: date(2027, 6, 1),
            end: date(2027, 7, 1)
        })
    );
}

#[test]
fn offline_gives_range_unavailable() {
    let (engine, fake, notices, _path) = setup();
    *fake.range.lock().unwrap() = Err(ProviderError::Offline("no route".to_owned()));
    engine.fetch_range(date(2027, 6, 1), date(2027, 7, 1));
    assert!(matches!(
        notices.take().last(),
        Some(Notice::RangeUnavailable { .. })
    ));
}

#[test]
fn fetched_events_are_pruned_on_the_next_window_slide() {
    let (engine, fake, _notices, path) = setup();
    *fake.range.lock().unwrap() = Ok(vec![remote(
        "later",
        "Later",
        "2027-06-10T09:00:00Z",
        "2027-06-10T10:00:00Z",
    )]);
    engine.fetch_range(date(2027, 6, 1), date(2027, 7, 1));
    let next_day = Engine::new(
        path.clone(),
        Arc::new(StaticTokens),
        Notices::default().sink(),
    )
    .with_provider(ProviderKind::Microsoft, fake.clone())
    .with_clock(
        Arc::new(|| "2026-12-16T10:00:00Z".parse().unwrap()),
        TimeZone::UTC,
    );
    next_day.sync_all();
    let store = Store::open(&path).unwrap();
    assert!(
        store
            .events_in_period(date(2027, 6, 1), date(2027, 7, 1), &TimeZone::UTC)
            .unwrap()
            .is_empty()
    );
}
