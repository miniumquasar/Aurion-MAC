//! The checks of S21 on the France cartridge: a vault created with a signed `fr` pack,
//! driven only through `l4.commands.dispatch`. Every expected value is worked by hand from
//! 06_CARTRIDGE_CONTRACT.md (FR-G01 to FR-G04, as corrected in docs/research/FR.md), the
//! texts the pack cites and the calendars of 2025 and 2027, never from the program's output.

use aurion_cart_fr::{CA3, CHART, COVERS_FROM, ID, NUMBERING, POLICY, ROLES, RULES, WATCH_LIST};
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l1_ledger::period::{LedgerPolicy, LongYearKind};
use aurion_l4_practice::commands::args::{ApplyLedgerPolicyArgs, LedgerPolicyArgs, ListAccountsArgs};
use aurion_l4_practice::commands::{
    CommandName, InstallPackArgs, ListRuleVersionsArgs, PackRef, PinPackSetArgs, PinReceiptView,
    RuleVersionListView,
};
use serde_json::{Value, json};

use crate::ae_checks::{in_force, schema_json};
use crate::compose::FreshLedger;
use crate::de_checks::{calendar, set_of, tampered_in, year};
use crate::pack_checks::Incoming;
use crate::pack_tool::VARIANTS;
use crate::period_checks::Lab;

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;

/// The `fr` pack `version`, signed with the public test key. Its second file is the role
/// map, as `pack_tool::variant_of` expects.
pub(crate) fn fr_pack(version: u64) -> PackBuilder {
    fr_pack_with(version, RULES)
}

/// The `fr` pack `version` with `rules` in place of the shipped rules.
pub(crate) fn fr_pack_with(version: u64, rules: &str) -> PackBuilder {
    PackBuilder::new(ID, "national", version)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!([CA3]))
        .field("configuration_schema", schema_json(&aurion_cart_fr::configuration_schema()))
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/rules.json", "rules", rules.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
        .file("data/numbering.json", "numbering", NUMBERING.as_bytes())
}

/// A French vault: created with `fr` pack 1 pinned, the clock at `now`. `keep` holds the
/// pack folder, which must live as long as the vault.
pub(crate) fn fr_lab(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = fr_pack(1).write(pack_dir.path(), "fr.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut lab = Lab::around(fresh)?;
    lab.at(now)?;
    Ok((lab, Box::new(pack_dir)))
}

fn tampered() -> Result<Vec<(char, String)>, String> {
    let (lab, _keep) = fr_lab("2030-01-02T09:00:00Z")?;
    tampered_in(lab, &fr_pack(1))
}

/// The steps of `s21-fr-dated-rules`, as `(step, result)`.
pub fn dated_rules() -> Result<Steps, String> {
    let (mut lab, _keep) = fr_lab("2030-02-10T09:00:00Z")?;
    let mut steps = Vec::new();
    let list: RuleVersionListView = lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs { rule_id: "fr.vat.rate.normal".to_owned() },
    )?;
    let listed: Vec<Value> = list
        .versions
        .iter()
        .map(|version| json!({"version": version.version, "valid_from": version.valid_from, "source": version.source}))
        .collect();
    steps.push(("versions of fr.vat.rate.normal".to_owned(), Value::Array(listed)));
    for (case, rule, dates) in [
        ("FR-G01", "fr.vat.rate.normal", &["2014-01-01"][..]),
        ("FR-G01", "fr.vat.rate.r10", &["2014-01-01"]),
        ("FR-G02", "fr.vat.rate.energy_sub", &["2025-07-31", "2025-08-01"]),
        ("FR-G03", "fr.vat.rate.normal", &["2013-12-31"]),
        ("FR-G03", "fr.vat.rate.r5_5", &["2013-12-31"]),
        ("FR-G03", "fr.deduct.diesel", &["2013-12-31"]),
        ("FR-G03", "fr.import.on_return", &["2021-12-31", "2022-01-01"]),
        // The research closed FR-U13: the values continue in the CIBS, so the day after the
        // CGI articles end resolves to the version that cites it, not to nothing.
        ("FR-U13", "fr.vat.rate.normal", &["2026-12-31", "2027-01-01"]),
        ("FR-U13", "fr.vat.rate.r5_5", &["2027-01-01"]),
        ("FR-U03", "fr.franchise.thresholds", &["2024-12-31", "2025-01-01", "2027-01-01"]),
        ("FR-U05", "fr.ca3.periodicity_test", &["2024-12-31", "2026-12-31", "2027-01-01"]),
        ("due day", "fr.ca3.due", &["2024-12-31", "2025-01-01"]),
    ] {
        for date in dates {
            steps.push((format!("{case} {rule} on {date}"), in_force(&mut lab, rule, date)));
        }
    }
    // The cartridge settings, as the Owner.
    for (key, value) in [
        ("fr.regime", "franchise"),
        ("fr.regime", "simplified"),
        ("fr.debit_option", "yes"),
        ("fr.debit_option", "true"),
        ("fr.ca3_periodicity", "yearly"),
        ("fr.ca3_periodicity", "quarterly"),
        ("fr.siren", "123456789"),
    ] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set_of(&mut lab, ID, key, value))));
    }
    let refusals: serde_json::Map<String, Value> = tampered()?
        .into_iter()
        .map(|(letter, code)| (letter.to_string(), json!(code)))
        .collect();
    steps.push(("variants a to m of the fr pack, installed".to_owned(), Value::Object(refusals)));
    Ok(steps)
}

