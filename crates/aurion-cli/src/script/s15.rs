//! The scenarios of the cartridges after the UK (Horizon 3), one golden file each. S15: `s15-ae-dated-rules` creates a UAE vault with the `ae` pack pinned,
//! lists the dated standard rate, looks it up either side of 2018-01-01 (AE-G04), shows the
//! rule blocked by AE-U16 failing closed (AE-G05) and drives the cartridge settings as the
//! Owner. The golden file is worked by hand from 06_CARTRIDGE_CONTRACT.md.

use serde_json::{Map, Value, json};

/// The cartridge scripts this module runs.
pub(super) const NAMES: [&str; 53] = [
    "s15-ae-dated-rules",
    "s16-ae-treatments",
    "s16-ae-recompute",
    "s17-ae-vat201",
    "s17-ae-late-document",
    "s17-other-vaults-unmoved",
    "s18-de-dated-rules",
    "s18-de-fiscal-year",
    "s19-de-treatments",
    "s19-de-recompute",
    "s21-fr-dated-rules",
    "s21-fr-ledger-policy",
    "s22-fr-treatments",
    "s22-fr-recompute",
    "s24-eu-dated-rules",
    "s24-eu-pack-refusals",
    "s24-eu-vat-prefix",
    "s25-eu-facts",
    "s25-eu-recompute",
    "s26-eu-recap",
    "s26-other-vaults-unmoved",
    "conformance-eu",
    "s27-us-dated-rules",
    "s30-in-dated-rules",
    "s30-in-hsn-rule",
    "s31-in-treatments",
    "s31-in-numbering",
    "s31-in-recompute",
    "s32-in-gstr3b",
    "s32-in-finalised",
    "s32-other-vaults-unmoved",
    "conformance-in",
    "s33-bd-dated-rules",
    "s33-bd-calendar",
    "s33-bd-creation-guard",
    "s34-bd-treatments",
    "s34-bd-recompute",
    "s28-us-treatments",
    "s28-us-recompute",
    "s29-us-01114",
    "s29-us-late-document",
    "s29-other-vaults-unmoved",
    "conformance-us",
    "conformance-us-sales-tx",
    "s20-de-ustva",
    "s20-de-finalised-refused",
    "s20-other-vaults-unmoved",
    "conformance-de",
    "conformance-ae",
    "s23-fr-ca3",
    "s23-fr-finalised",
    "s23-other-vaults-unmoved",
    "conformance-fr",
];

