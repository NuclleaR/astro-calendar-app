//! Shared model, local store and IPC protocol for Astro Calendar.
//!
//! This crate has no network and no UI code (plan.md, research R2).

/// The name users see: window title, tray tooltip, sign-in pages, messages.
pub const APP_NAME: &str = "Astro Calendar";

pub mod ipc;
pub mod model;
pub mod paths;
pub mod series;
pub mod store;
