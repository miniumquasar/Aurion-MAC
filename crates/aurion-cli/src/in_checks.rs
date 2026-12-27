//! The checks of S30 on the India cartridge: a vault created with a signed `in` pack, driven
//! only through `l4.commands.dispatch`. Every expected value is worked by hand from
//! 06_CARTRIDGE_CONTRACT.md (IN-G01 to IN-G04) as docs/research/IN.md corrects it, from the
//! notifications the pack cites and from the calendars of 2024 to 2026, never from the
//! program's output.

use aurion_cart_in::{
    CHART, CHECKLIST, COVERS_FROM, GSTR3B, HSN_DIGITS, ID, NUMBERING, POLICY, ROLES, RULES, TRACKING, WATCH_LIST,
};
use aurion_cartridge_api::ConfigurationValues;
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l1_ledger::chart::TrackingCategory;
use aurion_l1_ledger::period::LongYearKind;
use aurion_l4_practice::commands::args::{ListAccountsArgs, ListTrackingArgs};
use aurion_l4_practice::commands::{
    CommandName, InstallPackArgs, PackRef, PinPackSetArgs, PinReceiptView, RuleInForceArgs, RuleVersionSetView,
};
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

/// The `in` pack `version`, signed with the public test key. Its second file is the role
/// map, as `pack_tool::variant_of` expects; the tracking file is not `data/tracking.json`,
/// the name tampered variant m adds.
pub(crate) fn in_pack(version: u64) -> PackBuilder {
    in_pack_with(version, RULES)
}

/// [`in_pack`] with `rules` as its rules (S31: the pack-set upgrade).
pub(crate) fn in_pack_with(version: u64, rules: &str) -> PackBuilder {
    PackBuilder::new(ID, "national", version)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!([GSTR3B]))
        .field("configuration_schema", schema_json(&aurion_cart_in::configuration_schema()))
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/rules.json", "rules", rules.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
        .file("data/numbering.json", "numbering", NUMBERING.as_bytes())
        .file("data/line_tracking.json", "tracking_categories", TRACKING.as_bytes())
        .file("data/checklist.json", "checklist_rules", CHECKLIST.as_bytes())
}

