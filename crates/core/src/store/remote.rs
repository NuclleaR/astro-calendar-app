//! Writes that apply provider data to the store. Rows with local changes are never overwritten:
//! conflicts are detected when the change is sent (FR-033).

use std::collections::HashSet;

use jiff::civil::Date;
use rusqlite::{OptionalExtension, params};

use super::{Result, Store};
use crate::model::{
    AccountStatus, Attendee, ChangeState, EventTime, NewEvent, validate_email,
    validate_event_times, validate_time_zone,
};

const NO_PENDING: &str = "NOT EXISTS (SELECT 1 FROM pending_change p WHERE p.event_id = event.id)";

impl Store {
    /// Calendars of one account.
    pub fn calendars_of(&self, account_id: i64) -> Result<Vec<crate::model::Calendar>> {
        Ok(self
            .calendars()?
            .into_iter()
            .filter(|c| c.account_id == account_id)
            .collect())
    }

    /// Inserts or updates an event from the provider, unless the local row has unsent changes.
    /// Returns the local id, or `None` when the local row was kept.
    pub fn apply_remote_event(
        &self,
        calendar_id: i64,
        event: &NewEvent,
        attendees: &[Attendee],
    ) -> Result<Option<i64>> {
        validate_event_times(event.all_day, &event.start, &event.end)?;
        validate_time_zone(event.time_zone.as_deref())?;
        let id: Option<i64> = self
            .conn
            .query_row(
                "INSERT INTO event (calendar_id, remote_id, kind, series_remote_id, original_start,
                                    title, all_day, start, \"end\", time_zone, location,
                                    description, recurrence, organizer_email, my_response,
                                    reminder_minutes, etag, sync_state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                         ?17, 'synced')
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
                     etag = excluded.etag
                 WHERE event.sync_state = 'synced'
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
                    event
                        .reminder_minutes
                        .as_ref()
                        .map(|m| serde_json::to_string(m).expect("integers serialise")),
                    event.etag,
                ],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = id {
            self.replace_attendees(id, attendees)?;
        }
        Ok(id)
    }

    /// Replaces the attendees of an event.
    pub fn replace_attendees(&self, event_id: i64, attendees: &[Attendee]) -> Result<()> {
        self.conn
            .execute("DELETE FROM attendee WHERE event_id = ?1", [event_id])?;
        for attendee in attendees {
            validate_email(&attendee.email)?;
            self.conn.execute(
                "INSERT INTO attendee (event_id, email, name, response, is_self, is_organizer)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (event_id, email) DO NOTHING",
                params![
                    event_id,
                    attendee.email,
                    attendee.name,
                    attendee.response.as_str(),
                    attendee.is_self,
                    attendee.is_organizer,
                ],
            )?;
        }
        Ok(())
    }

    /// Attendees of an event.
    pub fn attendees(&self, event_id: i64) -> Result<Vec<Attendee>> {
        let mut stmt = self.conn.prepare(
            "SELECT email, name, response, is_self, is_organizer FROM attendee
             WHERE event_id = ?1 ORDER BY is_organizer DESC, email",
        )?;
        let rows = stmt.query_map([event_id], |row| {
            let response: String = row.get(2)?;
            Ok(Attendee {
                email: row.get(0)?,
                name: row.get(1)?,
                response: response.parse().unwrap_or(crate::model::Response::None),
                is_self: row.get(3)?,
                is_organizer: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes an event the provider deleted, unless it has unsent changes.
    pub fn delete_remote_event(&self, calendar_id: i64, remote_id: &str) -> Result<bool> {
        let sql = format!(
            "DELETE FROM event WHERE calendar_id = ?1 AND remote_id = ?2
             AND sync_state = 'synced' AND {NO_PENDING}"
        );
        Ok(self.conn.execute(&sql, params![calendar_id, remote_id])? > 0)
    }

    /// After a full batch: deletes synced events whose remote id is not in `keep`.
    pub fn delete_synced_events_except(
        &self,
        calendar_id: i64,
        keep: &HashSet<String>,
    ) -> Result<usize> {
        let sql = format!(
            "SELECT id, remote_id FROM event WHERE calendar_id = ?1 AND remote_id IS NOT NULL
             AND sync_state = 'synced' AND {NO_PENDING}"
        );
        let doomed: Vec<i64> = {
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map([calendar_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?;
            rows.filter_map(rusqlite::Result::ok)
                .filter(|(_, remote)| !keep.contains(remote))
                .map(|(id, _)| id)
                .collect()
        };
        for id in &doomed {
            self.conn.execute("DELETE FROM event WHERE id = ?1", [id])?;
        }
        Ok(doomed.len())
    }

    /// After a series refresh: deletes synced occurrences and exceptions of `series_remote_id`
    /// whose remote id is not in `keep`.
    pub fn delete_series_except(
        &self,
        calendar_id: i64,
        series_remote_id: &str,
        keep: &HashSet<String>,
    ) -> Result<usize> {
        let sql = format!(
            "SELECT id, remote_id FROM event WHERE calendar_id = ?1 AND series_remote_id = ?2
             AND remote_id IS NOT NULL AND sync_state = 'synced' AND {NO_PENDING}"
        );
        let doomed: Vec<i64> = {
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params![calendar_id, series_remote_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?;
            rows.filter_map(rusqlite::Result::ok)
                .filter(|(_, remote)| !keep.contains(remote))
                .map(|(id, _)| id)
                .collect()
        };
        for id in &doomed {
            self.conn.execute("DELETE FROM event WHERE id = ?1", [id])?;
        }
        Ok(doomed.len())
    }

    /// Deletes synced events that lie wholly outside `[start, end)` (daily window slide).
    pub fn prune_outside_window(&self, calendar_id: i64, start: Date, end: Date) -> Result<usize> {
        let sql = format!(
            "DELETE FROM event WHERE calendar_id = ?1 AND sync_state = 'synced' AND {NO_PENDING}
             AND (\"end\" <= ?2 OR start >= ?3)"
        );
        Ok(self.conn.execute(
            &sql,
            params![calendar_id, start.to_string(), end.to_string()],
        )?)
    }

    /// Stores the provider cursor and the window it covers.
    pub fn set_calendar_cursor(
        &self,
        calendar_id: i64,
        cursor: Option<&str>,
        window: Option<(Date, Date)>,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE calendar SET sync_cursor = ?2, window_start = ?3, window_end = ?4
             WHERE id = ?1",
            params![
                calendar_id,
                cursor,
                window.map(|w| w.0.to_string()),
                window.map(|w| w.1.to_string()),
            ],
        )?;
        Ok(())
    }

    /// Removes a calendar the provider no longer lists. If it has unsent changes, they are
    /// marked failed and the calendar is kept so the user sees them (spec edge case).
    pub fn remove_calendar(&self, calendar_id: i64) -> Result<bool> {
        let pending: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM pending_change p JOIN event e ON e.id = p.event_id
             WHERE e.calendar_id = ?1",
            [calendar_id],
            |row| row.get(0),
        )?;
        if pending > 0 {
            self.conn.execute(
                "UPDATE pending_change SET state = ?2, error = 'calendar removed in the provider'
                 WHERE event_id IN (SELECT id FROM event WHERE calendar_id = ?1)",
                params![calendar_id, ChangeState::Failed.as_str()],
            )?;
            return Ok(false);
        }
        self.conn
            .execute("DELETE FROM calendar WHERE id = ?1", [calendar_id])?;
        Ok(true)
    }

    /// Account.status and its detail (FR-006).
    pub fn set_account_status(
        &self,
        account_id: i64,
        status: AccountStatus,
        detail: Option<&str>,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE account SET status = ?2, status_detail = ?3 WHERE id = ?1",
            params![account_id, status.as_str(), detail],
        )?;
        Ok(())
    }

    /// Runs `f` in one transaction.
    pub fn transaction<T>(&self, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(self) {
            Ok(value) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(value)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }
}
