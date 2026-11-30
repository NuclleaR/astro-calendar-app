//! T008: per-OS data and config directories (research R15).

use std::ffi::OsString;
use std::path::PathBuf;

use astro_core::paths::{Os, config_dir_for, data_dir_for};

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |key| {
        pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| OsString::from(v))
    }
}

#[test]
fn linux_prefers_xdg_data_home() {
    let dir = data_dir_for(
        Os::Linux,
        env(&[("XDG_DATA_HOME", "/x/data"), ("HOME", "/home/u")]),
    );
    assert_eq!(dir, Some(PathBuf::from("/x/data/astro-calendar")));
}

#[test]
fn linux_falls_back_to_home_local_share() {
    let dir = data_dir_for(Os::Linux, env(&[("HOME", "/home/u")]));
    assert_eq!(
        dir,
        Some(PathBuf::from("/home/u/.local/share/astro-calendar"))
    );
}

#[test]
fn linux_ignores_relative_xdg_data_home() {
    let dir = data_dir_for(
        Os::Linux,
        env(&[("XDG_DATA_HOME", "rel"), ("HOME", "/home/u")]),
    );
    assert_eq!(
        dir,
        Some(PathBuf::from("/home/u/.local/share/astro-calendar"))
    );
}

#[test]
fn macos_uses_application_support() {
    let dir = data_dir_for(Os::MacOs, env(&[("HOME", "/Users/u")]));
    assert_eq!(
        dir,
        Some(PathBuf::from(
            "/Users/u/Library/Application Support/astro-calendar"
        ))
    );
}

#[test]
fn windows_uses_appdata() {
    let dir = data_dir_for(
        Os::Windows,
        env(&[("APPDATA", r"C:\Users\u\AppData\Roaming")]),
    );
    assert_eq!(
        dir,
        Some(PathBuf::from(r"C:\Users\u\AppData\Roaming").join("astro-calendar"))
    );
}

#[test]
fn missing_environment_gives_none() {
    assert_eq!(data_dir_for(Os::Linux, env(&[])), None);
    assert_eq!(data_dir_for(Os::MacOs, env(&[])), None);
    assert_eq!(data_dir_for(Os::Windows, env(&[])), None);
}

#[test]
fn linux_config_dir_prefers_xdg_config_home() {
    let dir = config_dir_for(
        Os::Linux,
        env(&[("XDG_CONFIG_HOME", "/x/cfg"), ("HOME", "/home/u")]),
    );
    assert_eq!(dir, Some(PathBuf::from("/x/cfg")));
    let dir = config_dir_for(Os::Linux, env(&[("HOME", "/home/u")]));
    assert_eq!(dir, Some(PathBuf::from("/home/u/.config")));
}
