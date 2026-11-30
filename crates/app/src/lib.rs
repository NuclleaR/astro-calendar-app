//! astro-calendar app library: everything the binary uses, split out so tests can reach it.

rust_i18n::i18n!("locales", fallback = "en");

pub mod daemon_link;
pub mod i18n;
pub mod layout;
pub mod views;
