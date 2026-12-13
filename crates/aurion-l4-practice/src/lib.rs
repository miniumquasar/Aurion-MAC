//! L4 practice shell: `permissions` and `commands` (S01).
//!
//! `permissions` authenticates the one built-in local user and is the only
//! place that builds a `HumanActor`. `commands` holds the single registry of
//! named commands and dispatches each one, through `authorize`, to its
//! handler; it is the single command channel between the UI and the kernel
//! (D-90).
#![forbid(unsafe_code)]

pub mod commands;
pub mod checklist;
pub mod engagement;
pub mod registers;
pub mod exchange;
pub mod import;
pub mod import_opening;
pub mod library;
pub mod licensing;
pub mod permissions;

#[cfg(test)]
mod testing;
