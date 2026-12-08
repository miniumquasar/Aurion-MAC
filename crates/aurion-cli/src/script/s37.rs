//! The scenarios of S37: `s37-blue-guardrail`, `s37-narrative-key`, `s37-batch-approve-reverse` and
//! `s37-index-rebuild`, driven through `l4.commands.dispatch`. The golden files are worked by hand
//! (never from the program's output).

use serde_json::{Map, Value};

#[cfg(feature = "test-fixtures")]
fn fill(actual: &mut Map<String, Value>, value: Result<Value, String>) -> Result<(), String> {
    if let Value::Object(map) = value? {
        actual.extend(map);
    }
    Ok(())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn blue_guardrail(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s37_checks::blue_guardrail())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn narrative_key(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s37_checks::narrative_keys())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn batch_approve_reverse(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s37_checks::batch_approve_reverse())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn match_proposal(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s37_checks::match_proposal())
}

#[cfg(feature = "test-fixtures")]
pub(super) fn index_rebuild(actual: &mut Map<String, Value>) -> Result<(), String> {
    fill(actual, crate::s37_checks::index_rebuild())
}

#[cfg(not(feature = "test-fixtures"))]
macro_rules! needs_fixtures {
    ($($name:ident),*) => {$(
        pub(super) fn $name(_actual: &mut Map<String, Value>) -> Result<(), String> {
            Err("the S37 scripts need a build with the test-fixtures feature".to_owned())
        }
    )*};
}

#[cfg(not(feature = "test-fixtures"))]
needs_fixtures!(
    blue_guardrail,
    narrative_key,
    batch_approve_reverse,
    match_proposal,
    index_rebuild
);
