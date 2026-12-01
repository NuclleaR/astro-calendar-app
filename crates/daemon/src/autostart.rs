//! The XDG autostart entry, so the daemon starts at login (FR-022, research R13; Linux only).
//!
//! The file is written once. An existing file is the user's choice and is never changed, so
//! `Hidden=true` there turns autostart off for good.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "astro-daemon.desktop";

/// `$XDG_CONFIG_HOME/autostart/astro-daemon.desktop`, or `~/.config/...` when the variable is
/// unset, empty or relative (XDG base directory rules).
pub fn desktop_file(xdg_config_home: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let config = xdg_config_home
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home.map(|home| home.join(".config")))?;
    Some(config.join("autostart").join(FILE_NAME))
}

/// The entry for the current user, from the environment.
pub fn user_desktop_file() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    desktop_file(xdg.as_deref(), home.as_deref())
}

/// A path as one quoted argument of `Exec` (Desktop Entry Specification, "The Exec key"),
/// with the string escaping of the file format on top.
fn exec_argument(path: &Path) -> String {
    let mut quoted = String::from("\"");
    for c in path.to_string_lossy().chars() {
        match c {
            // Escaped inside the quotes, then the backslash itself is escaped for the file.
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// The file's content.
pub fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Comment=Calendar sync and reminders\n\
         Exec={exec}\n\
         Icon=x-office-calendar\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        name = astro_core::APP_NAME,
        exec = exec_argument(exe),
    )
}

/// Writes the entry unless the file exists. Returns whether it was written.
pub fn ensure(file: &Path, exe: &Path) -> io::Result<bool> {
    if file.exists() {
        return Ok(false);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, desktop_entry(exe))?;
    Ok(true)
}