/// A journal between the two VAT accounts the role map names: its journal and number, or the
/// refusal code.
fn journal(lab: &mut Lab, on: &str, adjustment: bool) -> Result<Value, String> {
    Ok(match lab.journal(on, "44566", "44571", "10.00", adjustment)? {
        Ok(receipt) => json!(format!("{} {}", receipt.journal_code, receipt.number)),
        Err(code) => json!(code),
    })
}

/// The steps of `s21-fr-ledger-policy`, as `(step, result)`: FR-G04 under the strict policy
/// of the `fr` pack with the current date fixed, the numbers of its journals (INV-L09), then
/// the CA3 periods with the day shown for each.
pub fn ledger_policy() -> Result<Steps, String> {
    let (mut lab, _keep) = fr_lab("2030-01-31T09:00:00Z")?;
    let mut steps: Steps = Vec::new();
    let policy: LedgerPolicy = lab.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    steps.push((
        "the ledger policy of the fr pack".to_owned(),
        json!({
            "max_year_months": policy.max_year_months,
            "first_year_max_months": policy.first_year_max_months,
            "cessation_max_months": policy.cessation_max_months,
            "adjustment_period_allowed": policy.adjustment_period_allowed,
            "year_reopen_allowed": policy.year_reopen_allowed,
            "lock_move_back_allowed": policy.lock_move_back_allowed,
            "back_posting_limit": policy.back_posting_limit,
        }),
    ));
    let rows = "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'POLICY_CHANGED'";
    let before = lab.count(rows)?;
    steps.push((
        "the year 2030-01-01 to 2030-12-31 with an adjustment period".to_owned(),
        json!(lab.create_year("2030-01-01", "2030-12-31", true)?),
    ));
    let long = ("2030-01-01", "2031-01-31");
    steps.push(("a 13-month year 2030-01-01 to 2031-01-31".to_owned(), json!(year(&mut lab, long.0, long.1, None)?)));
    for (label, kind) in [("first-year", LongYearKind::FirstYear), ("cessation", LongYearKind::Cessation)] {
        let outcome = year(&mut lab, long.0, long.1, Some(kind))?;
        steps.push((format!("the same year as a {label} exception"), json!(outcome)));
    }
    steps.push(("POLICY_CHANGED rows the four refusals wrote".to_owned(), json!(lab.count(rows)? - before)));
    steps.push(("the year 2030-01-01 to 2030-12-31".to_owned(), json!(lab.create_year("2030-01-01", "2030-12-31", false)?)));
    steps.push(("a journal dated 2030-12-31 with the adjustment flag".to_owned(), journal(&mut lab, "2030-12-31", true)?));

    lab.at("2030-03-05T09:00:00Z")?;
    for (step, on) in [
        ("on 2030-03-05, a journal dated 2030-01-15", "2030-01-15"),
        ("on 2030-03-05, a journal dated 2030-02-15", "2030-02-15"),
        ("on 2030-03-05, a journal dated 2030-03-01", "2030-03-01"),
        ("on 2030-03-05, a second journal dated 2030-02-15", "2030-02-15"),
    ] {
        steps.push((step.to_owned(), journal(&mut lab, on, false)?));
    }
    steps.push(("the lock date set to 2030-02-28".to_owned(), json!(lab.lock("2030-02-28", None)?)));
    steps.push(("the lock date moved back to 2030-01-31".to_owned(), json!(lab.lock("2030-01-31", Some("why"))?)));
    let first = lab.year_id(0)?;
    let reopened = lab.reopen(first, "why")?.err().unwrap_or_else(|| "ok".to_owned());
    steps.push(("a reopen of the year 2030".to_owned(), json!(reopened)));
    let relaxed = LedgerPolicy { year_reopen_allowed: true, ..policy };
    let outcome = lab.outcome(CommandName::ApplyLedgerPolicy, &ApplyLedgerPolicyArgs { policy: relaxed });
    steps.push(("the Owner relaxes the policy: a year may be reopened".to_owned(), json!(outcome)));
    let after: LedgerPolicy = lab.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    steps.push(("the policy is unchanged".to_owned(), json!(after == policy)));

    // The periods are calendar months and quarters; the day shown is the earliest legal day.
    steps.push(("periods of 2027, no periodicity set".to_owned(), calendar(&mut lab, "2027-06-15")));
    steps.push(("Owner sets fr.ca3_periodicity = monthly".to_owned(), json!(set_of(&mut lab, ID, "fr.ca3_periodicity", "monthly"))));
    steps.push(("periods of 2027, monthly".to_owned(), calendar(&mut lab, "2027-06-15")));
    steps.push(("Owner sets fr.ca3_periodicity = quarterly".to_owned(), json!(set_of(&mut lab, ID, "fr.ca3_periodicity", "quarterly"))));
    steps.push(("periods of 2027, quarterly".to_owned(), calendar(&mut lab, "2027-06-15")));
    steps.push(("periods of 2025, quarterly".to_owned(), calendar(&mut lab, "2025-06-15")));
    steps.push(("periods of 2024, quarterly".to_owned(), calendar(&mut lab, "2024-06-15")));
    lab.add_users()?;
    lab.switch("V")?;
    steps.push(("a Viewer reads the periods of 2027, quarterly".to_owned(), calendar(&mut lab, "2027-06-15")));
    steps.push(("a Viewer sets fr.ca3_periodicity = monthly".to_owned(), json!(set_of(&mut lab, ID, "fr.ca3_periodicity", "monthly"))));
    Ok(steps)
}

