//! The local SQLite store shared by the app and the daemon (research R4, data-model.md).

mod pending;
mod queries;
mod reminders;
mod remote;
mod schema;

use std::fmt;
use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

use crate::model::ModelError;

pub use queries::{DEFAULT_SYNC_INTERVAL_MINUTES, DEFAULT_WEEK_START};
pub use schema::LATEST_SCHEMA_VERSION;

/// Errors from the store.
#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    Model(ModelError),
    InvalidSetting(String),
    NotFound(&'static str),
    ReadOnlyCalendar,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Sqlite(e) => write!(f, "database error: {e}"),
            StoreError::Io(e) => write!(f, "file error: {e}"),
            StoreError::Model(e) => write!(f, "invalid data: {e}"),
            StoreError::InvalidSetting(s) => write!(f, "invalid setting: {s}"),
            StoreError::NotFound(what) => write!(f, "{what} not found"),
            StoreError::ReadOnlyCalendar => f.write_str("the calendar is read-only"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Sqlite(e)
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e)
    }
}

impl From<ModelError> for StoreError {
    fn from(e: ModelError) -> Self {
        StoreError::Model(e)
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// One connection to the database file.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens (and creates or migrates) the database at `path`.
    pub fn open(path: &Path) -> Result<Store> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        schema::migrate(&mut conn)?;
        Ok(Store { conn })
    }

    /// The raw connection, for tests and for multi-statement work inside this crate.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// SQLite's `data_version`: changes when another connection commits (research R4).
    pub fn data_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA data_version", [], |row| row.get(0))?)
    }
}
