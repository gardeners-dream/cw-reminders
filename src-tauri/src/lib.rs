//! Sticky Reminders. `core` is the data model and every change to it, and is
//! the place for new reminder features; `mcp` is the Claude server; the rest
//! is the desktop app around them.

pub mod claude;
pub mod core;
pub mod layout;
pub mod mcp;
pub mod natural;
pub mod migrate;
pub mod trace;
pub mod update;

mod app;
mod platform;

pub use app::run;