/// Runs the cartridge script `name` against its golden file.
pub(super) fn run(name: &str) -> Option<Vec<String>> {
    match name {
        "s15-ae-dated-rules" => Some(super::compare(GOLDEN, s15_ae_dated_rules)),
        "s16-ae-treatments" => Some(super::compare(GOLDEN_S16, s16_ae_treatments)),
        "s16-ae-recompute" => Some(super::compare(GOLDEN_S16_RECOMPUTE, s16_ae_recompute)),
        "s17-ae-vat201" => Some(super::compare(GOLDEN_S17, |actual| s17_ae(actual, "s17-ae-vat201"))),
        "s17-ae-late-document" => Some(super::compare(GOLDEN_S17_LATE, |actual| s17_ae(actual, "s17-ae-late-document"))),
        "s17-other-vaults-unmoved" => Some(super::compare(GOLDEN_S17_UNMOVED, |actual| s17_ae(actual, "s17-other-vaults-unmoved"))),
        "s18-de-dated-rules" => Some(super::compare(GOLDEN_S18, s18_de_dated_rules)),
        "s18-de-fiscal-year" => Some(super::compare(GOLDEN_S18_YEAR, s18_de_fiscal_year)),
        "s19-de-treatments" => Some(super::compare(GOLDEN_S19, s19_de_treatments)),
        "s19-de-recompute" => Some(super::compare(GOLDEN_S19_RECOMPUTE, s19_de_recompute)),
        "s21-fr-dated-rules" => Some(super::compare(GOLDEN_S21, s21_fr_dated_rules)),
        "s21-fr-ledger-policy" => Some(super::compare(GOLDEN_S21_POLICY, s21_fr_ledger_policy)),
        "s22-fr-treatments" => Some(super::compare(GOLDEN_S22, s22_fr_treatments)),
        "s22-fr-recompute" => Some(super::compare(GOLDEN_S22_RECOMPUTE, s22_fr_recompute)),
        "s24-eu-dated-rules" => Some(super::compare(GOLDEN_S24, |actual| s24_eu(actual, "s24-eu-dated-rules"))),
        "s24-eu-pack-refusals" => Some(super::compare(GOLDEN_S24_REFUSALS, |actual| s24_eu(actual, "s24-eu-pack-refusals"))),
        "s24-eu-vat-prefix" => Some(super::compare(GOLDEN_S24_PREFIX, |actual| s24_eu(actual, "s24-eu-vat-prefix"))),
        "s25-eu-facts" => Some(super::compare(GOLDEN_S25, |actual| s25_eu(actual, "s25-eu-facts"))),
        "s25-eu-recompute" => Some(super::compare(GOLDEN_S25_RECOMPUTE, |actual| s25_eu(actual, "s25-eu-recompute"))),
        "s26-eu-recap" => Some(super::compare(GOLDEN_S26, |actual| s26_eu(actual, "s26-eu-recap"))),
        "s26-other-vaults-unmoved" => Some(super::compare(GOLDEN_S26_UNMOVED, |actual| s26_eu(actual, "s26-other-vaults-unmoved"))),
        "conformance-eu" => Some(super::compare(GOLDEN_CONFORMANCE_EU, conformance_eu)),
        "s27-us-dated-rules" => Some(super::compare(GOLDEN_S27, s27_us)),
        "s30-in-dated-rules" => Some(super::compare(GOLDEN_S30, |actual| s30_in(actual, "s30-in-dated-rules"))),
        "s30-in-hsn-rule" => Some(super::compare(GOLDEN_S30_HSN, |actual| s30_in(actual, "s30-in-hsn-rule"))),
        "s31-in-treatments" => Some(super::compare(GOLDEN_S31, |actual| s31_in(actual, "s31-in-treatments"))),
        "s31-in-numbering" => Some(super::compare(GOLDEN_S31_NUMBERING, |actual| s31_in(actual, "s31-in-numbering"))),
        "s31-in-recompute" => Some(super::compare(GOLDEN_S31_RECOMPUTE, |actual| s31_in(actual, "s31-in-recompute"))),
        "s34-bd-treatments" => Some(super::compare(GOLDEN_S34, |actual| s34_bd(actual, "s34-bd-treatments"))),
        "s34-bd-recompute" => Some(super::compare(GOLDEN_S34_RECOMPUTE, |actual| s34_bd(actual, "s34-bd-recompute"))),
        "s32-in-gstr3b" => Some(super::compare(GOLDEN_S32, |actual| s32_in(actual, "s32-in-gstr3b"))),
        "s32-in-finalised" => Some(super::compare(GOLDEN_S32_FINALISED, |actual| s32_in(actual, "s32-in-finalised"))),
        "s32-other-vaults-unmoved" => Some(super::compare(GOLDEN_S32_UNMOVED, |actual| s32_in(actual, "s32-other-vaults-unmoved"))),
        "conformance-in" => Some(super::compare(GOLDEN_CONFORMANCE_IN, conformance_in)),
        "s33-bd-dated-rules" => Some(super::compare(GOLDEN_S33, |actual| s33_bd(actual, "s33-bd-dated-rules"))),
        "s33-bd-calendar" => Some(super::compare(GOLDEN_S33_CALENDAR, |actual| s33_bd(actual, "s33-bd-calendar"))),
        "s33-bd-creation-guard" => Some(super::compare(GOLDEN_S33_GUARD, |actual| s33_bd(actual, "s33-bd-creation-guard"))),
        "s28-us-treatments" => Some(super::compare(GOLDEN_S28, |actual| s28_us(actual, "s28-us-treatments"))),
        "s28-us-recompute" => Some(super::compare(GOLDEN_S28_RECOMPUTE, |actual| s28_us(actual, "s28-us-recompute"))),
        "s29-us-01114" => Some(super::compare(GOLDEN_S29, |actual| s29_us(actual, "s29-us-01114"))),
        "s29-us-late-document" => Some(super::compare(GOLDEN_S29_LATE, |actual| s29_us(actual, "s29-us-late-document"))),
        "s29-other-vaults-unmoved" => Some(super::compare(GOLDEN_S29_UNMOVED, |actual| s29_us(actual, "s29-other-vaults-unmoved"))),
        "conformance-us" => Some(super::compare(GOLDEN_CONFORMANCE_US, conformance_us)),
        "conformance-us-sales-tx" => Some(super::compare(GOLDEN_CONFORMANCE_USTX, conformance_us_sales_tx)),
        "s20-de-ustva" => Some(super::compare(GOLDEN_S20, |actual| s20_de(actual, "s20-de-ustva"))),
        "s20-de-finalised-refused" => Some(super::compare(GOLDEN_S20_FINALISED, |actual| s20_de(actual, "s20-de-finalised-refused"))),
        "s20-other-vaults-unmoved" => Some(super::compare(GOLDEN_S20_UNMOVED, |actual| s20_de(actual, "s20-other-vaults-unmoved"))),
        "conformance-de" => Some(super::compare(GOLDEN_CONFORMANCE_DE, conformance_de)),
        "conformance-ae" => Some(super::compare(GOLDEN_CONFORMANCE_AE, conformance_ae)),
        "s23-fr-ca3" => Some(super::compare(GOLDEN_S23, |actual| s23_fr(actual, "s23-fr-ca3"))),
        "s23-fr-finalised" => Some(super::compare(GOLDEN_S23_FINALISED, |actual| s23_fr(actual, "s23-fr-finalised"))),
        "s23-other-vaults-unmoved" => Some(super::compare(GOLDEN_S23_UNMOVED, |actual| s23_fr(actual, "s23-other-vaults-unmoved"))),
        "conformance-fr" => Some(super::compare(GOLDEN_CONFORMANCE_FR, conformance_fr)),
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

/// The golden file of `s18-de-dated-rules`, worked by hand from DE-G06, DE-G07 as corrected
/// by the research session, and the refusal codes of INV-C02.
pub(super) const GOLDEN_S18: &str = include_str!("../../golden/s18-de-dated-rules.json");

/// The golden file of `s18-de-fiscal-year`, worked by hand: twelve months at most, and the
/// due days from the tenth-day rule, the standing extension and the 2027 calendar.
pub(super) const GOLDEN_S18_YEAR: &str = include_str!("../../golden/s18-de-fiscal-year.json");

/// The steps of a script as its golden file holds them.
#[cfg(feature = "test-fixtures")]
fn insert_steps(actual: &mut Map<String, Value>, script: &str, steps: Vec<(String, Value)>) {
    actual.insert("script".to_owned(), json!(script));
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|(step, result)| json!({"step": step, "result": result}))
        .collect();
    actual.insert("steps".to_owned(), Value::Array(steps));
}

/// `s18-de-dated-rules`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s18_de_dated_rules(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s18-de-dated-rules", crate::de_checks::dated_rules()?);
    Ok(())
}