/// An Indian vault: created with `in` pack 1 pinned, the clock at `now`. `keep` holds the
/// pack folder, which must live as long as the vault.
pub(crate) fn in_lab(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = in_pack(1).write(pack_dir.path(), "in.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut lab = Lab::around(fresh)?;
    lab.at(now)?;
    Ok((lab, Box::new(pack_dir)))
}

fn tampered() -> Result<Vec<(char, String)>, String> {
    let (lab, _keep) = in_lab("2030-01-02T09:00:00Z")?;
    tampered_in(lab, &in_pack(1))
}

/// The tracking categories of the book by name, each with its values in order.
fn tracking(lab: &mut Lab) -> Result<Value, String> {
    let mut categories: Vec<TrackingCategory> = lab.send(CommandName::ListTracking, &ListTrackingArgs {})?;
    categories.sort_by(|one, other| one.name.cmp(&other.name));
    Ok(categories
        .iter()
        .map(|category| {
            let mut values: Vec<&str> = category.values.iter().map(|value| value.name.as_str()).collect();
            values.sort_unstable();
            json!({"category": category.name, "values": values})
        })
        .collect())
}

/// The steps of `s30-in-dated-rules`, as `(step, result)`: IN-G01, IN-G02 and the other
/// dated rules, the cartridge settings, the GSTR-3B months with their due days (IN-G04 is
/// the April row of 2026), the State codes the pack seeds and the numbers of two financial
/// years.
pub fn dated_rules() -> Result<Steps, String> {
    let (mut lab, _keep) = in_lab("2030-02-10T09:00:00Z")?;
    let mut steps: Steps = Vec::new();
    steps.push(("versions of in.cgst.sch7".to_owned(), versions(&mut lab, "in.cgst.sch7")?));
    for (case, rule, dates) in [
        ("IN-G01", "in.cgst.sch2", &["2025-09-21", "2025-09-22"][..]),
        ("IN-G02", "in.cgst.sch7", &["2026-01-31", "2026-02-01"]),
        ("IN-G02", "in.utgst.sch7", &["2026-01-31", "2026-02-01"]),
        ("IN-G02", "in.igst.sch7", &["2026-01-31", "2026-02-01"]),
        // The Delhi end of Schedule VII is not evidenced; no other State has a rate.
        ("IN-U02", "in.sgst.07.sch7", &["2026-02-01"]),
        ("IN-U02", "in.sgst.27.sch2", &["2025-09-22"]),
        ("IN-U04", "in.cgst.sch1", &["2025-09-22"]),
        ("IN-U04", "in.cgst.sch5", &["2025-09-22"]),
        ("IN-U02", "in.utgst.sch4", &["2025-09-22"]),
        ("IN-U03", "in.igst.sch6", &["2025-09-22"]),
        ("check only", "in.gst.band.40", &["2025-09-22"]),
        // In force before the pack's first day: the earlier start stays in the source note.
        ("covers_from", "in.hsn.digits", &["2025-09-21", "2025-09-22"]),
        ("credit note", "in.gst.cn_rev", &["2025-09-30", "2025-10-01"]),
        ("note", "in.gst.discount_cn", &["2026-10-31", "2026-11-01"]),
        ("due day", "in.gst.3b.due", &["2025-09-30", "2025-10-31", "2026-03-31", "2026-04-30"]),
        ("not shipped", "in.gst.2b.day", &["2026-06-15"]),
    ] {
        for date in dates {
            steps.push((format!("{case} {rule} on {date}"), in_force(&mut lab, rule, date)));
        }
    }
    // The cartridge settings, as the Owner.
    for (key, value) in [
        ("in.reg_state", "27"),
        ("in.reg_state", "07"),
        ("in.scheme", "composition"),
        ("in.scheme", "regular"),
        ("in.aato_band", "le_5cr"),
        ("in.aato_band", "2025-26=le_5cr;2026-27=gt_5cr"),
        ("in.gst.annual_return_on", "2025-26=2026-03-31"),
        ("in.gst.annual_return_on", "2025-26=2026-12-15"),
        ("in.framework", "ind_as"),
        ("in.gst.reg_from", "July 2017"),
    ] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set_of(&mut lab, ID, key, value))));
    }
    // The return is monthly from the day the registration starts; a month the pack does not
    // cover has no due day.
    steps.push(("periods of 2025, no start of registration set".to_owned(), calendar(&mut lab, "2025-06-15")));
    for (from, years) in [("2017-07-01", ["2025", "2026"]), ("2026-11-10", ["2026", "2025"])] {
        steps.push((format!("Owner sets in.gst.reg_from = {from}"), json!(set_of(&mut lab, ID, "in.gst.reg_from", from))));
        for year in years {
            let periods = calendar(&mut lab, &format!("{year}-06-15"));
            steps.push((format!("periods of {year}, registered from {from}"), periods));
        }
    }
    steps.push(("tracking categories the pack seeds".to_owned(), tracking(&mut lab)?));
    // Numbers restart each financial year under its prefix (CGST Rules r.46(b)).
    lab.at("2031-04-10T09:00:00Z")?;
    for (start, end) in [("2030-04-01", "2031-03-31"), ("2031-04-01", "2032-03-31")] {
        steps.push((format!("the financial year {start} to {end}"), json!(lab.create_year(start, end, false)?)));
    }
    for on in ["2030-04-05", "2031-04-02", "2030-06-01"] {
        let number = match lab.journal(on, "1210", "2210", "10.00", false)? {
            Ok(receipt) => format!("{} {} {}", receipt.journal_code, receipt.number_prefix.unwrap_or_default(), receipt.number),
            Err(code) => code,
        };
        steps.push((format!("a journal dated {on}"), json!(number)));
    }
    lab.add_users()?;
    lab.switch("V")?;
    steps.push(("a Viewer reads the periods of 2026".to_owned(), calendar(&mut lab, "2026-06-15")));
    steps.push(("a Viewer sets in.gst.reg_from = 2017-07-01".to_owned(), json!(set_of(&mut lab, ID, "in.gst.reg_from", "2017-07-01"))));
    let refusals: serde_json::Map<String, Value> = tampered()?
        .into_iter()
        .map(|(letter, code)| (letter.to_string(), json!(code)))
        .collect();
    steps.push(("variants a to m of the in pack, installed".to_owned(), Value::Object(refusals)));
    Ok(steps)
}

