//! L3 jurisdiction runtime: `rate_tables` (S09).
//!
//! L3 verifies packs, stores rule versions append-only, resolves them by
//! date and holds the vault's pin set. It names no jurisdiction: a cartridge
//! crate supplies the law (D-189).
#![forbid(unsafe_code)]
