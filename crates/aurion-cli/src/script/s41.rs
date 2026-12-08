//! The scenario of S41: `s41-chart-equals-statements`, driven through `l4.commands.dispatch`. The
//! golden file is worked by hand (never from the program's output).

use serde_json::{Map, Value};

#[cfg(feature = "test-fixtures")]
pub(super) fn chart_equals_statements(actual: &mut Map<String, Value>) -> Result<(), String> {
    if let Value::Object(map) = crate::s41_checks::chart_equals_statements()? {
        actual.extend(map);
    }
    Ok(())
}

#[cfg(not(feature = "test-fixtures"))]
pub(super) fn chart_equals_statements(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("the S41 script needs a build with the test-fixtures feature".to_owned())
}
