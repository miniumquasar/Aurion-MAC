//! The checks of S33 on the Bangladesh cartridge: a vault created with a signed `bd` pack on
//! the answers of its creation guard, driven only through `l4.commands.dispatch`. Every
//! expected value is worked by hand from 06_CARTRIDGE_CONTRACT.md (BD-G01 to BD-G05) as
//! docs/research/BD.md corrects it, from the Acts the pack cites and from the calendars of
//! 2026 and 2027, never from the program's output.

use std::path::Path;

use aurion_cart_bd::{
    CHART, CHECKLIST, COVERS_FROM, CT_RETURN_DUE, ID, NUMBERING, POLICY, ROLES, RULES, TRACKING, VAT,
};
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l1_ledger::period::LongYearKind;
use aurion_l4_practice::commands::args::ListAccountsArgs;
use aurion_l4_practice::commands::{CommandName, InstallPackArgs, PackRef, PinPackSetArgs, PinReceiptView};
use serde_json::{Value, json};

use crate::ae_checks::{in_force, schema_json};
use crate::compose::FreshLedger;
use crate::de_checks::{calendar, set_of, tampered_in, year};
use crate::pack_checks::Incoming;
use crate::pack_tool::VARIANTS;
use crate::period_checks::Lab;
use crate::us_checks::versions;

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;

/// The answers of a business the pack serves: registered for VAT, not a withholding entity.
const SERVED: [(&str, &str); 2] = [("bd.bin_registered", "true"), ("bd.withholding_entity", "false")];

/// The `bd` pack `version`, signed with the public test key. Its second file is the role
/// map, as `pack_tool::variant_of` expects; the tracking file is not `data/tracking.json`,
/// which the tamper variants add themselves.
pub(crate) fn bd_pack(version: u64) -> PackBuilder {
    bd_pack_with(version, RULES)
}

/// [`bd_pack`] with `rules` as its rules file.
pub(crate) fn bd_pack_with(version: u64, rules: &str) -> PackBuilder {
    PackBuilder::new(ID, "national", version)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!([VAT]))
        .field("configuration_schema", schema_json(&aurion_cart_bd::configuration_schema()))
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/rules.json", "rules", rules.as_bytes())
        .file("data/numbering.json", "numbering", NUMBERING.as_bytes())
        .file("data/line_tracking.json", "tracking_categories", TRACKING.as_bytes())
        .file("data/checklist.json", "checklist_rules", CHECKLIST.as_bytes())
}

/// A ledger created with `bd` pack 1, written in `folder`, on the served answers, at `now`.
pub(crate) fn served_vault(folder: &Path, now: &str) -> Result<FreshLedger, String> {
    let pack = bd_pack(1).write(folder, "bd.aurpack").0;
    let start = now.parse().map_err(|error| format!("a start time: {error:?}"))?;
    FreshLedger::new_with_cartridge_settings(start, &[pack.as_path()], ID, false, &SERVED)
}

fn start() -> Result<aurion_l1_ledger::UtcTimestamp, String> {
    "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))
}

/// A Bangladesh vault: created with `bd` pack 1 pinned on the served answers, the clock at
/// `now`. `keep` holds the pack folder, which must live as long as the vault.
pub(crate) fn bd_lab(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = bd_pack(1).write(pack_dir.path(), "bd.aurpack").0;
    let fresh = FreshLedger::new_with_cartridge_settings(start()?, &[pack.as_path()], ID, false, &SERVED)?;
    let mut lab = Lab::around(fresh)?;
    lab.at(now)?;
    Ok((lab, Box::new(pack_dir)))
}

fn tampered() -> Result<Vec<(char, String)>, String> {
    let (lab, _keep) = bd_lab("2030-01-02T09:00:00Z")?;
    tampered_in(lab, &bd_pack(1))
}