/// The steps of `s30-in-hsn-rule`, as `(step, result)`: the rule part of IN-G03. The rule
/// version comes from the vault; the band is the one the Owner attested for the financial
/// year of the invoice; the cartridge's check says whether a code may stand on a line.
pub fn hsn_rule() -> Result<Steps, String> {
    let (mut lab, _keep) = in_lab("2030-02-10T09:00:00Z")?;
    let mut steps: Steps = Vec::new();
    for date in ["2025-09-21", "2025-09-22"] {
        steps.push((format!("in.hsn.digits on {date}"), in_force(&mut lab, HSN_DIGITS, date)));
    }
    let bands = "2025-26=le_5cr;2026-27=gt_5cr";
    for value in ["2026-27=10cr", bands] {
        steps.push((format!("Owner sets in.aato_band = {value}"), json!(set_of(&mut lab, ID, "in.aato_band", value))));
    }
    let configuration = ConfigurationValues([("in.aato_band".to_owned(), bands.to_owned())].into_iter().collect());
    for (case, date, code, registered) in [
        ("IN-G03 le_5cr, 4 digits", "2026-03-31", "1234", true),
        ("IN-G03 gt_5cr, 4 digits", "2026-04-01", "1234", true),
        ("gt_5cr, 6 digits", "2026-04-01", "123456", true),
        ("le_5cr, 8 digits", "2026-03-31", "12345678", true),
        ("le_5cr, 2 digits", "2026-03-31", "12", true),
        ("le_5cr, a letter in the code", "2026-03-31", "12A4", true),
        ("le_5cr, unregistered buyer, no code", "2026-03-31", "", false),
        ("le_5cr, registered buyer, no code", "2026-03-31", "", true),
        ("gt_5cr, unregistered buyer, no code", "2026-04-01", "", false),
        ("no band attested, 4 digits", "2027-04-01", "1234", true),
    ] {
        let args = RuleInForceArgs { rule_ids: vec![HSN_DIGITS.to_owned()], date: date.to_owned() };
        let rule: RuleVersionSetView = lab.send(CommandName::RuleInForce, &args)?;
        let result = match aurion_cart_in::aato_band(&configuration, date) {
            Some(band) => aurion_cart_in::check_hsn(code, &band, registered, &rule.versions[0].payload)
                .map_or_else(|reason| reason, |()| "ok".to_owned()),
            None => "no band attested for the financial year".to_owned(),
        };
        steps.push((format!("{case}, invoice of {date}"), json!(result)));
    }
    Ok(steps)
}

/// INV-C01 and INV-C08 for `in`: a date resolves to the version in force on it, never to a
/// later one, and a date before the pack's first day, or from the day a version is
/// withdrawn, resolves to nothing.
pub(crate) fn c01_c08_in() -> Result<(), String> {
    let (mut lab, _keep) = in_lab("2030-01-02T09:00:00Z")?;
    for (rule, date, version) in [
        ("in.cgst.sch2", "2025-09-22", 1),
        ("in.cgst.sch7", "2026-01-31", 1),
        ("in.gst.cn_rev", "2025-10-01", 1),
        ("in.gst.3b.due", "2025-09-30", 1),
        ("in.gst.3b.due", "2025-10-31", 2),
        ("in.gst.3b.due", "2026-03-31", 3),
        ("in.gst.3b.due", "2026-04-30", 4),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found["version"] == version, "{rule} on {date} resolves to {found}, not version {version}");
    }
    for (rule, date) in [
        ("in.cgst.sch2", "2025-09-21"),
        ("in.hsn.digits", "2025-09-21"),
        ("in.gst.3b.due", "2025-09-21"),
        ("in.gst.cn_rev", "2025-09-30"),
        ("in.cgst.sch7", "2026-02-01"),
        ("in.igst.sch7", "2026-02-01"),
        ("in.gst.discount_cn", "2026-10-31"),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found == "NoRuleInForce", "{rule} on {date} resolves to {found}");
    }
    Ok(())
}

