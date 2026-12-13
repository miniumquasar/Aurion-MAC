//! UK rule module version 3 (AC22, owner decision of 13 December 2026). The tax, the calendar,
//! the statutory period of a component and the corrections lines are version 2's own, run
//! unchanged. What version 3 adds is its return layout: boxes 6 to 9 are presented in whole
//! pounds, the pence left out, as the VAT return asks. Every amount inside AURION stays exact,
//! to the penny, and the drill of each box still shows it. Version 2 stays frozen (INV-C05).

use super::v2;

/// The module version this file is.
pub const MODULE_VERSION: u64 = 3;

/// The return layout of version 3: version 2's boxes, with boxes 6 to 9 in whole units.
pub const RETURNS: &str = include_str!("../../data/returns_v3.json");

/// The module version whose rules run for `module_version`: version 2's for version 3, any
/// other its own.
#[must_use]
pub fn rules_of(module_version: u64) -> u64 {
    if module_version == MODULE_VERSION {
        v2::MODULE_VERSION
    } else {
        module_version
    }
}
