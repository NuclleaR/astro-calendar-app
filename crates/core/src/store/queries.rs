//! Reads and writes on the store (data-model.md).

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use rusqlite::{OptionalExtension, Row, params};

use super::{Result, Store, StoreError};
use crate::model::{
    Account, Calendar, Event, EventTime, Language, NewAccount, NewCalendar, NewEvent, SyncState,
    TimeFormat, ViewKind, format_instant, validate_color, validate_event_times, validate_time_zone,
};

const SYNC_INTERVAL_KEY: &str = "sync_interval_minutes";
/// FR-023: the default sync interval.
pub const DEFAULT_SYNC_INTERVAL_MINUTES: u32 = 15;
const LANGUAGE_KEY: &str = "language";
const TIME_FORMAT_KEY: &str = "time_format";
const WEEK_START_KEY: &str = "week_start";
const LAST_VIEW_KEY: &str = "last_view";
/// FR-041: the default first day of the week.
pub const DEFAULT_WEEK_START: Weekday = Weekday::Monday;

const WEEKDAYS: [(Weekday, &str); 7] = [
    (Weekday::Monday, "monday"),
    (Weekday::Tuesday, "tuesday"),
    (Weekday::Wednesday, "wednesday"),
    (Weekday::Thursday, "thursday"),
    (Weekday::Friday, "friday"),
    (Weekday::Saturday, "saturday"),
    (Weekday::Sunday, "sunday"),
];

fn parse_ts(text: Option<String>) -> Option<Timestamp> {
    text.and_then(|t| t.parse().ok())
}

fn parse_date(text: Option<String>) -> Option<Date> {
    text.and_then(|t| t.parse().ok())
}

fn parse_minutes(text: Option<String>) -> Option<Vec<i64>> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

fn minutes_json(minutes: &Option<Vec<i64>>) -> Option<String> {
    minutes
        .as_ref()
        .map(|m| serde_json::to_string(m).expect("integers serialise"))
}

/// Maps a text column holding an enum value.
fn enum_col<T: std::str::FromStr>(row: &Row<'_>, index: &str) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    text.parse().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("unexpected value {text} in {index}").into(),
        )
    })
}

fn opt_enum_col<T: std::str::FromStr>(row: &Row<'_>, index: &str) -> rusqlite::Result<Option<T>> {
    let text: Option<String> = row.get(index)?;
    Ok(text.and_then(|t| t.parse().ok()))
}

fn time_col(row: &Row<'_>, index: &str) -> rusqlite::Result<EventTime> {
    let text: String = row.get(index)?;
    EventTime::from_db(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
    })
}

fn row_to_account(row: &Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get("id")?,
        provider: enum_col(row, "provider")?,
        kind: opt_enum_col(row, "kind")?,
        remote_user_id: row.get("remote_user_id")?,
        email: row.get("email")?,
        display_name: row.get("display_name")?,
        status: enum_col(row, "status")?,
        status_detail: row.get("status_detail")?,
        created_at: parse_ts(row.get("created_at")?).unwrap_or(Timestamp::UNIX_EPOCH),
    })
}

fn row_to_calendar(row: &Row<'_>) -> rusqlite::Result<Calendar> {
    Ok(Calendar {
        id: row.get("id")?,
        account_id: row.get("account_id")?,
        remote_id: row.get("remote_id")?,
        name: row.get("name")?,
        provider_color: row.get("provider_color")?,
        color_override: row.get("color_override")?,
        visible: row.get("visible")?,
        writable: row.get("writable")?,
        default_reminders: parse_minutes(row.get("default_reminders")?),
        sync_cursor: row.get("sync_cursor")?,
        window_start: parse_date(row.get("window_start")?),
        window_end: parse_date(row.get("window_end")?),
    })
}

pub(crate) fn row_to_event(row: &Row<'_>) -> rusqlite::Result<Event> {
    let original_start: Option<String> = row.get("original_start")?;
    Ok(Event {
        id: row.get("id")?,
        calendar_id: row.get("calendar_id")?,
        remote_id: row.get("remote_id")?,
        kind: enum_col(row, "kind")?,
        series_remote_id: row.get("series_remote_id")?,
        original_start: original_start.and_then(|t| EventTime::from_db(&t).ok()),
        title: row.get("title")?,
        all_day: row.get("all_day")?,
        start: time_col(row, "start")?,
        end: time_col(row, "end")?,
        time_zone: row.get("time_zone")?,
        location: row.get("location")?,
        description: row.get("description")?,
        recurrence: row.get("recurrence")?,
        organizer_email: row.get("organizer_email")?,
        my_response: enum_col(row, "my_response")?,
        reminder_minutes: parse_minutes(row.get("reminder_minutes")?),
        etag: row.get("etag")?,
        sync_state: enum_col(row, "sync_state")?,
    })
}

