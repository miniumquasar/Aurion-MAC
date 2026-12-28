//! The checks of S25 on the EU VAT overlay facts: German and French vaults at module version 3
//! with the `eu` pack pinned beside, driven only through `l4.commands.dispatch`. Every expected
//! value is worked by hand in the golden files of the scripts from EU-G05 to G11, DE-G11, G13,
//! G15, G17, FR-G13, G14, the forms and docs/research, never from the program's output.

use aurion_l1_ledger::period::StatutoryPeriodView;
use aurion_l1_ledger::posting::{DocumentId, DocumentType};
use aurion_l2_subledger::documents::{ContactInput, ContactState, IdentifierState, PartyKind, PriceMode};
use aurion_l2_subledger::ids::ContactId;
use aurion_l4_practice::commands::args::{ListStatutoryPeriodsArgs, SaveContactArgs};
use aurion_l4_practice::commands::CommandName;
use serde_json::{Value, json};

use crate::ae_checks::{components, trial_balance_of};
use crate::compose::FreshLedger;
use crate::de_checks::{calendar, de_pack_with, set_of};
use crate::de_doc_checks::{credit_note, dated, post, reference_dates, refusal, reproduced, sweep_code, totals};
use crate::eu_checks::{eu_pack, install_and_pin};
use crate::fr_checks::fr_pack_with;
use crate::s11_checks::draft_of;
use crate::uk_checks::{UkLab, on};

type Steps = Vec<(String, Value)>;
/// A vault with the documents to recompute, each under its name.
type Entered = (UkLab, Vec<(&'static str, DocumentId)>);
type Line<'a> = (&'a str, &'a str, &'a str);

/// After every document the cases enter, the latest of September 2026.
const NOW: &str = "2026-10-01T09:00:00Z";

/// A vault of `national` (`de` or `fr`) at module version 3 with `eu` pack 1 pinned beside it
/// and the given settings, as `(cartridge, key, value)`.
fn vault(national: &str, settings: &[(&str, &str, &str)]) -> Result<UkLab, String> {
    vault_with(national, 1, settings)
}

/// The same with the `eu` pack at module version `eu_module` (S26).
pub(crate) fn vault_with(national: &str, eu_module: u64, settings: &[(&str, &str, &str)]) -> Result<UkLab, String> {
    let builder = match national {
        "de" => de_pack_with(1, aurion_cart_de::RULES).field("obligations", json!(["de.ustva", "recap"])),
        _ => fr_pack_with(1, aurion_cart_fr::RULES).field("obligations", json!(["fr.ca3", "recap"])),
    };
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = builder.field("module_version", json!(3)).write(folder.path(), "national.aurpack").0;
    let start = NOW.parse().map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], national)?;
    let mut uk = UkLab::from_fresh(fresh, Box::new(folder), NOW)?;
    uk.lab.engage()?;
    let overlay = eu_pack(1).field("module_version", json!(eu_module));
    let outcome = install_and_pin(&mut uk.lab, national, &overlay, 1)?;
    if outcome != ("ok".to_owned(), "ok".to_owned()) {
        return Err(format!("the eu pack beside {national}: {outcome:?}"));
    }
    let periodicity = match national {
        "de" => ("de", "de.ustva_frequency", "monthly"),
        _ => ("fr", "fr.ca3_periodicity", "monthly"),
    };
    for (cartridge, key, value) in std::iter::once(&periodicity).chain(settings) {
        set(&mut uk, cartridge, key, value)?;
    }
    Ok(uk)
}

fn set(uk: &mut UkLab, cartridge: &str, key: &str, value: &str) -> Result<(), String> {
    let answer = set_of(&mut uk.lab, cartridge, key, value);
    if answer == "ok" { Ok(()) } else { Err(format!("{key} = {value} is refused: {answer}")) }
}

/// A new version of a contact: its country, identifier and kind.
fn party(uk: &mut UkLab, id: ContactId, country: &str, identifier: Option<&str>, state: IdentifierState, kind: PartyKind) -> Result<(), String> {
    let contact = ContactInput {
        contact_id: Some(id),
        name: format!("a party in {country}"),
        state: ContactState::Active,
        country: Some(country.to_owned()),
        tax_identifier: identifier.map(str::to_owned),
        tax_identifier_state: state,
        party_kind: kind,
    };
    let _: Value = uk.lab.send(CommandName::SaveContact, &SaveContactArgs { contact })?;
    Ok(())
}