/// INV-C02 for `in`: every tampered variant of the `in` pack gets the code of its row.
pub(crate) fn c02_in() -> Result<(), String> {
    for ((letter, code), (_, wanted)) in tampered()?.into_iter().zip(VARIANTS) {
        ensure!(code == wanted, "in variant {letter} is refused with {code}, not {wanted}");
    }
    Ok(())
}

/// INV-C03 for `in`: a Preparer's upgrade to pack 2 is refused, the Owner's replaces the pin
/// set, and the journal posted before it does not move.
pub(crate) fn c03_in() -> Result<(), String> {
    let (mut lab, _keep) = in_lab("2030-01-05T09:00:00Z")?;
    ensure!(lab.create_year("2030-01-01", "2030-12-31", false)? == "ok", "the year 2030 is refused");
    lab.journal("2030-01-05", "1210", "2210", "10.00", false)?
        .map_err(|code| format!("a journal is refused: {code}"))?;
    let digest = lab.digest()?;
    let incoming = Incoming::new()?;
    let second = incoming.write("in-2.aurpack", &in_pack(2).build())?;
    let install = InstallPackArgs { path: second.display().to_string() };
    ensure!(lab.outcome(CommandName::InstallPack, &install) == "ok", "in pack 2 is not installed");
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

/// INV-C07 for `in`: an Indian vault holds exactly the accounts of the pack's chart,
/// whichever way the setup questions are answered.
pub(crate) fn c07_in() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = in_pack(1).write(folder.path(), "in.aurpack").0;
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
        // The seventeen accounts of data/chart.json: four tax heads, each with an input, a
        // reverse-charge input, an output and a reverse-charge output account, and rounding.
        let wanted = [
            "1210", "1211", "1220", "1221", "1230", "1231", "1240", "1241", "2210", "2211", "2220", "2221", "2230",
            "2231", "2240", "2241", "7990",
        ];
        ensure!(codes == wanted, "the Indian chart (unified answers {unified}) is {codes:?}");
    }
    Ok(())
}

/// INV-L15 under the `in` policy, the default one (06 section 7.5): a year longer than
/// twelve months is refused with and without a long-year exception and writes nothing; a
/// year with an adjustment period is accepted.
pub(crate) fn l15_in() -> Result<(), String> {
    let (mut lab, _keep) = in_lab("2030-01-02T09:00:00Z")?;
    let rows = "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'POLICY_CHANGED'";
    let before = lab.count(rows)?;
    let long = year(&mut lab, "2030-04-01", "2031-04-30", None)?;
    ensure!(long == "YearTooLong", "under the in policy a 13-month year gives {long}");
    let excepted = year(&mut lab, "2030-04-01", "2031-04-30", Some(LongYearKind::FirstYear))?;
    ensure!(excepted == "LongYearExceptionNotAllowed", "the same year as a first-year exception gives {excepted}");
    ensure!(lab.count(rows)? == before, "a refused year wrote a POLICY_CHANGED row");
    ensure!(lab.create_year("2030-04-01", "2031-03-31", true)? == "ok", "a year with an adjustment period is refused");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_in_cases_of_the_pack_invariants_hold() {
        assert_eq!(c01_c08_in(), Ok(()));
        assert_eq!(c02_in(), Ok(()));
        assert_eq!(c03_in(), Ok(()));
        assert_eq!(c07_in(), Ok(()));
        assert_eq!(l15_in(), Ok(()));
    }
}
