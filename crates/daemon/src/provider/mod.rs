//! The provider abstraction and its errors (contracts/providers.md).

pub mod google;
pub mod msgraph;

use std::fmt;
use std::time::Duration;

use astro_core::model::{
    Attendee, Calendar, ChangeScope, Event, EventDraft, EventSnapshot, EventTime, NewCalendar,
    NewEvent, Response,
};
use jiff::civil::Date;
use jiff::tz::TimeZone;

/// The local window: today − 3 months to today + 3 months (FR-030).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub start: Date,
    pub end: Date,
}

/// An event as the provider reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEvent {
    pub event: NewEvent,
    pub attendees: Vec<Attendee>,
}

impl RemoteEvent {
    /// The stored form: PendingChange.base_snapshot and Conflict.remote_snapshot.
    pub fn snapshot(&self) -> EventSnapshot {
        EventSnapshot {
            event: self.event.clone(),
            attendees: self.attendees.clone(),
        }
    }
}

/// The local rows a write refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The row the user changed.
    pub event: Event,
    /// Its series master, for "this and following" and "entire series".
    pub master: Option<Event>,
    /// The attendees as stored before the change.
    pub attendees: Vec<Attendee>,
    /// The version the change is based on, for `If-Match`.
    pub etag: Option<String>,
}

impl Target {
    /// The remote id of the series master.
    pub fn master_id(&self) -> Result<&str, ProviderError> {
        self.event
            .series_remote_id
            .as_deref()
            .ok_or_else(|| ProviderError::Other("the event is not part of a series".into()))
    }

    /// The stored master, needed to split a series.
    pub fn master(&self) -> Result<&Event, ProviderError> {
        self.master
            .as_ref()
            .ok_or_else(|| ProviderError::Other("the series is not stored locally".into()))
    }

    /// Whether the draft lists other people than the stored invitees (FR-020).
    pub fn attendees_changed(&self, draft: &EventDraft) -> bool {
        let normalise = |emails: Vec<String>| {
            let mut emails: Vec<String> = emails.into_iter().map(|e| e.to_lowercase()).collect();
            emails.sort();
            emails.dedup();
            emails
        };
        let stored = self
            .attendees
            .iter()
            .filter(|a| !a.is_self && !a.is_organizer)
            .map(|a| a.email.clone())
            .collect();
        normalise(stored) != normalise(draft.attendees.clone())
    }
}

/// One change to send (contracts/providers.md, research R10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Create {
        draft: EventDraft,
    },
    Update {
        target: Target,
        scope: ChangeScope,
        draft: EventDraft,
    },
    Delete {
        target: Target,
        scope: ChangeScope,
    },
    /// Accept or decline an invitation (FR-019). `self_email` is the user's own attendee entry.
    Respond {
        target: Target,
        response: Response,
        self_email: String,
    },
}

/// The zone a draft's times are written in.
pub fn draft_zone(draft: &EventDraft) -> TimeZone {
    draft
        .time_zone
        .as_deref()
        .and_then(|name| TimeZone::get(name).ok())
        .unwrap_or(TimeZone::UTC)
}

/// The zone of a stored event, for dates of its series.
pub fn event_zone(event: &Event) -> TimeZone {
    event
        .time_zone
        .as_deref()
        .and_then(|name| TimeZone::get(name).ok())
        .unwrap_or(TimeZone::UTC)
}

/// The local day of an event time.
pub fn day_of(time: &EventTime, tz: &TimeZone) -> Date {
    match time {
        EventTime::Date(day) => *day,
        EventTime::At(ts) => ts.to_zoned_datetime(tz.clone()).date(),
    }
}

/// "Entire series" from one occurrence: the master's times moved by the same amount as the
/// occurrence, with the new length. `None` when the kinds of time differ.
pub fn shifted_series_times(
    draft: &EventDraft,
    occurrence: &Event,
    master: &Event,
) -> Option<(EventTime, EventTime)> {
    match (draft.start, draft.end, occurrence.start, master.start) {
        (EventTime::At(s), EventTime::At(e), EventTime::At(old), EventTime::At(m)) => {
            let start = m.checked_add(s.duration_since(old)).ok()?;
            let end = start.checked_add(e.duration_since(s)).ok()?;
            Some((EventTime::At(start), EventTime::At(end)))
        }
        (EventTime::Date(s), EventTime::Date(e), EventTime::Date(old), EventTime::Date(m)) => {
            let start = m.checked_add(old.until(s).ok()?).ok()?;
            let end = start.checked_add(s.until(e).ok()?).ok()?;
            Some((EventTime::Date(start), EventTime::Date(end)))
        }
        _ => None,
    }
}

