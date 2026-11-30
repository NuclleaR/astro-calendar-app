//! The provider abstraction and its errors (contracts/providers.md).

pub mod google;
pub mod msgraph;

use std::fmt;
use std::time::Duration;

use astro_core::model::{Attendee, Calendar, NewCalendar, NewEvent};
use jiff::civil::Date;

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
