//! The scenarios of the cartridges after the UK (Horizon 3), one golden file each. S15: `s15-ae-dated-rules` creates a UAE vault with the `ae` pack pinned,
//! lists the dated standard rate, looks it up either side of 2018-01-01 (AE-G04), shows the
//! rule blocked by AE-U16 failing closed (AE-G05) and drives the cartridge settings as the
//! Owner. The golden file is worked by hand from 06_CARTRIDGE_CONTRACT.md.

use serde_json::{Map, Value, json};

/// The cartridge scripts this module runs.
pub(super) const NAMES: [&str; 3] = ["s15-ae-dated-rules", "s16-ae-treatments", "s16-ae-recompute"];

/// Runs the cartridge script `name` against its golden file.
pub(super) fn run(name: &str) -> Option<Vec<String>> {
    match name {
        "s15-ae-dated-rules" => Some(super::compare(GOLDEN, s15_ae_dated_rules)),
        "s16-ae-treatments" => Some(super::compare(GOLDEN_S16, s16_ae_treatments)),
        "s16-ae-recompute" => Some(super::compare(GOLDEN_S16_RECOMPUTE, s16_ae_recompute)),
        _ => None,
    }
}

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

/// The golden file of `s16-ae-treatments`, worked by hand from AE-G01, G03, G07 to G11.
pub(super) const GOLDEN_S16: &str = include_str!("../../golden/s16-ae-treatments.json");

/// `s16-ae-treatments`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s16_ae_treatments(actual: &mut Map<String, Value>) -> Result<(), String> {
    let steps = crate::ae_checks::treatments()?;
    actual.insert("script".to_owned(), json!("s16-ae-treatments"));
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|(step, result)| json!({"step": step, "result": result}))
        .collect();
    actual.insert("steps".to_owned(), Value::Array(steps));
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s16_ae_treatments(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s16-ae-treatments needs a build with the test-fixtures feature".to_owned())
}

/// The golden file of `s16-ae-recompute`, worked by hand: 5% under pack 1, 10% under the
/// test pack 2, and the stored amounts unchanged by the upgrade.
pub(super) const GOLDEN_S16_RECOMPUTE: &str = include_str!("../../golden/s16-ae-recompute.json");

/// `s16-ae-recompute`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s16_ae_recompute(actual: &mut Map<String, Value>) -> Result<(), String> {
    let steps = crate::ae_checks::recompute()?;
    actual.insert("script".to_owned(), json!("s16-ae-recompute"));
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|(step, result)| json!({"step": step, "result": result}))
        .collect();
    actual.insert("steps".to_owned(), Value::Array(steps));
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s16_ae_recompute(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s16-ae-recompute needs a build with the test-fixtures feature".to_owned())
}