/// The steps of `s33-bd-dated-rules`, as `(step, result)`: BD-G02 to BD-G04 and the other
/// dated rules, a Viewer's read, and the tampered variants of the pack.
pub fn dated_rules() -> Result<Steps, String> {
    let (mut lab, _keep) = bd_lab("2030-02-10T09:00:00Z")?;
    let mut steps: Steps = Vec::new();
    steps.push(("versions of bd.vat.itc.window".to_owned(), versions(&mut lab, "bd.vat.itc.window")?));
    for (case, rule, dates) in [
        ("BD-G02", "bd.vat.rate.standard", &["2019-06-30", "2019-07-01"][..]),
        ("BD-G03", "bd.vat.tax_fraction", &["2024-06-30", "2024-07-01"]),
        (
            "BD-G04",
            "bd.vat.itc.window",
            &["2019-06-30", "2019-07-01", "2020-06-30", "2020-07-01", "2025-06-30", "2025-07-01"],
        ),
        ("zero rate", "bd.vat.rate.zero", &["2019-07-01"]),
        ("exemption", "bd.vat.exempt", &["2019-07-01"]),
        ("BD-U01", "bd.vat.rate.reduced.5", &["2019-07-01"]),
        ("BD-U01", "bd.vat.rate.reduced.7_5", &["2019-07-01"]),
        ("BD-U01", "bd.vat.rate.reduced.10", &["2019-06-30", "2019-07-01"]),
        // Left out of the pack: the trader rates and the specific amounts (decisions D3, D4).
        ("not shipped", "bd.vat.rate.reduced.2", &["2026-07-01"]),
        ("not shipped", "bd.vat.specific.1", &["2026-07-01"]),
        ("BD-U07", "bd.vat.itc.bank_threshold", &["2022-06-30", "2022-07-01"]),
        ("BD-U19", "bd.vat.itc.mixed_use", &["2025-06-30", "2025-07-01"]),
        ("credit note", "bd.vat.cn.recipient", &["2022-06-30", "2022-07-01"]),
        ("credit note", "bd.vat.cn.window", &["2019-07-01"]),
        ("tax period", "bd.vat.period", &["2019-07-01"]),
        ("BD-U05", "bd.vat.return.due", &["2026-06-30", "2026-07-01", "2026-09-30", "2026-10-01"]),
        ("BD-U17", "bd.ct.return.due", &["2026-06-30", "2026-07-01"]),
    ] {
        for date in dates {
            steps.push((format!("{case} {rule} on {date}"), in_force(&mut lab, rule, date)));
        }
    }
    lab.add_users()?;
    lab.switch("V")?;
    steps.push((
        "a Viewer reads bd.vat.rate.standard on 2026-07-01".to_owned(),
        in_force(&mut lab, "bd.vat.rate.standard", "2026-07-01"),
    ));
    let refusals: serde_json::Map<String, Value> = tampered()?
        .into_iter()
        .map(|(letter, code)| (letter.to_string(), json!(code)))
        .collect();
    steps.push(("variants a to m of the bd pack, installed".to_owned(), Value::Object(refusals)));
    Ok(steps)
}

/// The code of the return period that holds `date` in `periods`, or "none".
fn holding(periods: &Value, date: &str) -> Value {
    let found = periods.as_array().into_iter().flatten().find(|period| {
        period["start"].as_str().is_some_and(|start| start <= date)
            && period["end"].as_str().is_some_and(|end| date <= end)
    });
    found.map_or(json!("none"), |period| period["code"].clone())
}

/// The steps of `s33-bd-calendar`, as `(step, result)`: the VAT return periods with their
/// due days for both answers of the 20-day class (BD-G05), the company return date (BD-G01)
/// and the income year end.
pub fn calendar_steps() -> Result<Steps, String> {
    let (mut lab, _keep) = bd_lab("2030-02-10T09:00:00Z")?;
    let mut steps: Steps = Vec::new();
    let periods = calendar(&mut lab, "2026-08-15");
    for date in ["2026-06-30", "2026-07-01", "2026-09-30", "2026-10-01"] {
        steps.push((format!("the return period that holds {date}"), holding(&periods, date)));
    }
    steps.push(("periods of 2026, the 20-day class not answered".to_owned(), periods));
    steps.push(("periods of 2025".to_owned(), calendar(&mut lab, "2025-08-15")));
    for value in ["yes", "true"] {
        let set = set_of(&mut lab, ID, "bd.return_20_day_class", value);
        steps.push((format!("Owner sets bd.return_20_day_class = {value}"), json!(set)));
    }
    steps.push(("periods of 2026, in the 20-day class".to_owned(), calendar(&mut lab, "2026-08-15")));
    let set = set_of(&mut lab, ID, "bd.return_20_day_class", "false");
    steps.push(("Owner sets bd.return_20_day_class = false".to_owned(), json!(set)));
    steps.push(("periods of 2027, outside the 20-day class".to_owned(), calendar(&mut lab, "2027-02-01")));
    // BD-G01: the rule in force on the day after the income year ends, read from the vault,
    // and the cartridge's date from it.
    for year_end in ["2025-06-30", "2026-06-30", "2026-12-31", "2026-11-30"] {
        let next_day = aurion_cartridge_api::tax::days_from_date(year_end)
            .map(|days| aurion_cartridge_api::tax::date_from_days(days + 1))
            .ok_or_else(|| format!("{year_end} is no date"))?;
        let rule = in_force(&mut lab, CT_RETURN_DUE, &next_day);
        let result = match rule.get("payload") {
            Some(payload) => match aurion_cart_bd::ct_return_due(year_end, &payload.to_string()) {
                Some((last, early)) => json!({"due": last, "early_filing_by": early}),
                None => json!("no date"),
            },
            None => rule,
        };
        steps.push((format!("the company return for the income year to {year_end}"), result));
    }
    for value in ["12-31", "02-29", "30 June", "06-30"] {
        let set = set_of(&mut lab, ID, "bd.income_year_end", value);
        steps.push((format!("Owner sets bd.income_year_end = {value}"), json!(set)));
    }
    lab.add_users()?;
    lab.switch("V")?;
    steps.push(("a Viewer reads the periods of 2026".to_owned(), calendar(&mut lab, "2026-08-15")));
    let set = set_of(&mut lab, ID, "bd.return_20_day_class", "true");
    steps.push(("a Viewer sets bd.return_20_day_class = true".to_owned(), json!(set)));
    Ok(steps)
}

