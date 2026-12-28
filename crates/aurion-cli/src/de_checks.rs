//! The checks of S18 on the Germany cartridge: a vault created with a signed `de` pack,
//! driven only through `l4.commands.dispatch`. Every expected value is worked by hand from
//! 06_CARTRIDGE_CONTRACT.md (DE-G06; DE-G07 as corrected in docs/research/DE.md), the
//! statutes the pack cites and the calendar of 2027, never from the program's output.

use aurion_cart_de::{CHART, CHECKLIST, COVERS_FROM, ID, POLICY, ROLES, RULES, USTVA, WATCH_LIST};
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l1_ledger::period::{LedgerPolicy, LongYearKind};
use aurion_l4_practice::commands::args::{CreateFiscalYearArgs, LedgerPolicyArgs, ListAccountsArgs};
use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
use aurion_l4_practice::commands::{
    CalendarPeriodView, CommandName, InstallPackArgs, ListRuleVersionsArgs, PackRef, PinPackSetArgs,
    PinReceiptView, RuleVersionListView, StatutoryCalendarArgs,
};
use aurion_l4_practice::permissions::VaultSettingChange;
use serde_json::{Value, json};

use crate::ae_checks::{in_force, schema_json};
use crate::compose::FreshLedger;
use crate::pack_checks::Incoming;
use crate::pack_tool::{VARIANTS, variant_of};
use crate::period_checks::Lab;

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;

/// The `de` pack `version`, signed with the public test key. Its second file is the role
/// map, as `pack_tool::variant_of` expects.
pub(crate) fn de_pack(version: u64) -> PackBuilder {
    de_pack_with(version, RULES)
}

/// The `de` pack `version` with `rules` as its rule file.
pub(crate) fn de_pack_with(version: u64, rules: &str) -> PackBuilder {
    PackBuilder::new(ID, "national", version)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!([USTVA]))
        .field("configuration_schema", schema_json(&aurion_cart_de::configuration_schema()))
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/checklist.json", "checklist_rules", CHECKLIST.as_bytes())
        .file("data/rules.json", "rules", rules.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
}

