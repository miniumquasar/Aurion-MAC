//! The checks of S24 on the EU VAT overlay: a German vault with a signed `eu` pack pinned
//! beside the `de` pack, driven only through `l4.commands.dispatch`. Every expected value is
//! worked by hand from 06_CARTRIDGE_CONTRACT.md (EU-G01 to EU-G04) as docs/research/EU.md
//! corrects it (the rates the Commission's database gives back to 2020-01-01), never from
//! the program's output.

use aurion_cart_eu::{COVERS_FROM, ID, REQUIRES, RULES, WATCH_LIST};
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l2_subledger::documents::{ContactInput, ContactState, ContactView, IdentifierState};
use aurion_l2_subledger::ids::ContactId;
use aurion_l4_practice::commands::args::{ListContactsArgs, SaveContactArgs};
use aurion_l4_practice::commands::{
    CheckPartyIdentifierArgs, CommandName, InstallPackArgs, ListRuleVersionsArgs, PackRef,
    PartyIdentifierView, PinPackSetArgs, RuleVersionListView,
};
use serde_json::{Value, json};

use crate::ae_checks::{ae_lab, in_force, schema_json};
use crate::de_checks::{de_lab, set_of, tampered_in};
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

/// The prefixes of the 27 Member States, EL for Greece (Directive 2006/112/EC art. 215).
const STATES: [&str; 27] = [
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "EL", "ES", "FI", "FR", "HR", "HU", "IE", "IT", "LT", "LU",
    "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI", "SK",
];

/// The `eu` pack `version`, signed with the public test key.
pub(crate) fn eu_pack(version: u64) -> PackBuilder {
    eu_pack_with(version, RULES)
}

/// The `eu` pack `version` with `rules` in place of the shipped rules. An overlay ships no
/// chart, no role map, no policy and no obligation.
pub(crate) fn eu_pack_with(version: u64, rules: &str) -> PackBuilder {
    PackBuilder::new(ID, "overlay", version)
        .field("covers_from", json!(COVERS_FROM))
        .field("requires", json!(REQUIRES))
        .field("obligations", json!([]))
        .field("configuration_schema", schema_json(&aurion_cart_eu::configuration_schema()))
        .file("data/rules.json", "rules", rules.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
}

/// Installs `pack`: `ok` or the refusal code.
fn install(lab: &mut Lab, pack: &PackBuilder) -> Result<String, String> {
    let incoming = Incoming::new()?;
    let path = incoming.write("eu.aurpack", &pack.build())?;
    Ok(lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: path.display().to_string() }))
}

/// The pin set of pack 1 of the vault's national cartridge with `eu` pack `version`.
fn beside(national: &str, version: u64) -> PinPackSetArgs {
    PinPackSetArgs {
        packs: vec![
            PackRef { cartridge_id: national.to_owned(), pack_version: 1 },
            PackRef { cartridge_id: ID.to_owned(), pack_version: version },
        ],
    }
}

/// Installs `pack` and pins it beside pack 1 of the vault's national cartridge: the outcome
/// of the install and of the pin.
pub(crate) fn install_and_pin(lab: &mut Lab, national: &str, pack: &PackBuilder, version: u64) -> Result<(String, String), String> {
    let installed = install(lab, pack)?;
    Ok((installed, lab.outcome(CommandName::PinPackSet, &beside(national, version))))
}

/// A German vault with `eu` pack 1 pinned beside `de` pack 1, the clock at `now`.
pub(crate) fn eu_lab(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let (mut lab, keep) = de_lab(now)?;
    let outcome = install_and_pin(&mut lab, "de", &eu_pack(1), 1)?;
    ensure!(outcome == ("ok".to_owned(), "ok".to_owned()), "the eu pack in a German vault: {outcome:?}");
    Ok((lab, keep))
}

fn tampered() -> Result<Vec<(char, String)>, String> {
    let (lab, _keep) = eu_lab("2030-01-02T09:00:00Z")?;
    tampered_in(lab, &eu_pack(1))
}

fn standard(state: &str) -> String {
    format!("eu.vat.rate.standard.{state}")
}

