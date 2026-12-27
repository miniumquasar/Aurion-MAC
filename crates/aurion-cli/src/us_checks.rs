//! The checks of S27 on the United States packs: a vault created with a signed `us` pack,
//! the signed Texas pack `us-sales-tx` pinned beside it in one pin set, driven only through
//! `l4.commands.dispatch`. Every expected value is worked by hand from
//! 06_CARTRIDGE_CONTRACT.md (US-G10, US-G14, US-G15) as docs/research/US.md corrects it, from
//! the rows of the Comptroller's rate file and from its page of the changes of 1 January
//! 2027, never from the program's output.

use aurion_cart_us::{CHART, CHECKLIST, COVERS_FROM, ID, POLICY, REGISTRATIONS, ROLES, RULES, TRACKING, WATCH_LIST};
use aurion_cart_us_sales::{REQUIRES, tx};
use aurion_cartridge_api::ConfigurationSchema;
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l1_ledger::chart::{TrackingCategory, TrackingInput};
use aurion_l1_ledger::period::LongYearKind;
use aurion_l4_practice::commands::args::{ListAccountsArgs, ListTrackingArgs, SaveTrackingArgs};
use aurion_l4_practice::commands::{
    CommandName, InstallPackArgs, ListRuleVersionsArgs, PackRef, PinPackSetArgs, PinReceiptView,
    RuleVersionListView,
};
use serde_json::{Value, json};

use crate::ae_checks::{in_force, schema_json};
use crate::compose::FreshLedger;
use crate::de_checks::{de_lab, set_of, tampered_in, year};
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

/// The `us` pack `version`, signed with the public test key. Its second file is the role
/// map, as `pack_tool::variant_of` expects.
pub(crate) fn us_pack(version: u64) -> PackBuilder {
    PackBuilder::new(ID, "national", version)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!([]))
        .field("configuration_schema", schema_json(&aurion_cart_us::configuration_schema()))
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/rules.json", "rules", RULES.as_bytes())
        // Not data/tracking.json: variant m of the tampered packs adds a file of that name.
        .file("data/sales_tracking.json", "tracking_categories", TRACKING.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
        .file("data/checklist.json", "checklist_rules", CHECKLIST.as_bytes())
}

/// The Texas pack `version`.
pub(crate) fn tx_pack(version: u64) -> PackBuilder {
    tx_pack_with(version, tx::RULES)
}

/// The Texas pack `version` with `rules` in place of the shipped rules. A state pack ships
/// no chart, no role map and no setting.
pub(crate) fn tx_pack_with(version: u64, rules: &str) -> PackBuilder {
    PackBuilder::new(tx::ID, "adapter", version)
        .field("covers_from", json!(tx::COVERS_FROM))
        .field("requires", json!(REQUIRES))
        .field("obligations", json!([tx::RETURN]))
        .field("configuration_schema", schema_json(&ConfigurationSchema { keys: Vec::new() }))
        .file("data/rules.json", "rules", rules.as_bytes())
        .file("data/watch.json", "watch_list", tx::WATCH_LIST.as_bytes())
}

/// The pin set of `us` pack `us` and the Texas pack `texas`.
fn both(us: u64, texas: u64) -> PinPackSetArgs {
    PinPackSetArgs {
        packs: vec![
            PackRef { cartridge_id: ID.to_owned(), pack_version: us },
            PackRef { cartridge_id: tx::ID.to_owned(), pack_version: texas },
        ],
    }
}

