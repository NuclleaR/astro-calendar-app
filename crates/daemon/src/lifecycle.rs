//! The daemon's lifetime (FR-022, FR-044, research R17).
//!
//! With a tray icon (Linux), the daemon runs until "Quit" in the tray menu. Without one (macOS,
//! Windows, a Linux desktop without a tray) it stops when the last app disconnects, so it never
//! runs without a visible tray icon or window.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use astro_core::ipc::Notice;

use crate::server::Clients;

/// An entry of the tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenCalendar,
    Quit,
}

/// What the daemon's main loop does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Run,
    Stop,
}

/// Starts the app when no app is connected.
pub trait AppLauncher: Send {
    fn launch(&mut self);
}

pub struct Lifecycle {
    clients: Clients,
    tray_shown: Box<dyn Fn() -> bool + Send>,
    launcher: Box<dyn AppLauncher>,
}

impl Lifecycle {
    /// `tray_shown` tells whether the tray icon is visible right now.
    pub fn new(
        clients: Clients,
        tray_shown: impl Fn() -> bool + Send + 'static,
        launcher: impl AppLauncher + 'static,
    ) -> Lifecycle {
        Lifecycle {
            clients,
            tray_shown: Box::new(tray_shown),
            launcher: Box::new(launcher),
        }
    }

    /// Called after an app closed its connection.
    pub fn app_disconnected(&mut self) -> Next {
        if self.clients.is_empty() && !(self.tray_shown)() {
            Next::Stop
        } else {
            Next::Run
        }
    }

    /// Called for a click in the tray menu.
    pub fn tray_action(&mut self, action: TrayAction) -> Next {
        match action {
            TrayAction::OpenCalendar => {
                if self.clients.is_empty() {
                    self.launcher.launch();
                } else {
                    self.clients.broadcast(&Notice::ShowWindow);
                }
                Next::Run
            }
            TrayAction::Quit => {
                self.clients.broadcast(&Notice::Quit);
                Next::Stop
            }
        }
    }
}

/// The app binary beside the daemon executable.
pub fn app_path(daemon_exe: &Path) -> PathBuf {
    daemon_exe.with_file_name(format!("astro-calendar{}", std::env::consts::EXE_SUFFIX))
}

/// Starts the app binary; a click while the started app still runs starts nothing (it shows
/// its window once it connects).
pub struct AppStarter {
    path: PathBuf,
    running: Arc<AtomicBool>,
}

impl AppStarter {
    pub fn new(path: PathBuf) -> AppStarter {
        AppStarter {
            path,
            running: Arc::default(),
        }
    }
}

impl AppLauncher for AppStarter {
    fn launch(&mut self) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut command = std::process::Command::new(&self.path);
        command.stdin(Stdio::null());
        detach(&mut command);
        match command.spawn() {
            Ok(mut child) => {
                let running = Arc::clone(&self.running);
                // Reaps the app when it exits, so a later click starts it again.
                std::thread::spawn(move || {
                    let _ = child.wait();
                    running.store(false, Ordering::SeqCst);
                });
            }
            Err(e) => {
                self.running.store(false, Ordering::SeqCst);
                eprintln!("astro-daemon: cannot start {}: {e}", self.path.display());
            }
        }
    }
}

/// Signals sent to the daemon's process group do not reach the app.
#[cfg(unix)]
fn detach(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(not(unix))]
fn detach(_command: &mut std::process::Command) {}
