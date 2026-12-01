//! T074: reminder times, delivery once, hidden calendars and missed reminders (FR-029,
//! FR-036, research R11).

mod support;

use std::sync::{Arc, Mutex};

use astro_core::model::{EventKind, EventTime, NewEvent};
use astro_core::store::Store;
use astro_daemon::reminders::{Notifier, Reminder, Reminders, fire_times};
use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;
use support::fake_provider::cal;
use support::{db_with_account, temp_dir};

fn ts(text: &str) -> Timestamp {
    text.parse().unwrap()
}

/// Records what would be shown.
#[derive(Clone, Default)]
struct Shown(Arc<Mutex<Vec<Reminder>>>);

impl Notifier for Shown {
    fn show(&self, reminder: &Reminder) -> Result<(), String> {
        self.0.lock().unwrap().push(reminder.clone());
        Ok(())
    }
}

impl Shown {
    fn titles(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.title.clone())
            .collect()
    }
}

struct Setup {
    store: Store,
    calendar: i64,
    hidden: i64,
    shown: Shown,
    reminders: Reminders,
}

fn setup() -> Setup {
    let (path, account) = db_with_account(astro_core::model::Provider::Microsoft);
    let store = Store::open(&path).unwrap();
    let calendar = store.upsert_calendar(account, &cal("work")).unwrap();
    let hidden = store.upsert_calendar(account, &cal("hidden")).unwrap();
    store.set_calendar_visible(hidden, false).unwrap();
    let shown = Shown::default();
    let reminders = Reminders::new(Arc::new(shown.clone()), TimeZone::UTC);
    Setup {
        store,
        calendar,
        hidden,
        shown,
        reminders,
    }
}

fn timed(remote_id: &str, start: &str, minutes: &[i64]) -> NewEvent {
    let start = ts(start);
    let mut event = NewEvent::timed(
        Some(remote_id.to_owned()),
        EventKind::Single,
        remote_id,
        EventTime::At(start),
        EventTime::At(
            start
                .checked_add(jiff::SignedDuration::from_hours(1))
                .unwrap(),
        ),
    );
    event.reminder_minutes = Some(minutes.to_vec());
    event
}

#[test]
fn fire_times_come_from_the_start_and_the_minutes() {
    let s = setup();
    let id = s
        .store
        .upsert_event(s.calendar, &timed("a", "2026-12-10T09:00:00Z", &[15, 60]))
        .unwrap();
    let event = s.store.event(id).unwrap().unwrap();
    let mut times = fire_times(&event, &TimeZone::UTC);
    times.sort();
    assert_eq!(
        times,
        vec![ts("2026-12-10T08:00:00Z"), ts("2026-12-10T08:45:00Z")]
    );

    // All-day events count from midnight in the computer's zone.
    let mut day = NewEvent::all_day(
        Some("d".to_owned()),
        EventKind::Single,
        "Day",
        date(2026, 12, 10),
        date(2026, 12, 11),
    );
    day.reminder_minutes = Some(vec![15 * 60]);
    let id = s.store.upsert_event(s.calendar, &day).unwrap();
    let event = s.store.event(id).unwrap().unwrap();
    let kyiv = TimeZone::get("Europe/Kyiv").unwrap();
    assert_eq!(fire_times(&event, &kyiv), vec![ts("2026-12-09T07:00:00Z")]);
}

#[test]
fn a_due_reminder_is_shown_once() {
    let s = setup();
    s.store
        .upsert_event(s.calendar, &timed("a", "2026-12-10T09:00:00Z", &[15]))
        .unwrap();
    s.reminders
        .scan(&s.store, ts("2026-12-10T08:00:00Z"))
        .unwrap();
    assert!(s.shown.titles().is_empty(), "not yet");

    s.reminders
        .scan(&s.store, ts("2026-12-10T08:46:00Z"))
        .unwrap();
    s.reminders
        .scan(&s.store, ts("2026-12-10T08:50:00Z"))
        .unwrap();
    assert_eq!(s.shown.titles(), vec!["a"]);
}

#[test]
fn hidden_calendars_produce_no_reminders() {
    let s = setup();
    s.store
        .upsert_event(s.hidden, &timed("h", "2026-12-10T09:00:00Z", &[15]))
        .unwrap();
    s.reminders
        .scan(&s.store, ts("2026-12-10T08:00:00Z"))
        .unwrap();
    let next = s
        .reminders
        .scan(&s.store, ts("2026-12-10T08:50:00Z"))
        .unwrap();
    assert!(s.shown.titles().is_empty());
    assert_eq!(next, None);
}