/// INV-C01 and INV-C08 for `fr`: a date resolves to the version in force on it, never to a
/// later one, and a date before the first version resolves to nothing.
pub(crate) fn c01_c08_fr() -> Result<(), String> {
    let (mut lab, _keep) = fr_lab("2030-01-02T09:00:00Z")?;
    for (rule, date, version) in [
        ("fr.vat.rate.normal", "2014-01-01", 1),
        ("fr.vat.rate.normal", "2026-12-31", 1),
        ("fr.vat.rate.normal", "2027-01-01", 2),
        ("fr.vat.rate.energy_sub", "2025-07-31", 1),
        ("fr.vat.rate.energy_sub", "2025-08-01", 2),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found["version"] == version, "{rule} on {date} resolves to {found}, not version {version}");
    }
    for (rule, date) in [
        ("fr.vat.rate.normal", "2013-12-31"),
        ("fr.import.on_return", "2021-12-31"),
        ("fr.franchise.thresholds", "2024-12-31"),
        ("fr.ca3.due", "2024-12-31"),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found == "NoRuleInForce", "{rule} on {date} resolves to {found}");
    }
    Ok(())
}

/// INV-C02 for `fr`: every tampered variant of the `fr` pack gets the code of its row.
pub(crate) fn c02_fr() -> Result<(), String> {
    for ((letter, code), (_, wanted)) in tampered()?.into_iter().zip(VARIANTS) {
        ensure!(code == wanted, "fr variant {letter} is refused with {code}, not {wanted}");
    }
    Ok(())
}

