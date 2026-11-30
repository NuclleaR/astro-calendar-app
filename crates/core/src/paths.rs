//! Per-OS data and config directories, from environment variables only (research R15).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Directory name used under the platform data directory.
pub const APP_DIR: &str = "astro-calendar";

/// The operating systems the app supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOs,
    Windows,
}

impl Os {
    /// The system this binary was built for.
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

fn absolute(value: Option<OsString>) -> Option<PathBuf> {
    value
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() || path.has_root())
}

fn windows_absolute(value: Option<OsString>) -> Option<PathBuf> {
    // Windows paths are not "absolute" by Unix rules on a Linux test host,
    // so accept any non-empty value for APPDATA.
    value.filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The data directory for `os`, looking variables up with `env`.
pub fn data_dir_for(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    match os {
        Os::Linux => absolute(env("XDG_DATA_HOME"))
            .or_else(|| absolute(env("HOME")).map(|home| home.join(".local").join("share")))
            .map(|base| base.join(APP_DIR)),
        Os::MacOs => absolute(env("HOME")).map(|home| {
            home.join("Library")
                .join("Application Support")
                .join(APP_DIR)
        }),
        Os::Windows => windows_absolute(env("APPDATA")).map(|base| base.join(APP_DIR)),
    }
}

/// The user configuration directory for `os` (used for Linux autostart files).
pub fn config_dir_for(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    match os {
        Os::Linux => absolute(env("XDG_CONFIG_HOME"))
            .or_else(|| absolute(env("HOME")).map(|home| home.join(".config"))),
        Os::MacOs => absolute(env("HOME")).map(|home| home.join("Library").join("Preferences")),
        Os::Windows => windows_absolute(env("APPDATA")),
    }
}

/// The data directory of the current user on this system.
pub fn data_dir() -> Option<PathBuf> {
    data_dir_for(Os::current(), |key| std::env::var_os(key))
}

/// The configuration directory of the current user on this system.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_for(Os::current(), |key| std::env::var_os(key))
}

/// The SQLite database inside a data directory.
pub fn database_path(data_dir: &Path) -> PathBuf {
    data_dir.join("astro-calendar.db")
}

/// The daemon's single-instance lock file inside a data directory.
pub fn lock_path(data_dir: &Path) -> PathBuf {
    data_dir.join("daemon.lock")
}