/// The steps of `s24-eu-dated-rules`, as `(step, result)`: EU-G01, EU-G02 with the day
/// before each change answered by the earlier rate, the first day of every other rule, the
/// overlay's settings and the tampered variants.
pub fn dated_rules() -> Result<Steps, String> {
    let (mut lab, _keep) = eu_lab("2030-02-10T09:00:00Z")?;
    let mut steps = Vec::new();
    let list: RuleVersionListView = lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs { rule_id: standard("DE") },
    )?;
    let listed: Vec<Value> = list
        .versions
        .iter()
        .map(|version| json!({"version": version.version, "valid_from": version.valid_from, "source": version.source}))
        .collect();
    steps.push(("versions of eu.vat.rate.standard.DE".to_owned(), Value::Array(listed)));
    for state in STATES {
        steps.push((format!("EU-G01 {state} on 2026-07-13"), in_force(&mut lab, &standard(state), "2026-07-13")));
    }
    for (case, state, dates) in [
        ("EU-G02", "FI", &["2024-08-31", "2024-09-01"][..]),
        ("EU-G02", "SK", &["2024-12-31", "2025-01-01"]),
        ("EU-G02", "EE", &["2025-06-30", "2025-07-01"]),
        ("EU-G02", "RO", &["2025-07-31", "2025-08-01"]),
        ("EU-U12", "DE", &["2020-06-30", "2020-07-01", "2020-12-31", "2021-01-01"]),
        ("EU-U12", "EE", &["2023-12-31", "2024-01-01"]),
        ("EU-U12", "IE", &["2020-08-31", "2020-09-01", "2021-02-28", "2021-03-01"]),
        ("EU-U12", "LU", &["2022-12-31", "2023-01-01", "2023-12-31", "2024-01-01"]),
        ("EU-U10", "AT", &["2019-12-31", "2020-01-01"]),
        ("EU-U10", "FI", &["2019-12-31"]),
    ] {
        for date in dates {
            steps.push((format!("{case} {state} on {date}"), in_force(&mut lab, &standard(state), date)));
        }
    }
    for (case, rule, dates) in [
        ("EU-U10", "eu.fact.ics", &["2019-12-31", "2020-01-01"][..]),
        ("EU-U10", "eu.fact.ica", &["2019-12-31", "2020-01-01"]),
        ("EU-U10", "eu.fact.srv", &["2019-12-31", "2020-01-01"]),
        ("EU-U11", "eu.fact.ds", &["2021-06-30", "2021-07-01", "2026-12-31", "2027-01-01", "2028-06-30", "2028-07-01"]),
        ("EU-U11", "eu.ds.threshold", &["2021-06-30", "2021-07-01", "2027-01-01"]),
        ("EU-U03", "eu.vat.prefix_list", &["2019-12-31", "2020-01-01"]),
        ("S26", "eu.recap.map", &["2026-07-13"]),
    ] {
        for date in dates {
            steps.push((format!("{case} {rule} on {date}"), in_force(&mut lab, rule, date)));
        }
    }
    // The overlay's settings, as the Owner.
    for (key, value) in [
        ("eu.oss_union_from", "2021-06-30"),
        ("eu.oss_union_from", "2021-07-01"),
        ("eu.ds_taxation", "both"),
        ("eu.ds_taxation", "destination"),
        ("eu.ds_taxation_from", "2026-02-30"),
        ("eu.ds_taxation_from", "2026-01-01"),
        ("eu.ds_taxation", "destination"),
        ("eu.ds_taxation_from", ""),
        ("eu.unknown", "x"),
    ] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set_of(&mut lab, ID, key, value))));
    }
    lab.add_users()?;
    lab.switch("V")?;
    steps.push(("a Viewer sets eu.ds_taxation = origin".to_owned(), json!(set_of(&mut lab, ID, "eu.ds_taxation", "origin"))));
    let refusals: serde_json::Map<String, Value> = tampered()?
        .into_iter()
        .map(|(letter, code)| (letter.to_string(), json!(code)))
        .collect();
    steps.push(("variants a to m of the eu pack, installed".to_owned(), Value::Object(refusals)));
    Ok(steps)
}

/// The pin sets and the audit rows of a vault, to show a refusal wrote nothing.
fn pin_state(lab: &Lab) -> Result<(i64, i64), String> {
    Ok((lab.count("SELECT COUNT(*) FROM l3_pin_set")?, lab.count("SELECT COUNT(*) FROM l1_audit_event")?))
}

/// The steps of a vault whose national cartridge the overlay does not load with: the pack
/// installs, the pin is refused, and the refusal leaves the pin set and the audit trail alone.
fn foreign_vault(steps: &mut Steps, lab: &mut Lab, national: &str) -> Result<(), String> {
    steps.push((format!("the eu pack installed in a {national} vault"), json!(install(lab, &eu_pack(1))?)));
    let before = pin_state(lab)?;
    let pinned = lab.outcome(CommandName::PinPackSet, &beside(national, 1));
    steps.push((format!("eu pinned beside {national} in a {national} vault"), json!(pinned)));
    let after = pin_state(lab)?;
    steps.push((format!("pin sets of the {national} vault after the refusal"), json!(after.0)));
    steps.push((format!("pin sets and audit rows the refusal wrote in the {national} vault"), json!([after.0 - before.0, after.1 - before.1])));
    Ok(())
}