/// A US vault as it is created: `us` pack 1 pinned, the Texas pack installed and not yet
/// pinned, the clock at `now`. `keep` holds the pack folder.
fn new_vault(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let us = us_pack(1).write(pack_dir.path(), "us.aurpack").0;
    let texas = tx_pack(1).write(pack_dir.path(), "us-sales-tx.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[us.as_path(), texas.as_path()], ID)?;
    let mut lab = Lab::around(fresh)?;
    lab.at(now)?;
    Ok((lab, Box::new(pack_dir)))
}

/// A US vault with `us` pack 1 and the Texas pack 1 in one pin set.
pub(crate) fn us_lab(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let (mut lab, keep) = new_vault(now)?;
    let outcome = lab.outcome(CommandName::PinPackSet, &both(1, 1));
    ensure!(outcome == "ok", "us and us-sales-tx in one pin set: {outcome}");
    Ok((lab, keep))
}

/// The refusal code of each tampered variant of the `us` pack and of the Texas pack.
fn tampered() -> Result<[Vec<(char, String)>; 2], String> {
    let (lab, _keep) = us_lab("2030-01-02T09:00:00Z")?;
    let us = tampered_in(lab, &us_pack(1))?;
    let (lab, _keep) = us_lab("2030-01-02T09:00:00Z")?;
    Ok([us, tampered_in(lab, &tx_pack(1))?])
}

fn local(code: &str) -> String {
    format!("{}{code}", tx::RATE_LOCAL)
}

/// The versions of `rule`, each with its first day and its source.
pub(crate) fn versions(lab: &mut Lab, rule: &str) -> Result<Value, String> {
    let list: RuleVersionListView =
        lab.send(CommandName::ListRuleVersions, &ListRuleVersionsArgs { rule_id: rule.to_owned() })?;
    Ok(list
        .versions
        .iter()
        .map(|version| json!({"version": version.version, "valid_from": version.valid_from, "source": version.source}))
        .collect())
}

/// The tracking categories of the book, each with the names of its values.
fn tracking(lab: &mut Lab) -> Result<Vec<TrackingCategory>, String> {
    lab.send(CommandName::ListTracking, &ListTrackingArgs {})
}

/// A pin set of one pack, as the Packs screen sends it: the vault's other pinned cartridges
/// stay in the new set.
fn alone(cartridge_id: &str, pack_version: u64) -> PinPackSetArgs {
    PinPackSetArgs { packs: vec![PackRef { cartridge_id: cartridge_id.to_owned(), pack_version }] }
}

/// How many packs of the vault's newest pin set are `cartridge_id` pack `pack_version`.
fn pins(lab: &Lab, cartridge_id: &str, pack_version: u64) -> Result<i64, String> {
    lab.count(&format!(
        "SELECT COUNT(*) FROM l3_pin_set_pack WHERE pin_set_id = (SELECT MAX(pin_set_id) FROM l3_pin_set) \
         AND cartridge_id = '{cartridge_id}' AND pack_version = {pack_version}"
    ))
}

fn tracking_names(lab: &mut Lab) -> Result<Value, String> {
    Ok(tracking(lab)?
        .iter()
        .map(|category| {
            let values: Vec<&str> = category.values.iter().map(|value| value.name.as_str()).collect();
            json!({"category": category.name, "values": values})
        })
        .collect())
}

/// The steps of `s27-us-dated-rules`, as `(step, result)`: the one pin set, US-G14, US-G10
/// (lookup), US-G15, the local rates of the rate file with the changes of 1 January 2027,
/// the Owner's flags and registrations, a destination key, and the tampered variants.
pub fn dated_rules() -> Result<Steps, String> {
    let (mut lab, _keep) = new_vault("2030-02-10T09:00:00Z")?;
    let mut steps: Steps = Vec::new();
    let pin_sets = "SELECT COUNT(*) FROM l3_pin_set";
    steps.push(("pin sets of a new US vault".to_owned(), json!(lab.count(pin_sets)?)));
    let packs = "SELECT COUNT(*) FROM l3_pin_set_pack WHERE pin_set_id = (SELECT MAX(pin_set_id) FROM l3_pin_set)";
    steps.push(("packs of that pin set".to_owned(), json!(lab.count(packs)?)));
    steps.push(("the Texas state rate before its pack is pinned".to_owned(), in_force(&mut lab, tx::RATE_STATE, "2026-10-01")));
    // The Texas pack pinned on its own, as the Packs screen does: the us pin stays.
    let receipt: PinReceiptView = lab.send(CommandName::PinPackSet, &alone(tx::ID, 1))?;
    steps.push(("the pin set the Texas pack is pinned in".to_owned(), json!(receipt.pin_set_id)));
    steps.push(("us 1 and us-sales-tx 1 in that pin set, of its packs".to_owned(), json!([pins(&lab, ID, 1)?, pins(&lab, tx::ID, 1)?, lab.count(packs)?])));
    steps.push(("versions of us.ir.nec".to_owned(), versions(&mut lab, "us.ir.nec")?));
    steps.push(("versions of ustx.rate.single_local".to_owned(), versions(&mut lab, tx::RATE_SINGLE_LOCAL)?));
    let cases: [(&str, String, &[&str]); 22] = [
        ("US-G14", tx::RATE_STATE.to_owned(), &["2026-09-30", "2026-10-01"]),
        ("US-G10", tx::RATE_SINGLE_LOCAL.to_owned(), &["2026-12-31", "2027-01-01"]),
        ("US-G15", "us.ir.nec".to_owned(), &["2025-12-31", "2026-01-02"]),
        ("floor", "us.ir.nec".to_owned(), &["2024-12-31", "2025-01-01", "2027-01-02"]),
        ("floor", "us.ir.misc.box10".to_owned(), &["2023-12-31", "2024-01-01"]),
        ("floor", "us.ir.misc.royalty".to_owned(), &["2024-01-01"]),
        ("floor", "us.ir.k".to_owned(), &["2024-01-01"]),
        ("floor", "us.ir.efile".to_owned(), &["2024-01-01"]),
        ("floor", "us.due.1120.june30".to_owned(), &["2025-12-31", "2026-01-01"]),
        ("floor", tx::CAP_LOCAL.to_owned(), &["2026-09-30", "2026-10-01"]),
        ("floor", tx::DUE.to_owned(), &["2026-10-01"]),
        ("floor", tx::FREQUENCY.to_owned(), &["2026-10-01"]),
        ("rate file", local("2109064"), &["2026-09-30", "2026-10-01"]),
        ("rate file", local("4109000"), &["2026-10-01"]),
        ("rate file", local("5111505"), &["2026-10-01"]),
        ("rate file", local("3101990"), &["2026-10-01"]),
        ("rate file", local("6109607"), &["2026-10-01"]),
        ("rate file, repaired row", local("6079630"), &["2026-10-01"]),
        ("January 2027", local("2061239"), &["2026-12-31", "2027-01-01"]),
        ("January 2027", local("2079015"), &["2026-12-31", "2027-01-01"]),
        ("January 2027", local("5079809"), &["2026-12-31", "2027-01-01"]),
        ("January 2027", local("6079621"), &["2026-12-31", "2027-01-01"]),
    ];
    for (case, rule, dates) in &cases {
        for date in *dates {
            steps.push((format!("{case} {rule} on {date}"), in_force(&mut lab, rule, date)));
        }
    }
    // The rows of the rate file that name no authority are no rule of the pack.
    for code in ["1777779", "1555553", "2254995", "5999502"] {
        steps.push((format!("left out {} on 2026-10-01", local(code)), in_force(&mut lab, &local(code), "2026-10-01")));
    }
    // The Owner's flags and registrations; each accepted one writes a POLICY_CHANGED row.
    let rows = "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'POLICY_CHANGED'";
    let before = lab.count(rows)?;
    for (key, value) in [
        ("us.entity_type", "llc"),
        ("us.entity_type", "c_corporation"),
        ("us.tax_year_end", "06-31"),
        ("us.tax_year_end", "06-30"),
        ("us.book_framework", "gaap"),
        ("us.tax_method", "accruals"),
        ("us.tax_method", "accrual"),
        (REGISTRATIONS, "TX 2026-10-01 open quarterly"),
        (REGISTRATIONS, "TX 2026-10-01 open quarterly by_place 00001=Abbott"),
        (REGISTRATIONS, "TX 2026-10-01 open monthly by_place; TX 2027-01-01 open quarterly by_place"),
        (REGISTRATIONS, "TX 2026-10-01 open quarterly by_place 00001=2109064+4109000"),
        ("us.unknown", "x"),
    ] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set_of(&mut lab, ID, key, value))));
    }
    steps.push(("POLICY_CHANGED rows the twelve settings wrote".to_owned(), json!(lab.count(rows)? - before)));
    // A destination key built from two Texas authorities, saved as a value of the pack's
    // category; each of its authorities has a rate in force.
    steps.push(("tracking categories of the vault".to_owned(), tracking_names(&mut lab)?));
    let key = tx::STATE.destination_key(&["4109000", "2109064"])?;
    steps.push(("the destination key of Abbott in Hill County".to_owned(), json!(key)));
    let category = tracking(&mut lab)?
        .iter()
        .find(|category| category.name == "us.sales.dest")
        .map(|category| category.category_id)
        .ok_or("the vault has no us.sales.dest category")?;
    let saved = lab.outcome(
        CommandName::SaveTracking,
        &SaveTrackingArgs {
            tracking: TrackingInput::Value { value_id: None, category_id: category, name: key.clone(), active: true },
        },
    );
    steps.push(("the key saved as a value of us.sales.dest".to_owned(), json!(saved)));
    steps.push(("tracking categories of the vault with the key".to_owned(), tracking_names(&mut lab)?));
    for code in tx::STATE.destination_authorities(&key).ok_or("the key is not read back")? {
        steps.push((format!("authority {code} of the key on 2026-10-15"), in_force(&mut lab, &local(code), "2026-10-15")));
    }
    lab.add_users()?;
    lab.switch("P")?;
    steps.push(("a Preparer sets us.tax_method = cash".to_owned(), json!(set_of(&mut lab, ID, "us.tax_method", "cash"))));
    steps.push((
        "a Preparer sets the registrations".to_owned(),
        json!(set_of(&mut lab, ID, REGISTRATIONS, "TX 2026-10-01 open monthly by_place")),
    ));
    // A Texas pack whose rate of one authority is above the pack's own cap; the pack in a
    // vault of another country.
    let abbott = "\"payload\": {\"rate\": \"0.015\", \"name\": \"Abbott\", \"kind\": \"city\"}";
    ensure!(tx::RULES.matches(abbott).count() == 1, "the shipped rules hold no Abbott rate to change");
    let (mut german, _keep_german) = de_lab("2030-01-02T09:00:00Z")?;
    let incoming = Incoming::new()?;
    for (version, rate, shown) in [(7, "0.02125", "2.125"), (8, "0.02", "2")] {
        let rules = tx::RULES.replace(abbott, &abbott.replace("0.015", rate));
        let path = incoming.write(&format!("tx-{version}.aurpack"), &tx_pack_with(version, &rules).build())?;
        let outcome = german.outcome(CommandName::InstallPack, &InstallPackArgs { path: path.display().to_string() });
        steps.push((format!("a Texas pack whose rate of Abbott is {shown} %, installed"), json!(outcome)));
    }
    let state = |lab: &Lab| -> Result<(i64, i64), String> {
        Ok((lab.count(pin_sets)?, lab.count("SELECT COUNT(*) FROM l1_audit_event")?))
    };
    let had = state(&german)?;
    let pin = PinPackSetArgs {
        packs: vec![
            PackRef { cartridge_id: "de".to_owned(), pack_version: 1 },
            PackRef { cartridge_id: tx::ID.to_owned(), pack_version: 8 },
        ],
    };
    steps.push(("us-sales-tx pinned beside de in a German vault".to_owned(), json!(german.outcome(CommandName::PinPackSet, &pin))));
    let has = state(&german)?;
    steps.push(("pin sets and audit rows the refusal wrote".to_owned(), json!([has.0 - had.0, has.1 - had.1])));
    for (name, refusals) in ["us", "us-sales-tx"].into_iter().zip(tampered()?) {
        let map: serde_json::Map<String, Value> =
            refusals.into_iter().map(|(letter, code)| (letter.to_string(), json!(code))).collect();
        steps.push((format!("variants a to m of the {name} pack, installed"), Value::Object(map)));
    }
    Ok(steps)
}

