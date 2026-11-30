//! The app ↔ daemon link (contracts/ipc.md "Connection", research R12).
//!
//! One background thread connects to the daemon, starts it when the socket is missing, and
//! reconnects after the daemon restarts. Events go to a queue that the UI awaits.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use astro_core::ipc::{
    Command, LineWriter, Notice, PROTOCOL_VERSION, SocketName, connect, decode_notice,
};

/// The daemon binary beside the app executable.
pub fn daemon_path(app_exe: &Path) -> PathBuf {
    app_exe.with_file_name(format!("astro-daemon{}", std::env::consts::EXE_SUFFIX))
}

/// What the link reports to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkEvent {
    /// The handshake with the daemon finished.
    Connected,
    /// The daemon closed the connection; the link tries again, except after `Quit`.
    Disconnected,
    /// A notice from the daemon (never `Welcome`).
    Notice(Notice),
}

impl LinkEvent {
    /// Whether the UI must re-read the store after this event.
    pub fn reloads_store(&self) -> bool {
        match self {
            LinkEvent::Connected => true,
            LinkEvent::Disconnected => false,
            LinkEvent::Notice(notice) => matches!(
                notice,
                Notice::DataChanged
                    | Notice::SyncStarted { .. }
                    | Notice::SyncFinished { .. }
                    | Notice::AccountConnected { .. }
                    | Notice::AccountRemoved { .. }
                    | Notice::RangeReady { .. }
            ),
        }
    }
}

#[derive(Debug)]
pub enum LinkError {
    /// No daemon connection at the moment.
    NotConnected,
    Io(io::Error),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::NotConnected => write!(f, "not connected to the daemon"),
            LinkError::Io(e) => write!(f, "daemon connection: {e}"),
        }
    }
}

impl std::error::Error for LinkError {}

pub struct LinkConfig {
    pub socket: SocketName,
    /// The pause between connection attempts.
    pub retry: Duration,
    /// Called when a connection attempt fails.
    pub start_daemon: Box<dyn FnMut() + Send>,
}

/// Sends commands to the daemon. Dropping it stops the link thread.
pub struct DaemonLink {
    writer: Arc<Mutex<Option<LineWriter>>>,
    stop: Arc<AtomicBool>,
}

impl DaemonLink {
    pub fn start(config: LinkConfig) -> (DaemonLink, LinkEvents) {
        let writer: Arc<Mutex<Option<LineWriter>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let events = LinkEvents::default();
        let thread_writer = Arc::clone(&writer);
        let thread_stop = Arc::clone(&stop);
        let thread_events = events.clone();
        std::thread::spawn(move || {
            run(config, &thread_writer, &thread_stop, &thread_events);
            thread_events.close();
        });
        (DaemonLink { writer, stop }, events)
    }

    pub fn send(&self, command: &Command) -> Result<(), LinkError> {
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let Some(w) = writer.as_mut() else {
            return Err(LinkError::NotConnected);
        };
        w.send(command).map_err(|e| {
            *writer = None;
            LinkError::Io(e)
        })
    }
}

impl Drop for DaemonLink {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn run(
    mut config: LinkConfig,
    writer: &Mutex<Option<LineWriter>>,
    stop: &AtomicBool,
    events: &LinkEvents,
) {
    while !stop.load(Ordering::SeqCst) {
        match connect(&config.socket) {
            Ok(connection) => {
                let (mut reader, mut w) = connection.split();
                let hello = Command::Hello {
                    version: PROTOCOL_VERSION,
                };
                if w.send(&hello).is_ok() {
                    *writer.lock().unwrap_or_else(|e| e.into_inner()) = Some(w);
                    let mut connected = false;
                    while let Ok(Some(line)) = reader.recv_line() {
                        match decode_notice(&line) {
                            Some(Notice::Welcome { .. }) => {
                                connected = true;
                                events.push(LinkEvent::Connected);
                            }
                            Some(Notice::Quit) => {
                                // Tray "Quit" (FR-044): the app ends, and the daemon exits
                                // next, so never connect or start the daemon again.
                                stop.store(true, Ordering::SeqCst);
                                events.push(LinkEvent::Notice(Notice::Quit));
                            }
                            Some(notice) => events.push(LinkEvent::Notice(notice)),
                            None => eprintln!("astro-calendar: skipped daemon message: {line}"),
                        }
                    }
                    *writer.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    if connected {
                        events.push(LinkEvent::Disconnected);
                    }
                }
            }
            Err(_) => (config.start_daemon)(),
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(config.retry);
    }
}

/// Starts the daemon binary at most once at a time: a new start waits until the previous
/// process has exited.
pub struct DaemonStarter {
    path: PathBuf,
    child: Option<Child>,
}

impl DaemonStarter {
    pub fn new(path: PathBuf) -> DaemonStarter {
        DaemonStarter { path, child: None }
    }

    pub fn start(&mut self) {
        if let Some(child) = &mut self.child
            && matches!(child.try_wait(), Ok(None))
        {
            return;
        }
        let mut command = std::process::Command::new(&self.path);
        command.stdin(Stdio::null());
        detach(&mut command);
        match command.spawn() {
            Ok(child) => self.child = Some(child),
            Err(e) => {
                self.child = None;
                eprintln!("astro-calendar: cannot start {}: {e}", self.path.display());
            }
        }
    }
}

/// The daemon outlives the app and has no console window.
#[cfg(unix)]
fn detach(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(windows)]
fn detach(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

#[derive(Default)]
struct Queue {
    items: VecDeque<LinkEvent>,
    waker: Option<Waker>,
    closed: bool,
}

/// The link's event queue: `next` for the UI's async task, `recv_timeout` for blocking callers.
#[derive(Clone, Default)]
pub struct LinkEvents {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}

impl LinkEvents {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.shared.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, event: LinkEvent) {
        let mut queue = self.lock();
        queue.items.push_back(event);
        if let Some(waker) = queue.waker.take() {
            waker.wake();
        }
        self.shared.1.notify_all();
    }

    fn close(&self) {
        let mut queue = self.lock();
        queue.closed = true;
        if let Some(waker) = queue.waker.take() {
            waker.wake();
        }
        self.shared.1.notify_all();
    }

    /// The next event, or `None` when the link stopped.
    pub fn next(&self) -> NextEvent<'_> {
        NextEvent { events: self }
    }

    /// The next event, or `None` after `timeout` or when the link stopped.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<LinkEvent> {
        let deadline = Instant::now() + timeout;
        let mut queue = self.lock();
        loop {
            if let Some(event) = queue.items.pop_front() {
                return Some(event);
            }
            let now = Instant::now();
            if queue.closed || now >= deadline {
                return None;
            }
            queue = self
                .shared
                .1
                .wait_timeout(queue, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

pub struct NextEvent<'a> {
    events: &'a LinkEvents,
}

impl Future for NextEvent<'_> {
    type Output = Option<LinkEvent>;

    fn poll(self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        let mut queue = self.events.lock();
        if let Some(event) = queue.items.pop_front() {
            Poll::Ready(Some(event))
        } else if queue.closed {
            Poll::Ready(None)
        } else {
            queue.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}
