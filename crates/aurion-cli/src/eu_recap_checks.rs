//! The checks of S26 on the recapitulative-statement draft: German and French vaults with the
//! `eu` pack at module version 2 pinned beside, driven only through `l4.commands.dispatch`.
//! Every expected value is worked by hand in the golden files of the scripts from EU-G12 to
//! G14, EU-U04, U13 and the decisions D6 and D10 of docs/research/EU.md, never from the
//! program's output.

use aurion_l1_ledger::period::{StatutoryPeriodState, StatutoryPeriodView};
use aurion_l1_ledger::posting::{DocumentId, DocumentType};
use aurion_l2_subledger::documents::{ContactInput, ContactState, ContactView, IdentifierState, OriginalLineRef, PartyKind, PriceMode};
use aurion_l2_subledger::ids::ContactId;
use aurion_l4_practice::commands::args::{ListContactsArgs, ListStatutoryPeriodsArgs, SaveContactArgs};
use aurion_l4_practice::commands::{CommandName, InstallPackArgs, ReturnArgs, ReturnDraftView};
use serde_json::{Value, json};

use crate::ae_checks::ae_lab;
use crate::ae_checks::posted;
use crate::de_doc_checks::{dated, post, refusal};
use crate::eu_checks::eu_pack;
use crate::eu_doc_checks::{periods, vault_with};
use crate::period_checks::Lab;
use crate::fr_return_checks::transition;
use crate::s11_checks::{bill, draft_of, module_two_lab, period_of, sale};
use crate::uk_checks::{UkLab, on};
use crate::{de_return_checks, fr_doc_checks};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;

const DE_SETTINGS: [(&str, &str, &str); 2] =
    [("de", "de.vat_id", "DE123456789"), ("de", "de.zm_services_monthly", "true")];

/// A further business customer of another state.
fn another(uk: &mut UkLab, name: &str, country: &str, identifier: &str) -> Result<ContactId, String> {
    let contact = ContactInput {
        contact_id: None,
        name: name.to_owned(),
        state: ContactState::Active,
        country: Some(country.to_owned()),
        tax_identifier: Some(identifier.to_owned()),
        tax_identifier_state: IdentifierState::SyntaxValid,
        party_kind: PartyKind::Business,
    };
    let _: Value = uk.lab.send(CommandName::SaveContact, &SaveContactArgs { contact })?;
    let contacts: Vec<ContactView> = uk.lab.send(CommandName::ListContacts, &ListContactsArgs {})?;
    contacts.iter().find(|entry| entry.name == name).map(|entry| entry.contact_id).ok_or_else(|| format!("{name} was not saved"))
}

/// The same contact as a business of `country` with `identifier`.
fn business(uk: &mut UkLab, id: ContactId, country: &str, identifier: &str) -> Result<(), String> {
    let contact = ContactInput {
        contact_id: Some(id),
        name: format!("a party in {country}"),
        state: ContactState::Active,
        country: Some(country.to_owned()),
        tax_identifier: Some(identifier.to_owned()),
        tax_identifier_state: IdentifierState::SyntaxValid,
        party_kind: PartyKind::Business,
    };
    let _: Value = uk.lab.send(CommandName::SaveContact, &SaveContactArgs { contact })?;
    Ok(())
}

/// An invoice to `customer` on `date`.
fn sold(uk: &mut UkLab, customer: ContactId, date: &str, amount: &str, code: &str) -> Result<DocumentId, String> {
    let usual = uk.customer;
    uk.customer = customer;
    let made = post(uk, DocumentType::SalesInvoice, on(date)?, &[("4000", amount, code)], code);
    uk.customer = usual;
    made
}

/// A credit note of `amount` to `customer` against the first line of `original`.
fn credited(uk: &mut UkLab, customer: ContactId, date: &str, amount: &str, code: &str, original: DocumentId) -> Result<(), String> {
    let usual = uk.customer;
    uk.customer = customer;
    let args = uk.draft(DocumentType::SalesCreditNote, PriceMode::Exclusive, on(date)?, &[("4000", amount, code)]);
    uk.customer = usual;
    let mut note = args?;
    note.draft.lines[0].original_line = Some(OriginalLineRef { document_id: original, line_index: 0 });
    posted(uk, &note, "the credit note")?;
    Ok(())
}

