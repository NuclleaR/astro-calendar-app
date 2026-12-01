//! The pending-change queue (data-model.md PendingChange and Conflict; FR-014 … FR-018,
//! FR-031 … FR-033). The app writes every edit here; the daemon sends the rows in id order.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params};

use super::queries::{EVENT_COLUMNS, row_to_event};
use super::{Result, Store, StoreError};
use crate::model::{
    Attendee, Calendar, ChangeOp, ChangeScope, ChangeState, Conflict, Event, EventDraft, EventKind,
    EventSnapshot, EventSyncState, NewEvent, PendingChange, Response, format_instant,
};

fn row_to_change(row: &Row<'_>) -> rusqlite::Result<PendingChange> {
    let parse = |index: &str| -> rusqlite::Result<String> { row.get(index) };
    let bad = |index: &str, text: String| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("unexpected value {text} in {index}").into(),
        )
    };
    let op = parse("op")?;
    let scope = parse("scope")?;
    let state = parse("state")?;
    let created_at: String = row.get("created_at")?;
    Ok(PendingChange {
        id: row.get("id")?,
        account_id: row.get("account_id")?,
        event_id: row.get("event_id")?,
        op: op.parse().map_err(|_| bad("op", op.clone()))?,
        scope: scope.parse().map_err(|_| bad("scope", scope.clone()))?,
        payload: row.get("payload")?,
        base_snapshot: row.get("base_snapshot")?,
        base_etag: row.get("base_etag")?,
        state: state.parse().map_err(|_| bad("state", state.clone()))?,
        error: row.get("error")?,
        created_at: created_at.parse().unwrap_or(Timestamp::UNIX_EPOCH),
    })
}

fn row_to_conflict(row: &Row<'_>) -> rusqlite::Result<Conflict> {
    let detected: String = row.get("detected_at")?;
    Ok(Conflict {
        pending_change_id: row.get("pending_change_id")?,
        remote_snapshot: row.get("remote_snapshot")?,
        remote_etag: row.get("remote_etag")?,
        detected_at: detected.parse().unwrap_or(Timestamp::UNIX_EPOCH),
    })
}

const CHANGE_COLUMNS: &str = "id, account_id, event_id, op, scope, payload, base_snapshot, \
    base_etag, state, error, created_at";

/// The attendee list after an edit: kept entries keep their name and response, new addresses
/// start without a response, and the user's own and the organiser's entries stay.
fn merge_attendees(current: &[Attendee], emails: &[String]) -> Vec<Attendee> {
    let mut merged: Vec<Attendee> = current
        .iter()
        .filter(|a| a.is_self || a.is_organizer)
        .cloned()
        .collect();
    for email in emails {
        if merged.iter().any(|a| a.email.eq_ignore_ascii_case(email)) {
            continue;
        }
        merged.push(
            current
                .iter()
                .find(|a| a.email.eq_ignore_ascii_case(email))
                .cloned()
                .unwrap_or_else(|| Attendee {
                    email: email.clone(),
                    name: None,
                    response: Response::None,
                    is_self: false,
                    is_organizer: false,
                }),
        );
    }
    merged
}

impl Store {
    /// The calendar for a write, or `ReadOnlyCalendar` (FR-015).
    fn writable_calendar(&self, calendar_id: i64) -> Result<Calendar> {
        let calendar = self
            .calendar(calendar_id)?
            .ok_or(StoreError::NotFound("calendar"))?;
        if calendar.writable {
            Ok(calendar)
        } else {
            Err(StoreError::ReadOnlyCalendar)
        }
    }

    fn event_and_calendar(&self, event_id: i64) -> Result<(Event, Calendar)> {
        let event = self.event(event_id)?.ok_or(StoreError::NotFound("event"))?;
        let calendar = self
            .calendar(event.calendar_id)?
            .ok_or(StoreError::NotFound("calendar"))?;
        Ok((event, calendar))
    }

    /// The scope stored for a change: none for single events, "this occurrence" when a
    /// recurring event comes without one (FR-017).
    fn effective_scope(event: &Event, scope: ChangeScope) -> ChangeScope {
        match (event.is_recurring(), scope) {
            (false, _) => ChangeScope::None,
            (true, ChangeScope::None) => ChangeScope::This,
            (true, scope) => scope,
        }
    }