/// INV-C03 for `fr`: a Preparer's upgrade to pack 2 is refused, the Owner's replaces the pin
/// set, and the journal posted before it does not move.
pub(crate) fn c03_fr() -> Result<(), String> {
    let (mut lab, _keep) = fr_lab("2030-01-05T09:00:00Z")?;
    ensure!(lab.create_year("2030-01-01", "2030-12-31", false)? == "ok", "the year 2030 is refused");
    lab.journal("2030-01-05", "44566", "44571", "10.00", false)?
        .map_err(|code| format!("a journal is refused: {code}"))?;
    let digest = lab.digest()?;
    let incoming = Incoming::new()?;
    let second = incoming.write("fr-2.aurpack", &fr_pack(2).build())?;
    let install = InstallPackArgs { path: second.display().to_string() };
    ensure!(lab.outcome(CommandName::InstallPack, &install) == "ok", "fr pack 2 is not installed");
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

/// INV-C07 for `fr`: a French vault holds exactly the accounts of the pack's chart, whichever
/// way the setup questions are answered.
pub(crate) fn c07_fr() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = fr_pack(1).write(folder.path(), "fr.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    for unified in [false, true] {
        let fresh = if unified {
            FreshLedger::new_with_cartridge_unified_answers(start, &[pack.as_path()], ID)?
        } else {
            FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?
        };
        let mut lab = Lab::around(fresh)?;
        let accounts: Vec<aurion_l1_ledger::chart::Account> =
            lab.send(CommandName::ListAccounts, &ListAccountsArgs::default())?;
        let mut codes: Vec<String> = accounts.into_iter().map(|account| account.code).collect();
        codes.sort();
        // The fourteen accounts of data/chart.json: nine of the plan, five the product opens.
        let chart = [
            "4452", "44551", "44562", "44566", "445669", "44567", "44571", "445718", "445719", "44583", "44586", "44587",
            "445891", "445892",
        ];
        ensure!(
            codes == chart,
            "the French chart (unified answers {unified}) is {codes:?}"
        );
    }
    Ok(())
}

/// The result of `step` in `steps`.
fn result_of<'a>(steps: &'a Steps, step: &str) -> Option<&'a Value> {
    steps.iter().find(|(name, _)| name == step).map(|(_, result)| result)
}

/// INV-L15 under the `fr` policy: every action FR-G04 names is refused with its code, the
/// refusals write nothing and the policy stays as the pack set it.
pub(crate) fn l15_fr() -> Result<(), String> {
    let steps = ledger_policy()?;
    for (step, wanted) in [
        ("the year 2030-01-01 to 2030-12-31 with an adjustment period", json!("AdjustmentPeriodNotAllowed")),
        ("a 13-month year 2030-01-01 to 2031-01-31", json!("YearTooLong")),
        ("the same year as a first-year exception", json!("LongYearExceptionNotAllowed")),
        ("the same year as a cessation exception", json!("LongYearExceptionNotAllowed")),
        ("POLICY_CHANGED rows the four refusals wrote", json!(0)),
        ("a journal dated 2030-12-31 with the adjustment flag", json!("NoAdjustmentPeriod")),
        ("on 2030-03-05, a journal dated 2030-01-15", json!("BackPostingRefused")),
        ("the lock date moved back to 2030-01-31", json!("MoveBackNotAllowed")),
        ("a reopen of the year 2030", json!("ReopenNotAllowed")),
        ("the Owner relaxes the policy: a year may be reopened", json!("RelaxationRefused")),
        ("the policy is unchanged", json!(true)),
    ] {
        let found = result_of(&steps, step);
        ensure!(found == Some(&wanted), "under the fr policy, {step} gives {found:?}, not {wanted}");
    }
    Ok(())
}

/// INV-L09 in a French vault under `Continuous`: the journals take 1, 2 and 3 in the order
/// they are committed, and the two refused posts take no number.
pub(crate) fn l09_fr() -> Result<(), String> {
    let steps = ledger_policy()?;
    for (step, wanted) in [
        ("on 2030-03-05, a journal dated 2030-02-15", "GJ 1"),
        ("on 2030-03-05, a journal dated 2030-03-01", "GJ 2"),
        ("on 2030-03-05, a second journal dated 2030-02-15", "GJ 3"),
    ] {
        let found = result_of(&steps, step);
        ensure!(found == Some(&json!(wanted)), "in a French vault, {step} is {found:?}, not {wanted}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fr_cases_of_the_pack_invariants_hold() {
        assert_eq!(c01_c08_fr(), Ok(()));
        assert_eq!(c02_fr(), Ok(()));
        assert_eq!(c03_fr(), Ok(()));
        assert_eq!(c07_fr(), Ok(()));
    }

    #[test]
    fn the_fr_policy_and_numbering_cases_hold() {
        assert_eq!(l15_fr(), Ok(()));
        assert_eq!(l09_fr(), Ok(()));
    }
}
