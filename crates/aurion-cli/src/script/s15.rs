//! The scenario of S15: `s15-ae-dated-rules` creates a UAE vault with the `ae` pack pinned,
//! lists the dated standard rate, looks it up either side of 2018-01-01 (AE-G04), shows the
//! rule blocked by AE-U16 failing closed (AE-G05) and drives the cartridge settings as the
//! Owner. The golden file is worked by hand from 06_CARTRIDGE_CONTRACT.md.

use serde_json::{Map, Value, json};

/// The golden file of `s15-ae-dated-rules`, worked by hand from AE-G04 and AE-G05.
pub(super) const GOLDEN: &str = include_str!("../../golden/s15-ae-dated-rules.json");

/// `s15-ae-dated-rules`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s15_ae_dated_rules(actual: &mut Map<String, Value>) -> Result<(), String> {
    let steps = crate::ae_checks::dated_rules()?;
    actual.insert("script".to_owned(), json!("s15-ae-dated-rules"));
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|(step, result)| json!({"step": step, "result": result}))
        .collect();
    actual.insert("steps".to_owned(), Value::Array(steps));
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s15_ae_dated_rules(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s15-ae-dated-rules needs a build with the test-fixtures feature".to_owned())
}