/// What creating a Bangladesh vault on `answers` gives: "ok", or why it is refused.
fn created_on(pack: &Path, answers: &[(&str, &str)]) -> Result<String, String> {
    Ok(match FreshLedger::new_with_cartridge_settings(start()?, &[pack], ID, false, answers) {
        Ok(_) => "ok".to_owned(),
        Err(text) => text
            .strip_prefix("the test vault cannot be created: ")
            .unwrap_or(&text)
            .to_owned(),
    })
}

/// The rows the settings of the cartridge hold in the vault: how many versions, and how
/// many `POLICY_CHANGED` rows name them.
fn setting_rows(lab: &Lab) -> Result<Value, String> {
    Ok(json!({
        "versions": lab.count("SELECT COUNT(*) FROM l4_vault_setting_version WHERE setting_key LIKE 'cartridge.bd.%'")?,
        "policy_changed": lab.count(
            "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'POLICY_CHANGED' AND object_ref LIKE 'setting:cartridge.bd.%'",
        )?,
    }))
}

/// The steps of `s33-bd-creation-guard`, as `(step, result)`: the answers a vault is and is
/// not created on, the rows a created vault holds, the later changes of the Owner and of
/// the other roles, and a vault with no cartridge that tries to pin the pack.
pub fn creation_guard() -> Result<Steps, String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = bd_pack(1).write(pack_dir.path(), "bd.aurpack").0;
    let mut steps: Steps = Vec::new();
    let cases: [(&str, &[(&str, &str)]); 12] = [
        ("no answer", &[]),
        ("the withholding answer only", &[("bd.withholding_entity", "false")]),
        ("a withholding entity", &[("bd.bin_registered", "true"), ("bd.withholding_entity", "true")]),
        ("no BIN", &[("bd.bin_registered", "false"), ("bd.withholding_entity", "false")]),
        (
            "a registered trader",
            &[("bd.bin_registered", "true"), ("bd.vat_profile", "trader_911"), ("bd.withholding_entity", "false")],
        ),
        (
            "an enlisted person",
            &[("bd.bin_registered", "true"), ("bd.vat_profile", "enlisted_92"), ("bd.withholding_entity", "false")],
        ),
        (
            "a profile the pack does not list",
            &[("bd.bin_registered", "true"), ("bd.vat_profile", "other"), ("bd.withholding_entity", "false")],
        ),
        ("an answer that is not yes or no", &[("bd.bin_registered", "true"), ("bd.withholding_entity", "no")]),
        (
            "a key the pack does not declare",
            &[("bd.bin_registered", "true"), ("bd.unknown", "x"), ("bd.withholding_entity", "false")],
        ),
        (
            "an income year that ends on 30 February",
            &[("bd.bin_registered", "true"), ("bd.income_year_end", "02-30"), ("bd.withholding_entity", "false")],
        ),
        ("the served answers", &SERVED),
        (
            "the served answers with every key",
            &[
                ("bd.bin_registered", "true"),
                ("bd.income_year_end", "12-31"),
                ("bd.return_20_day_class", "true"),
                ("bd.vat_profile", "registered_91"),
                ("bd.withholding_entity", "false"),
            ],
        ),
    ];
    for (case, answers) in cases {
        steps.push((format!("a vault created on {case}"), json!(created_on(&pack, answers)?)));
    }
    // The vault created on the served answers: the two answers are its first settings.
    let fresh = FreshLedger::new_with_cartridge_settings(start()?, &[pack.as_path()], ID, false, &SERVED)?;
    let mut lab = Lab::around(fresh)?;
    lab.at("2030-02-10T09:00:00Z")?;
    steps.push(("the setting rows of the created vault".to_owned(), setting_rows(&lab)?));
    for (key, value) in [("bd.withholding_entity", "false"), ("bd.bin_registered", "true")] {
        let stored = lab.count(&format!(
            "SELECT COUNT(*) FROM l4_vault_setting_version WHERE setting_key = 'cartridge.bd.{key}' AND version = 1 AND value = '{value}'"
        ))?;
        steps.push((format!("first versions of {key} holding {value}"), json!(stored)));
    }
    for (key, value) in [
        ("bd.withholding_entity", "true"),
        ("bd.vat_profile", "trader_911"),
        ("bd.bin_registered", "false"),
    ] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set_of(&mut lab, ID, key, value))));
    }
    steps.push(("the setting rows after the refused changes".to_owned(), setting_rows(&lab)?));
    for (key, value) in [("bd.return_20_day_class", "true"), ("bd.vat_profile", "registered_91")] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set_of(&mut lab, ID, key, value))));
    }
    steps.push(("the setting rows after the accepted changes".to_owned(), setting_rows(&lab)?));
    lab.add_users()?;
    for (who, role) in [("P", "a Preparer"), ("V", "a Viewer")] {
        lab.switch(who)?;
        let set = set_of(&mut lab, ID, "bd.return_20_day_class", "false");
        steps.push((format!("{role} sets bd.return_20_day_class = false"), json!(set)));
    }
    // A vault with no cartridge has no answers: the pack is installed, and its pin is refused.
    let plain = FreshLedger::new_with_installed(start()?, &[pack.as_path()])?;
    let mut plain = Lab::around(plain)?;
    let pin = PinPackSetArgs {
        packs: vec![PackRef { cartridge_id: ID.to_owned(), pack_version: 1 }],
    };
    steps.push((
        "a vault with no cartridge pins the bd pack".to_owned(),
        json!(plain.outcome(CommandName::PinPackSet, &pin)),
    ));
    steps.push((
        "pin sets of that vault".to_owned(),
        json!(plain.count("SELECT COUNT(*) FROM l3_pin_set")?),
    ));
    Ok(steps)
}