fn period(uk: &mut UkLab, obligation: &str, day: &str) -> Result<StatutoryPeriodView, String> {
    let args = ListStatutoryPeriodsArgs {
        obligation: Some(obligation.to_owned()),
        containing: Some(day.parse().map_err(|error| format!("a date: {error}"))?),
        state: None,
    };
    let views: Vec<StatutoryPeriodView> = uk.lab.send(CommandName::ListStatutoryPeriods, &args)?;
    views.into_iter().next().ok_or_else(|| format!("no {obligation} period holds {day}"))
}

fn args(period: &StatutoryPeriodView) -> ReturnArgs {
    ReturnArgs { statutory_period_id: period.statutory_period_id.to_string() }
}

fn statement(uk: &mut UkLab, day: &str) -> Result<ReturnDraftView, String> {
    let held = period(uk, "recap", day)?;
    uk.lab.send(CommandName::GetReturnDraft, &args(&held))
}

/// The lines of a draft as `box value`.
fn lines(shown: &ReturnDraftView) -> Value {
    json!(shown.boxes.iter().map(|entry| format!("{} {}", entry.box_id, entry.value)).collect::<Vec<_>>())
}

/// The amounts each line drills to.
fn drills(shown: &ReturnDraftView) -> Value {
    json!(shown
        .boxes
        .iter()
        .map(|entry| entry.drill.iter().map(|part| part.base.as_str()).collect::<Vec<_>>().join(" + "))
        .collect::<Vec<_>>())
}

/// The notes of a draft that start with `start`.
fn noted(shown: &ReturnDraftView, start: &str) -> Value {
    json!(shown.notes.iter().filter(|note| note.starts_with(start)).collect::<Vec<_>>())
}

fn marked_corrected(shown: &ReturnDraftView) -> Value {
    json!(shown.notes.iter().any(|note| note.starts_with("This period was finalised before.")))
}

