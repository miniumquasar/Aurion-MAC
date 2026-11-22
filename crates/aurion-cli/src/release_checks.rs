//! The selfcheck row of S11: INV-S11, the release of deferred base and tax by allocation and
//! un-allocation is exact and reversible. The case runs the script `s11-tax-release` on a UK
//! cash vault and requires it to equal the hand-worked golden file; the same numbers are
//! asserted at L2 (`open_items::release_tests`) on the test cartridge.

use crate::harness::{Binding, Slice};

/// The bindings of the S11 rows.
pub const BINDINGS: &[Binding] = &[Binding {
    id: "INV-S11",
    check: inv_s11,
}];

fn inv_s11(_slice: Slice) -> Result<(), String> {
    let differences = crate::script::run("s11-tax-release")
        .ok_or_else(|| "the script s11-tax-release is not compiled".to_owned())?;
    if differences.is_empty() {
        Ok(())
    } else {
        Err(differences.join("; "))
    }
}