/// INV-C01 and INV-C08 for `bd`: a date resolves to the version in force on it, never to a
/// later one, and a date before the pack's first day, or before a rule's first day,
/// resolves to nothing.
pub(crate) fn c01_c08_bd() -> Result<(), String> {
    let (mut lab, _keep) = bd_lab("2030-01-02T09:00:00Z")?;
    for (rule, date, version) in [
        ("bd.vat.rate.standard", "2019-07-01", 1),
        ("bd.vat.itc.window", "2020-06-30", 1),
        ("bd.vat.itc.window", "2020-07-01", 2),
        ("bd.vat.itc.window", "2025-06-30", 2),
        ("bd.vat.itc.window", "2025-07-01", 3),
        ("bd.vat.itc.bank_threshold", "2022-06-30", 1),
        ("bd.vat.itc.bank_threshold", "2022-07-01", 2),
        ("bd.vat.return.due", "2026-09-30", 1),
        ("bd.vat.return.due", "2026-10-01", 2),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found["version"] == version, "{rule} on {date} resolves to {found}, not version {version}");
    }
    for (rule, date) in [
        ("bd.vat.rate.standard", "2019-06-30"),
        ("bd.vat.itc.window", "2019-06-30"),
        ("bd.vat.tax_fraction", "2024-06-30"),
        ("bd.vat.itc.mixed_use", "2025-06-30"),
        ("bd.vat.return.due", "2026-06-30"),
        ("bd.ct.return.due", "2026-06-30"),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found == "NoRuleInForce", "{rule} on {date} resolves to {found}");
    }
    Ok(())
}