/// The steps of `s24-eu-pack-refusals`, as `(step, result)`: EU-G03.
pub fn pack_refusals() -> Result<Steps, String> {
    let mut steps: Steps = Vec::new();
    let (mut lab, _keep) = de_lab("2030-01-02T09:00:00Z")?;
    let at = "{\"rule_id\": \"eu.vat.rate.standard.AT\", \"versions\": [\n    {\"version\": 1, \"valid_from\": \"2020-01-01\", \"payload\": {\"rate\": \"0.20\"}";
    ensure!(RULES.matches(at).count() == 1, "the shipped rules hold no AT rate to change");
    for (version, rate, shown) in [(7, "0.149", "14.9"), (8, "0.15", "15")] {
        let rules = RULES.replace(at, &at.replace("0.20", rate));
        let outcome = install(&mut lab, &eu_pack_with(version, &rules))?;
        steps.push((format!("an eu pack whose standard rate of AT is {shown} %, installed"), json!(outcome)));
    }
    let mut alone = eu_pack(9);
    if let Some(manifest) = alone.manifest.as_object_mut() {
        manifest.remove("requires");
    }
    steps.push(("an eu pack that names no national cartridge, installed".to_owned(), json!(install(&mut lab, &alone)?)));
    let refusals: serde_json::Map<String, Value> = tampered()?
        .into_iter()
        .map(|(letter, code)| (letter.to_string(), json!(code)))
        .collect();
    steps.push(("variants a to m of the eu pack, installed".to_owned(), Value::Object(refusals)));

    // D-83: the overlay loads only beside `de` or `fr`.
    let mut uk = crate::uk_checks::UkLab::new()?;
    foreign_vault(&mut steps, &mut uk.lab, "uk")?;
    let (mut ae, _keep_ae) = ae_lab("2030-01-02T09:00:00Z")?;
    foreign_vault(&mut steps, &mut ae, "ae")?;

    // In a German vault: not by a Preparer; by the Owner, named on its own (the `de` pin stays
    // in the new set, S27) and named beside `de`.
    steps.push(("the eu pack installed in a de vault".to_owned(), json!(install(&mut lab, &eu_pack(1))?)));
    let before = pin_state(&lab)?;
    let alone = PinPackSetArgs { packs: vec![PackRef { cartridge_id: ID.to_owned(), pack_version: 1 }] };
    let both = beside("de", 1);
    lab.add_users()?;
    lab.switch("P")?;
    steps.push(("a Preparer pins eu on its own".to_owned(), json!(lab.outcome(CommandName::PinPackSet, &alone))));
    steps.push(("a Preparer pins eu beside de".to_owned(), json!(lab.outcome(CommandName::PinPackSet, &both))));
    lab.switch("O")?;
    let refused = pin_state(&lab)?;
    steps.push(("pin sets the two refusals wrote in the de vault".to_owned(), json!(refused.0 - before.0)));
    steps.push(("the Owner pins eu on its own in a de vault".to_owned(), json!(lab.outcome(CommandName::PinPackSet, &alone))));
    let held = "SELECT COUNT(*) FROM l3_pin_set_pack WHERE pin_set_id = (SELECT MAX(pin_set_id) FROM l3_pin_set)";
    steps.push(("packs of the pin set that wrote".to_owned(), json!(lab.count(held)?)));
    steps.push(("the Owner pins eu beside de".to_owned(), json!(lab.outcome(CommandName::PinPackSet, &both))));
    steps.push(("pin sets of the de vault".to_owned(), json!(pin_state(&lab)?.0)));
    let (mut fr, _keep_fr) = crate::fr_checks::fr_lab("2030-01-02T09:00:00Z")?;
    let (installed, pinned) = install_and_pin(&mut fr, "fr", &eu_pack(1), 1)?;
    steps.push(("the eu pack installed and pinned beside fr in a fr vault".to_owned(), json!([installed, pinned])));
    Ok(steps)
}