#[test]
fn reminders_missed_while_asleep_are_shown_without_a_cut_off() {
    let s = setup();
    for (id, day) in [("mon", 7), ("tue", 8), ("wed", 9)] {
        s.store
            .upsert_event(
                s.calendar,
                &timed(id, &format!("2026-12-{day:02}T09:00:00Z"), &[15]),
            )
            .unwrap();
    }
    // The daemon last looked on Sunday, then the computer slept until Thursday.
    s.reminders
        .scan(&s.store, ts("2026-12-06T20:00:00Z"))
        .unwrap();
    s.reminders
        .scan(&s.store, ts("2026-12-10T07:00:00Z"))
        .unwrap();
    let mut titles = s.shown.titles();
    titles.sort();
    assert_eq!(titles, vec!["mon", "tue", "wed"]);
}

#[test]
fn past_reminders_are_not_shown_on_the_first_scan() {
    let s = setup();
    s.store
        .upsert_event(s.calendar, &timed("old", "2026-12-01T09:00:00Z", &[15]))
        .unwrap();
    // Due 5 minutes ago, the event is still ahead: shown.
    s.store
        .upsert_event(s.calendar, &timed("soon", "2026-12-10T09:10:00Z", &[15]))
        .unwrap();
    s.reminders
        .scan(&s.store, ts("2026-12-10T09:00:00Z"))
        .unwrap();
    assert_eq!(s.shown.titles(), vec!["soon"]);
}

#[test]
fn the_scan_time_advances_and_the_next_reminder_is_returned() {
    let s = setup();
    s.store
        .upsert_event(s.calendar, &timed("a", "2026-12-10T09:00:00Z", &[15]))
        .unwrap();
    s.store
        .upsert_event(s.calendar, &timed("b", "2026-12-11T09:00:00Z", &[30]))
        .unwrap();
    let next = s
        .reminders
        .scan(&s.store, ts("2026-12-10T08:00:00Z"))
        .unwrap();
    assert_eq!(next, Some(ts("2026-12-10T08:45:00Z")));
    assert_eq!(
        s.store.last_reminder_scan_at().unwrap(),
        Some(ts("2026-12-10T08:00:00Z"))
    );
    let next = s
        .reminders
        .scan(&s.store, ts("2026-12-10T08:45:00Z"))
        .unwrap();
    assert_eq!(next, Some(ts("2026-12-11T08:30:00Z")));
    assert_eq!(
        s.store.last_reminder_scan_at().unwrap(),
        Some(ts("2026-12-10T08:45:00Z"))
    );
}

#[test]
fn a_failed_notification_is_tried_again() {
    struct Failing(Mutex<u32>);
    impl Notifier for Failing {
        fn show(&self, _: &Reminder) -> Result<(), String> {
            let mut calls = self.0.lock().unwrap();
            *calls += 1;
            if *calls == 1 {
                Err("no notification service".into())
            } else {
                Ok(())
            }
        }
    }
    let path = temp_dir().join("astro.db");
    let store = Store::open(&path).unwrap();
    let account = store
        .insert_account(&astro_core::model::NewAccount {
            provider: astro_core::model::Provider::Google,
            kind: None,
            remote_user_id: "me".to_owned(),
            email: "me@gmail.com".to_owned(),
            display_name: "Me".to_owned(),
        })
        .unwrap();
    let calendar = store.upsert_calendar(account, &cal("c")).unwrap();
    store
        .upsert_event(calendar, &timed("a", "2026-12-10T09:00:00Z", &[15]))
        .unwrap();
    let notifier = Arc::new(Failing(Mutex::new(0)));
    let reminders = Reminders::new(notifier.clone(), TimeZone::UTC);
    reminders.scan(&store, ts("2026-12-10T08:00:00Z")).unwrap();
    reminders.scan(&store, ts("2026-12-10T08:46:00Z")).unwrap();
    reminders.scan(&store, ts("2026-12-10T08:47:00Z")).unwrap();
    reminders.scan(&store, ts("2026-12-10T08:48:00Z")).unwrap();
    assert_eq!(*notifier.0.lock().unwrap(), 2, "once failed, once shown");
}
