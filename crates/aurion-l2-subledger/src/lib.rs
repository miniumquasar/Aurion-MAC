//! L2 subledgers: `documents` and `open_items` (S04).
//!
//! A subledger turns business documents into intents; it never writes
//! postings (D-54). L1 `posting` validates and commits them. L2 names no
//! jurisdiction: tax arrives only through [`documents::TaxDeterminer`], and
//! until a cartridge is pinned that is the built-in
//! [`documents::ManualTaxDeterminer`] over user-defined flat-rate codes (D-20).
#![forbid(unsafe_code)]

pub mod documents;
pub mod error;
pub mod ids;
pub mod open_items;

pub use crate::error::DocumentError;
pub use crate::ids::{ContactId, DraftId, TaxCodeId};

/// The text of the L2 migrations with their global numbers (D-188). L2 may not
/// depend on L0, so the composition root and L4 turn these into the units that
/// `l0.vault_container.migrate` applies.
pub const MIGRATIONS: &[(u32, &str, &str)] =
    &[(4, "0004_l2", include_str!("../migrations/0004_l2.sql"))];

#[cfg(test)]
mod testing;
