//! Domain types and validation rules (data-model.md).

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

/// Errors from validation rules in data-model.md.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    UnknownValue { kind: &'static str, value: String },
    EndNotAfterStart,
    AllDayMismatch,
    UnknownTimeZone(String),
    InvalidEmail(String),
    InvalidColor(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::UnknownValue { kind, value } => write!(f, "unknown {kind}: {value}"),
            ModelError::EndNotAfterStart => f.write_str("event end must be after its start"),
            ModelError::AllDayMismatch => {
                f.write_str("all-day events need dates, timed events need instants")
            }
            ModelError::UnknownTimeZone(tz) => write!(f, "unknown time zone: {tz}"),
            ModelError::InvalidEmail(email) => write!(f, "invalid email address: {email}"),
            ModelError::InvalidColor(color) => write!(f, "invalid color (need #rrggbb): {color}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// Declares a string-backed enum with `as_ref`, `FromStr`, `Display` and serde in snake_case.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = ModelError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                match value {
                    $($text => Ok($name::$variant),)+
                    _ => Err(ModelError::UnknownValue {
                        kind: stringify!($name),
                        value: value.to_owned(),
                    }),
                }
            }
        }
    };
}

string_enum!(
    /// Account.provider
    Provider { Microsoft => "microsoft", Google => "google" }
);
string_enum!(
    /// Account.kind (Microsoft only)
    AccountKind { Work => "work", Personal => "personal" }
);
string_enum!(
    /// Account.status
    AccountStatus {
        Active => "active",
        ReauthRequired => "reauth_required",
        ConsentRequired => "consent_required",
    }
);
string_enum!(
    /// Event.kind
    EventKind {
        Single => "single",
        Occurrence => "occurrence",
        Exception => "exception",
        Master => "master",
    }
);
string_enum!(
    /// Event.my_response and Attendee.response
    Response {
        None => "none",
        Accepted => "accepted",
        Declined => "declined",
        Tentative => "tentative",
        NeedsAction => "needs_action",
        Organizer => "organizer",
    }
);
string_enum!(
    /// Event.sync_state
    EventSyncState { Synced => "synced", Pending => "pending", Conflict => "conflict" }
);
string_enum!(
    /// PendingChange.op
    ChangeOp { Create => "create", Update => "update", Delete => "delete", Respond => "respond" }
);
string_enum!(
    /// PendingChange.scope
    ChangeScope { None => "none", This => "this", Following => "following", Series => "series" }
);
string_enum!(
    /// PendingChange.state
    ChangeState { Queued => "queued", Sending => "sending", Conflict => "conflict", Failed => "failed" }
);
string_enum!(
    /// Setting.language (FR-040)
    Language { En => "en", Uk => "uk" }
);

impl Language {
    /// The language for a system locale such as `uk-UA` or `uk_UA.UTF-8`; English when the
    /// locale is unknown or unsupported (FR-040).
    pub fn from_locale(locale: Option<&str>) -> Language {
        let primary = locale
            .and_then(|l| l.split(['-', '_', '.', '@']).next())
            .unwrap_or("");
        if primary.eq_ignore_ascii_case("uk") {
            Language::Uk
        } else {
            Language::En
        }
    }
}

string_enum!(
    /// Setting.time_format (FR-041)
    TimeFormat { H12 => "h12", H24 => "h24" }
);
string_enum!(
    /// Setting.last_view (FR-042)
    ViewKind { Day => "day", Week => "week", Month => "month", Agenda => "agenda" }
);

/// Event.start / Event.end: a UTC instant for timed events, a civil date for all-day events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EventTime {
    At(Timestamp),
    Date(Date),
}

impl EventTime {
    /// Storage form: `YYYY-MM-DDTHH:MM:SSZ` for instants (sortable), `YYYY-MM-DD` for dates.
    pub fn to_db(&self) -> String {
        match self {
            EventTime::At(ts) => format_instant(*ts),
            EventTime::Date(date) => date.to_string(),
        }
    }

    pub fn from_db(text: &str) -> Result<EventTime, ModelError> {
        let unknown = || ModelError::UnknownValue {
            kind: "EventTime",
            value: text.to_owned(),
        };
        if text.len() == 10 {
            text.parse::<Date>()
                .map(EventTime::Date)
                .map_err(|_| unknown())
        } else {
            text.parse::<Timestamp>()
                .map(EventTime::At)
                .map_err(|_| unknown())
        }
    }
}

