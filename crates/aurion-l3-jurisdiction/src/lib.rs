//! L3 jurisdiction runtime: `rate_tables` (S09).
//!
//! L3 verifies packs, stores rule versions append-only, resolves them by
//! date and holds the vault's pin set. It names no jurisdiction: a cartridge
//! crate supplies the law (D-189).
#![forbid(unsafe_code)]

pub mod book_data;
pub mod calendar;
pub mod config;
pub mod content;
pub mod error;
pub mod handoff;
pub mod identifier;
pub mod pin;
pub mod rate_tables;
pub mod registry;
pub mod report_maps;
pub mod tax_module;
pub mod unified_overlay;
pub mod verify;

#[cfg(test)]
mod tax_module_tests;
#[cfg(test)]
mod uk_tests;
#[cfg(test)]
mod ae_tests;
#[cfg(test)]
mod de_tests;

pub use crate::error::PackError;
pub use crate::pin::{DriftReport, PinError, PinReceipt, drift_report, pin_pack_set};
pub use crate::rate_tables::{RateError, RuleVersionRecord, RuleVersionSet};
pub use crate::registry::compiled_cartridges;
pub use crate::verify::{LoadedPack, verify_pack};

/// The text of the L3 migrations with their global numbers (D-188). L3 may
/// not depend on a layer that applies migrations, so the composition root and
/// L4 turn these into the units that `l0.vault_container.migrate` applies.
pub const MIGRATIONS: &[(u32, &str, &str)] = &[
    (
        12,
        "0012_l3_s09",
        include_str!("../migrations/0012_l3_s09.sql"),
    ),
    (
        14,
        "0014_l3_s09_config",
        include_str!("../migrations/0014_l3_s09_config.sql"),
    ),
    (
        16,
        "0016_l3_s10",
        include_str!("../migrations/0016_l3_s10.sql"),
    ),
    (
        19,
        "0019_l3_s11",
        include_str!("../migrations/0019_l3_s11.sql"),
    ),
    (
        26,
        "0026_l3_s14",
        include_str!("../migrations/0026_l3_s14.sql"),
    ),
    (
        61,
        "0061_l3_vat_handoff",
        include_str!("../migrations/0061_l3_vat_handoff.sql"),
    ),
    (
        66,
        "0066_l3_tracking",
        include_str!("../migrations/0066_l3_tracking.sql"),
    ),
];

/// The audit codes L3 writes, declared to L1 and registered by the composition
/// root at start-up (D-189): `PACK_PINNED` of the pin-set unit (S09).
#[must_use]
pub fn audit_action_specs() -> Vec<aurion_l1_ledger::audit::AuditActionSpec> {
    ["PACK_PINNED", "RETURN_PREPARED"]
        .iter()
        .map(|code| aurion_l1_ledger::audit::AuditActionSpec::Action {
            code: (*code).to_owned(),
            declared_by: "aurion-l3-jurisdiction".to_owned(),
        })
        .collect()
}
