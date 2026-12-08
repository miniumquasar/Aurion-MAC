//! The scenarios of S40: `s40-activity`, `s40-ratios-all-cartridges` and `s40-ratio-refusals`,
//! driven through `l4.commands.dispatch`. The golden files are worked by hand (never from the
//! program's output).

use serde_json::{Map, Value};

#[cfg(feature = "test-fixtures")]
fn fill(actual: &mut Map<String, Value>, value: Result<Value, String>) -> Result<(), String> {
    if let Value::Object(map) = value? {
        actual.extend(map);
    }
    Ok(())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn activity(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s40_checks::activity())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn ratios_all_cartridges(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s40_checks::ratios_all_cartridges())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn ratio_refusals(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s40_checks::ratio_refusals())
}

#[cfg(not(feature = "test-fixtures"))]
macro_rules! needs_fixtures {
    ($($name:ident),*) => {$(
        pub(super) fn $name(_actual: &mut Map<String, Value>) -> Result<(), String> {
            Err("the S40 scripts need a build with the test-fixtures feature".to_owned())
        }
    )*};
}

#[cfg(not(feature = "test-fixtures"))]
needs_fixtures!(activity, ratios_all_cartridges, ratio_refusals);