/// A German vault: created with `de` pack 1 pinned, the clock at `now`. `keep` holds the
/// pack folder, which must live as long as the vault.
pub(crate) fn de_lab(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = de_pack(1).write(pack_dir.path(), "de.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut lab = Lab::around(fresh)?;
    lab.at(now)?;
    Ok((lab, Box::new(pack_dir)))
}

/// Saves one cartridge setting as the session's user; `ok` or the refusal code.
pub(crate) fn set(lab: &mut Lab, key: &str, value: &str) -> String {
    set_of(lab, ID, key, value)
}

/// Saves one setting of the cartridge `id` as the session's user; `ok` or the refusal code.
pub(crate) fn set_of(lab: &mut Lab, id: &str, key: &str, value: &str) -> String {
    lab.outcome(
        CommandName::SaveVaultSetting,
        &SaveVaultSettingArgs {
            change: VaultSettingChange::CartridgeSetting {
                cartridge_id: id.to_owned(),
                key: key.to_owned(),
                value: value.to_owned(),
            },
        },
    )
}

/// The return periods that end in the year of `date`, or the refusal code.
pub(crate) fn calendar(lab: &mut Lab, date: &str) -> Value {
    let args = StatutoryCalendarArgs { date: date.to_owned() };
    match lab.send::<_, Vec<CalendarPeriodView>>(CommandName::StatutoryCalendar, &args) {
        Ok(periods) => periods
            .into_iter()
            .map(|period| {
                json!({
                    "obligation": period.obligation,
                    "code": period.code,
                    "start": period.start,
                    "end": period.end,
                    "due": period.due_date,
                    "holidays_applied": period.holidays_applied,
                })
            })
            .collect(),
        Err(_) => json!(lab.outcome(CommandName::StatutoryCalendar, &args)),
    }
}

/// Installs each variant (a) to (m) of INV-C02 of the `de` pack in a German vault and returns
/// the refusal codes, after checking that each refusal left the vault as it was.
fn tampered() -> Result<Vec<(char, String)>, String> {
    let (lab, _keep) = de_lab("2030-01-02T09:00:00Z")?;
    tampered_in(lab, &de_pack(1))
}

/// Installs each variant (a) to (m) of the pack `base` in the vault of `lab` and returns the
/// refusal codes, after checking that each refusal left the vault as it was.
pub(crate) fn tampered_in(mut lab: Lab, base: &PackBuilder) -> Result<Vec<(char, String)>, String> {
    let incoming = Incoming::new()?;
    let audit_before = lab.audit_actions()?;
    let stored = "SELECT COUNT(*) FROM l3_pack_version";
    let stored_before = lab.count(stored)?;
    let mut refusals = Vec::new();
    for (letter, _) in VARIANTS {
        let bytes = variant_of(base.clone(), letter).ok_or_else(|| format!("no variant {letter}"))?;
        let path = incoming.write(&format!("variant-{letter}.aurpack"), &bytes)?;
        let args = InstallPackArgs { path: path.display().to_string() };
        refusals.push((letter, lab.outcome(CommandName::InstallPack, &args)));
        ensure!(lab.audit_actions()? == audit_before, "variant {letter}: the refusal wrote an audit row");
        ensure!(lab.count(stored)? == stored_before, "variant {letter}: the refusal stored a pack version");
    }
    Ok(refusals)
}

/// The steps of `s18-de-dated-rules`, as `(step, result)`.
pub fn dated_rules() -> Result<Steps, String> {
    let (mut lab, _keep) = de_lab("2030-02-10T09:00:00Z")?;
    let mut steps = Vec::new();
    let list: RuleVersionListView = lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs { rule_id: "de.vat.rate.standard".to_owned() },
    )?;
    let listed: Vec<Value> = list
        .versions
        .iter()
        .map(|version| json!({"version": version.version, "valid_from": version.valid_from, "source": version.source}))
        .collect();
    steps.push(("versions of de.vat.rate.standard".to_owned(), Value::Array(listed)));
    for (case, rule, dates) in [
        ("DE-G06", "de.vat.rate.standard", &["2006-12-31", "2020-06-30", "2020-07-01", "2020-12-31", "2021-01-01"][..]),
        ("DE-G07", "de.vat.rate.reduced", &["2020-06-30", "2020-07-01", "2021-01-01"]),
        (
            "DE-G07",
            "de.vat.rate.catering",
            &["2020-06-30", "2020-07-01", "2021-01-01", "2023-12-31", "2024-01-01", "2025-12-31", "2026-01-01"],
        ),
        ("DE-G07", "de.vat.rate.gasheat", &["2024-03-31", "2024-04-01"]),
        // The deadline was read in the text in force on 2026-12-27; no earlier day is claimed.
        ("deadline", "de.ustva.due", &["2026-12-26", "2026-12-27"]),
    ] {
        for date in dates {
            steps.push((format!("{case} {rule} on {date}"), in_force(&mut lab, rule, date)));
        }
    }
    // The cartridge settings, as the Owner.
    for (key, value) in [
        ("de.vat_regime", "kleinunternehmer"),
        ("de.vat_regime", "flat_rate"),
        ("de.ku_end_date", "2006-12-31"),
        ("de.ku_end_date", "2030-02-30"),
        ("de.ku_end_date", "2030-12-31"),
        ("de.taxation_basis", "receipts"),
        ("de.ustva_frequency", "weekly"),
        ("de.ustva_frequency", "quarterly"),
        ("de.standing_extension", "yes"),
        ("de.standing_extension", "true"),
        ("de.zm_goods_period", "quarterly"),
        ("de.registered", "true"),
    ] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set(&mut lab, key, value))));
    }
    let refusals: serde_json::Map<String, Value> = tampered()?
        .into_iter()
        .map(|(letter, code)| (letter.to_string(), json!(code)))
        .collect();
    steps.push(("variants a to m of the de pack, installed".to_owned(), Value::Object(refusals)));
    Ok(steps)
}