/// INV-C02 for `bd`: every tampered variant of the `bd` pack gets the code of its row.
pub(crate) fn c02_bd() -> Result<(), String> {
    for ((letter, code), (_, wanted)) in tampered()?.into_iter().zip(VARIANTS) {
        ensure!(code == wanted, "bd variant {letter} is refused with {code}, not {wanted}");
    }
    Ok(())
}

/// INV-C03 for `bd`: a Preparer's upgrade to pack 2 is refused, the Owner's replaces the pin
/// set, and the journal posted before it does not move.
pub(crate) fn c03_bd() -> Result<(), String> {
    let (mut lab, _keep) = bd_lab("2030-01-05T09:00:00Z")?;
    ensure!(lab.create_year("2030-01-01", "2030-12-31", false)? == "ok", "the year 2030 is refused");
    lab.journal("2030-01-05", "1210", "2210", "10.00", false)?
        .map_err(|code| format!("a journal is refused: {code}"))?;
    let digest = lab.digest()?;
    let incoming = Incoming::new()?;
    let second = incoming.write("bd-2.aurpack", &bd_pack(2).build())?;
    let install = InstallPackArgs { path: second.display().to_string() };
    ensure!(lab.outcome(CommandName::InstallPack, &install) == "ok", "bd pack 2 is not installed");
    let pin = PinPackSetArgs {
        packs: vec![PackRef { cartridge_id: ID.to_owned(), pack_version: 2 }],
    };
    lab.add_users()?;
    lab.switch("P")?;
    ensure!(lab.outcome(CommandName::PinPackSet, &pin) == "RedLine", "a Preparer upgraded the pin set");
    lab.switch("O")?;
    let receipt: PinReceiptView = lab.send(CommandName::PinPackSet, &pin)?;
    ensure!(receipt.pin_set_id == 2, "the upgrade is pin set {}", receipt.pin_set_id);
    ensure!(lab.digest()? == digest, "the upgrade changed what was posted");
    Ok(())
}

/// INV-C07 for `bd`: a Bangladesh vault holds exactly the accounts of the pack's chart,
/// whichever way the setup questions are answered.
pub(crate) fn c07_bd() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = bd_pack(1).write(folder.path(), "bd.aurpack").0;
    for unified in [false, true] {
        let fresh = FreshLedger::new_with_cartridge_settings(start()?, &[pack.as_path()], ID, unified, &SERVED)?;
        let mut lab = Lab::around(fresh)?;
        let accounts: Vec<aurion_l1_ledger::chart::Account> =
            lab.send(CommandName::ListAccounts, &ListAccountsArgs::default())?;
        let mut codes: Vec<String> = accounts.into_iter().map(|account| account.code).collect();
        codes.sort();
        // The two accounts of data/chart.json: input tax and output tax.
        ensure!(codes == ["1210", "2210"], "the Bangladesh chart (unified answers {unified}) is {codes:?}");
    }
    Ok(())
}

/// INV-L15 under the `bd` policy (06, Bangladesh, Ledger policy): a year of fifteen months
/// is accepted; one of sixteen is refused with and without a long-year exception and
/// writes nothing.
pub(crate) fn l15_bd() -> Result<(), String> {
    let (mut lab, _keep) = bd_lab("2030-01-02T09:00:00Z")?;
    let rows = "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'POLICY_CHANGED'";
    let before = lab.count(rows)?;
    // 1 July 2030 to 31 October 2031 is sixteen months.
    let long = year(&mut lab, "2030-07-01", "2031-10-31", None)?;
    ensure!(long == "YearTooLong", "under the bd policy a 16-month year gives {long}");
    let excepted = year(&mut lab, "2030-07-01", "2031-10-31", Some(LongYearKind::FirstYear))?;
    ensure!(excepted == "LongYearExceptionNotAllowed", "the same year as a first-year exception gives {excepted}");
    ensure!(lab.count(rows)? == before, "a refused year wrote a POLICY_CHANGED row");
    // 1 July 2030 to 30 September 2031 is fifteen months.
    let fifteen = year(&mut lab, "2030-07-01", "2031-09-30", None)?;
    ensure!(fifteen == "ok", "under the bd policy a 15-month year gives {fifteen}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bd_cases_of_the_pack_invariants_hold() {
        assert_eq!(c01_c08_bd(), Ok(()));
        assert_eq!(c02_bd(), Ok(()));
        assert_eq!(c03_bd(), Ok(()));
        assert_eq!(c07_bd(), Ok(()));
        assert_eq!(l15_bd(), Ok(()));
    }
}
