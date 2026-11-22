//! The scenarios of S09: `s09-tampered-pack` installs each tampered variant (a) to (m) of
//! INV-C02 into a vault pinned to TP pack 1 and records the refusal code of each, and that
//! nothing was stored, pinned or audited; `s09-configuration` drives the cartridge
//! settings of the pinned pack as the Owner and as a Preparer. Everything goes through
//! `l4.commands.dispatch`. The golden files are worked by hand from 07_INVARIANTS.md
//! INV-C02 and 08_BUILD_SLICES.md S09 (never from the program's output).

use serde_json::{Map, Value, json};

/// `s09-tampered-pack`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s09_tampered_pack(actual: &mut Map<String, Value>) -> Result<(), String> {
    let run = crate::pack_checks::tampered_pack_refusals()?;
    actual.insert("script".to_owned(), json!("s09-tampered-pack"));
    let variants: Vec<Value> = run
        .refusals
        .iter()
        .map(|refusal| json!({"variant": refusal.letter.to_string(), "result": refusal.code}))
        .collect();
    actual.insert("variants".to_owned(), Value::Array(variants));
    actual.insert("packs_installed".to_owned(), json!(run.packs_listed));
    actual.insert("audit_rows_added".to_owned(), json!(run.audit_rows_added));
    actual.insert("pin_sets".to_owned(), json!(run.pin_sets));
    Ok(())
}

/// `s09-configuration`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s09_configuration(actual: &mut Map<String, Value>) -> Result<(), String> {
    let cases = crate::pack_checks::configuration_cases()?;
    actual.insert("script".to_owned(), json!("s09-configuration"));
    let steps: Vec<Value> = cases
        .into_iter()
        .map(|(step, result)| json!({"step": step, "result": result}))
        .collect();
    actual.insert("steps".to_owned(), Value::Array(steps));
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s09_tampered_pack(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s09-tampered-pack needs a build with the test-fixtures feature".to_owned())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s09_configuration(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s09-configuration needs a build with the test-fixtures feature".to_owned())
}