pub(crate) fn year(lab: &mut Lab, start: &str, end: &str, kind: Option<LongYearKind>) -> Result<String, String> {
    let day = |text: &str| text.parse().map_err(|error| format!("{text}: {error}"));
    let args = CreateFiscalYearArgs {
        start: day(start)?,
        end: day(end)?,
        adjustment_period: false,
        long_year: kind,
    };
    Ok(lab.outcome(CommandName::CreateFiscalYear, &args))
}

/// The steps of `s18-de-fiscal-year`, as `(step, result)`: the fiscal year under the `de`
/// policy (INV-L15), then the advance-return periods with their due days.
pub fn fiscal_year() -> Result<Steps, String> {
    let (mut lab, _keep) = de_lab("2030-01-02T09:00:00Z")?;
    let mut steps: Steps = Vec::new();
    let policy: LedgerPolicy = lab.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    steps.push((
        "the ledger policy of the de pack".to_owned(),
        json!({
            "max_year_months": policy.max_year_months,
            "first_year_max_months": policy.first_year_max_months,
            "cessation_max_months": policy.cessation_max_months,
            "adjustment_period_allowed": policy.adjustment_period_allowed,
            "year_reopen_allowed": policy.year_reopen_allowed,
            "lock_move_back_allowed": policy.lock_move_back_allowed,
        }),
    ));
    let rows = "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'POLICY_CHANGED'";
    let before = lab.count(rows)?;
    let long = ("2030-01-01", "2031-01-31");
    steps.push(("a 13-month year 2030-01-01 to 2031-01-31".to_owned(), json!(year(&mut lab, long.0, long.1, None)?)));
    for (label, kind) in [("first-year", LongYearKind::FirstYear), ("cessation", LongYearKind::Cessation)] {
        let outcome = year(&mut lab, long.0, long.1, Some(kind))?;
        steps.push((format!("the same year as a {label} exception"), json!(outcome)));
    }
    steps.push(("POLICY_CHANGED rows the three refusals wrote".to_owned(), json!(lab.count(rows)? - before)));
    steps.push(("a short first year 2030-01-01 to 2030-06-30".to_owned(), json!(year(&mut lab, "2030-01-01", "2030-06-30", None)?)));
    steps.push(("a 12-month year 2030-07-01 to 2031-06-30".to_owned(), json!(year(&mut lab, "2030-07-01", "2031-06-30", None)?)));
    steps.push(("POLICY_CHANGED rows the two years wrote".to_owned(), json!(lab.count(rows)? - before)));

    // The periods are calendar months and quarters; the year from 1 July does not move them.
    steps.push(("periods of 2027, no return frequency set".to_owned(), calendar(&mut lab, "2027-06-15")));
    steps.push(("Owner sets de.ustva_frequency = monthly".to_owned(), json!(set(&mut lab, "de.ustva_frequency", "monthly"))));
    steps.push(("periods of 2027, monthly".to_owned(), calendar(&mut lab, "2027-06-15")));
    steps.push(("Owner sets de.ustva_frequency = quarterly".to_owned(), json!(set(&mut lab, "de.ustva_frequency", "quarterly"))));
    steps.push(("Owner sets de.standing_extension = true".to_owned(), json!(set(&mut lab, "de.standing_extension", "true"))));
    steps.push(("periods of 2027, quarterly with the standing extension".to_owned(), calendar(&mut lab, "2027-06-15")));
    steps.push(("periods of 2026, quarterly with the standing extension".to_owned(), calendar(&mut lab, "2026-12-31")));
    steps.push(("Owner sets de.standing_extension = false".to_owned(), json!(set(&mut lab, "de.standing_extension", "false"))));
    steps.push(("periods of 2026, quarterly".to_owned(), calendar(&mut lab, "2026-12-31")));
    steps.push(("periods of a day that is no date".to_owned(), calendar(&mut lab, "2027-02-30")));
    lab.add_users()?;
    lab.switch("V")?;
    steps.push(("a Viewer reads the periods of 2027, quarterly".to_owned(), calendar(&mut lab, "2027-06-15")));
    steps.push(("a Viewer sets de.ustva_frequency = exempt".to_owned(), json!(set(&mut lab, "de.ustva_frequency", "exempt"))));
    lab.switch("O")?;
    steps.push(("Owner sets de.ustva_frequency = exempt".to_owned(), json!(set(&mut lab, "de.ustva_frequency", "exempt"))));
    steps.push(("periods of 2027, exempt".to_owned(), calendar(&mut lab, "2027-06-15")));
    Ok(steps)
}