/// `s18-de-fiscal-year`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s18_de_fiscal_year(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s18-de-fiscal-year", crate::de_checks::fiscal_year()?);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s18_de_dated_rules(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s18-de-dated-rules needs a build with the test-fixtures feature".to_owned())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s18_de_fiscal_year(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s18-de-fiscal-year needs a build with the test-fixtures feature".to_owned())
}

/// The golden file of `s19-de-treatments`, worked by hand from DE-G01 to G04, G08 to G10,
/// G12, G14, G16 and G18 as corrected by the research session.
pub(super) const GOLDEN_S19: &str = include_str!("../../golden/s19-de-treatments.json");

/// The golden file of `s19-de-recompute`, worked by hand: 16% on 2020-09-15 (DE-G05), 19%
/// under pack 1, 25% under the test pack 2, and the stored amounts unchanged by the upgrade.
pub(super) const GOLDEN_S19_RECOMPUTE: &str = include_str!("../../golden/s19-de-recompute.json");

/// `s19-de-treatments`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s19_de_treatments(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s19-de-treatments", crate::de_doc_checks::treatments()?);
    Ok(())
}

/// `s19-de-recompute`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s19_de_recompute(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s19-de-recompute", crate::de_doc_checks::recompute()?);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s19_de_treatments(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s19-de-treatments needs a build with the test-fixtures feature".to_owned())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s19_de_recompute(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s19-de-recompute needs a build with the test-fixtures feature".to_owned())
}

/// The golden file of `s21-fr-dated-rules`, worked by hand from FR-G01 to FR-G03 as corrected
/// by the research session, and the refusal codes of INV-C02.
pub(super) const GOLDEN_S21: &str = include_str!("../../golden/s21-fr-dated-rules.json");

/// The golden file of `s21-fr-ledger-policy`, worked by hand: FR-G04 with the current date
/// fixed, and the days shown from the fifteenth-day rule and the 2025 and 2027 calendars.
pub(super) const GOLDEN_S21_POLICY: &str = include_str!("../../golden/s21-fr-ledger-policy.json");

/// `s21-fr-dated-rules`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s21_fr_dated_rules(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s21-fr-dated-rules", crate::fr_checks::dated_rules()?);
    Ok(())
}

