//! T076: the XDG autostart entry (research R13; Linux only).
#![cfg(target_os = "linux")]

mod support;

use std::ffi::OsStr;
use std::path::Path;

use astro_daemon::autostart::{desktop_entry, desktop_file, ensure};
use support::temp_dir;

#[test]
fn the_file_lives_in_the_config_home() {
    assert_eq!(
        desktop_file(Some(OsStr::new("/tmp/cfg")), Some(Path::new("/home/me"))),
        Some(Path::new("/tmp/cfg/autostart/astro-daemon.desktop").to_path_buf())
    );
    // An empty or relative XDG_CONFIG_HOME is ignored (XDG base directory rules).
    assert_eq!(
        desktop_file(Some(OsStr::new("")), Some(Path::new("/home/me"))),
        Some(Path::new("/home/me/.config/autostart/astro-daemon.desktop").to_path_buf())
    );
    assert_eq!(
        desktop_file(Some(OsStr::new("cfg")), Some(Path::new("/home/me"))),
        Some(Path::new("/home/me/.config/autostart/astro-daemon.desktop").to_path_buf())
    );
    assert_eq!(desktop_file(None, None), None);
}

#[test]
fn a_missing_file_is_written_with_the_daemon_path() {
    let config = temp_dir();
    let file = desktop_file(Some(config.as_os_str()), None).unwrap();
    let exe = Path::new("/opt/Astro Calendar/astro-daemon");
    assert!(ensure(&file, exe).unwrap(), "written");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("[Desktop Entry]\n"));
    assert!(text.contains("Type=Application\n"));
    assert!(text.contains("Name=Astro Calendar\n"));
    assert!(text.contains("Exec=\"/opt/Astro Calendar/astro-daemon\"\n"));
    assert_eq!(text, desktop_entry(exe));
}

#[test]
fn an_existing_file_stays_unchanged() {
    let config = temp_dir();
    let file = desktop_file(Some(config.as_os_str()), None).unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    // The user's own edit, for example `Hidden=true` to turn autostart off.
    std::fs::write(&file, "[Desktop Entry]\nHidden=true\n").unwrap();
    assert!(!ensure(&file, Path::new("/usr/bin/astro-daemon")).unwrap());
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "[Desktop Entry]\nHidden=true\n"
    );
}

#[test]
fn special_characters_in_the_path_are_escaped() {
    let entry = desktop_entry(Path::new("/home/a$b/astro-daemon"));
    assert!(
        entry.contains("Exec=\"/home/a\\\\$b/astro-daemon\"\n"),
        "{entry}"
    );
}
