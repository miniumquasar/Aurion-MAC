//! The EU VAT overlay, module version 2 (S26): version 1's facts, unchanged, and the map of
//! the recapitulative-statement draft of each national cartridge. The draft is built by the
//! host from stored components, grouped by customer; the overlay computes nothing on it.
//!
//! Sources: 06 "EU VAT overlay" (fields R1 to R3), EU-U04 and EU-U13 and the decisions D5,
//! D6, D10 and D12 of `docs/research/EU.md`.

/// The module version this file is.
pub const MODULE_VERSION: u64 = 2;

/// The statement maps of this module version.
pub const RETURNS: &str = include_str!("../../data/returns_v2.json");