/// Saves a contact with a tax identifier and its state, and returns its id.
fn contact(lab: &mut Lab, name: &str, identifier: Option<&str>, state: IdentifierState) -> Result<ContactId, String> {
    let _: MasterDataReceipt = lab.send(
        CommandName::SaveContact,
        &SaveContactArgs {
            contact: ContactInput {
                contact_id: None,
                name: name.to_owned(),
                state: ContactState::Active,
                country: None,
                tax_identifier: identifier.map(str::to_owned),
                tax_identifier_state: state,
                party_kind: Default::default(),
            },
        },
    )?;
    let contacts: Vec<ContactView> = lab.send(CommandName::ListContacts, &ListContactsArgs {})?;
    contacts
        .iter()
        .find(|contact| contact.name == name)
        .map(|contact| contact.contact_id)
        .ok_or_else(|| format!("{name} was not saved"))
}

/// One run of `check_party_identifier` as a golden step: the answer, or the refusal code.
fn checked(lab: &mut Lab, contact_id: &str) -> Value {
    let args = CheckPartyIdentifierArgs { contact_id: contact_id.to_owned() };
    match lab.send::<_, PartyIdentifierView>(CommandName::CheckPartyIdentifier, &args) {
        Ok(view) => json!({
            "check": view.check,
            "reason": view.reason,
            "state": view.tax_identifier_state,
            "saved": view.saved,
        }),
        Err(_) => json!(lab.outcome(CommandName::CheckPartyIdentifier, &args)),
    }
}

/// The steps of `s24-eu-vat-prefix`, as `(step, result)`: EU-G04 through the command, in a
/// German vault. The prefix list is the pinned pack's: a second pack without FR changes the
/// answer for a French identifier.
pub fn vat_prefix() -> Result<Steps, String> {
    let mut steps: Steps = Vec::new();
    let (mut lab, _keep) = de_lab("2030-02-10T09:00:00Z")?;
    let unchecked = IdentifierState::Unchecked;
    let french = contact(&mut lab, "Fournier SARL", Some("FR12345678901"), unchecked.clone())?;
    steps.push(("no eu pack pinned: a French identifier".to_owned(), checked(&mut lab, &french.to_string())));
    let outcome = install_and_pin(&mut lab, "de", &eu_pack(1), 1)?;
    steps.push(("the eu pack installed and pinned beside de".to_owned(), json!([outcome.0, outcome.1])));

    let rows = "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'MASTER_DATA_CHANGED'";
    let before = lab.count(rows)?;
    let mut ids = vec![("FR12345678901", french)];
    for (name, identifier) in [
        ("Elliniki AE", "EL123456789"),
        ("Deutsche GmbH", "DE123456789"),
        ("Belfast Ltd", "XI123456789"),
        ("Dallas Inc", "US123456789"),
        ("Keno AE", "EL"),
        ("Athina AE", "GR123456789"),
        ("Wien GmbH", " AT U12345678 "),
    ] {
        ids.push((identifier, contact(&mut lab, name, Some(identifier), unchecked.clone())?));
    }
    let saved = lab.count(rows)?;
    for (identifier, id) in &ids {
        steps.push((format!("EU-G04 the identifier \"{identifier}\""), checked(&mut lab, &id.to_string())));
    }
    steps.push(("MASTER_DATA_CHANGED rows the eight checks wrote".to_owned(), json!(lab.count(rows)? - saved)));
    steps.push(("MASTER_DATA_CHANGED rows the seven new contacts wrote".to_owned(), json!(saved - before)));
    steps.push(("the French identifier, checked again".to_owned(), checked(&mut lab, &french.to_string())));

    let none = contact(&mut lab, "Sans Numero", None, unchecked)?;
    steps.push(("a contact with no tax identifier".to_owned(), checked(&mut lab, &none.to_string())));
    let validated = IdentifierState::Validated { on: "2030-01-15".to_owned() };
    let belfast = contact(&mut lab, "Antrim Ltd", Some("XI987654321"), validated.clone())?;
    steps.push(("an XI identifier a person recorded as validated".to_owned(), checked(&mut lab, &belfast.to_string())));
    let lyon = contact(&mut lab, "Lyon SAS", Some("FR98765432109"), validated)?;
    steps.push(("a French identifier a person recorded as validated".to_owned(), checked(&mut lab, &lyon.to_string())));
    let claimed = contact(&mut lab, "Boston LLC", Some("US555"), IdentifierState::SyntaxValid)?;
    steps.push(("a US identifier a person recorded as syntax-valid".to_owned(), checked(&mut lab, &claimed.to_string())));
    steps.push(("a contact that does not exist".to_owned(), checked(&mut lab, "999")));
    steps.push(("a contact id that is no id".to_owned(), checked(&mut lab, "FR")));

    // The list is pack data: the same code, a pack whose list lacks FR, another answer.
    let list = "\"FR\", ";
    ensure!(RULES.matches(list).count() == 1, "the shipped prefix list holds FR {} times", RULES.matches(list).count());
    let outcome = install_and_pin(&mut lab, "de", &eu_pack_with(2, &RULES.replace(list, "")), 2)?;
    steps.push(("eu pack 2, whose prefix list lacks FR, installed and pinned".to_owned(), json!([outcome.0, outcome.1])));
    steps.push(("under pack 2, the French identifier".to_owned(), checked(&mut lab, &french.to_string())));
    steps.push(("under pack 2, the Greek identifier".to_owned(), checked(&mut lab, &ids[1].1.to_string())));

    lab.add_users()?;
    lab.switch("P")?;
    steps.push(("a Preparer checks the German identifier".to_owned(), checked(&mut lab, &ids[2].1.to_string())));
    lab.switch("V")?;
    steps.push(("a Viewer checks the German identifier".to_owned(), checked(&mut lab, &ids[2].1.to_string())));
    Ok(steps)
}

