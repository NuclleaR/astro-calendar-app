//! T027: the pull side of the sync engine against the fake provider.

mod support;

use std::sync::{Arc, Mutex};

use astro_core::ipc::Notice;
use astro_core::model::{EventSyncState, Provider as ProviderKind};
use astro_core::store::Store;
use astro_daemon::provider::{ProviderError, Window};
use astro_daemon::sync::Engine;
use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;
use support::fake_provider::{FakeProvider, batch, cal, remote};
use support::{Notices, StaticTokens, db_with_account};

struct Setup {
    engine: Engine,
    fake: Arc<FakeProvider>,
    notices: Notices,
    path: std::path::PathBuf,
    account: i64,
    now: Arc<Mutex<Timestamp>>,
}

fn setup() -> Setup {
    let (path, account) = db_with_account(ProviderKind::Microsoft);
    let fake = Arc::new(FakeProvider::with_calendars(vec![cal("work")]));
    let notices = Notices::default();
    let now = Arc::new(Mutex::new(
        "2026-12-15T10:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let clock_now = Arc::clone(&now);
    let engine = Engine::new(path.clone(), Arc::new(StaticTokens), notices.sink())
        .with_provider(ProviderKind::Microsoft, fake.clone())
        .with_clock(Arc::new(move || *clock_now.lock().unwrap()), TimeZone::UTC);
    Setup {
        engine,
        fake,
        notices,
        path,
        account,
        now,
    }
}

fn titles(path: &std::path::Path) -> Vec<String> {
    let store = Store::open(path).unwrap();
    let mut titles: Vec<String> = store
        .conn()
        .prepare("SELECT title FROM event ORDER BY title")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    titles.sort();
    titles
}

#[test]
fn window_is_today_minus_and_plus_three_months() {
    let s = setup();
    s.engine.sync_account(s.account).unwrap();
    let calls = s.fake.calls();
    assert_eq!(
        calls[0].window,
        Window {
            start: date(2026, 9, 15),
            end: date(2027, 3, 15)
        }
    );
    let store = Store::open(&s.path).unwrap();
    let calendar = &store.calendars().unwrap()[0];
    assert_eq!(calendar.window_start, Some(date(2026, 9, 15)));
    assert_eq!(calendar.window_end, Some(date(2027, 3, 15)));
}

#[test]
fn stored_cursor_is_reused_on_the_same_day() {
    let s = setup();
    s.fake.push("work", Ok(batch(vec![], &[], "c1", true)));
    s.fake.push("work", Ok(batch(vec![], &[], "c2", false)));
    s.engine.sync_account(s.account).unwrap();
    s.engine.sync_account(s.account).unwrap();
    let calls = s.fake.calls();
    assert_eq!(calls[0].cursor, None);
    assert_eq!(calls[1].cursor.as_deref(), Some("c1"));
    let store = Store::open(&s.path).unwrap();
    assert_eq!(
        store.calendars().unwrap()[0].sync_cursor.as_deref(),
        Some("c2")
    );
}

#[test]
fn a_new_local_day_reinitialises_the_cursor() {
    let s = setup();
    s.fake.push("work", Ok(batch(vec![], &[], "c1", true)));
    s.engine.sync_account(s.account).unwrap();
    *s.now.lock().unwrap() = "2026-12-16T00:05:00Z".parse().unwrap();
    s.engine.sync_account(s.account).unwrap();
    let calls = s.fake.calls();
    assert_eq!(calls[1].cursor, None);
    assert_eq!(calls[1].window.start, date(2026, 9, 16));
}

#[test]
fn upserts_and_deletes_reach_the_store() {
    let s = setup();
    s.fake.push(
        "work",
        Ok(batch(
            vec![
                remote("e1", "One", "2026-12-15T09:00:00Z", "2026-12-15T10:00:00Z"),
                remote("e2", "Two", "2026-12-16T09:00:00Z", "2026-12-16T10:00:00Z"),
            ],
            &[],
            "c1",
            true,
        )),
    );
    s.fake.push(
        "work",
        Ok(batch(
            vec![remote(
                "e1",
                "One renamed",
                "2026-12-15T09:00:00Z",
                "2026-12-15T10:00:00Z",
            )],
            &["e2"],
            "c2",
            false,
        )),
    );
    s.engine.sync_account(s.account).unwrap();
    assert_eq!(titles(&s.path), vec!["One", "Two"]);
    s.engine.sync_account(s.account).unwrap();
    assert_eq!(titles(&s.path), vec!["One renamed"]);
}

fn occurrence(
    id: &str,
    title: &str,
    start: &str,
    end: &str,
) -> astro_daemon::provider::RemoteEvent {
    let mut remote = remote(id, title, start, end);
    remote.event.kind = astro_core::model::EventKind::Occurrence;
    remote.event.series_remote_id = Some("m1".to_owned());
    remote
}

#[test]
fn a_refreshed_series_drops_occurrences_it_no_longer_has() {
    let s = setup();
    s.fake.push(
        "work",
        Ok(batch(
            vec![
                occurrence("m1_a", "A", "2026-12-15T09:00:00Z", "2026-12-15T10:00:00Z"),
                occurrence("m1_b", "B", "2026-12-22T09:00:00Z", "2026-12-22T10:00:00Z"),
                remote(
                    "other",
                    "Other",
                    "2026-12-16T09:00:00Z",
                    "2026-12-16T10:00:00Z",
                ),
            ],
            &[],
            "c1",
            true,
        )),
    );
    // The series was shortened: only the first occurrence is left.
    let mut shortened = batch(
        vec![occurrence(
            "m1_a",
            "A",
            "2026-12-15T09:00:00Z",
            "2026-12-15T10:00:00Z",
        )],
        &[],
        "c2",
        false,
    );
    shortened.series_refreshed = vec!["m1".to_owned()];
    s.fake.push("work", Ok(shortened));
    // The master was deleted: none of its occurrences are left.
    let mut deleted = batch(vec![], &["m1"], "c3", false);
    deleted.series_refreshed = vec!["m1".to_owned()];
    s.fake.push("work", Ok(deleted));

    s.engine.sync_account(s.account).unwrap();
    assert_eq!(titles(&s.path), vec!["A", "B", "Other"]);
    s.engine.sync_account(s.account).unwrap();
    assert_eq!(titles(&s.path), vec!["A", "Other"]);
    s.engine.sync_account(s.account).unwrap();
    assert_eq!(titles(&s.path), vec!["Other"]);
}

#[test]
fn a_full_batch_removes_synced_events_it_does_not_contain() {
    let s = setup();
    s.fake.push(
        "work",
        Ok(batch(
            vec![remote(
                "e1",
                "One",
                "2026-12-15T09:00:00Z",
                "2026-12-15T10:00:00Z",
            )],
            &[],
            "c1",
            true,
        )),
    );
    s.engine.sync_account(s.account).unwrap();
    *s.now.lock().unwrap() = "2026-12-16T08:00:00Z".parse().unwrap();
    s.fake.push("work", Ok(batch(vec![], &[], "c2", true)));
    s.engine.sync_account(s.account).unwrap();
    assert!(titles(&s.path).is_empty());
}

#[test]
fn provider_data_does_not_overwrite_a_pending_local_edit() {
    let s = setup();
    s.fake.push(
        "work",
        Ok(batch(
            vec![remote(
                "e1",
                "Server",
                "2026-12-15T09:00:00Z",
                "2026-12-15T10:00:00Z",
            )],
            &[],
            "c1",
            true,
        )),
    );
    s.engine.sync_account(s.account).unwrap();
    {
        let store = Store::open(&s.path).unwrap();
        store
            .conn()
            .execute(
                "UPDATE event SET title = 'Mine', sync_state = ?1",
                [EventSyncState::Pending.as_str()],
            )
            .unwrap();
    }
    s.fake.push(
        "work",
        Ok(batch(
            vec![remote(
                "e1",
                "Server 2",
                "2026-12-15T09:00:00Z",
                "2026-12-15T10:00:00Z",
            )],
            &["e1"],
            "c2",
            false,
        )),
    );
    s.engine.sync_account(s.account).unwrap();
    assert_eq!(titles(&s.path), vec!["Mine"]);
}

#[test]
fn an_expired_cursor_triggers_a_full_resync() {
    let s = setup();
    s.fake.push("work", Ok(batch(vec![], &[], "c1", true)));
    s.fake.push("work", Err(ProviderError::CursorExpired));
    s.fake.push(
        "work",
        Ok(batch(
            vec![remote(
                "e1",
                "Fresh",
                "2026-12-15T09:00:00Z",
                "2026-12-15T10:00:00Z",
            )],
            &[],
            "c3",
            true,
        )),
    );
    s.engine.sync_account(s.account).unwrap();
    s.engine.sync_account(s.account).unwrap();
    let calls = s.fake.calls();
    assert_eq!(calls[1].cursor.as_deref(), Some("c1"));
    assert_eq!(calls[2].cursor, None);
    assert_eq!(titles(&s.path), vec!["Fresh"]);
}

#[test]
fn calendars_that_disappear_are_removed() {
    let s = setup();
    s.engine.sync_account(s.account).unwrap();
    s.fake.set_calendars(Ok(vec![cal("other")]));
    s.engine.sync_account(s.account).unwrap();
    let store = Store::open(&s.path).unwrap();
    let names: Vec<String> = store
        .calendars()
        .unwrap()
        .into_iter()
        .map(|c| c.remote_id)
        .collect();
    assert_eq!(names, vec!["other"]);
}

#[test]
fn sync_state_and_notices_on_success() {
    let s = setup();
    s.fake.push(
        "work",
        Ok(batch(
            vec![remote(
                "e1",
                "One",
                "2026-12-15T09:00:00Z",
                "2026-12-15T10:00:00Z",
            )],
            &[],
            "c1",
            true,
        )),
    );
    s.engine.sync_account(s.account).unwrap();
    let store = Store::open(&s.path).unwrap();
    let state = store.sync_state(s.account).unwrap();
    assert!(!state.in_progress);
    assert_eq!(
        state.last_success_at,
        Some("2026-12-15T10:00:00Z".parse().unwrap())
    );
    assert_eq!(state.last_error, None);
    let notices = s.notices.take();
    assert_eq!(
        notices.first(),
        Some(&Notice::SyncStarted {
            account_id: s.account
        })
    );
    assert!(notices.contains(&Notice::DataChanged));
    assert_eq!(
        notices.last(),
        Some(&Notice::SyncFinished {
            account_id: s.account,
            ok: true,
            error: None
        })
    );
}

#[test]
fn offline_keeps_data_and_reports_failure() {
    let s = setup();
    s.fake.push(
        "work",
        Ok(batch(
            vec![remote(
                "e1",
                "One",
                "2026-12-15T09:00:00Z",
                "2026-12-15T10:00:00Z",
            )],
            &[],
            "c1",
            true,
        )),
    );
    s.engine.sync_account(s.account).unwrap();
    s.notices.take();
    s.fake
        .set_calendars(Err(ProviderError::Offline("no route".to_owned())));
    let result = s.engine.sync_account(s.account);
    assert!(matches!(result, Err(ProviderError::Offline(_))));
    assert_eq!(titles(&s.path), vec!["One"]);
    let store = Store::open(&s.path).unwrap();
    let state = store.sync_state(s.account).unwrap();
    assert!(!state.in_progress);
    assert!(state.last_error.is_some());
    let notices = s.notices.take();
    assert!(matches!(
        notices.last(),
        Some(Notice::SyncFinished { ok: false, .. })
    ));
}

#[test]
fn sync_all_runs_every_account() {
    let s = setup();
    let results = s.engine.sync_all();
    assert_eq!(results.len(), 1);
    assert!(results[0].1.is_ok());
}