fn business(uk: &mut UkLab, id: ContactId, country: &str, identifier: &str) -> Result<(), String> {
    party(uk, id, country, Some(identifier), IdentifierState::SyntaxValid, PartyKind::Business)
}

fn consumer(uk: &mut UkLab, country: &str) -> Result<(), String> {
    let id = uk.customer;
    party(uk, id, country, None, IdentifierState::Unchecked, PartyKind::Consumer)
}

/// The periods of a document as `obligation code`.
pub(crate) fn periods(uk: &mut UkLab, document: DocumentId) -> Result<Value, String> {
    let held: String = uk
        .lab
        .fresh
        .raw()?
        .query_row(
            "SELECT COALESCE(group_concat(DISTINCT period.obligation || ' ' || period.code), '') \
             FROM l1_tax_component AS component, json_each(component.obligation_periods) AS held \
             JOIN l1_statutory_period AS period \
               ON period.statutory_period_id = CAST(json_extract(held.value, '$.period_id') AS INTEGER) \
             WHERE component.document_id = ?1",
            [document.to_string()],
            |row| row.get(0),
        )
        .map_err(|error| format!("the periods of document {document}: {error}"))?;
    let mut held: Vec<&str> = held.split(',').filter(|text| !text.is_empty()).collect();
    held.sort_unstable();
    Ok(json!(held))
}

/// A posted document as one step: its components, reference dates and periods.
fn shown(uk: &mut UkLab, document: DocumentId) -> Result<Value, String> {
    Ok(json!({
        "components": components(uk, document)?,
        "reference": reference_dates(uk, document)?,
        "periods": periods(uk, document)?,
    }))
}

/// The named boxes of the return draft of the month that holds `day`, as `id value`.
fn boxes(uk: &mut UkLab, obligation: &str, day: &str, named: &[&str]) -> Result<Value, String> {
    // The return is the first obligation of the pinned national cartridge.
    let args = ListStatutoryPeriodsArgs {
        obligation: Some(obligation.to_owned()),
        containing: Some(day.parse().map_err(|error| format!("a date: {error}"))?),
        state: None,
    };
    let views: Vec<StatutoryPeriodView> = uk.lab.send(CommandName::ListStatutoryPeriods, &args)?;
    let period = views.into_iter().next().ok_or_else(|| format!("no return period holds {day}"))?;
    let made = draft_of(uk, &period)?;
    Ok(json!(named
        .iter()
        .map(|id| {
            let value = made.boxes.iter().find(|entry| entry.box_id == *id).map(|entry| entry.value.clone());
            format!("{id} {}", value.unwrap_or_else(|| "absent".to_owned()))
        })
        .collect::<Vec<_>>()))
}

/// The `recap` period `code` of the calendar of its year.
fn recap_of(uk: &mut UkLab, code: &str) -> Value {
    let all = calendar(&mut uk.lab, &format!("{code}-15"));
    let found = all.as_array().and_then(|list| {
        list.iter().find(|entry| entry["obligation"] == "recap" && entry["code"] == code).cloned()
    });
    found.unwrap_or(all)
}