/// INV-C01 and INV-C08 for `eu`: a date resolves to the version in force on it, never to a
/// later one; a date before the first version, and a date under a refusal version, resolve
/// to nothing.
pub(crate) fn c01_c08_eu() -> Result<(), String> {
    let (mut lab, _keep) = eu_lab("2030-01-02T09:00:00Z")?;
    for (rule, date, version) in [
        ("eu.vat.rate.standard.DE", "2020-06-30", 1),
        ("eu.vat.rate.standard.DE", "2020-07-01", 2),
        ("eu.vat.rate.standard.DE", "2021-01-01", 3),
        ("eu.vat.rate.standard.RO", "2025-07-31", 1),
        ("eu.vat.rate.standard.RO", "2025-08-01", 2),
        ("eu.fact.ds", "2026-12-31", 1),
        ("eu.fact.ds", "2027-01-01", 2),
        // The national rules of the same pin set still resolve beside the overlay's.
        ("de.vat.rate.standard", "2021-01-01", 3),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found["version"] == version, "{rule} on {date} resolves to {found}, not version {version}");
    }
    for (rule, date) in [
        ("eu.vat.rate.standard.DE", "2019-12-31"),
        ("eu.fact.ds", "2021-06-30"),
        ("eu.fact.ds", "2028-07-01"),
        ("eu.ds.threshold", "2021-06-30"),
        ("eu.recap.map", "2026-07-13"),
    ] {
        let found = in_force(&mut lab, rule, date);
        ensure!(found == "NoRuleInForce", "{rule} on {date} resolves to {found}");
    }
    Ok(())
}

/// INV-C02 for `eu`: every tampered variant of the `eu` pack gets the code of its row.
pub(crate) fn c02_eu() -> Result<(), String> {
    for ((letter, code), (_, wanted)) in tampered()?.into_iter().zip(VARIANTS) {
        ensure!(code == wanted, "eu variant {letter} is refused with {code}, not {wanted}");
    }
    Ok(())
}

/// INV-C03 for `eu`: a Preparer's upgrade of the overlay to pack 2 is refused, the Owner's
/// replaces the pin set, and the journal posted before it does not move.
pub(crate) fn c03_eu() -> Result<(), String> {
    let (mut lab, _keep) = eu_lab("2030-01-05T09:00:00Z")?;
    lab.journal("2030-01-05", "1210", "2210", "10.00", false)?
        .map_err(|code| format!("a journal is refused: {code}"))?;
    let digest = lab.digest()?;
    ensure!(install(&mut lab, &eu_pack(2))? == "ok", "eu pack 2 is not installed");
    let pin = beside("de", 2);
    lab.add_users()?;
    lab.switch("P")?;
    ensure!(lab.outcome(CommandName::PinPackSet, &pin) == "RedLine", "a Preparer upgraded the pin set");
    lab.switch("O")?;
    ensure!(lab.outcome(CommandName::PinPackSet, &pin) == "ok", "the Owner's upgrade is refused");
    ensure!(pin_state(&lab)?.0 == 3, "the upgrade is pin set {}", pin_state(&lab)?.0);
    ensure!(lab.digest()? == digest, "the upgrade changed what was posted");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_eu_cases_of_the_pack_invariants_hold() {
        assert_eq!(c01_c08_eu(), Ok(()));
        assert_eq!(c02_eu(), Ok(()));
        assert_eq!(c03_eu(), Ok(()));
    }
}