/// INV-C01 and INV-C08 for `us` and `us-sales-tx`: a date resolves to the version in force
/// on it, never to a later one, and a date before the first version, or from the day a
/// version is withdrawn, resolves to nothing.
pub(crate) fn c01_c08_us() -> Result<(), String> {
    let (mut lab, _keep) = us_lab("2030-01-02T09:00:00Z")?;
    for (rule, date, version) in [
        ("us.ir.nec".to_owned(), "2025-12-31", 1),
        ("us.ir.nec".to_owned(), "2026-01-01", 2),
        (tx::RATE_STATE.to_owned(), "2026-10-01", 1),
        (tx::RATE_SINGLE_LOCAL.to_owned(), "2026-12-31", 1),
        (local("2061239"), "2026-12-31", 1),
        (local("2061239"), "2027-01-01", 2),
        (local("5079809"), "2027-01-01", 1),
    ] {
        let found = in_force(&mut lab, &rule, date);
        ensure!(found["version"] == version, "{rule} on {date} resolves to {found}, not version {version}");
    }
    for (rule, date) in [
        ("us.ir.nec".to_owned(), "2024-12-31"),
        ("us.ir.k".to_owned(), "2023-12-31"),
        (tx::RATE_STATE.to_owned(), "2026-09-30"),
        (tx::RATE_SINGLE_LOCAL.to_owned(), "2027-01-01"),
        (local("5079809"), "2026-12-31"),
        (local("6079621"), "2027-01-01"),
    ] {
        let found = in_force(&mut lab, &rule, date);
        ensure!(found == "NoRuleInForce", "{rule} on {date} resolves to {found}");
    }
    Ok(())
}

