//! The headless gate runner: the invariant registry, the selfcheck runner
//! and, at S00, the command-channel types of the `selfcheck` command.
//! `aurion-app` links this library, so the app and `aurion-cli selfcheck`
//! report the same table from the same code.
#![forbid(unsafe_code)]

pub mod channel;
pub mod cli;
pub mod harness;
pub mod paths;
pub mod registry;
pub mod selfcheck;
