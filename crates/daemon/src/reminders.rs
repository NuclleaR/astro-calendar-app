//! Reminder notifications (FR-029, FR-036, research R11).
//!
//! On every wake the daemon shows each due reminder once: those that came due since the last
//! scan, however long ago that was (the computer slept or was off), and those of events that
//! have not started yet. The first scan after installation shows nothing older.

use std::sync::Arc;

use astro_core::model::{Event, EventTime, TimeFormat};
use astro_core::store::{Store, StoreError};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

/// One notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    pub event_id: i64,
    pub fire_at: Timestamp,
    pub title: String,
    /// The start time and the place, in one line.
    pub body: String,
}

/// Shows notifications: the desktop's notification service in the daemon, a recorder in tests.
pub trait Notifier: Send + Sync {
    fn show(&self, reminder: &Reminder) -> Result<(), String>;
}

/// Desktop notifications through `notify-rust` (libdbus on Linux).
pub struct DesktopNotifier;

impl Notifier for DesktopNotifier {
    fn show(&self, reminder: &Reminder) -> Result<(), String> {
        notify_rust::Notification::new()
            .appname(astro_core::APP_NAME)
            .summary(&reminder.title)
            .body(&reminder.body)
            .icon("x-office-calendar")
            .show()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// The start of an event as an instant: all-day events start at midnight in `tz`.
fn start_instant(event: &Event, tz: &TimeZone) -> Option<Timestamp> {
    match event.start {
        EventTime::At(ts) => Some(ts),
        EventTime::Date(day) => tz
            .to_timestamp(day.to_datetime(jiff::civil::Time::midnight()))
            .ok(),
    }
}

/// When the reminders of an event fire: its start minus each reminder's minutes.
pub fn fire_times(event: &Event, tz: &TimeZone) -> Vec<Timestamp> {
    let Some(start) = start_instant(event, tz) else {
        return Vec::new();
    };
    let mut times: Vec<Timestamp> = event
        .reminder_minutes
        .iter()
        .flatten()
        .filter(|minutes| **minutes >= 0)
        .filter_map(|minutes| start.checked_sub(SignedDuration::from_mins(*minutes)).ok())
        .collect();
    times.sort();
    times.dedup();
    times
}

/// Finds and shows due reminders.
pub struct Reminders {
    notifier: Arc<dyn Notifier>,
    tz: TimeZone,
}

impl Reminders {
    pub fn new(notifier: Arc<dyn Notifier>, tz: TimeZone) -> Reminders {
        Reminders { notifier, tz }
    }

    /// Shows every due reminder once, records the scan time, and returns when the next
    /// reminder fires (the scheduler wakes up then, FR-028).
    pub fn scan(&self, store: &Store, now: Timestamp) -> Result<Option<Timestamp>, StoreError> {
        let since = store.last_reminder_scan_at()?.unwrap_or(now).min(now);
        // A day earlier than needed covers all-day events in any zone.
        let first_day = self
            .tz
            .to_datetime(since)
            .date()
            .yesterday()
            .unwrap_or_else(|_| self.tz.to_datetime(since).date());
        let twelve_hours = uses_12_hours(store);
        let mut next: Option<Timestamp> = None;
        for event in store.reminder_events(first_day)? {
            let started = start_instant(&event, &self.tz).is_none_or(|start| start <= now);
            for fire_at in fire_times(&event, &self.tz) {
                if fire_at > now {
                    next = Some(next.map_or(fire_at, |n| n.min(fire_at)));
                    continue;
                }
                let missed_or_new = fire_at > since || !started;
                if !missed_or_new || store.reminder_delivered(event.id, fire_at)? {
                    continue;
                }
                let reminder = Reminder {
                    event_id: event.id,
                    fire_at,
                    title: if event.title.trim().is_empty() {
                        astro_core::APP_NAME.to_owned()
                    } else {
                        event.title.clone()
                    },
                    body: self.body(&event, twelve_hours),
                };
                match self.notifier.show(&reminder) {
                    Ok(()) => store.mark_reminder_delivered(event.id, fire_at)?,
                    // Shown at the next wake while the event is still ahead.
                    Err(e) => eprintln!("astro-daemon: cannot show a reminder: {e}"),
                }
            }
        }
        store.set_last_reminder_scan_at(now)?;
        Ok(next)
    }

    /// "09:00 · Room 1", or the date for all-day events.
    fn body(&self, event: &Event, twelve_hours: bool) -> String {
        let when = match event.start {
            EventTime::At(ts) => {
                let time = self.tz.to_datetime(ts).time();
                if twelve_hours {
                    let hour = time.hour() % 12;
                    let hour = if hour == 0 { 12 } else { hour };
                    let suffix = if time.hour() < 12 { "AM" } else { "PM" };
                    format!("{hour}:{:02} {suffix}", time.minute())
                } else {
                    format!("{:02}:{:02}", time.hour(), time.minute())
                }
            }
            EventTime::Date(day) => day.to_string(),
        };
        if event.location.trim().is_empty() {
            when
        } else {
            format!("{when} · {}", event.location.trim())
        }
    }
}

/// The time format setting, else the default of the language (FR-041).
fn uses_12_hours(store: &Store) -> bool {
    match store.time_format().ok().flatten() {
        Some(format) => format == TimeFormat::H12,
        None => {
            let language = store
                .language()
                .ok()
                .flatten()
                .unwrap_or_else(system_language);
            language == astro_core::model::Language::En
        }
    }
}

#[cfg(target_os = "linux")]
fn system_language() -> astro_core::model::Language {
    crate::tray::system_language()
}

#[cfg(not(target_os = "linux"))]
fn system_language() -> astro_core::model::Language {
    astro_core::model::Language::En
}
