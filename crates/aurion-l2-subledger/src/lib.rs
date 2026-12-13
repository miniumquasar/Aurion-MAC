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
pub mod matching;
pub mod open_items;

pub use crate::error::DocumentError;
pub use crate::ids::{
    AllocationId, ContactId, DraftId, ImportBatchId, MatchId, ReconciliationId, StatementLineId,
    TaxCodeId,
};

/// The text of the L2 migrations with their global numbers (D-188). L2 may not
/// depend on L0, so the composition root and L4 turn these into the units that
/// `l0.vault_container.migrate` applies.
pub const MIGRATIONS: &[(u32, &str, &str)] = &[
    (4, "0004_l2", include_str!("../migrations/0004_l2.sql")),
    (
        7,
        "0007_l2_s06",
        include_str!("../migrations/0007_l2_s06.sql"),
    ),
    (
        8,
        "0008_l2_s07",
        include_str!("../migrations/0008_l2_s07.sql"),
    ),
    (
        10,
        "0010_l2_s08",
        include_str!("../migrations/0010_l2_s08.sql"),
    ),
    (
        15,
        "0015_l2_s10",
        include_str!("../migrations/0015_l2_s10.sql"),
    ),
    (
        18,
        "0018_l2_s11",
        include_str!("../migrations/0018_l2_s11.sql"),
    ),
    (
        23,
        "0023_l2_s12",
        include_str!("../migrations/0023_l2_s12.sql"),
    ),
    (
        25,
        "0025_l2_s13",
        include_str!("../migrations/0025_l2_s13.sql"),
    ),
    (
        55,
        "0055_l2_quantity",
        include_str!("../migrations/0055_l2_quantity.sql"),
    ),
    (
        60,
        "0060_l2_cash_exit",
        include_str!("../migrations/0060_l2_cash_exit.sql"),
    ),
];

/// The audit codes L2 writes, declared to L1 and registered by the composition
/// root at start-up (D-189): the allocation codes of S06 and the import, match
/// and reconciliation codes of S07.
#[must_use]
pub fn audit_action_specs() -> Vec<aurion_l1_ledger::audit::AuditActionSpec> {
    [
        "ALLOCATION_MADE",
        "ALLOCATION_REMOVED",
        "ATTACHMENT_LINKED",
        "IMPORT_COMMITTED",
        "MATCH_MADE",
        "MATCH_REMOVED",
        "RECONCILIATION_FINALISED",
        "RECONCILIATION_REOPENED",
    ]
    .iter()
        .map(|code| aurion_l1_ledger::audit::AuditActionSpec::Action {
            code: (*code).to_owned(),
            declared_by: "aurion-l2-subledger".to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod testing;
