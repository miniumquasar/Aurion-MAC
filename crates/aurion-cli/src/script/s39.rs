//! The scenarios of S39: `s39-closed-set`, `s39-switch-off`, `s39-loopback`,
//! `s39-model-absent-close` and `s39-model-killed-close`, driven through `l4.commands.dispatch`
//! with a stub model process on a loopback port. The golden files are worked by hand (never from
//! the program's output).

use serde_json::{Map, Value};

#[cfg(feature = "test-fixtures")]
fn fill(actual: &mut Map<String, Value>, value: Result<Value, String>) -> Result<(), String> {
    if let Value::Object(map) = value? {
        actual.extend(map);
    }
    Ok(())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn closed_set(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s39_checks::closed_set())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn switch_off(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s39_checks::switch_off())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn loopback(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s39_checks::loopback_scenario())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn model_absent_close(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s39_checks::model_absent_close())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn model_killed_close(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s39_checks::model_killed_close())
}

#[cfg(not(feature = "test-fixtures"))]
macro_rules! needs_fixtures {
    ($($name:ident),*) => {$(
        pub(super) fn $name(_actual: &mut Map<String, Value>) -> Result<(), String> {
            Err("the S39 scripts need a build with the test-fixtures feature".to_owned())
        }
    )*};
}

#[cfg(not(feature = "test-fixtures"))]
needs_fixtures!(closed_set, switch_off, loopback, model_absent_close, model_killed_close);