/// `s21-fr-ledger-policy`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s21_fr_ledger_policy(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s21-fr-ledger-policy", crate::fr_checks::ledger_policy()?);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s21_fr_dated_rules(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s21-fr-dated-rules needs a build with the test-fixtures feature".to_owned())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s21_fr_ledger_policy(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s21-fr-ledger-policy needs a build with the test-fixtures feature".to_owned())
}

/// The golden file of `s22-fr-treatments`, worked by hand from FR-G07 to FR-G12 and FR-G15
/// as corrected by the research session, at the rates the pack holds for 2026.
pub(super) const GOLDEN_S22: &str = include_str!("../../golden/s22-fr-treatments.json");

/// The golden file of `s22-fr-recompute`, worked by hand: version 1 of the normal rate on
/// 2014-01-15, version 2 in January 2027 under pack 1, 25% under the test pack 2, and the
/// stored amounts unchanged by the upgrade.
pub(super) const GOLDEN_S22_RECOMPUTE: &str = include_str!("../../golden/s22-fr-recompute.json");

/// `s22-fr-treatments`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s22_fr_treatments(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s22-fr-treatments", crate::fr_doc_checks::treatments()?);
    Ok(())
}

/// `s22-fr-recompute`.
#[cfg(feature = "test-fixtures")]
pub(super) fn s22_fr_recompute(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s22-fr-recompute", crate::fr_doc_checks::recompute()?);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s22_fr_treatments(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s22-fr-treatments needs a build with the test-fixtures feature".to_owned())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s22_fr_recompute(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s22-fr-recompute needs a build with the test-fixtures feature".to_owned())
}

/// The golden file of `s24-eu-dated-rules`, worked by hand from EU-G01 and EU-G02 with the
/// rate history of the research session (docs/research/EU.md, "Dated rules to ship").
pub(super) const GOLDEN_S24: &str = include_str!("../../golden/s24-eu-dated-rules.json");

/// The golden file of `s24-eu-pack-refusals`, worked by hand from EU-G03, D-83 and INV-C02.
pub(super) const GOLDEN_S24_REFUSALS: &str = include_str!("../../golden/s24-eu-pack-refusals.json");

/// The golden file of `s24-eu-vat-prefix`, worked by hand from EU-G04 and art. 215.
pub(super) const GOLDEN_S24_PREFIX: &str = include_str!("../../golden/s24-eu-vat-prefix.json");

