//! The scenario of S36: `s36-queue-colours`, driven through `l4.commands.dispatch`. The golden file
//! is worked by hand (never from the program's output).

use serde_json::{Map, Value};

#[cfg(feature = "test-fixtures")]
pub(super) fn queue_colours(actual: &mut Map<String, Value>) -> Result<(), String> {
    if let Value::Object(map) = crate::s36_checks::queue_colours()? {
        actual.extend(map);
    }
    Ok(())
}

#[cfg(not(feature = "test-fixtures"))]
pub(super) fn queue_colours(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("the S36 script needs a build with the test-fixtures feature".to_owned())
}