/// INV-C02 for `us` and `us-sales-tx`: every tampered variant of each pack gets the code of
/// its row.
pub(crate) fn c02_us() -> Result<(), String> {
    for (name, refusals) in ["us", "us-sales-tx"].into_iter().zip(tampered()?) {
        for ((letter, code), (_, wanted)) in refusals.into_iter().zip(VARIANTS) {
            ensure!(code == wanted, "{name} variant {letter} is refused with {code}, not {wanted}");
        }
    }
    Ok(())
}

/// INV-C03 for `us` and `us-sales-tx`: a Preparer's upgrade of either pack is refused, the
/// Owner's replaces the pin set and keeps the other cartridge's pin, and the journal posted
/// before it does not move.
pub(crate) fn c03_us() -> Result<(), String> {
    let (mut lab, _keep) = us_lab("2030-01-05T09:00:00Z")?;
    ensure!(lab.create_year("2030-01-01", "2030-12-31", false)? == "ok", "the year 2030 is refused");
    lab.journal("2030-01-05", "2310", "2312", "10.00", false)?
        .map_err(|code| format!("a journal is refused: {code}"))?;
    let digest = lab.digest()?;
    let incoming = Incoming::new()?;
    for (file, pack) in [("us-2.aurpack", us_pack(2)), ("tx-2.aurpack", tx_pack(2))] {
        let path = incoming.write(file, &pack.build())?;
        let install = InstallPackArgs { path: path.display().to_string() };
        ensure!(lab.outcome(CommandName::InstallPack, &install) == "ok", "{file} is not installed");
    }
    lab.add_users()?;
    let mut pin_set = lab.count("SELECT MAX(pin_set_id) FROM l3_pin_set")?;
    // Each pack is upgraded on its own; the other one stays pinned at its version.
    for (upgrade, us, texas) in [(alone(ID, 2), 2, 1), (alone(tx::ID, 2), 2, 2)] {
        lab.switch("P")?;
        ensure!(lab.outcome(CommandName::PinPackSet, &upgrade) == "RedLine", "a Preparer upgraded the pin set");
        lab.switch("O")?;
        let receipt: PinReceiptView = lab.send(CommandName::PinPackSet, &upgrade)?;
        pin_set += 1;
        ensure!(receipt.pin_set_id == pin_set, "the upgrade is pin set {}, not {pin_set}", receipt.pin_set_id);
        ensure!(
            pins(&lab, ID, us)? == 1 && pins(&lab, tx::ID, texas)? == 1,
            "pin set {pin_set} does not hold us {us} and us-sales-tx {texas}"
        );
        ensure!(lab.digest()? == digest, "the upgrade changed what was posted");
    }
    Ok(())
}

