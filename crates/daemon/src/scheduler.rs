//! Wait/wake logic and single-instance lock (research R3, R11, R12).

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use astro_core::ipc::Command;
use jiff::Timestamp;

use crate::lifecycle::TrayAction;

/// Messages that wake the scheduler loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    /// Sync all accounts now (window opened, Sync button, new account).
    SyncNow,
    /// Any other command from a connected app.
    Command(Command),
    /// An app closed its connection (FR-044).
    AppDisconnected,
    /// A click in the tray menu (FR-044).
    Tray(TrayAction),
    /// Stop the loop.
    Shutdown,
}

/// How long to wait: until the earlier of the next sync and the next reminder.
pub fn wait_duration(
    now: Timestamp,
    next_sync: Timestamp,
    next_reminder: Option<Timestamp>,
) -> Duration {
    let deadline = match next_reminder {
        Some(reminder) if reminder < next_sync => reminder,
        _ => next_sync,
    };
    let span = deadline.duration_since(now);
    if span.is_negative() {
        Duration::ZERO
    } else {
        Duration::try_from(span).unwrap_or(Duration::ZERO)
    }
}

/// Lets only one sync run at a time; a request during a sync is folded into it.
#[derive(Debug, Default)]
pub struct SyncGate {
    running: AtomicBool,
}

/// Held while a sync runs.
pub struct SyncGuard<'a> {
    gate: &'a SyncGate,
}

impl SyncGate {
    pub fn try_begin(&self) -> Option<SyncGuard<'_>> {
        self.running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| SyncGuard { gate: self })
    }
}

impl Drop for SyncGuard<'_> {
    fn drop(&mut self) {
        self.gate.running.store(false, Ordering::Release);
    }
}

/// A [`SyncGuard`] that can move into a sync thread.
pub struct OwnedSyncGuard {
    gate: std::sync::Arc<SyncGate>,
}

impl SyncGate {
    pub fn try_begin_owned(self: &std::sync::Arc<Self>) -> Option<OwnedSyncGuard> {
        self.running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| OwnedSyncGuard {
                gate: std::sync::Arc::clone(self),
            })
    }
}

impl Drop for OwnedSyncGuard {
    fn drop(&mut self) {
        self.gate.running.store(false, Ordering::Release);
    }
}

/// The daemon's single-instance lock (std `File::try_lock`).
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    /// Takes the lock, or returns `None` if another daemon holds it.
    pub fn acquire(path: &Path) -> io::Result<Option<InstanceLock>> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(InstanceLock { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}