    /// The base of a new change: the base of an earlier unsent change of the same event, else
    /// the event as it is now (it is synced then). A new event has none.
    fn base_for(&self, event: &Event) -> Result<(Option<String>, Option<String>)> {
        let earlier = self
            .conn
            .query_row(
                "SELECT op, base_snapshot, base_etag FROM pending_change
                 WHERE event_id = ?1 ORDER BY id LIMIT 1",
                [event.id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((op, snapshot, etag)) = earlier {
            return Ok(if op == ChangeOp::Create.as_str() {
                (None, None)
            } else {
                (snapshot, etag)
            });
        }
        let snapshot = EventSnapshot {
            event: event.to_new(),
            attendees: self.attendees(event.id)?,
        };
        Ok((
            Some(serde_json::to_string(&snapshot).expect("snapshots serialise")),
            event.etag.clone(),
        ))
    }

    fn insert_change(
        &self,
        account_id: i64,
        event_id: i64,
        op: ChangeOp,
        scope: ChangeScope,
        payload: &str,
        base: (Option<String>, Option<String>),
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO pending_change (account_id, event_id, op, scope, payload, base_snapshot,
                                         base_etag, state, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'queued', ?8)",
            params![
                account_id,
                event_id,
                op.as_str(),
                scope.as_str(),
                payload,
                base.0,
                base.1,
                format_instant(Timestamp::now()),
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// FR-014: a new event in a writable calendar. The row has no remote id until the provider
    /// accepts it; a recurring event shows its first occurrence only until then (FR-038).
    /// Returns the event id and the change id.
    pub fn queue_create(&self, calendar_id: i64, draft: &EventDraft) -> Result<(i64, i64)> {
        draft.validate()?;
        self.transaction(|st| {
            let calendar = st.writable_calendar(calendar_id)?;
            let organizer = st.account(calendar.account_id)?.map(|a| a.email);
            let event = NewEvent {
                time_zone: draft.time_zone.clone(),
                location: draft.location.clone(),
                description: draft.description.clone(),
                organizer_email: organizer,
                my_response: Response::Organizer,
                sync_state: EventSyncState::Pending,
                all_day: draft.all_day,
                ..NewEvent::timed(
                    None,
                    EventKind::Single,
                    &draft.title,
                    draft.start,
                    draft.end,
                )
            };
            let event_id = st.upsert_event(calendar_id, &event)?;
            st.replace_attendees(event_id, &merge_attendees(&[], &draft.attendees))?;
            let payload = serde_json::to_string(draft).expect("drafts serialise");
            let change = st.insert_change(
                calendar.account_id,
                event_id,
                ChangeOp::Create,
                ChangeScope::None,
                &payload,
                (None, None),
            )?;
            Ok((event_id, change))
        })
    }

    /// FR-015, FR-017: new field values for an event. The row shows them at once, marked as
    /// not sent (FR-032).
    pub fn queue_update(
        &self,
        event_id: i64,
        scope: ChangeScope,
        draft: &EventDraft,
    ) -> Result<i64> {
        draft.validate()?;
        self.transaction(|st| {
            let (event, calendar) = st.event_and_calendar(event_id)?;
            st.writable_calendar(calendar.id)?;
            let scope = Store::effective_scope(&event, scope);
            let base = st.base_for(&event)?;
            st.conn.execute(
                "UPDATE event SET title = ?2, all_day = ?3, start = ?4, \"end\" = ?5,
                     time_zone = ?6, location = ?7, description = ?8, sync_state = 'pending'
                 WHERE id = ?1",
                params![
                    event_id,
                    draft.title,
                    draft.all_day,
                    draft.start.to_db(),
                    draft.end.to_db(),
                    draft.time_zone,
                    draft.location,
                    draft.description,
                ],
            )?;
            let attendees = merge_attendees(&st.attendees(event_id)?, &draft.attendees);
            st.replace_attendees(event_id, &attendees)?;
            let payload = serde_json::to_string(draft).expect("drafts serialise");
            st.insert_change(
                calendar.account_id,
                event_id,
                ChangeOp::Update,
                scope,
                &payload,
                base,
            )
        })
    }

    /// FR-015, FR-016: delete an event (the app asks first). Views hide it at once.
    pub fn queue_delete(&self, event_id: i64, scope: ChangeScope) -> Result<i64> {
        self.transaction(|st| {
            let (event, calendar) = st.event_and_calendar(event_id)?;
            st.writable_calendar(calendar.id)?;
            let scope = Store::effective_scope(&event, scope);
            let base = st.base_for(&event)?;
            st.set_event_sync_state(event_id, EventSyncState::Pending)?;
            st.insert_change(
                calendar.account_id,
                event_id,
                ChangeOp::Delete,
                scope,
                "{}",
                base,
            )
        })
    }

    /// FR-019: accept or decline an invitation. The row shows the answer at once.
    pub fn queue_respond(&self, event_id: i64, response: Response) -> Result<i64> {
        self.transaction(|st| {
            let (event, calendar) = st.event_and_calendar(event_id)?;
            let base = st.base_for(&event)?;
            st.conn.execute(
                "UPDATE event SET my_response = ?2, sync_state = 'pending' WHERE id = ?1",
                params![event_id, response.as_str()],
            )?;
            st.conn.execute(
                "UPDATE attendee SET response = ?2 WHERE event_id = ?1 AND is_self = 1",
                params![event_id, response.as_str()],
            )?;
            let payload = serde_json::json!({ "response": response }).to_string();
            st.insert_change(
                calendar.account_id,
                event_id,
                ChangeOp::Respond,
                ChangeScope::None,
                &payload,
                base,
            )
        })
    }

    pub fn pending_change(&self, id: i64) -> Result<Option<PendingChange>> {
        let sql = format!("SELECT {CHANGE_COLUMNS} FROM pending_change WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], row_to_change).optional()?)
    }

    /// Every change of an account in sending order (FR-031).
    pub fn pending_changes(&self, account_id: i64) -> Result<Vec<PendingChange>> {
        let sql = format!(
            "SELECT {CHANGE_COLUMNS} FROM pending_change WHERE account_id = ?1 ORDER BY id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([account_id], row_to_change)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Changes of every account in one state, oldest first (the app lists failed changes and
    /// conflicts).
    pub fn changes_in_state(&self, state: ChangeState) -> Result<Vec<PendingChange>> {
        let sql =
            format!("SELECT {CHANGE_COLUMNS} FROM pending_change WHERE state = ?1 ORDER BY id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([state.as_str()], row_to_change)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Account ids that have queued changes.
    pub fn accounts_with_queued_changes(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT account_id FROM pending_change WHERE state IN ('queued', 'sending')
             ORDER BY account_id",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn set_event_sync_state(&self, event_id: i64, state: EventSyncState) -> Result<()> {
        self.conn.execute(
            "UPDATE event SET sync_state = ?2 WHERE id = ?1",
            params![event_id, state.as_str()],
        )?;
        Ok(())
    }

    /// Event.sync_state from its changes: `conflict` while a conflict exists, `pending` while a
    /// change is queued or sending, `synced` otherwise (data-model.md PendingChange).
    pub fn refresh_event_state(&self, event_id: i64) -> Result<EventSyncState> {
        let states: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT state FROM pending_change WHERE event_id = ?1")?;
            let rows = stmt.query_map([event_id], |row| row.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let state = if states.iter().any(|s| s == ChangeState::Conflict.as_str()) {
            EventSyncState::Conflict
        } else if states
            .iter()
            .any(|s| s == ChangeState::Queued.as_str() || s == ChangeState::Sending.as_str())
        {
            EventSyncState::Pending
        } else {
            EventSyncState::Synced
        };
        self.set_event_sync_state(event_id, state)?;
        Ok(state)
    }

    /// Sets a change's state and error, and the event's sync state with it.
    pub fn set_change_state(&self, id: i64, state: ChangeState, error: Option<&str>) -> Result<()> {
        let event_id: Option<i64> = self
            .conn
            .query_row(
                "UPDATE pending_change SET state = ?2, error = ?3 WHERE id = ?1
                 RETURNING event_id",
                params![id, state.as_str(), error],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(event_id) = event_id {
            self.refresh_event_state(event_id)?;
        }
        Ok(())
    }

    /// After a restart: changes left in `sending` go back to `queued` (FR-031).
    pub fn requeue_sending(&self, account_id: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE pending_change SET state = 'queued' WHERE account_id = ?1 AND state = 'sending'",
            [account_id],
        )?)
    }

    /// The user dismisses a failed change; the next sync shows the provider's version.
    pub fn dismiss_change(&self, id: i64) -> Result<()> {
        self.transaction(|st| {
            let event_id: Option<i64> = st
                .conn
                .query_row(
                    "DELETE FROM pending_change WHERE id = ?1 AND state = 'failed'
                     RETURNING event_id",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(event_id) = event_id {
                st.forget_unsent_event(event_id)?;
            }
            Ok(())
        })
    }

    /// An event that never reached the provider and has no changes left is removed; any other
    /// event gets its sync state back.
    fn forget_unsent_event(&self, event_id: i64) -> Result<()> {
        let unsent: bool = self
            .conn
            .query_row(
                "SELECT remote_id IS NULL FROM event WHERE id = ?1",
                [event_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false);
        let left: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM pending_change WHERE event_id = ?1",
            [event_id],
            |row| row.get(0),
        )?;
        if unsent && left == 0 {
            self.conn
                .execute("DELETE FROM event WHERE id = ?1", [event_id])?;
        } else {
            self.refresh_event_state(event_id)?;
        }
        Ok(())
    }

    /// The provider accepted a change (data-model.md state transitions): the row goes, the
    /// event takes the provider's version when there is one, and later changes of the same
    /// event are re-based on it so they are not mistaken for conflicts.
    pub fn accept_change(&self, id: i64, remote: Option<&EventSnapshot>) -> Result<()> {
        self.transaction(|st| {
            let change = st
                .pending_change(id)?
                .ok_or(StoreError::NotFound("pending change"))?;
            st.conn
                .execute("DELETE FROM pending_change WHERE id = ?1", [id])?;
            let Some(event) = st.event(change.event_id)? else {
                return Ok(());
            };
            match change.op {
                ChangeOp::Delete => {
                    st.delete_accepted(&event, change.scope)?;
                    return Ok(());
                }
                ChangeOp::Respond => {
                    if let Some(response) = change.response() {
                        st.conn.execute(
                            "UPDATE event SET my_response = ?2 WHERE id = ?1",
                            params![event.id, response.as_str()],
                        )?;
                    }
                }
                ChangeOp::Create | ChangeOp::Update => {}
            }
            let remote = remote.filter(|_| {
                // A "following" split returns the new series, not this row.
                !(change.op == ChangeOp::Update && change.scope == ChangeScope::Following)
            });
            // The provider's version of this very row (not a series master after a series edit).
            let same_row = remote
                .filter(|r| change.op == ChangeOp::Create || r.event.remote_id == event.remote_id);
            if let Some(remote) = same_row {
                st.conn.execute(
                    "UPDATE event SET remote_id = ?2, etag = ?3 WHERE id = ?1",
                    params![event.id, remote.event.remote_id, remote.event.etag],
                )?;
                let snapshot = serde_json::to_string(remote).expect("snapshots serialise");
                st.conn.execute(
                    "UPDATE pending_change SET base_snapshot = ?2, base_etag = ?3
                     WHERE event_id = ?1",
                    params![event.id, snapshot, remote.event.etag],
                )?;
            }
            if st.refresh_event_state(event.id)? == EventSyncState::Synced
                && let Some(remote) = remote
                && change.op != ChangeOp::Create
            {
                st.apply_remote_event(event.calendar_id, &remote.event, &remote.attendees)?;
            }
            Ok(())
        })
    }

    /// Removes what an accepted delete removed in the provider.
    fn delete_accepted(&self, event: &Event, scope: ChangeScope) -> Result<()> {
        match (scope, event.series_remote_id.as_deref()) {
            (ChangeScope::Series, Some(series)) => {
                self.conn.execute(
                    "DELETE FROM event WHERE calendar_id = ?1
                     AND (series_remote_id = ?2 OR remote_id = ?2)",
                    params![event.calendar_id, series],
                )?;
            }
            (ChangeScope::Following, Some(series)) => {
                self.conn.execute(
                    "DELETE FROM event WHERE calendar_id = ?1 AND series_remote_id = ?2
                     AND COALESCE(original_start, start) >= ?3",
                    params![event.calendar_id, series, event.series_position().to_db()],
                )?;
            }
            _ => {
                self.conn
                    .execute("DELETE FROM event WHERE id = ?1", [event.id])?;
            }
        }
        Ok(())
    }

    // --------------------------------------------------------------- conflicts

    /// FR-033: the provider changed the event too; nothing is overwritten until the user
    /// chooses.
    pub fn record_conflict(
        &self,
        change_id: i64,
        remote: Option<&EventSnapshot>,
        detected_at: Timestamp,
    ) -> Result<()> {
        self.transaction(|st| {
            st.conn.execute(
                "INSERT INTO conflict (pending_change_id, remote_snapshot, remote_etag, detected_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (pending_change_id) DO UPDATE SET
                     remote_snapshot = excluded.remote_snapshot,
                     remote_etag = excluded.remote_etag,
                     detected_at = excluded.detected_at",
                params![
                    change_id,
                    remote.map(|r| serde_json::to_string(r).expect("snapshots serialise")),
                    remote.and_then(|r| r.event.etag.clone()),
                    format_instant(detected_at),
                ],
            )?;
            st.set_change_state(change_id, ChangeState::Conflict, None)
        })
    }

    pub fn conflict(&self, change_id: i64) -> Result<Option<Conflict>> {
        Ok(self
            .conn
            .query_row(
                "SELECT * FROM conflict WHERE pending_change_id = ?1",
                [change_id],
                row_to_conflict,
            )
            .optional()?)
    }

    /// "Keep mine": the change is re-based on the provider's version and queued again.
    pub fn keep_mine(&self, change_id: i64) -> Result<()> {
        self.transaction(|st| {
            let conflict = st
                .conflict(change_id)?
                .ok_or(StoreError::NotFound("conflict"))?;
            st.conn.execute(
                "UPDATE pending_change SET base_snapshot = ?2, base_etag = ?3 WHERE id = ?1",
                params![change_id, conflict.remote_snapshot, conflict.remote_etag],
            )?;
            st.conn.execute(
                "DELETE FROM conflict WHERE pending_change_id = ?1",
                [change_id],
            )?;
            st.set_change_state(change_id, ChangeState::Queued, None)
        })
    }

    /// "Keep theirs": the change is dropped and the provider's version is shown; a deletion
    /// in the provider removes the local row.
    pub fn keep_theirs(&self, change_id: i64) -> Result<()> {
        self.transaction(|st| {
            let change = st
                .pending_change(change_id)?
                .ok_or(StoreError::NotFound("pending change"))?;
            let conflict = st
                .conflict(change_id)?
                .ok_or(StoreError::NotFound("conflict"))?;
            st.conn
                .execute("DELETE FROM pending_change WHERE id = ?1", [change_id])?;
            let Some(event) = st.event(change.event_id)? else {
                return Ok(());
            };
            match conflict.remote() {
                None => {
                    st.conn
                        .execute("DELETE FROM event WHERE id = ?1", [event.id])?;
                }
                Some(remote) => {
                    if st.refresh_event_state(event.id)? == EventSyncState::Synced {
                        st.apply_remote_event(event.calendar_id, &remote.event, &remote.attendees)?;
                    }
                }
            }
            Ok(())
        })
    }

    // ------------------------------------------------------------------ series

    /// Every stored row of a series: its master, occurrences and changed occurrences.
    pub fn series_members(&self, calendar_id: i64, series_remote_id: &str) -> Result<Vec<Event>> {
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM event e WHERE e.calendar_id = ?1
             AND (e.series_remote_id = ?2 OR (e.kind = 'master' AND e.remote_id = ?2))
             ORDER BY e.start"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![calendar_id, series_remote_id], row_to_event)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The master row of an occurrence's series, when it is stored.
    pub fn series_master(&self, event: &Event) -> Result<Option<Event>> {
        let Some(series) = event.series_remote_id.as_deref() else {
            return Ok(None);
        };
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM event e WHERE e.calendar_id = ?1 AND e.remote_id = ?2
             AND e.kind = 'master'"
        );
        Ok(self
            .conn
            .query_row(&sql, params![event.calendar_id, series], row_to_event)
            .optional()?)
    }
}