pub(crate) const EVENT_COLUMNS: &str = "e.id, e.calendar_id, e.remote_id, e.kind, \
    e.series_remote_id, e.original_start, e.title, e.all_day, e.start, e.\"end\", e.time_zone, \
    e.location, e.description, e.recurrence, e.organizer_email, e.my_response, \
    e.reminder_minutes, e.etag, e.sync_state";

impl Store {
    // ---------------------------------------------------------------- accounts

    /// Inserts an Account. Fails if `provider` + `remote_user_id` already exists.
    pub fn insert_account(&self, account: &NewAccount) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO account (provider, kind, remote_user_id, email, display_name, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                account.provider.as_str(),
                account.kind.map(|k| k.as_str()),
                account.remote_user_id,
                account.email,
                account.display_name,
                format_instant(Timestamp::now()),
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Inserts an Account or, for the same `provider` + `remote_user_id`, refreshes its profile
    /// and sets it back to `active` (reconnect, FR-006).
    pub fn upsert_account(&self, account: &NewAccount) -> Result<i64> {
        Ok(self.conn.query_row(
            "INSERT INTO account (provider, kind, remote_user_id, email, display_name, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (provider, remote_user_id) DO UPDATE SET
                 kind = excluded.kind,
                 email = excluded.email,
                 display_name = excluded.display_name,
                 status = 'active',
                 status_detail = NULL
             RETURNING id",
            params![
                account.provider.as_str(),
                account.kind.map(|k| k.as_str()),
                account.remote_user_id,
                account.email,
                account.display_name,
                format_instant(Timestamp::now()),
            ],
            |row| row.get(0),
        )?)
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        let mut stmt = self.conn.prepare("SELECT * FROM account ORDER BY id")?;
        let rows = stmt.query_map([], row_to_account)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn account(&self, id: i64) -> Result<Option<Account>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM account WHERE id = ?1", [id], row_to_account)
            .optional()?)
    }

    /// Deletes an Account and, by cascade, all its rows (FR-007).
    pub fn delete_account(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM account WHERE id = ?1", [id])?;
        Ok(())
    }

    // --------------------------------------------------------------- calendars

    /// Inserts or updates a Calendar by `account_id` + `remote_id`; keeps local fields.
    pub fn upsert_calendar(&self, account_id: i64, calendar: &NewCalendar) -> Result<i64> {
        validate_color(&calendar.provider_color)?;
        let id = self.conn.query_row(
            "INSERT INTO calendar (account_id, remote_id, name, provider_color, writable,
                                   default_reminders)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (account_id, remote_id) DO UPDATE SET
                 name = excluded.name,
                 provider_color = excluded.provider_color,
                 writable = excluded.writable,
                 default_reminders = excluded.default_reminders
             RETURNING id",
            params![
                account_id,
                calendar.remote_id,
                calendar.name,
                calendar.provider_color,
                calendar.writable,
                minutes_json(&calendar.default_reminders),
            ],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    pub fn calendars(&self) -> Result<Vec<Calendar>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM calendar ORDER BY account_id, name")?;
        let rows = stmt.query_map([], row_to_calendar)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn calendar(&self, id: i64) -> Result<Option<Calendar>> {
        Ok(self
            .conn
            .query_row(
                "SELECT * FROM calendar WHERE id = ?1",
                [id],
                row_to_calendar,
            )
            .optional()?)
    }

    /// FR-011: show or hide one calendar.
    pub fn set_calendar_visible(&self, id: i64, visible: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE calendar SET visible = ?2 WHERE id = ?1",
            params![id, visible],
        )?;
        Ok(())
    }