/// INV-C07 for `us`: a US vault holds exactly the accounts of the pack's chart, whichever
/// way the setup questions are answered, before and after the Texas pack is pinned.
pub(crate) fn c07_us() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let us = us_pack(1).write(folder.path(), "us.aurpack").0;
    let texas = tx_pack(1).write(folder.path(), "us-sales-tx.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    for unified in [false, true] {
        let packs = [us.as_path(), texas.as_path()];
        let fresh = if unified {
            FreshLedger::new_with_cartridge_unified_answers(start, &packs, ID)?
        } else {
            FreshLedger::new_with_cartridge(start, &packs, ID)?
        };
        let mut lab = Lab::around(fresh)?;
        for pinned in ["us alone", "us and us-sales-tx"] {
            let accounts: Vec<aurion_l1_ledger::chart::Account> =
                lab.send(CommandName::ListAccounts, &ListAccountsArgs::default())?;
            let mut codes: Vec<String> = accounts.into_iter().map(|account| account.code).collect();
            codes.sort();
            // The four accounts of data/chart.json.
            ensure!(
                codes == ["2310", "2311", "2312", "7990"],
                "the US chart (unified answers {unified}, {pinned}) is {codes:?}"
            );
            ensure!(lab.outcome(CommandName::PinPackSet, &both(1, 1)) == "ok", "the Texas pack is not pinned");
        }
    }
    Ok(())
}

/// INV-L15 under the `us` policy, the default one (06 section 7.5): a year longer than
/// twelve months is refused with and without a long-year exception and writes nothing; a
/// year with an adjustment period is accepted.
pub(crate) fn l15_us() -> Result<(), String> {
    let (mut lab, _keep) = us_lab("2030-01-02T09:00:00Z")?;
    let rows = "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'POLICY_CHANGED'";
    let before = lab.count(rows)?;
    let long = year(&mut lab, "2030-01-01", "2031-01-31", None)?;
    ensure!(long == "YearTooLong", "under the us policy a 13-month year gives {long}");
    let excepted = year(&mut lab, "2030-01-01", "2031-01-31", Some(LongYearKind::FirstYear))?;
    ensure!(excepted == "LongYearExceptionNotAllowed", "the same year as a first-year exception gives {excepted}");
    ensure!(lab.count(rows)? == before, "a refused year wrote a POLICY_CHANGED row");
    ensure!(lab.create_year("2030-01-01", "2030-12-31", true)? == "ok", "a year with an adjustment period is refused");
    Ok(())
}
