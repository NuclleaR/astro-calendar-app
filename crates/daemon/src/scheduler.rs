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
    /// The computer woke from suspend (research R11).
    Resumed,
    /// A background sync or send changed events (reminders may have changed).
    DataChanged,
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

/// Network work in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    /// Pull every account, then send its queued changes.
    Sync,
    /// Send queued changes only (`ChangesQueued`, FR-018).
    Push,
}

/// One background worker at a time for syncs and sends; requests made while it runs are folded
/// into one more run of each kind.
#[derive(Debug, Default)]
pub struct Jobs {
    running: AtomicBool,
    sync: AtomicBool,
    push: AtomicBool,
}

impl Jobs {
    /// Records a request. Returns true when no worker runs: the caller must start one that
    /// calls [`Jobs::next`] until it returns `None`.
    pub fn request(&self, job: Job) -> bool {
        match job {
            Job::Sync => self.sync.store(true, Ordering::Release),
            Job::Push => self.push.store(true, Ordering::Release),
        }
        self.running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// The worker's next job, or `None` when it must stop.
    pub fn next(&self) -> Option<Job> {
        loop {
            if self.sync.swap(false, Ordering::AcqRel) {
                return Some(Job::Sync);
            }
            if self.push.swap(false, Ordering::AcqRel) {
                return Some(Job::Push);
            }
            self.running.store(false, Ordering::Release);
            // A request that came after the checks above and before the release found the
            // worker running; take it over unless a new worker started already.
            let waiting = self.sync.load(Ordering::Acquire) || self.push.load(Ordering::Acquire);
            if !waiting
                || self
                    .running
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
            {
                return None;
            }
        }
    }
}

/// When the next sync is due (FR-023): the interval from the settings, counted from the last
/// sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    last_sync: Timestamp,
    interval_minutes: u32,
}

impl Schedule {
    pub fn new(last_sync: Timestamp, interval_minutes: u32) -> Schedule {
        Schedule {
            last_sync,
            interval_minutes: interval_minutes.max(1),
        }
    }

    /// With `Setting.sync_interval_minutes`.
    pub fn from_store(
        store: &astro_core::store::Store,
        last_sync: Timestamp,
    ) -> astro_core::store::Result<Schedule> {
        Ok(Schedule::new(last_sync, store.sync_interval_minutes()?))
    }

    /// `SettingsChanged`: the new interval applies from the last sync on; a non-positive
    /// value is ignored.
    pub fn set_interval(&mut self, minutes: u32) {
        if minutes > 0 {
            self.interval_minutes = minutes;
        }
    }

    pub fn synced(&mut self, at: Timestamp) {
        self.last_sync = at;
    }

    pub fn next_sync(&self) -> Timestamp {
        let span = jiff::SignedDuration::from_mins(i64::from(self.interval_minutes));
        self.last_sync.checked_add(span).unwrap_or(self.last_sync)
    }

    pub fn sync_due(&self, now: Timestamp) -> bool {
        now >= self.next_sync()
    }

    /// How long to sleep: until the next sync or the next reminder (FR-028).
    pub fn wait(&self, now: Timestamp, next_reminder: Option<Timestamp>) -> Duration {
        wait_duration(now, self.next_sync(), next_reminder)
    }
}

/// Calls `on_resume` each time the computer wakes from suspend: logind's
/// `PrepareForSleep(false)` on the system bus (research R11). `address` replaces the system
/// bus in tests. The watcher runs on its own thread for the daemon's lifetime.
#[cfg(target_os = "linux")]
pub fn watch_resume(
    address: Option<&str>,
    on_resume: impl Fn() + Send + 'static,
) -> Result<std::thread::JoinHandle<()>, dbus::Error> {
    use dbus::blocking::Connection;
    use dbus::message::MatchRule;

    let conn = match address {
        Some(address) => Connection::new_address(address)?,
        None => Connection::new_system()?,
    };
    let rule = MatchRule::new_signal("org.freedesktop.login1.Manager", "PrepareForSleep")
        .with_sender("org.freedesktop.login1")
        .with_path("/org/freedesktop/login1");
    conn.add_match(
        rule,
        move |(sleeping,): (bool,), _: &Connection, _: &dbus::Message| {
            if !sleeping {
                on_resume();
            }
            true
        },
    )?;
    Ok(std::thread::spawn(move || {
        while conn.process(Duration::from_secs(3600)).is_ok() {}
    }))
}