    /// Sets or clears Calendar.color_override (FR-012). It stays local: no PendingChange.
    pub fn set_calendar_color(&self, id: i64, color: Option<&str>) -> Result<()> {
        let color = match color {
            Some(color) => {
                validate_color(color)?;
                Some(color.to_ascii_lowercase())
            }
            None => None,
        };
        self.conn.execute(
            "UPDATE calendar SET color_override = ?2 WHERE id = ?1",
            params![id, color],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------------ events

    /// Inserts an Event, or updates it by `calendar_id` + `remote_id` keeping its local id.
    pub fn upsert_event(&self, calendar_id: i64, event: &NewEvent) -> Result<i64> {
        validate_event_times(event.all_day, &event.start, &event.end)?;
        validate_time_zone(event.time_zone.as_deref())?;
        let id = self.conn.query_row(
            "INSERT INTO event (calendar_id, remote_id, kind, series_remote_id, original_start,
                                title, all_day, start, \"end\", time_zone, location, description,
                                recurrence, organizer_email, my_response, reminder_minutes, etag,
                                sync_state)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                     ?18)
             ON CONFLICT (calendar_id, remote_id) DO UPDATE SET
                 kind = excluded.kind,
                 series_remote_id = excluded.series_remote_id,
                 original_start = excluded.original_start,
                 title = excluded.title,
                 all_day = excluded.all_day,
                 start = excluded.start,
                 \"end\" = excluded.\"end\",
                 time_zone = excluded.time_zone,
                 location = excluded.location,
                 description = excluded.description,
                 recurrence = excluded.recurrence,
                 organizer_email = excluded.organizer_email,
                 my_response = excluded.my_response,
                 reminder_minutes = excluded.reminder_minutes,
                 etag = excluded.etag,
                 sync_state = excluded.sync_state
             RETURNING id",
            params![
                calendar_id,
                event.remote_id,
                event.kind.as_str(),
                event.series_remote_id,
                event.original_start.as_ref().map(EventTime::to_db),
                event.title,
                event.all_day,
                event.start.to_db(),
                event.end.to_db(),
                event.time_zone,
                event.location,
                event.description,
                event.recurrence,
                event.organizer_email,
                event.my_response.as_str(),
                minutes_json(&event.reminder_minutes),
                event.etag,
                event.sync_state.as_str(),
            ],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    pub fn event(&self, id: i64) -> Result<Option<Event>> {
        let sql = format!("SELECT {EVENT_COLUMNS} FROM event e WHERE e.id = ?1");
        Ok(self.conn.query_row(&sql, [id], row_to_event).optional()?)
    }

    /// Events that intersect `[from, to)` in `tz`, from visible calendars, without masters and
    /// without events that a pending delete covers: the event itself, its whole series, or the
    /// series from that occurrence on (data-model.md Event, FR-017).
    pub fn events_in_period(&self, from: Date, to: Date, tz: &TimeZone) -> Result<Vec<Event>> {
        let start_of = |date: Date| -> Result<String> {
            let ts = tz
                .to_timestamp(date.to_datetime(jiff::civil::Time::midnight()))
                .map_err(|e| StoreError::InvalidSetting(e.to_string()))?;
            Ok(format_instant(ts))
        };
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM event e JOIN calendar c ON c.id = e.calendar_id
             WHERE c.visible = 1 AND e.kind != 'master'
               AND NOT EXISTS (
                   SELECT 1 FROM pending_change p JOIN event t ON t.id = p.event_id
                   WHERE p.op = 'delete' AND p.state != 'failed'
                     AND (p.event_id = e.id
                       OR (p.scope IN ('series', 'following')
                           AND t.calendar_id = e.calendar_id
                           AND e.series_remote_id = t.series_remote_id
                           AND (p.scope = 'series'
                             OR COALESCE(e.original_start, e.start)
                                >= COALESCE(t.original_start, t.start)))))
               AND ((e.all_day = 0 AND e.start < ?1 AND e.\"end\" > ?2)
                 OR (e.all_day = 1 AND e.start < ?3 AND e.\"end\" > ?4))
             ORDER BY e.start, e.id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                start_of(to)?,
                start_of(from)?,
                to.to_string(),
                from.to_string()
            ],
            row_to_event,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---------------------------------------------------------------- settings

    pub(super) fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub(super) fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO setting (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    /// Setting.sync_interval_minutes, default 15 (FR-023).
    pub fn sync_interval_minutes(&self) -> Result<u32> {
        Ok(self
            .setting(SYNC_INTERVAL_KEY)?
            .and_then(|v| v.parse().ok())
            .filter(|&v: &u32| v > 0)
            .unwrap_or(DEFAULT_SYNC_INTERVAL_MINUTES))
    }

    /// Sets Setting.sync_interval_minutes; it must be a positive integer.
    pub fn set_sync_interval_minutes(&self, minutes: u32) -> Result<()> {
        if minutes == 0 {
            return Err(StoreError::InvalidSetting(
                "sync interval must be at least 1 minute".to_owned(),
            ));
        }
        self.set_setting(SYNC_INTERVAL_KEY, &minutes.to_string())
    }

    fn delete_setting(&self, key: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM setting WHERE key = ?1", [key])?;
        Ok(())
    }

    /// A setting parsed with `FromStr`; unknown stored values count as absent.
    fn parsed_setting<T: std::str::FromStr>(&self, key: &str) -> Result<Option<T>> {
        Ok(self.setting(key)?.and_then(|v| v.parse().ok()))
    }

    fn set_or_clear(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(value) => self.set_setting(key, value),
            None => self.delete_setting(key),
        }
    }

    /// Setting.language; `None` means "from the system" (FR-040).
    pub fn language(&self) -> Result<Option<Language>> {
        self.parsed_setting(LANGUAGE_KEY)
    }

    pub fn set_language(&self, language: Option<Language>) -> Result<()> {
        self.set_or_clear(LANGUAGE_KEY, language.map(Language::as_str))
    }

    /// Setting.time_format; `None` means "by language" (FR-041).
    pub fn time_format(&self) -> Result<Option<TimeFormat>> {
        self.parsed_setting(TIME_FORMAT_KEY)
    }

    pub fn set_time_format(&self, format: Option<TimeFormat>) -> Result<()> {
        self.set_or_clear(TIME_FORMAT_KEY, format.map(TimeFormat::as_str))
    }

    /// Setting.week_start, default Monday (FR-041).
    pub fn week_start(&self) -> Result<Weekday> {
        let stored = self.setting(WEEK_START_KEY)?;
        Ok(WEEKDAYS
            .iter()
            .find(|(_, name)| Some(*name) == stored.as_deref())
            .map_or(DEFAULT_WEEK_START, |(day, _)| *day))
    }

    pub fn set_week_start(&self, day: Weekday) -> Result<()> {
        let name = WEEKDAYS
            .iter()
            .find(|(d, _)| *d == day)
            .map(|(_, name)| *name)
            .expect("every weekday has a name");
        self.set_setting(WEEK_START_KEY, name)
    }

    /// Setting.last_view; `None` before the first view switch (FR-042).
    pub fn last_view(&self) -> Result<Option<ViewKind>> {
        self.parsed_setting(LAST_VIEW_KEY)
    }

    pub fn set_last_view(&self, view: ViewKind) -> Result<()> {
        self.set_setting(LAST_VIEW_KEY, view.as_str())
    }

    // -------------------------------------------------------------- sync state

    pub fn sync_state(&self, account_id: i64) -> Result<SyncState> {
        let state = self
            .conn
            .query_row(
                "SELECT last_attempt_at, last_success_at, last_error, in_progress
                 FROM sync_state WHERE account_id = ?1",
                [account_id],
                |row| {
                    Ok(SyncState {
                        last_attempt_at: parse_ts(row.get(0)?),
                        last_success_at: parse_ts(row.get(1)?),
                        last_error: row.get(2)?,
                        in_progress: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(state.unwrap_or_default())
    }

    /// At daemon start no sync runs: clears `in_progress` left by a crash (FR-027).
    pub fn reset_sync_in_progress(&self) -> Result<()> {
        self.conn
            .execute("UPDATE sync_state SET in_progress = 0", [])?;
        Ok(())
    }

    /// SyncState: a sync of the account started at `at`.
    pub fn mark_sync_started(&self, account_id: i64, at: Timestamp) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_state (account_id, last_attempt_at, in_progress) VALUES (?1, ?2, 1)
             ON CONFLICT (account_id) DO UPDATE SET
                 last_attempt_at = excluded.last_attempt_at, in_progress = 1",
            params![account_id, format_instant(at)],
        )?;
        Ok(())
    }

    /// SyncState: a sync finished at `at`, with an error message on failure.
    pub fn mark_sync_finished(
        &self,
        account_id: i64,
        at: Timestamp,
        outcome: std::result::Result<(), &str>,
    ) -> Result<()> {
        match outcome {
            Ok(()) => self.conn.execute(
                "INSERT INTO sync_state (account_id, last_success_at, in_progress)
                 VALUES (?1, ?2, 0)
                 ON CONFLICT (account_id) DO UPDATE SET
                     last_success_at = excluded.last_success_at, last_error = NULL,
                     in_progress = 0",
                params![account_id, format_instant(at)],
            )?,
            Err(error) => self.conn.execute(
                "INSERT INTO sync_state (account_id, last_error, in_progress) VALUES (?1, ?2, 0)
                 ON CONFLICT (account_id) DO UPDATE SET
                     last_error = excluded.last_error, in_progress = 0",
                params![account_id, error],
            )?,
        };
        Ok(())
    }
}