/// The three scripts of the EU VAT overlay pack (S24).
#[cfg(feature = "test-fixtures")]
pub(super) fn s24_eu(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s24-eu-dated-rules" => crate::eu_checks::dated_rules()?,
        "s24-eu-pack-refusals" => crate::eu_checks::pack_refusals()?,
        _ => crate::eu_checks::vat_prefix()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s24_eu(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

pub(super) const GOLDEN_S26: &str = include_str!("../../golden/s26-eu-recap.json");
pub(super) const GOLDEN_S26_UNMOVED: &str = include_str!("../../golden/s26-other-vaults-unmoved.json");
pub(super) const GOLDEN_CONFORMANCE_EU: &str = include_str!("../../golden/conformance-eu.json");

/// The scripts of the recapitulative-statement draft (S26).
#[cfg(feature = "test-fixtures")]
pub(super) fn s26_eu(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s26-eu-recap" => crate::eu_recap_checks::recap()?,
        _ => crate::eu_recap_checks::other_vaults()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s26_eu(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// `conformance-eu`: every overlay golden case on every released module version.
fn conformance_eu(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_cart_eu::golden::{cases, run_all, source_is_cited};
    let results = run_all();
    let failed: Vec<String> = results
        .iter()
        .filter(|result| !result.passed)
        .map(|result| format!("{} on module {}: {}", result.id, result.module_version, result.detail))
        .collect();
    let latest = results.iter().map(|result| result.module_version).max().unwrap_or(0);
    let on_latest = results.iter().filter(|result| result.module_version == latest).count();
    let report = json!({
        "script": "conformance-eu",
        "note": "Twelve overlay fact cases (EU-G05 to G08 and G10) on both released module versions: 24 runs.",
        "cases": cases().len(),
        "runs": results.len(),
        "failed": failed,
        "latest_module_version": latest,
        "latest_runs_every_case": on_latest == cases().len(),
        "every_case_cites_a_source": cases().iter().all(|case| source_is_cited(case.source)),
    });
    actual.extend(report.as_object().cloned().unwrap_or_default());
    Ok(())
}

/// The golden files of the S25 scripts, worked by hand from EU-G05 to G11, DE-G11 to G17 and
/// FR-G13, G14.
pub(super) const GOLDEN_S25: &str = include_str!("../../golden/s25-eu-facts.json");
pub(super) const GOLDEN_S25_RECOMPUTE: &str = include_str!("../../golden/s25-eu-recompute.json");

/// The two scripts of the EU facts on documents (S25).
#[cfg(feature = "test-fixtures")]
pub(super) fn s25_eu(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s25-eu-facts" => crate::eu_doc_checks::facts()?,
        _ => crate::eu_doc_checks::recompute()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s25_eu(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// The golden file of `s27-us-dated-rules`, worked by hand from US-G10, US-G14 and US-G15,
/// the rows of the Texas rate file and the changes of 1 January 2027 (docs/research/US.md).
pub(super) const GOLDEN_S27: &str = include_str!("../../golden/s27-us-dated-rules.json");

/// The script of the United States packs (S27).
#[cfg(feature = "test-fixtures")]
pub(super) fn s27_us(actual: &mut Map<String, Value>) -> Result<(), String> {
    insert_steps(actual, "s27-us-dated-rules", crate::us_checks::dated_rules()?);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s27_us(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s27-us-dated-rules needs a build with the test-fixtures feature".to_owned())
}

/// The golden files of the India scripts, worked by hand from IN-G01 to IN-G04 as
/// docs/research/IN.md corrects them and from the notifications the pack cites.
pub(super) const GOLDEN_S30: &str = include_str!("../../golden/s30-in-dated-rules.json");
pub(super) const GOLDEN_S30_HSN: &str = include_str!("../../golden/s30-in-hsn-rule.json");

/// The scripts of the India pack (S30).
#[cfg(feature = "test-fixtures")]
pub(super) fn s30_in(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s30-in-dated-rules" => crate::in_checks::dated_rules()?,
        _ => crate::in_checks::hsn_rule()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s30_in(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// The golden files of the S31 India scripts, worked by hand from IN-G05 to IN-G16, IN-G23,
/// IN-G24 and IN-G26 as docs/research/IN.md corrects them, at the rates the pack holds.
pub(super) const GOLDEN_S31: &str = include_str!("../../golden/s31-in-treatments.json");
pub(super) const GOLDEN_S31_NUMBERING: &str = include_str!("../../golden/s31-in-numbering.json");
pub(super) const GOLDEN_S31_RECOMPUTE: &str = include_str!("../../golden/s31-in-recompute.json");

/// The scripts of GST on documents (S31).
#[cfg(feature = "test-fixtures")]
pub(super) fn s31_in(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s31-in-treatments" => crate::in_doc_checks::treatments()?,
        "s31-in-numbering" => crate::in_doc_checks::numbering()?,
        _ => crate::in_doc_checks::recompute()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s31_in(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// The golden files of the S28 United States scripts, worked by hand from US-G01 to US-G17 as
/// docs/research/US.md corrects them, at the rates the pack holds.
pub(super) const GOLDEN_S28: &str = include_str!("../../golden/s28-us-treatments.json");
pub(super) const GOLDEN_S28_RECOMPUTE: &str = include_str!("../../golden/s28-us-recompute.json");

/// The scripts of sales and use tax on documents (S28).
#[cfg(feature = "test-fixtures")]
pub(super) fn s28_us(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s28-us-treatments" => crate::us_doc_checks::treatments()?,
        _ => crate::us_doc_checks::recompute()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s28_us(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// The golden files of the S29 scripts, worked by hand from US-G18 and US-U18 in
/// docs/research/US.md.
pub(super) const GOLDEN_S29: &str = include_str!("../../golden/s29-us-01114.json");
pub(super) const GOLDEN_S29_LATE: &str = include_str!("../../golden/s29-us-late-document.json");
pub(super) const GOLDEN_S29_UNMOVED: &str = include_str!("../../golden/s29-other-vaults-unmoved.json");
pub(super) const GOLDEN_CONFORMANCE_US: &str = include_str!("../../golden/conformance-us.json");
pub(super) const GOLDEN_CONFORMANCE_USTX: &str = include_str!("../../golden/conformance-us-sales-tx.json");

/// The scripts of the Form 01-114 draft (S29).
#[cfg(feature = "test-fixtures")]
pub(super) fn s29_us(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s29-us-01114" => crate::us_return_checks::form_01_114()?,
        "s29-us-late-document" => crate::us_return_checks::late_document()?,
        _ => crate::us_return_checks::other_vaults()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s29_us(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// `conformance-us`: the federal cartridge holds no tax module.
fn conformance_us(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_cartridge_api::Cartridge;
    let us = &aurion_cart_us::US;
    let failed = run("s27-us-dated-rules").ok_or("no script s27-us-dated-rules")?;
    let report = json!({
        "script": "conformance-us",
        "note": "The us cartridge decides no tax and holds no tax golden case; its golden is s27-us-dated-rules.",
        "module_versions": us.module_versions(),
        "obligations": us.obligations().iter().map(|obligation| obligation.0.clone()).collect::<Vec<_>>(),
        "tax_codes": us.tax_codes().len(),
        "return_map": us.report_map(aurion_cart_us::MODULE_VERSION).is_some(),
        "failed": failed,
    });
    actual.extend(report.as_object().cloned().unwrap_or_default());
    Ok(())
}

/// `conformance-us-sales-tx`: every Texas golden case on every released module version.
fn conformance_us_sales_tx(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_cart_us_sales::golden::{cases, run_all, source_is_cited};
    let results = run_all();
    let failed: Vec<String> = results
        .iter()
        .filter(|result| !result.passed)
        .map(|result| format!("{} on module {}", result.id, result.module_version))
        .collect();
    let latest = results.iter().map(|result| result.module_version).max().unwrap_or(0);
    let on_latest = results.iter().filter(|result| result.module_version == latest).count();
    let report = json!({
        "script": "conformance-us-sales-tx",
        "note": "Sixteen golden cases (US-G01 to G13, G16, G17, R01) on both released module versions: 32 runs.",
        "cases": cases().len(),
        "runs": results.len(),
        "failed": failed,
        "latest_module_version": latest,
        "latest_runs_every_case": on_latest == cases().len(),
        "every_case_cites_a_source": cases().iter().all(|case| source_is_cited(case.source)),
    });
    actual.extend(report.as_object().cloned().unwrap_or_default());
    Ok(())
}

/// The golden files of the S34 Bangladesh scripts, worked by hand from BD-G06 to BD-G14 as
/// docs/research/BD.md corrects them, at the rates the pack holds.
pub(super) const GOLDEN_S34: &str = include_str!("../../golden/s34-bd-treatments.json");
pub(super) const GOLDEN_S34_RECOMPUTE: &str = include_str!("../../golden/s34-bd-recompute.json");

/// The scripts of VAT on documents in Bangladesh (S34).
#[cfg(feature = "test-fixtures")]
pub(super) fn s34_bd(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s34-bd-treatments" => crate::bd_doc_checks::treatments()?,
        _ => crate::bd_doc_checks::recompute()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s34_bd(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// The golden files of the S32 India scripts, worked by hand from IN-G17, IN-G19, IN-G22 and
/// IN-G25 as docs/research/IN.md corrects them.
pub(super) const GOLDEN_S32: &str = include_str!("../../golden/s32-in-gstr3b.json");
pub(super) const GOLDEN_S32_FINALISED: &str = include_str!("../../golden/s32-in-finalised.json");
pub(super) const GOLDEN_S32_UNMOVED: &str = include_str!("../../golden/s32-other-vaults-unmoved.json");
pub(super) const GOLDEN_CONFORMANCE_IN: &str = include_str!("../../golden/conformance-in.json");

/// The scripts of the GSTR-3B draft (S32).
#[cfg(feature = "test-fixtures")]
pub(super) fn s32_in(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s32-in-gstr3b" => crate::in_doc_checks::gstr3b()?,
        "s32-in-finalised" => crate::in_doc_checks::finalised()?,
        _ => crate::in_doc_checks::other_vaults()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s32_in(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// `conformance-in`: every India golden case on every released module version.
fn conformance_in(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_cart_in::golden::{cases, run_all, source_is_cited};
    let results = run_all();
    let failed: Vec<String> = results
        .iter()
        .filter(|result| !result.passed)
        .map(|result| format!("{} on module {}: {}", result.id, result.module_version, result.detail))
        .collect();
    let latest = results.iter().map(|result| result.module_version).max().unwrap_or(0);
    let on_latest = results.iter().filter(|result| result.module_version == latest).count();
    let report = json!({
        "script": "conformance-in",
        "note": "Fourteen golden cases on both released module versions and two more on version 2: 30 runs.",
        "cases": cases().len(),
        "runs": results.len(),
        "failed": failed,
        "latest_module_version": latest,
        "latest_runs_every_case": on_latest == cases().len(),
        "every_case_cites_a_source": cases().iter().all(|case| source_is_cited(case.source)),
    });
    actual.extend(report.as_object().cloned().unwrap_or_default());
    Ok(())
}

/// The golden files of the Bangladesh scripts, worked by hand from BD-G01 to BD-G05 as
/// docs/research/BD.md corrects them and from the Acts the pack cites.
pub(super) const GOLDEN_S33: &str = include_str!("../../golden/s33-bd-dated-rules.json");
pub(super) const GOLDEN_S33_CALENDAR: &str = include_str!("../../golden/s33-bd-calendar.json");
pub(super) const GOLDEN_S33_GUARD: &str = include_str!("../../golden/s33-bd-creation-guard.json");

/// The scripts of the Bangladesh pack (S33).
#[cfg(feature = "test-fixtures")]
pub(super) fn s33_bd(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s33-bd-dated-rules" => crate::bd_checks::dated_rules()?,
        "s33-bd-calendar" => crate::bd_checks::calendar_steps()?,
        _ => crate::bd_checks::creation_guard()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s33_bd(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// The golden files of the S20 Germany scripts, worked by hand from DE-G13, G14 and G18 and
/// the rules of docs/research/DE.md.
pub(super) const GOLDEN_S20: &str = include_str!("../../golden/s20-de-ustva.json");
pub(super) const GOLDEN_S20_FINALISED: &str = include_str!("../../golden/s20-de-finalised-refused.json");
pub(super) const GOLDEN_S20_UNMOVED: &str = include_str!("../../golden/s20-other-vaults-unmoved.json");
pub(super) const GOLDEN_CONFORMANCE_DE: &str = include_str!("../../golden/conformance-de.json");
pub(super) const GOLDEN_CONFORMANCE_AE: &str = include_str!("../../golden/conformance-ae.json");

/// The scripts of the German advance return (S20).
#[cfg(feature = "test-fixtures")]
pub(super) fn s20_de(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s20-de-ustva" => crate::de_return_checks::advance_return()?,
        "s20-de-finalised-refused" => crate::de_return_checks::finalised()?,
        _ => crate::de_return_checks::other_vaults()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s20_de(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// `conformance-de`: every golden case of the cartridge on every released module version.
fn conformance_de(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_cart_de::golden::{cases, run_all, source_is_cited};
    let results = run_all();
    let failed: Vec<String> = results
        .iter()
        .filter(|result| !result.passed)
        .map(|result| format!("{} on module {}: {}", result.id, result.module_version, result.detail))
        .collect();
    let latest = results.iter().map(|result| result.module_version).max().unwrap_or(0);
    let on_latest = results.iter().filter(|result| result.module_version == latest).count();
    let report = json!({
        "script": "conformance-de",
        "note": "Twelve golden cases on three released module versions: 36 runs.",
        "cases": cases().len(),
        "runs": results.len(),
        "failed": failed,
        "latest_module_version": latest,
        "latest_runs_every_case": on_latest == cases().len(),
        "every_case_cites_a_source": cases().iter().all(|case| source_is_cited(case.source)),
    });
    actual.extend(report.as_object().cloned().unwrap_or_default());
    Ok(())
}

/// The golden files of the S17 scripts, worked by hand from AE-G14 to AE-G17.
pub(super) const GOLDEN_S17: &str = include_str!("../../golden/s17-ae-vat201.json");
pub(super) const GOLDEN_S17_LATE: &str = include_str!("../../golden/s17-ae-late-document.json");
pub(super) const GOLDEN_S17_UNMOVED: &str = include_str!("../../golden/s17-other-vaults-unmoved.json");

/// The scripts of the VAT201 draft (S17).
#[cfg(feature = "test-fixtures")]
pub(super) fn s17_ae(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s17-ae-vat201" => crate::ae_return_checks::vat201()?,
        "s17-ae-late-document" => crate::ae_return_checks::late_document()?,
        _ => crate::ae_return_checks::other_vaults()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s17_ae(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// `conformance-ae`: every golden case of the cartridge on every released module version.
fn conformance_ae(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_cart_ae::golden::{cases, run_all, source_is_cited};
    let results = run_all();
    let failed: Vec<String> = results
        .iter()
        .filter(|result| !result.passed)
        .map(|result| format!("{} on module {}: {}", result.id, result.module_version, result.detail))
        .collect();
    let latest = results.iter().map(|result| result.module_version).max().unwrap_or(0);
    let on_latest = results.iter().filter(|result| result.module_version == latest).count();
    let report = json!({
        "script": "conformance-ae",
        "note": "Ten golden cases on two released module versions, AE-G16 from version 2: 19 runs.",
        "cases": cases().len(),
        "runs": results.len(),
        "failed": failed,
        "latest_module_version": latest,
        "latest_runs_every_case": on_latest == cases().len(),
        "every_case_cites_a_source": cases().iter().all(|case| source_is_cited(case.source)),
    });
    actual.extend(report.as_object().cloned().unwrap_or_default());
    Ok(())
}

/// The golden files of the S23 France scripts, worked by hand from FR-G09, G12, G17, G18 and
/// the form recorded in docs/research/FR.md.
pub(super) const GOLDEN_S23: &str = include_str!("../../golden/s23-fr-ca3.json");
pub(super) const GOLDEN_S23_FINALISED: &str = include_str!("../../golden/s23-fr-finalised.json");
pub(super) const GOLDEN_S23_UNMOVED: &str = include_str!("../../golden/s23-other-vaults-unmoved.json");
pub(super) const GOLDEN_CONFORMANCE_FR: &str = include_str!("../../golden/conformance-fr.json");

/// The scripts of the CA3 draft (S23).
#[cfg(feature = "test-fixtures")]
pub(super) fn s23_fr(actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    let steps = match name {
        "s23-fr-ca3" => crate::fr_return_checks::ca3()?,
        "s23-fr-finalised" => crate::fr_return_checks::finalised()?,
        _ => crate::fr_return_checks::other_vaults()?,
    };
    insert_steps(actual, name, steps);
    Ok(())
}

/// Without the test fixtures there is no test pack to sign.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s23_fr(_actual: &mut Map<String, Value>, name: &str) -> Result<(), String> {
    Err(format!("{name} needs a build with the test-fixtures feature"))
}

/// `conformance-fr`: every golden case of the cartridge on every released module version.
fn conformance_fr(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_cart_fr::golden::{cases, run_all, source_is_cited};
    let results = run_all();
    let failed: Vec<String> = results
        .iter()
        .filter(|result| !result.passed)
        .map(|result| format!("{} on module {}: {}", result.id, result.module_version, result.detail))
        .collect();
    let latest = results.iter().map(|result| result.module_version).max().unwrap_or(0);
    let on_latest = results.iter().filter(|result| result.module_version == latest).count();
    let report = json!({
        "script": "conformance-fr",
        "note": "Ten golden cases on three released module versions: 30 runs.",
        "cases": cases().len(),
        "runs": results.len(),
        "failed": failed,
        "latest_module_version": latest,
        "latest_runs_every_case": on_latest == cases().len(),
        "every_case_cites_a_source": cases().iter().all(|case| source_is_cited(case.source)),
    });
    actual.extend(report.as_object().cloned().unwrap_or_default());
    Ok(())
}

#[cfg(all(test, feature = "test-fixtures"))]
mod tests {
    #[test]
    fn the_s23_scripts_match_their_golden_files() {
        for name in ["s23-fr-ca3", "s23-fr-finalised", "s23-other-vaults-unmoved", "conformance-fr"] {
            assert_eq!(super::run(name), Some(Vec::new()), "{name}");
        }
    }

    #[test]
    fn the_s17_scripts_match_their_golden_files() {
        for name in ["s17-ae-vat201", "s17-ae-late-document", "s17-other-vaults-unmoved"] {
            assert_eq!(super::run(name), Some(Vec::new()), "{name}");
        }
    }

    #[test]
    fn the_s20_scripts_match_their_golden_files() {
        for name in ["s20-de-ustva", "s20-de-finalised-refused", "s20-other-vaults-unmoved", "conformance-de", "conformance-ae"] {
            assert_eq!(super::run(name), Some(Vec::new()), "{name}");
        }
    }

    #[test]
    fn the_s28_scripts_match_their_golden_files() {
        assert_eq!(super::run("s28-us-treatments"), Some(Vec::new()));
        assert_eq!(super::run("s28-us-recompute"), Some(Vec::new()));
    }

    #[test]
    fn the_s29_scripts_match_their_golden_files() {
        for name in ["s29-us-01114", "s29-us-late-document", "s29-other-vaults-unmoved", "conformance-us", "conformance-us-sales-tx"] {
            assert_eq!(super::run(name), Some(Vec::new()), "{name}");
        }
    }

    #[test]
    fn the_s34_scripts_match_their_golden_files() {
        assert_eq!(super::run("s34-bd-treatments"), Some(Vec::new()));
        assert_eq!(super::run("s34-bd-recompute"), Some(Vec::new()));
    }
}