/// The checklist items of March 2026 that the recapitulative statement adds.
fn recap_items(uk: &mut UkLab) -> Result<Value, String> {
    let checklist: Value = uk.lab.send(CommandName::BuildChecklist, &json!({"month": "2026-03"}))?;
    Ok(json!(checklist["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["id"].as_str().is_some_and(|id| id.starts_with("eu.")))
        .map(|item| format!(
            "{} {} {}",
            item["id"].as_str().unwrap_or_default(),
            item["status"].as_str().unwrap_or_default(),
            item["evidence"][0]["amount_minor"]
        ))
        .collect::<Vec<_>>()))
}

fn sale(uk: &mut UkLab, date: &str, line: Line, what: &str) -> Result<DocumentId, String> {
    post(uk, DocumentType::SalesInvoice, on(date)?, &[line], what)
}

fn bill(uk: &mut UkLab, date: &str, line: Line, what: &str) -> Result<DocumentId, String> {
    post(uk, DocumentType::PurchaseBill, on(date)?, &[line], what)
}

fn refused(uk: &mut UkLab, date: &str, line: Line) -> Result<Value, String> {
    refusal(uk, DocumentType::SalesInvoice, PriceMode::Exclusive, on(date)?, &[line])
}

const IDENTIFIED_DE: (&str, &str, &str) = ("de", "de.vat_id", "DE123456789");
const IDENTIFIED_FR: (&str, &str, &str) = ("fr", "fr.vat_id", "FR12345678901");

/// The German cases: a supply, a service and two acquisitions across the border, then distance
/// sales. Each posted document is returned under a name for the recomputation.
fn german(steps: &mut Steps) -> Result<Entered, String> {
    let mut de = vault("de", &[])?;
    let mut documents = Vec::new();
    let (customer, supplier) = (de.customer, de.supplier);
    let goods = ("4000", "10000.00", "de.s.ics");
    business(&mut de, customer, "FR", "FR12345678901")?;
    business(&mut de, supplier, "FR", "FR12345678901")?;
    steps.push(("EU-G05 with no identifier of the seller".to_owned(), refused(&mut de, "2026-03-05", goods)?));
    set(&mut de, IDENTIFIED_DE.0, IDENTIFIED_DE.1, IDENTIFIED_DE.2)?;
    party(&mut de, customer, "FR", Some("FR12345678901"), IdentifierState::Unchecked, PartyKind::Business)?;
    steps.push(("EU-G05 to a customer whose identifier is unchecked".to_owned(), refused(&mut de, "2026-03-05", goods)?));
    business(&mut de, customer, "FR", "FR12345678901")?;
    let one = sale(&mut de, "2026-03-05", goods, "the intra-Community supply")?;
    steps.push(("EU-G05 the intra-Community supply".to_owned(), shown(&mut de, one)?));
    documents.push(("intra-Community supply", one));
    let note = credit_note(&mut de, DocumentType::SalesCreditNote, "4000", "de.s.ics", one, "2026-04-10")?;
    steps.push(("a credit note of 100.00 against the supply, in April".to_owned(), shown(&mut de, note)?));
    documents.push(("credit note of the supply", note));
    // DE-G15, EU-G07: a service to a business in another state.
    let service = ("4000", "2000.00", "de.s.eusrv");
    let two = sale(&mut de, "2026-03-06", service, "the EU service")?;
    steps.push(("DE-G15 the service to a French business".to_owned(), shown(&mut de, two)?));
    documents.push(("EU service sold", two));
    consumer(&mut de, "FR")?;
    steps.push(("EU-G07 the same to a French consumer".to_owned(), refused(&mut de, "2026-03-06", service)?));
    // DE-G11: supplied 2026-03-10, invoiced 2026-04-20; and invoiced 2026-05-05.
    let acquired = [("5000", "10000.00", "de.p.ica")];
    for (name, issued) in [("DE-G11 invoiced 2026-04-20", "2026-04-20"), ("DE-G11 invoiced 2026-05-05", "2026-05-05")] {
        let dates = dated(issued, Some(issued), Some("2026-03-10"), Some(issued))?;
        let owed = totals(&mut de, DocumentType::PurchaseBill, PriceMode::Exclusive, dates, &acquired)?;
        let made = post(&mut de, DocumentType::PurchaseBill, dates, &acquired, name)?;
        let mut step = shown(&mut de, made)?;
        step["owed"] = owed["gross"].clone();
        steps.push((name.to_owned(), step));
        documents.push((if issued == "2026-04-20" { "acquisition" } else { "late acquisition" }, made));
    }
    let three = bill(&mut de, "2026-03-10", ("5000", "1000.00", "de.p.eusrv"), "the EU service bought")?;
    steps.push(("DE-G17 the service of a French supplier".to_owned(), shown(&mut de, three)?));
    documents.push(("EU service bought", three));
    // EU-G08 to G10: distance sales, in the origin state until the seller taxes at destination.
    consumer(&mut de, "FR")?;
    let distance = ("4000", "100.00", "de.s.ds");
    let home = sale(&mut de, "2026-09-01", distance, "the distance sale taxed at home")?;
    steps.push(("EU-G08 a distance sale taxed in the origin state".to_owned(), shown(&mut de, home)?));
    set(&mut de, "eu", "eu.oss_union_from", "2021-07-01")?;
    set(&mut de, "eu", "eu.ds_taxation_from", "2026-01-01")?;
    set(&mut de, "eu", "eu.ds_taxation", "destination")?;
    let abroad = sale(&mut de, "2026-09-02", distance, "the distance sale taxed at destination")?;
    steps.push(("EU-G08 a distance sale taxed at destination".to_owned(), shown(&mut de, abroad)?));
    documents.push(("distance sale", abroad));
    steps.push((
        "EU-G09 a price of 120.00 that includes the French tax".to_owned(),
        totals(&mut de, DocumentType::SalesInvoice, PriceMode::Inclusive, on("2026-09-03")?, &[("4000", "120.00", "de.s.ds")])?,
    ));
    consumer(&mut de, "DE")?;
    let near = sale(&mut de, "2026-09-04", distance, "the sale to a German consumer")?;
    steps.push(("EU-G10 the same code to a German consumer".to_owned(), shown(&mut de, near)?));
    documents.push(("sale at home", near));
    steps.push((
        "September 2026 trial balance".to_owned(),
        trial_balance_of(&mut de, "2026-09-01", "2026-09-30", &["1100", "2210", "2215", "4000"])?,
    ));
    Ok((de, documents))
}

/// The French cases.
fn french(steps: &mut Steps) -> Result<Entered, String> {
    let mut fr = vault("fr", &[IDENTIFIED_FR])?;
    let mut documents = Vec::new();
    let (customer, supplier) = (fr.customer, fr.supplier);
    business(&mut fr, customer, "DE", "DE123456789")?;
    business(&mut fr, supplier, "DE", "DE123456789")?;
    let one = sale(&mut fr, "2026-03-05", ("4000", "10000.00", "fr.s.ics"), "the intra-Community supply")?;
    steps.push(("FR-G14 the intra-Community supply".to_owned(), shown(&mut fr, one)?));
    documents.push(("French supply", one));
    let note = credit_note(&mut fr, DocumentType::SalesCreditNote, "4000", "fr.s.ics", one, "2026-04-10")?;
    steps.push(("a French credit note of 100.00 against the supply, in April".to_owned(), shown(&mut fr, note)?));
    documents.push(("French credit note", note));
    let two = sale(&mut fr, "2026-03-06", ("4000", "500.00", "fr.s.eusrv"), "the EU service")?;
    steps.push(("a service to a German business".to_owned(), shown(&mut fr, two)?));
    documents.push(("French service sold", two));
    let acquired = [("5000", "5000.00", "fr.p.ica.20")];
    for (name, dates) in [
        ("FR-G13 invoiced 2026-03-25", dated("2026-03-25", Some("2026-03-25"), Some("2026-03-20"), Some("2026-03-25"))?),
        ("FR-G13 with no invoice by the 15th", dated("2026-04-30", None, Some("2026-03-20"), Some("2026-04-30"))?),
    ] {
        let made = post(&mut fr, DocumentType::PurchaseBill, dates, &acquired, name)?;
        steps.push((name.to_owned(), shown(&mut fr, made)?));
        documents.push((if name.ends_with("15th") { "late French acquisition" } else { "French acquisition" }, made));
    }
    let three = bill(&mut fr, "2026-03-10", ("5000", "1000.00", "fr.p.srvx.20"), "the EU service bought")?;
    steps.push(("EU-G07 the service of a German supplier".to_owned(), shown(&mut fr, three)?));
    documents.push(("French service bought", three));
    Ok((fr, documents))
}

/// The steps of `s25-eu-facts`, as `(step, result)`.
pub fn facts() -> Result<Steps, String> {
    let mut steps = Vec::new();
    let (mut de, _) = german(&mut steps)?;
    steps.push((
        "German return of March 2026".to_owned(),
        boxes(&mut de, "de.ustva", "2026-03-15", &["41", "21", "89", "61", "46", "47", "67", "Z37", "83"])?,
    ));
    steps.push(("German return of April 2026".to_owned(), boxes(&mut de, "de.ustva", "2026-04-15", &["41", "89", "61", "Z37", "83"])?));
    steps.push(("German return of September 2026".to_owned(), boxes(&mut de, "de.ustva", "2026-09-15", &["81", "45", "83"])?));
    steps.push(("German statement of March 2026".to_owned(), recap_of(&mut de, "2026-03")));
    steps.push(("German statement of March 2027, whose due day falls on a Sunday".to_owned(), recap_of(&mut de, "2027-03")));
    steps.push(("German month-end of March 2026".to_owned(), recap_items(&mut de)?));

    // DE-G13 with its intra-Community lines.
    let mut month = vault("de", &[IDENTIFIED_DE])?;
    let (customer, supplier) = (month.customer, month.supplier);
    business(&mut month, customer, "FR", "FR12345678901")?;
    business(&mut month, supplier, "FR", "FR12345678901")?;
    crate::de_return_checks::domestic(&mut month)?;
    sale(&mut month, "2026-03-11", ("4000", "5000.00", "de.s.ics"), "the supply")?;
    bill(&mut month, "2026-03-12", ("5000", "10000.00", "de.p.ica"), "the acquisition")?;
    steps.push((
        "DE-G13 the return of March 2026".to_owned(),
        boxes(&mut month, "de.ustva", "2026-03-15", &["81", "86", "41", "60", "89", "73", "74", "66", "61", "67", "Z37", "83"])?,
    ));

    // Goods filed by the quarter, over the limit of 50,000.00 (decision D2).
    let mut quarterly = vault("de", &[IDENTIFIED_DE, ("de", "de.zm_goods_period", "quarterly")])?;
    let customer = quarterly.customer;
    business(&mut quarterly, customer, "FR", "FR12345678901")?;
    sale(&mut quarterly, "2026-03-05", ("4000", "60000.00", "de.s.ics"), "the large supply")?;
    steps.push(("month-end of a quarterly filer over the limit".to_owned(), recap_items(&mut quarterly)?));

    let (mut fr, _) = french(&mut steps)?;
    steps.push((
        "French return of March 2026".to_owned(),
        boxes(&mut fr, "fr.ca3", "2026-03-15", &["A3", "B2", "E2", "E3", "F2", "F8", "08/base", "08/tax", "17", "20"])?,
    ));
    steps.push((
        "French return of April 2026".to_owned(),
        boxes(&mut fr, "fr.ca3", "2026-04-15", &["B2", "F2", "F8", "08/base", "08/tax", "17", "20"])?,
    ));
    steps.push(("French statement of March 2026".to_owned(), recap_of(&mut fr, "2026-03")));
    Ok(steps)
}

/// The steps of `s25-eu-recompute`: EU-G11. Every document of the German and French cases is
/// recomputed from the rule versions it stored, after its contacts changed.
pub fn recompute() -> Result<Steps, String> {
    let mut steps = Vec::new();
    for (mut uk, documents) in [german(&mut Vec::new())?, french(&mut Vec::new())?] {
        consumer(&mut uk, "US")?;
        for (name, document) in documents {
            let again = reproduced(&mut uk, document)?;
            steps.push((format!("the {name} reproduces from its stored versions"), again["equals_stored"].clone()));
        }
    }
    Ok(steps)
}

/// INV-C04(eu): every document of the German and French cases reproduces (EU-G11).
pub(crate) fn c04_eu() -> Result<(), String> {
    for (step, equal) in recompute()? {
        if equal != json!(true) {
            return Err(format!("{step}: {equal}"));
        }
    }
    Ok(())
}

/// INV-S01(eu): the codes across a border give the same figures inclusive and exclusive: the
/// zero-rated supplies, the taxes the buyer owes and distance sales at the destination's rate.
pub fn inv_s01_eu(nets: i64) -> Result<(), String> {
    for (national, identified) in [("de", IDENTIFIED_DE), ("fr", IDENTIFIED_FR)] {
        let abroad = if national == "de" { "FR" } else { "DE" };
        let mut uk = vault(national, &[identified, ("eu", "eu.oss_union_from", "2021-07-01")])?;
        set(&mut uk, "eu", "eu.ds_taxation_from", "2026-01-01")?;
        set(&mut uk, "eu", "eu.ds_taxation", "destination")?;
        let (customer, supplier) = (uk.customer, uk.supplier);
        let identifier = if abroad == "FR" { "FR12345678901" } else { "DE123456789" };
        business(&mut uk, customer, abroad, identifier)?;
        business(&mut uk, supplier, abroad, identifier)?;
        let codes: &[(bool, &str)] = if national == "de" {
            &[(true, "de.s.ics"), (true, "de.s.eusrv"), (false, "de.p.ica"), (false, "de.p.eusrv")]
        } else {
            &[(true, "fr.s.ics"), (true, "fr.s.eusrv"), (false, "fr.p.ica.20"), (false, "fr.p.srvx.20")]
        };
        for (sales, code) in codes {
            sweep_code(&mut uk, *sales, code, "2026-03-02", nets)?;
        }
        consumer(&mut uk, abroad)?;
        let distance = if national == "de" { "de.s.ds" } else { "fr.s.ds.20" };
        sweep_code(&mut uk, true, distance, "2026-03-02", nets)?;
    }
    Ok(())
}
