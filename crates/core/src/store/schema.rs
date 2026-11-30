//! Hand-rolled migrations on `PRAGMA user_version` (research R4).

use rusqlite::Connection;

/// Each entry moves the schema from version `index` to `index + 1`.
const MIGRATIONS: &[&str] = &[MIGRATION_1];

/// The schema version a fresh database ends up with.
pub const LATEST_SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// Applies all migrations newer than the database's `user_version`.
pub fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (index + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

/// Version 1: every entity in data-model.md.
const MIGRATION_1: &str = r#"
CREATE TABLE account (
    id              INTEGER PRIMARY KEY,
    provider        TEXT NOT NULL CHECK (provider IN ('microsoft', 'google')),
    kind            TEXT CHECK (kind IN ('work', 'personal')),
    remote_user_id  TEXT NOT NULL,
    email           TEXT NOT NULL,
    display_name    TEXT NOT NULL DEFAULT '',
    status          TEXT NOT NULL DEFAULT 'active'
                    CHECK (status IN ('active', 'reauth_required', 'consent_required')),
    status_detail   TEXT,
    created_at      TEXT NOT NULL,
    UNIQUE (provider, remote_user_id)
);

CREATE TABLE calendar (
    id                 INTEGER PRIMARY KEY,
    account_id         INTEGER NOT NULL REFERENCES account(id) ON DELETE CASCADE,
    remote_id          TEXT NOT NULL,
    name               TEXT NOT NULL,
    provider_color     TEXT NOT NULL,
    color_override     TEXT,
    visible            INTEGER NOT NULL DEFAULT 1,
    writable           INTEGER NOT NULL DEFAULT 0,
    default_reminders  TEXT,
    sync_cursor        TEXT,
    window_start       TEXT,
    window_end         TEXT,
    UNIQUE (account_id, remote_id)
);

CREATE TABLE event (
    id                INTEGER PRIMARY KEY,
    calendar_id       INTEGER NOT NULL REFERENCES calendar(id) ON DELETE CASCADE,
    remote_id         TEXT,
    kind              TEXT NOT NULL CHECK (kind IN ('single', 'occurrence', 'exception', 'master')),
    series_remote_id  TEXT,
    original_start    TEXT,
    title             TEXT NOT NULL DEFAULT '',
    all_day           INTEGER NOT NULL,
    start             TEXT NOT NULL,
    "end"             TEXT NOT NULL,
    time_zone         TEXT,
    location          TEXT NOT NULL DEFAULT '',
    description       TEXT NOT NULL DEFAULT '',
    recurrence        TEXT,
    organizer_email   TEXT,
    my_response       TEXT NOT NULL DEFAULT 'none'
                      CHECK (my_response IN ('none', 'accepted', 'declined', 'tentative',
                                             'needs_action', 'organizer')),
    reminder_minutes  TEXT,
    etag              TEXT,
    sync_state        TEXT NOT NULL DEFAULT 'synced'
                      CHECK (sync_state IN ('synced', 'pending', 'conflict')),
    UNIQUE (calendar_id, remote_id)
);
CREATE INDEX event_calendar_start ON event (calendar_id, start);
CREATE INDEX event_series ON event (calendar_id, series_remote_id);

CREATE TABLE attendee (
    event_id      INTEGER NOT NULL REFERENCES event(id) ON DELETE CASCADE,
    email         TEXT NOT NULL,
    name          TEXT,
    response      TEXT NOT NULL DEFAULT 'none'
                  CHECK (response IN ('none', 'accepted', 'declined', 'tentative',
                                      'needs_action', 'organizer')),
    is_self       INTEGER NOT NULL DEFAULT 0,
    is_organizer  INTEGER NOT NULL DEFAULT 0,
    UNIQUE (event_id, email)
);

CREATE TABLE pending_change (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id     INTEGER NOT NULL REFERENCES account(id) ON DELETE CASCADE,
    event_id       INTEGER NOT NULL REFERENCES event(id) ON DELETE CASCADE,
    op             TEXT NOT NULL CHECK (op IN ('create', 'update', 'delete', 'respond')),
    scope          TEXT NOT NULL DEFAULT 'none'
                   CHECK (scope IN ('none', 'this', 'following', 'series')),
    payload        TEXT NOT NULL,
    base_snapshot  TEXT,
    base_etag      TEXT,
    state          TEXT NOT NULL DEFAULT 'queued'
                   CHECK (state IN ('queued', 'sending', 'conflict', 'failed')),
    error          TEXT,
    created_at     TEXT NOT NULL
);

CREATE TABLE conflict (
    pending_change_id  INTEGER PRIMARY KEY REFERENCES pending_change(id) ON DELETE CASCADE,
    remote_snapshot    TEXT,
    remote_etag        TEXT,
    detected_at        TEXT NOT NULL
);

CREATE TABLE sync_state (
    account_id       INTEGER PRIMARY KEY REFERENCES account(id) ON DELETE CASCADE,
    last_attempt_at  TEXT,
    last_success_at  TEXT,
    last_error       TEXT,
    in_progress      INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE delivered_reminder (
    event_id  INTEGER NOT NULL REFERENCES event(id) ON DELETE CASCADE,
    fire_at   TEXT NOT NULL,
    UNIQUE (event_id, fire_at)
);

CREATE TABLE setting (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
);
"#;
