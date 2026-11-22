//! L3 jurisdiction runtime: `rate_tables` (S09).
//!
//! L3 verifies packs, stores rule versions append-only, resolves them by
//! date and holds the vault's pin set. It names no jurisdiction: a cartridge
//! crate supplies the law (D-189).
#![forbid(unsafe_code)]

pub mod book_data;
pub mod content;
pub mod error;
pub mod rate_tables;
pub mod registry;
pub mod verify;

pub use crate::error::PackError;
pub use crate::rate_tables::{RateError, RuleVersionRecord, RuleVersionSet};
pub use crate::registry::compiled_cartridges;
pub use crate::verify::{LoadedPack, verify_pack};

/// The text of the L3 migrations with their global numbers (D-188). L3 may
/// not depend on a layer that applies migrations, so the composition root and
/// L4 turn these into the units that `l0.vault_container.migrate` applies.
pub const MIGRATIONS: &[(u32, &str, &str)] = &[(
    12,
    "0012_l3_s09",
    include_str!("../migrations/0012_l3_s09.sql"),
)];
