//! What the daemon needs for reminders (data-model.md DeliveredReminder and
//! `Setting.last_reminder_scan_at`; FR-029, FR-036).

use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::params;

use super::queries::{EVENT_COLUMNS, row_to_event};
use super::{Result, Store};
use crate::model::{Event, format_instant};

const LAST_SCAN_KEY: &str = "last_reminder_scan_at";

impl Store {
    /// When the daemon last looked for due reminders.
    pub fn last_reminder_scan_at(&self) -> Result<Option<Timestamp>> {
        Ok(self.setting(LAST_SCAN_KEY)?.and_then(|v| v.parse().ok()))
    }

    pub fn set_last_reminder_scan_at(&self, at: Timestamp) -> Result<()> {
        self.set_setting(LAST_SCAN_KEY, &format_instant(at))
    }

    /// Events with reminders that start on or after `since`, from visible calendars only
    /// (FR-029), without masters and without events the user is deleting.
    pub fn reminder_events(&self, since: Date) -> Result<Vec<Event>> {
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM event e JOIN calendar c ON c.id = e.calendar_id
             WHERE c.visible = 1 AND e.kind != 'master'
               AND e.reminder_minutes IS NOT NULL AND e.reminder_minutes != '[]'
               AND e.start >= ?1
               AND NOT EXISTS (SELECT 1 FROM pending_change p
                               WHERE p.event_id = e.id AND p.op = 'delete')
             ORDER BY e.start"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([since.to_string()], row_to_event)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether this reminder was shown already (FR-036: each one once).
    pub fn reminder_delivered(&self, event_id: i64, fire_at: Timestamp) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM delivered_reminder WHERE event_id = ?1 AND fire_at = ?2)",
            params![event_id, format_instant(fire_at)],
            |row| row.get(0),
        )?)
    }

    pub fn mark_reminder_delivered(&self, event_id: i64, fire_at: Timestamp) -> Result<()> {
        self.conn.execute(
            "INSERT INTO delivered_reminder (event_id, fire_at) VALUES (?1, ?2)
             ON CONFLICT (event_id, fire_at) DO NOTHING",
            params![event_id, format_instant(fire_at)],
        )?;
        Ok(())
    }
}