/// INV-C01 and INV-C08 for `de`: a date resolves to the version in force on it, never to a
/// later one, and a date before the first version or under a tombstone resolves to nothing.
pub(crate) fn c01_c08_de() -> Result<(), String> {
    let (mut lab, _keep) = de_lab("2030-01-02T09:00:00Z")?;
    for (date, version) in [("2020-06-30", 1), ("2020-07-01", 2), ("2020-12-31", 2), ("2021-01-01", 3)] {
        let found = in_force(&mut lab, "de.vat.rate.standard", date);
        ensure!(found["version"] == version, "{date} resolves to {found}, not version {version}");
    }
    for (rule, date) in [
        ("de.vat.rate.standard", "2006-12-31"),
        ("de.vat.rate.catering", "2024-01-01"),
        ("de.vat.rate.gasheat", "2024-04-01"),
        ("de.ustva.due", "2026-12-26"),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found == "NoRuleInForce", "{rule} on {date} resolves to {found}");
    }
    Ok(())
}

/// INV-C02 for `de`: every tampered variant of the `de` pack gets the code of its row.
pub(crate) fn c02_de() -> Result<(), String> {
    for ((letter, code), (_, wanted)) in tampered()?.into_iter().zip(VARIANTS) {
        ensure!(code == wanted, "de variant {letter} is refused with {code}, not {wanted}");
    }
    Ok(())
}

/// INV-C03 for `de`: a Preparer's upgrade to pack 2 is refused, the Owner's replaces the pin
/// set, and the journal posted before it does not move.
pub(crate) fn c03_de() -> Result<(), String> {
    let (mut lab, _keep) = de_lab("2030-01-05T09:00:00Z")?;
    lab.journal("2030-01-05", "1210", "2210", "10.00", false)?
        .map_err(|code| format!("a journal is refused: {code}"))?;
    let digest = lab.digest()?;
    let incoming = Incoming::new()?;
    let second = incoming.write("de-2.aurpack", &de_pack(2).build())?;
    let install = InstallPackArgs { path: second.display().to_string() };
    ensure!(lab.outcome(CommandName::InstallPack, &install) == "ok", "de pack 2 is not installed");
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

/// INV-C07 for `de`: a German vault holds exactly the accounts of the pack's chart, whichever
/// way the setup questions are answered.
pub(crate) fn c07_de() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = de_pack(1).write(folder.path(), "de.aurpack").0;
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
        // The seven accounts of data/chart.json.
        ensure!(
            codes == ["1210", "1211", "2210", "2211", "2215", "2220", "7990"],
            "the German chart (unified answers {unified}) is {codes:?}"
        );
    }
    Ok(())
}

/// INV-L15 under the `de` policy: the year longer than twelve months and both long-year kinds
/// are refused and write nothing; the shorter and the non-calendar year are accepted.
pub(crate) fn l15_de() -> Result<(), String> {
    let steps = fiscal_year()?;
    for (step, wanted) in [
        ("a 13-month year 2030-01-01 to 2031-01-31", json!("YearTooLong")),
        ("the same year as a first-year exception", json!("LongYearExceptionNotAllowed")),
        ("the same year as a cessation exception", json!("LongYearExceptionNotAllowed")),
        ("POLICY_CHANGED rows the three refusals wrote", json!(0)),
        ("a short first year 2030-01-01 to 2030-06-30", json!("ok")),
        ("a 12-month year 2030-07-01 to 2031-06-30", json!("ok")),
        ("POLICY_CHANGED rows the two years wrote", json!(2)),
    ] {
        let found = steps.iter().find(|(name, _)| name == step).map(|(_, result)| result);
        ensure!(found == Some(&wanted), "under the de policy, {step} gives {found:?}, not {wanted}");
    }
    Ok(())
}
