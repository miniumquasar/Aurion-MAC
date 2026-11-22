//! The scenarios of S10: `s10-uk-rounding-examples` reproduces each official rounding
//! example of 01_RESEARCH.md section 1 (and the worked values of 06_CARTRIDGE_CONTRACT.md
//! UK-G01 to G06, G14 to G18) to the minor unit through the previews of a vault pinned to
//! the UK pack, and `s10-uk-credit-notes` posts an invoice and a credit note against it.
//! Everything goes through `l4.commands.dispatch`. The golden files are worked by hand
//! (never from the program's output).

use serde_json::{Map, Value, json};

/// `s10-uk-rounding-examples`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s10_uk_rounding_examples(actual: &mut Map<String, Value>) -> Result<(), String> {
    let steps = crate::uk_checks::rounding_examples()?;
    actual.insert("script".to_owned(), json!("s10-uk-rounding-examples"));
    actual.insert("steps".to_owned(), Value::Array(steps));
    Ok(())
}

/// `s10-uk-credit-notes`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s10_uk_credit_notes(actual: &mut Map<String, Value>) -> Result<(), String> {
    let cases = crate::uk_checks::credit_note_cases()?;
    actual.insert("script".to_owned(), json!("s10-uk-credit-notes"));
    let steps: Vec<Value> = cases
        .into_iter()
        .map(|(step, result)| json!({"step": step, "result": result}))
        .collect();
    actual.insert("steps".to_owned(), Value::Array(steps));
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s10_uk_rounding_examples(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s10-uk-rounding-examples needs a build with the test-fixtures feature".to_owned())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s10_uk_credit_notes(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s10-uk-credit-notes needs a build with the test-fixtures feature".to_owned())
}
