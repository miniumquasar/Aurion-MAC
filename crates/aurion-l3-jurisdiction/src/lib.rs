//! L3 jurisdiction runtime: `rate_tables` (S09).
//!
//! L3 verifies packs, stores rule versions append-only, resolves them by
//! date and holds the vault's pin set. It names no jurisdiction: a cartridge
//! crate supplies the law (D-189).
#![forbid(unsafe_code)]

pub mod content;
pub mod error;
pub mod registry;
pub mod verify;

pub use crate::error::PackError;
pub use crate::registry::compiled_cartridges;
pub use crate::verify::{LoadedPack, verify_pack};
