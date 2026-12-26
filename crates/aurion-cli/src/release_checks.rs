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

fn inv_s11(slice: Slice) -> Result<(), String> {
    let mut differences = crate::script::run("s11-tax-release")
        .ok_or_else(|| "the script s11-tax-release is not compiled".to_owned())?;
    // From S19: the German receipts basis releases the same way (DE-G12, a step of this script).
    if Slice::parse("S19").is_some_and(|first| slice >= first) {
        differences.extend(
            crate::script::run("s19-de-treatments")
                .ok_or_else(|| "the script s19-de-treatments is not compiled".to_owned())?,
        );
    }
    if differences.is_empty() {
        Ok(())
    } else {
        Err(differences.join("; "))
    }
}
