//! The scenarios of S38: `s38-air-gap` and `s38-redaction`, driven through `l4.commands.dispatch`
//! and the gate `l0.egress.request` with mock resolver and transport. The golden files are worked
//! by hand (never from the program's output).

use serde_json::{Map, Value};

#[cfg(feature = "test-fixtures")]
fn fill(actual: &mut Map<String, Value>, value: Result<Value, String>) -> Result<(), String> {
    if let Value::Object(map) = value? {
        actual.extend(map);
    }
    Ok(())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn air_gap(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s38_checks::air_gap())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn redaction(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s38_checks::redaction())
}

#[cfg(not(feature = "test-fixtures"))]
macro_rules! needs_fixtures {
    ($($name:ident),*) => {$(
        pub(super) fn $name(_actual: &mut Map<String, Value>) -> Result<(), String> {
            Err("the S38 scripts need a build with the test-fixtures feature".to_owned())
        }
    )*};
}

#[cfg(not(feature = "test-fixtures"))]
needs_fixtures!(air_gap, redaction);
