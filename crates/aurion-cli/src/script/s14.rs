//! The scenarios of S14: `s14-toy-month-close`, `s14-trail-verify` and `conformance-uk`, driven
//! through `l4.commands.dispatch`. The golden files are worked by hand (never from the program's
//! output).

use serde_json::{Map, Value};

#[cfg(feature = "test-fixtures")]
fn fill(actual: &mut Map<String, Value>, value: Result<Value, String>) -> Result<(), String> {
    if let Value::Object(map) = value? {
        actual.extend(map);
    }
    Ok(())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn toy_month_close(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s14_checks::toy_month_close())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn trail_verify(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s14_checks::trail_verify())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn conformance_uk(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s14_checks::conformance_uk())
}

#[cfg(not(feature = "test-fixtures"))]
macro_rules! needs_fixtures {
    ($($name:ident),*) => {$(
        pub(super) fn $name(_actual: &mut Map<String, Value>) -> Result<(), String> {
            Err("the S14 scripts need a build with the test-fixtures feature".to_owned())
        }
    )*};
}

#[cfg(not(feature = "test-fixtures"))]
needs_fixtures!(toy_month_close, trail_verify, conformance_uk);
