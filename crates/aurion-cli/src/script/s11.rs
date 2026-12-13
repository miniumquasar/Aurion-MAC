//! The scenarios of S11: cash-basis release of tax and the UK VAT return draft, driven
//! through `l4.commands.dispatch` on a vault pinned to a UK pack that names module version 2.
//! The golden files are worked by hand (never from the program's output).

use serde_json::{Map, Value};

#[cfg(feature = "test-fixtures")]
fn fill(actual: &mut Map<String, Value>, value: Result<Value, String>) -> Result<(), String> {
    if let Value::Object(map) = value? {
        actual.extend(map);
    }
    Ok(())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn tax_release(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s11_checks::tax_release_steps())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn return_standard(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s11_checks::return_standard())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn return_cash(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s11_checks::return_cash())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn late_document(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s11_checks::late_document())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn prepare_return(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s11_checks::prepare_return())
}

/// The six UK reference quarters of the Acceptance Addendum v0.6 (B1).
macro_rules! quarters {
    ($($name:ident => $text:literal),*) => {$(
        #[cfg(feature = "test-fixtures")]
        pub(super) fn $name(actual: &mut Map<String, Value>) -> Result<(), String> {
            fill(actual, crate::uk_quarter_checks::quarter($text))
        }
    )*};
}

/// G: the accountant's checklist page.
#[cfg(feature = "test-fixtures")]
pub(super) fn accountant_checklist(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::checklist_checks::accountant_checklist())
}

/// AC32: independent numbers (F2).
#[cfg(feature = "test-fixtures")]
pub(super) fn independent_numbers(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::numbers_checks::independent_numbers())
}

/// AC34, AC29 and E4: the practice registers (E2 to E4).
#[cfg(feature = "test-fixtures")]
pub(super) fn practice_registers(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::registers_checks::practice_registers())
}

/// AC27: practice acceptance (E1).
#[cfg(feature = "test-fixtures")]
pub(super) fn practice_acceptance(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::engagement_checks::practice_acceptance())
}

/// AC24: the VAT handoff record on UK-01 (D1).
#[cfg(feature = "test-fixtures")]
pub(super) fn uk_handoff(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::uk_quarter_checks::handoff())
}

quarters!(uk_01 => "uk-01", uk_02 => "uk-02", uk_03 => "uk-03", uk_04 => "uk-04", uk_05 => "uk-05", uk_01b => "uk-01b");

#[cfg(not(feature = "test-fixtures"))]
macro_rules! needs_fixtures {
    ($($name:ident),*) => {$(
        pub(super) fn $name(_actual: &mut Map<String, Value>) -> Result<(), String> {
            Err("the S11 scripts need a build with the test-fixtures feature".to_owned())
        }
    )*};
}

#[cfg(not(feature = "test-fixtures"))]
needs_fixtures!(
    tax_release, return_standard, return_cash, late_document, prepare_return, uk_01, uk_02, uk_03, uk_04,
    uk_05, uk_01b, uk_handoff, practice_acceptance, practice_registers, independent_numbers, accountant_checklist
);