fn checklist(uk: &mut UkLab, month: &str) -> Result<Value, String> {
    let shown: Value = uk.lab.send(CommandName::BuildChecklist, &json!({ "month": month }))?;
    Ok(json!(shown["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["id"].as_str().is_some_and(|id| id.starts_with("eu.")))
        .map(|item| format!("{} {}", item["id"].as_str().unwrap_or_default(), item["evidence"][0]["amount_minor"]))
        .collect::<Vec<_>>()))
}

fn move_to(uk: &mut UkLab, held: &StatutoryPeriodView, to: StatutoryPeriodState, reason: Option<&str>) -> Value {
    json!(uk.lab.outcome(CommandName::TransitionStatutoryPeriod, &transition(held, to, reason)))
}

/// EU-G12, EU-G13 and the German rounding, credit notes and period states.
fn german(steps: &mut Steps) -> Result<(), String> {
    let mut early = vault_with("de", 2, &DE_SETTINGS)?;
    let customer = early.customer;
    business(&mut early, customer, "FR", "FR12345678901")?;
    let dates = dated("2026-04-20", Some("2026-04-20"), Some("2026-03-10"), None)?;
    let made = post(&mut early, DocumentType::SalesInvoice, dates, &[("4000", "100.00", "de.s.ics")], "EU-G12")?;
    steps.push(("EU-G12 supplied 2026-03-10 and invoiced 2026-04-20".to_owned(), periods(&mut early, made)?));

    let mut de = vault_with("de", 2, &DE_SETTINGS)?;
    let (x, supplier) = (de.customer, de.supplier);
    business(&mut de, x, "FR", "FR12345678901")?;
    business(&mut de, supplier, "FR", "FR12345678901")?;
    let y = another(&mut de, "a party in AT", "AT", "ATU 12345678")?;
    let first = sold(&mut de, x, "2026-04-07", "10000.00", "de.s.ics")?;
    sold(&mut de, x, "2026-04-14", "2500.00", "de.s.ics")?;
    let austrian = sold(&mut de, y, "2026-04-15", "4000.00", "de.s.ics")?;
    sold(&mut de, x, "2026-04-16", "1000.00", "de.s.eusrv")?;
    post(&mut de, DocumentType::PurchaseBill, on("2026-04-17")?, &[("5000", "3000.00", "de.p.ica")], "the acquisition")?;
    sold(&mut de, x, "2026-04-18", "500.00", "de.s.19")?;
    let april = period(&mut de, "recap", "2026-04-15")?;
    let shown = statement(&mut de, "2026-04-15")?;
    steps.push(("EU-G13 the statement of April 2026".to_owned(), lines(&shown)));
    steps.push(("each of its lines drills to".to_owned(), drills(&shown)));
    steps.push(("its month-end before the draft is prepared".to_owned(), checklist(&mut de, "2026-04")?));
    steps.push(("it is prepared".to_owned(), json!(de.lab.outcome(CommandName::PrepareReturn, &args(&april)))));
    steps.push(("its period is then".to_owned(), json!(period(&mut de, "recap", "2026-04-15")?.state)));
    steps.push(("its month-end after".to_owned(), checklist(&mut de, "2026-04")?));

    // May: rounding of the customer's total, credit notes netted, a total of nothing.
    credited(&mut de, x, "2026-05-05", "200.00", "de.s.ics", first)?;
    sold(&mut de, x, "2026-05-06", "100.50", "de.s.ics")?;
    sold(&mut de, x, "2026-05-07", "0.25", "de.s.eusrv")?;
    sold(&mut de, x, "2026-05-08", "0.25", "de.s.eusrv")?;
    credited(&mut de, y, "2026-05-11", "4000.00", "de.s.ics", austrian)?;
    sold(&mut de, y, "2026-05-12", "4000.00", "de.s.ics")?;
    steps.push(("May: a credit note larger than the supplies, two small services, a total of nothing".to_owned(), lines(&statement(&mut de, "2026-05-15")?)));

    steps.push(("April is finalised".to_owned(), move_to(&mut de, &april, StatutoryPeriodState::Finalised, None)));
    steps.push((
        "a supply dated 2026-04-25 is then".to_owned(),
        refusal(&mut de, DocumentType::SalesInvoice, PriceMode::Exclusive, on("2026-04-25")?, &[("4000", "10.00", "de.s.ics")])?,
    ));
    steps.push((
        "a domestic sale of that day, judged by the return period, is".to_owned(),
        refusal(&mut de, DocumentType::SalesInvoice, PriceMode::Exclusive, on("2026-04-25")?, &[("4000", "10.00", "de.s.19")])?,
    ));
    steps.push(("April is marked as a correction while finalised".to_owned(), marked_corrected(&shown)));
    steps.push(("the Owner reopens April with a reason".to_owned(), move_to(&mut de, &april, StatutoryPeriodState::Open, Some("a supply was missed"))));
    let again = statement(&mut de, "2026-04-15")?;
    steps.push(("the reopened draft is marked as a correction".to_owned(), marked_corrected(&again)));

    // A vault whose overlay is at module version 1 has periods and no draft.
    let mut old = vault_with("de", 1, &DE_SETTINGS)?;
    let customer = old.customer;
    business(&mut old, customer, "FR", "FR12345678901")?;
    sold(&mut old, customer, "2026-04-07", "10.00", "de.s.ics")?;
    let held = period(&mut old, "recap", "2026-04-15")?;
    steps.push(("the draft with the eu module at version 1".to_owned(), json!(old.lab.outcome(CommandName::GetReturnDraft, &args(&held)))));
    Ok(())
}

/// The French statements: régime 21 and 25 for goods, one total per customer for services.
fn french(steps: &mut Steps) -> Result<(), String> {
    let mut fr = vault_with("fr", 2, &[("fr", "fr.vat_id", "FR12345678901")])?;
    let x = fr.customer;
    business(&mut fr, x, "DE", "DE123456789")?;
    let y = another(&mut fr, "a party in AT", "AT", "ATU12345678")?;
    let goods = sold(&mut fr, x, "2026-03-05", "10000.00", "fr.s.ics")?;
    sold(&mut fr, x, "2026-03-06", "0.50", "fr.s.ics")?;
    let services = sold(&mut fr, x, "2026-03-09", "500.50", "fr.s.eusrv")?;
    sold(&mut fr, y, "2026-03-10", "0.25", "fr.s.ics")?;
    let march = statement(&mut fr, "2026-03-15")?;
    steps.push(("the French statements of March 2026".to_owned(), lines(&march)));
    steps.push(("a total that rounds to zero is".to_owned(), noted(&march, "21/")));

    credited(&mut fr, x, "2026-04-03", "100.00", "fr.s.ics", goods)?;
    sold(&mut fr, x, "2026-04-07", "200.00", "fr.s.ics")?;
    credited(&mut fr, x, "2026-04-08", "100.00", "fr.s.eusrv", services)?;
    let april = statement(&mut fr, "2026-04-15")?;
    steps.push(("the French statements of April 2026".to_owned(), lines(&april)));
    steps.push(("a negative services balance is".to_owned(), noted(&april, "DES/")));
    let held = period(&mut fr, "recap", "2026-04-15")?;
    steps.push(("April is prepared".to_owned(), json!(fr.lab.outcome(CommandName::PrepareReturn, &args(&held)))));
    Ok(())
}

/// The steps of `s26-eu-recap`.
pub fn recap() -> Result<Steps, String> {
    let mut steps = Vec::new();
    german(&mut steps)?;
    french(&mut steps)?;
    Ok(steps)
}

/// Installs `eu` pack at module version 2 in another vault, then prepares a statement in a
/// German vault of its own: the other ledger's digest does not move (INV-C06).
/// `[install, the digest is unchanged]`.
fn beside_eu(lab: &mut Lab) -> Result<Value, String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let path = eu_pack(1).field("module_version", json!(2)).write(folder.path(), "eu.aurpack").0;
    let before = lab.digest()?;
    let installed = lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: path.display().to_string() });
    let mut german = vault_with("de", 2, &DE_SETTINGS)?;
    let customer = german.customer;
    business(&mut german, customer, "FR", "FR12345678901")?;
    sold(&mut german, customer, "2026-04-07", "10000.00", "de.s.ics")?;
    let held = period(&mut german, "recap", "2026-04-15")?;
    let prepared = german.lab.outcome(CommandName::PrepareReturn, &args(&held));
    ensure!(prepared == "ok", "the statement is not prepared: {prepared}");
    Ok(json!([installed, lab.digest()? == before]))
}