/// The result of one `sync_events` call, all pages included.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncBatch {
    pub upserts: Vec<RemoteEvent>,
    /// Remote ids that were deleted or cancelled.
    pub deletes: Vec<String>,
    /// The cursor for the next call (Graph delta link, Google sync token).
    pub cursor: Option<String>,
    /// True when `upserts` is the complete content of the calendar for the window.
    pub full: bool,
    /// Series whose occurrences in the window are complete in `upserts`; stored occurrences of
    /// these series that are not in `upserts` are gone (Google `instances`, research R8).
    pub series_refreshed: Vec<String>,
}

/// Whether an event intersects the window.
pub fn in_window(event: &NewEvent, window: Window) -> bool {
    use astro_core::model::EventTime;
    use jiff::tz::TimeZone;
    match (&event.start, &event.end) {
        (EventTime::Date(s), EventTime::Date(e)) => *s < window.end && *e > window.start,
        (EventTime::At(s), EventTime::At(e)) => {
            let to_ts = |d: Date| {
                TimeZone::UTC
                    .to_timestamp(d.to_datetime(jiff::civil::Time::midnight()))
                    .ok()
            };
            match (to_ts(window.start), to_ts(window.end)) {
                (Some(ws), Some(we)) => *s < we && *e >= ws,
                _ => true,
            }
        }
        _ => true,
    }
}

/// One calendar service (Microsoft Graph or Google Calendar).
pub trait Provider: Send + Sync {
    fn list_calendars(&self, token: &str) -> Result<Vec<NewCalendar>, ProviderError>;

    /// Changes since `cursor`, or everything in `window` when `cursor` is `None`.
    fn sync_events(
        &self,
        token: &str,
        calendar: &Calendar,
        window: Window,
        cursor: Option<&str>,
    ) -> Result<SyncBatch, ProviderError>;

    /// Events in `[start, end)`, for periods outside the window (FR-030).
    fn fetch_range(
        &self,
        token: &str,
        calendar: &Calendar,
        start: Date,
        end: Date,
    ) -> Result<Vec<RemoteEvent>, ProviderError>;

    /// The current version of one event; `None` if it was deleted.
    fn get_event(
        &self,
        token: &str,
        calendar: &Calendar,
        remote_id: &str,
    ) -> Result<Option<RemoteEvent>, ProviderError>;

    /// Sends one change. Returns the provider's version of the written event when it reports
    /// one: the new event, the updated event or master, or the new series of a split.
    /// Deleting an event that is already gone succeeds.
    fn write(
        &self,
        token: &str,
        calendar: &Calendar,
        write: &Write,
    ) -> Result<Option<RemoteEvent>, ProviderError>;
}

/// Provider errors after mapping HTTP responses (contracts/providers.md "Error mapping").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// 401 after a refresh, or `invalid_grant`: the user must sign in again.
    AuthExpired,
    /// The organisation requires administrator approval.
    ConsentRequired(String),
    /// 403 on a write (read-only calendar) or other permission problem.
    Forbidden(String),
    /// 404.
    NotFound,
    /// The calendar no longer exists.
    CalendarGone,
    /// The sync cursor expired; a full re-sync is needed.
    CursorExpired,
    /// 412: the event changed since the base version.
    PreconditionFailed,
    /// 429, Google rate limits, 5xx.
    Retryable { retry_after: Option<Duration> },
    /// The network is unreachable.
    Offline(String),
    /// Anything else.
    Other(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::AuthExpired => f.write_str("sign-in expired"),
            ProviderError::ConsentRequired(d) => write!(f, "administrator approval required: {d}"),
            ProviderError::Forbidden(d) => write!(f, "not allowed: {d}"),
            ProviderError::NotFound => f.write_str("not found"),
            ProviderError::CalendarGone => f.write_str("the calendar no longer exists"),
            ProviderError::CursorExpired => f.write_str("sync state expired"),
            ProviderError::PreconditionFailed => f.write_str("the event changed on the server"),
            ProviderError::Retryable { .. } => f.write_str("the service is busy; will retry"),
            ProviderError::Offline(d) => write!(f, "offline: {d}"),
            ProviderError::Other(d) => f.write_str(d),
        }
    }
}

impl std::error::Error for ProviderError {}