/// Formats an instant with whole seconds in UTC so that text order equals time order.
pub fn format_instant(ts: Timestamp) -> String {
    ts.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// The local copy's window for a given local day: `[today − 3 months, today + 3 months)`
/// (FR-030). The daemon syncs it; the app asks for `FetchRange` outside it.
pub fn cache_window(today: Date) -> (Date, Date) {
    use jiff::ToSpan;
    (
        today.checked_sub(3.months()).unwrap_or(today),
        today.checked_add(3.months()).unwrap_or(today),
    )
}

/// Validation of Event.start / Event.end against Event.all_day.
pub fn validate_event_times(
    all_day: bool,
    start: &EventTime,
    end: &EventTime,
) -> Result<(), ModelError> {
    match (all_day, start, end) {
        // Zero-length timed events exist in Outlook and Google (plan.md Deviations).
        (false, EventTime::At(s), EventTime::At(e)) => {
            if e >= s {
                Ok(())
            } else {
                Err(ModelError::EndNotAfterStart)
            }
        }
        (true, EventTime::Date(s), EventTime::Date(e)) => {
            if e > s {
                Ok(())
            } else {
                Err(ModelError::EndNotAfterStart)
            }
        }
        _ => Err(ModelError::AllDayMismatch),
    }
}

/// Event.time_zone must be a known IANA name or absent.
pub fn validate_time_zone(name: Option<&str>) -> Result<(), ModelError> {
    match name {
        None => Ok(()),
        Some(name) => jiff::tz::TimeZone::get(name)
            .map(|_| ())
            .map_err(|_| ModelError::UnknownTimeZone(name.to_owned())),
    }
}

/// Attendee.email must contain `@`; the provider validates the rest.
pub fn validate_email(email: &str) -> Result<(), ModelError> {
    if email.contains('@') {
        Ok(())
    } else {
        Err(ModelError::InvalidEmail(email.to_owned()))
    }
}

/// Calendar.provider_color and Calendar.color_override are `#rrggbb`.
pub fn validate_color(color: &str) -> Result<(), ModelError> {
    let bytes = color.as_bytes();
    if bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        Ok(())
    } else {
        Err(ModelError::InvalidColor(color.to_owned()))
    }
}

/// The color a calendar is drawn with: the override if set, else the provider color.
pub fn effective_color<'a>(provider_color: &'a str, color_override: Option<&'a str>) -> &'a str {
    color_override.unwrap_or(provider_color)
}

/// Input for a new Account row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAccount {
    pub provider: Provider,
    pub kind: Option<AccountKind>,
    pub remote_user_id: String,
    pub email: String,
    pub display_name: String,
}

/// A stored Account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub provider: Provider,
    pub kind: Option<AccountKind>,
    pub remote_user_id: String,
    pub email: String,
    pub display_name: String,
    pub status: AccountStatus,
    pub status_detail: Option<String>,
    pub created_at: Timestamp,
}

/// Provider data for a Calendar row; local fields (visibility, override, cursor) are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCalendar {
    pub remote_id: String,
    pub name: String,
    pub provider_color: String,
    pub writable: bool,
    /// Google `defaultReminders` as minutes before start.
    pub default_reminders: Option<Vec<i64>>,
}

/// A stored Calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calendar {
    pub id: i64,
    pub account_id: i64,
    pub remote_id: String,
    pub name: String,
    pub provider_color: String,
    pub color_override: Option<String>,
    pub visible: bool,
    pub writable: bool,
    pub default_reminders: Option<Vec<i64>>,
    pub sync_cursor: Option<String>,
    pub window_start: Option<Date>,
    pub window_end: Option<Date>,
}

impl Calendar {
    pub fn color(&self) -> &str {
        effective_color(&self.provider_color, self.color_override.as_deref())
    }
}

/// Provider or app data for an Event row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewEvent {
    pub remote_id: Option<String>,
    pub kind: EventKind,
    pub series_remote_id: Option<String>,
    pub original_start: Option<EventTime>,
    pub title: String,
    pub all_day: bool,
    pub start: EventTime,
    pub end: EventTime,
    pub time_zone: Option<String>,
    pub location: String,
    pub description: String,
    /// Graph `recurrence` JSON or Google `RRULE` lines; masters only.
    pub recurrence: Option<String>,
    pub organizer_email: Option<String>,
    pub my_response: Response,
    pub reminder_minutes: Option<Vec<i64>>,
    pub etag: Option<String>,
    pub sync_state: EventSyncState,
}

impl NewEvent {
    /// A timed event with defaults for the optional fields.
    pub fn timed(
        remote_id: Option<String>,
        kind: EventKind,
        title: &str,
        start: EventTime,
        end: EventTime,
    ) -> NewEvent {
        NewEvent {
            remote_id,
            kind,
            series_remote_id: None,
            original_start: None,
            title: title.to_owned(),
            all_day: false,
            start,
            end,
            time_zone: None,
            location: String::new(),
            description: String::new(),
            recurrence: None,
            organizer_email: None,
            my_response: Response::None,
            reminder_minutes: None,
            etag: None,
            sync_state: EventSyncState::Synced,
        }
    }

    /// An all-day event over `[start, end)`.
    pub fn all_day(
        remote_id: Option<String>,
        kind: EventKind,
        title: &str,
        start: Date,
        end: Date,
    ) -> NewEvent {
        NewEvent {
            all_day: true,
            ..NewEvent::timed(
                remote_id,
                kind,
                title,
                EventTime::Date(start),
                EventTime::Date(end),
            )
        }
    }
}

/// A stored Event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: i64,
    pub calendar_id: i64,
    pub remote_id: Option<String>,
    pub kind: EventKind,
    pub series_remote_id: Option<String>,
    pub original_start: Option<EventTime>,
    pub title: String,
    pub all_day: bool,
    pub start: EventTime,
    pub end: EventTime,
    pub time_zone: Option<String>,
    pub location: String,
    pub description: String,
    pub recurrence: Option<String>,
    pub organizer_email: Option<String>,
    pub my_response: Response,
    pub reminder_minutes: Option<Vec<i64>>,
    pub etag: Option<String>,
    pub sync_state: EventSyncState,
}

/// An Attendee of an event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attendee {
    pub email: String,
    pub name: Option<String>,
    pub response: Response,
    pub is_self: bool,
    pub is_organizer: bool,
}

/// SyncState of one account.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncState {
    pub last_attempt_at: Option<Timestamp>,
    pub last_success_at: Option<Timestamp>,
    pub last_error: Option<String>,
    pub in_progress: bool,
}
