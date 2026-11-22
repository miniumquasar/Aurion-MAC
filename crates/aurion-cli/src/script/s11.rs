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

#[cfg(not(feature = "test-fixtures"))]
macro_rules! needs_fixtures {
    ($($name:ident),*) => {$(
        pub(super) fn $name(_actual: &mut Map<String, Value>) -> Result<(), String> {
            Err("the S11 scripts need a build with the test-fixtures feature".to_owned())
        }
    )*};
}

#[cfg(not(feature = "test-fixtures"))]
needs_fixtures!(tax_release, return_standard, return_cash, late_document, prepare_return);
