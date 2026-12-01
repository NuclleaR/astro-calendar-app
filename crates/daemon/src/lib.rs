//! The Astro Calendar background daemon: the only process that talks to the network
//! (plan.md, research R2).

pub mod accounts;
#[cfg(target_os = "linux")]
pub mod autostart;
pub mod config;
pub mod conflicts;
pub mod http;
pub mod lifecycle;
pub mod oauth;
pub mod provider;
pub mod reminders;
pub mod scheduler;
pub mod secrets;
pub mod server;
pub mod sync;
pub mod tokens;
#[cfg(target_os = "linux")]
pub mod tray;