/// The steps of `s26-other-vaults-unmoved` (EU-G14).
pub fn other_vaults() -> Result<Steps, String> {
    const DAY: &str = "2030-01-02T09:00:00Z";
    let mut steps: Steps = Vec::new();
    let mut add = |vault: &str, result: Value| {
        steps.push((format!("{vault}: eu is installed; after a statement elsewhere the ledger and the draft are as before"), result));
    };

    let mut uk = module_two_lab()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    bill(&mut uk, "2030-02-20", "100.00")?;
    let held = period_of(&mut uk, "2030-02-15")?;
    let draft = draft_of(&mut uk, &held)?;
    let result = beside_eu(&mut uk.lab)?;
    ensure!(draft_of(&mut uk, &held)? == draft, "the UK draft moved");
    add("uk", result);

    let (lab, keep) = ae_lab(DAY)?;
    let mut ae = UkLab::from_fresh(lab.fresh, keep, DAY)?;
    ae.lab.journal("2030-01-02", "5000", "4000", "100.00", false)?.map_err(|code| format!("a journal: {code}"))?;
    add("ae", beside_eu(&mut ae.lab)?);

    let mut de = de_return_checks::vault("2026-06-10T09:00:00Z", &[])?;
    de_return_checks::domestic(&mut de)?;
    let draft = de_return_checks::draft(&mut de, "2026-03-15")?;
    let result = beside_eu(&mut de.lab)?;
    ensure!(de_return_checks::draft(&mut de, "2026-03-15")? == draft, "the German draft moved");
    add("de", result);

    let mut fr = fr_doc_checks::monthly("2026-05-15T09:00:00Z")?;
    fr_doc_checks::fixture_month(&mut fr, &mut Vec::new())?;
    add("fr", beside_eu(&mut fr.lab)?);
    Ok(steps)
}
