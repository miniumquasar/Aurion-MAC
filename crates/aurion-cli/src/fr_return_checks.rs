//! The checks of S23 on the CA3 draft: a vault with the `fr` pack at module version 2, driven
//! only through `l4.commands.dispatch`. Every expected value is worked by hand in the golden
//! files of the scripts from FR-G09, FR-G12, FR-G17, FR-G18 and the form recorded in
//! docs/research/FR.md, never from the program's output.

use aurion_cart_fr::{ID, RULES};
use aurion_l1_ledger::audit::Reason;
use aurion_l1_ledger::period::{StatutoryPeriodState, StatutoryPeriodView};
use aurion_l1_ledger::posting::{DocumentId, DocumentType};
use aurion_l2_subledger::documents::PriceMode;
use aurion_l4_practice::commands::args::{ListStatutoryPeriodsArgs, TransitionStatutoryPeriodArgs};
use aurion_l4_practice::commands::{CommandName, InstallPackArgs, ReturnArgs, ReturnDraftView};
use serde_json::{Value, json};

use crate::ae_checks::{ae_lab, trial_balance_of};
use crate::compose::FreshLedger;
use crate::de_checks::set_of;
use crate::de_doc_checks::{credit_note, dated, periods, post, refusal};
use crate::de_return_checks;
use crate::fr_checks::fr_pack_with;
use crate::fr_doc_checks::fixture_month;
use crate::period_checks::Lab;
use crate::s11_checks::{allocate, bill, draft_of, module_two_lab, period_of, sale, settlement};
use crate::uk_checks::{UkLab, on};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;

/// The clock of the French cases, as in S22.
const NOW: &str = "2026-06-10T09:00:00Z";

fn pack_two() -> aurion_l0_platform::updates::testing::PackBuilder {
    fr_pack_with(1, RULES).field("module_version", json!(2))
}

fn set(fr: &mut UkLab, key: &str, value: &str) -> String {
    set_of(&mut fr.lab, ID, key, value)
}

/// A French vault at module version 2 with a monthly CA3.
fn vault() -> Result<UkLab, String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = pack_two().write(folder.path(), "fr.aurpack").0;
    let start = NOW.parse().map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut fr = UkLab::from_fresh(fresh, Box::new(folder), NOW)?;
    fr.lab.engage()?;
    let answer = set(&mut fr, "fr.ca3_periodicity", "monthly");
    ensure!(answer == "ok", "the periodicity is refused: {answer}");
    Ok(fr)
}

fn month(fr: &mut UkLab, day: &str) -> Result<StatutoryPeriodView, String> {
    let views: Vec<StatutoryPeriodView> = fr.lab.send(
        CommandName::ListStatutoryPeriods,
        &ListStatutoryPeriodsArgs {
            obligation: Some(aurion_cart_fr::CA3.to_owned()),
            containing: Some(day.parse().map_err(|error| format!("a date: {error}"))?),
            state: None,
        },
    )?;
    views.into_iter().next().ok_or_else(|| format!("no return period holds {day}"))
}

fn args(period: &StatutoryPeriodView) -> ReturnArgs {
    ReturnArgs { statutory_period_id: period.statutory_period_id.to_string() }
}

fn draft(fr: &mut UkLab, day: &str) -> Result<ReturnDraftView, String> {
    let period = month(fr, day)?;
    fr.lab.send(CommandName::GetReturnDraft, &args(&period))
}

fn rows(draft: &ReturnDraftView) -> Value {
    json!(draft.boxes.iter().map(|entry| format!("{} {}", entry.box_id, entry.value)).collect::<Vec<_>>())
}

/// The notes after the six that every draft carries.
fn own_notes(draft: &ReturnDraftView) -> Value {
    json!(draft.notes.iter().skip(6).collect::<Vec<_>>())
}

/// `id count bases sum|taxes sum` of the boxes named.
fn drills(draft: &ReturnDraftView, boxes: &[(&str, bool)]) -> Result<Value, String> {
    let mut out = Vec::new();
    for (id, tax) in boxes {
        let entry = draft.boxes.iter().find(|entry| entry.box_id == *id).ok_or_else(|| format!("no box {id}"))?;
        let mut sum = 0_i64;
        for part in &entry.drill {
            let text = if *tax { &part.tax } else { &part.base };
            sum += text.replace('.', "").parse::<i64>().map_err(|_| format!("{text} is not an amount"))?;
        }
        let kind = if *tax { "taxes" } else { "bases" };
        let sign = if sum < 0 { "-" } else { "" };
        let sum = sum.unsigned_abs();
        out.push(format!("{id} {} {kind} {sign}{}.{:02}", entry.drill.len(), sum / 100, sum % 100));
    }
    Ok(json!(out))
}

/// FR-G17, March 2026: the S22 fixture month, then every other drafted treatment, a release
/// each way and three credit notes.
fn march(fr: &mut UkLab) -> Result<(), String> {
    let documents = fixture_month(fr, &mut Vec::new())?;
    let of = |name: &str| -> Result<DocumentId, String> {
        documents.iter().find(|(known, _)| *known == name).map(|(_, id)| *id).ok_or_else(|| format!("no {name}"))
    };
    let (four_rate, abroad) = (of("four-rate invoice")?, of("bill of a supplier not established in France")?);
    let invoice = DocumentType::SalesInvoice;
    let purchase = DocumentType::PurchaseBill;
    post(fr, purchase, on("2026-03-18")?, &[("5000", "300.00", "fr.p.rc.neg.10")], "goods of a supplier abroad")?;
    let ordinary = post(fr, purchase, on("2026-03-19")?, &[("5000", "500.50", "fr.p.std.20")], "an ordinary bill")?;
    post(fr, purchase, on("2026-03-19")?, &[("5000", "101.00", "fr.p.rc.imp.10")], "an import at 10%")?;
    post(fr, invoice, on("2026-03-27")?, &[("4000", "10000.00", "fr.s.goods.20")], "a large sale")?;
    post(fr, invoice, on("2026-03-27")?, &[("4000", "0.50", "fr.s.goods.20")], "a sale of 50 cents")?;
    // FR-G09: 40% of a service of 1,000.00 is received in March.
    let service = post(fr, invoice, on("2026-03-04")?, &[("4000", "1000.00", "fr.s.srv.20")], "a service invoice")?;
    let receipt = settlement(fr, DocumentType::CustomerReceipt, "2026-03-10", "480.00")?;
    allocate(fr, receipt, service, "480.00", "2026-03-10", "fr-g17-1")?;
    // A service bought is paid in full in March.
    let bought = post(fr, purchase, on("2026-03-05")?, &[("5000", "250.00", "fr.p.srv.20")], "a service bill")?;
    let payment = settlement(fr, DocumentType::SupplierPayment, "2026-03-20", "300.00")?;
    allocate(fr, payment, bought, "300.00", "2026-03-20", "fr-g17-2")?;
    credit_note(fr, DocumentType::SalesCreditNote, "4000", "fr.s.goods.20", four_rate, "2026-03-25")?;
    credit_note(fr, DocumentType::PurchaseCreditNote, "5000", "fr.p.std.20", ordinary, "2026-03-26")?;
    credit_note(fr, DocumentType::PurchaseCreditNote, "5000", "fr.p.rc.ne.20", abroad, "2026-03-26")?;
    Ok(())
}

const ACCOUNTS: [&str; 12] = [
    "1000", "1100", "2000", "4000", "44562", "44566", "445669", "44571", "445719", "445891", "445892", "5000",
];

/// The steps of `s23-fr-ca3`.
pub fn ca3() -> Result<Steps, String> {
    let mut steps: Steps = Vec::new();
    let mut add = |step: &str, result: Value| steps.push((step.to_owned(), result));
    let mut fr = vault()?;
    march(&mut fr)?;
    let shown = draft(&mut fr, "2026-03-15")?;
    add("FR-G17 the draft of March 2026", rows(&shown));
    add(
        "the lines drill to",
        drills(&shown, &[("A1", false), ("08/tax", true), ("B4", false), ("15", true), ("20", true), ("24", true)])?,
    );
    add("layout in force and count of standing notes", json!([shown.layout_valid_from, shown.notes.len() >= 6]));
    add("components on no line", own_notes(&shown));
    add("lines not drafted", json!(shown.omitted.len()));
    let before = trial_balance_of(&mut fr, "2026-03-01", "2026-03-31", &ACCOUNTS)?;
    let period = month(&mut fr, "2026-03-15")?;
    add("March 2026 is prepared", json!(fr.lab.outcome(CommandName::PrepareReturn, &args(&period))));
    add("March 2026 is now", json!(format!("{:?}", month(&mut fr, "2026-03-15")?.state)));
    add("preparing posted nothing", json!(trial_balance_of(&mut fr, "2026-03-01", "2026-03-31", &ACCOUNTS)? == before));

    let totals = |shown: &ReturnDraftView| {
        json!(shown.boxes.iter().filter(|entry| matches!(entry.box_id.as_str(), "16" | "22" | "23" | "TD" | "25" | "28"))
            .map(|entry| format!("{} {}", entry.box_id, entry.value)).collect::<Vec<_>>())
    };
    add("a carried credit with cents", json!(set(&mut fr, "fr.ca3_credit_brought_forward", "2026-03 150.50")));
    add("the Owner enters the credit carried into March", json!(set(&mut fr, "fr.ca3_credit_brought_forward", "2026-03 150")));
    add("March 2026 with the credit", totals(&draft(&mut fr, "2026-03-15")?));
    add("April 2026 does not take it", totals(&draft(&mut fr, "2026-04-15")?));
    add("April 2026 is an empty return", rows_above_zero(&draft(&mut fr, "2026-04-15")?));
    Ok(steps)
}

fn rows_above_zero(shown: &ReturnDraftView) -> Value {
    json!(shown.boxes.iter().filter(|entry| entry.value != "0").count())
}

pub(crate) fn transition(period: &StatutoryPeriodView, to: StatutoryPeriodState, reason: Option<&str>) -> TransitionStatutoryPeriodArgs {
    TransitionStatutoryPeriodArgs {
        statutory_period_id: period.statutory_period_id,
        to,
        reason: reason.and_then(|text| Reason::new(text).ok()),
    }
}

/// The steps of `s23-fr-finalised` (FR-G18).
pub fn finalised() -> Result<Steps, String> {
    let mut fr = vault()?;
    let original = post(&mut fr, DocumentType::SalesInvoice, on("2026-03-02")?, &[("4000", "1000.00", "fr.s.goods.20")], "a sale")?;
    let march = month(&mut fr, "2026-03-15")?;
    let mut steps: Steps = Vec::new();
    let mut add = |step: &str, result: Value| steps.push((step.to_owned(), result));
    add("March 2026 is prepared", json!(fr.lab.outcome(CommandName::PrepareReturn, &args(&march))));
    let done = transition(&march, StatutoryPeriodState::Finalised, None);
    add("March 2026 is finalised", json!(fr.lab.outcome(CommandName::TransitionStatutoryPeriod, &done)));
    let before = fr.lab.digest()?;
    let purchase = DocumentType::PurchaseBill;
    let sold = [("4000", "100.00", "fr.s.goods.20")];
    let bought = [("5000", "100.00", "fr.p.std.20")];
    let owed = [("5000", "100.00", "fr.p.rc.ne.20")];
    add("FR-G18 a bill dated 2026-03-20", refusal(&mut fr, purchase, PriceMode::Exclusive, on("2026-03-20")?, &bought)?);
    add("a sale dated 2026-03-20", refusal(&mut fr, DocumentType::SalesInvoice, PriceMode::Exclusive, on("2026-03-20")?, &sold)?);
    let late = dated("2026-04-02", Some("2026-03-25"), Some("2026-03-25"), Some("2026-04-02"))?;
    add("tax the buyer owes on a March invoice entered in April", refusal(&mut fr, purchase, PriceMode::Exclusive, late, &owed)?);
    add("the refusals changed nothing", json!(fr.lab.digest()? == before));
    add("ordinary input tax of a March supply held in April", refusal(&mut fr, purchase, PriceMode::Exclusive, late, &bought)?);
    let note = credit_note(&mut fr, DocumentType::SalesCreditNote, "4000", "fr.s.goods.20", original, "2026-04-02")?;
    add("a credit note of 2026-04-02 against the March sale belongs to", periods(&mut fr, note)?);
    let april = draft(&mut fr, "2026-04-15")?;
    let lines = april.boxes.iter().filter(|entry| matches!(entry.box_id.as_str(), "B5" | "21" | "25"));
    add("April 2026 shows the credit note on", json!(lines.map(|entry| format!("{} {}", entry.box_id, entry.value)).collect::<Vec<_>>()));
    let reopen = transition(&march, StatutoryPeriodState::Open, Some("corrected return: a sale was missed"));
    add("the Owner reopens March 2026 with a reason", json!(fr.lab.outcome(CommandName::TransitionStatutoryPeriod, &reopen)));
    add(
        "a sale dated 2026-03-20 after the reopening",
        refusal(&mut fr, DocumentType::SalesInvoice, PriceMode::Exclusive, on("2026-03-20")?, &sold)?,
    );
    Ok(steps)
}

/// Installs the `fr` pack in another country's vault, then runs a French month in a vault of
/// its own: the other ledger's digest does not move (INV-C06).
/// `[install, the digest is unchanged]`.
fn beside_fr(lab: &mut Lab) -> Result<Value, String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let path = pack_two().write(folder.path(), "fr.aurpack").0;
    let before = lab.digest()?;
    let installed = lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: path.display().to_string() });
    let mut french = vault()?;
    march(&mut french)?;
    let period = month(&mut french, "2026-03-15")?;
    let prepared = french.lab.outcome(CommandName::PrepareReturn, &args(&period));
    ensure!(prepared == "ok", "the French month is not prepared: {prepared}");
    Ok(json!([installed, lab.digest()? == before]))
}

/// The steps of `s23-other-vaults-unmoved`.
pub fn other_vaults() -> Result<Steps, String> {
    const DAY: &str = "2030-01-02T09:00:00Z";
    let mut steps: Steps = Vec::new();
    let mut add = |vault: &str, result: Value| {
        steps.push((format!("{vault}: fr is installed; after a French month the ledger and the draft are as before"), result));
    };

    let mut uk = module_two_lab()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    bill(&mut uk, "2030-02-20", "100.00")?;
    let period = period_of(&mut uk, "2030-02-15")?;
    let draft = draft_of(&mut uk, &period)?;
    let result = beside_fr(&mut uk.lab)?;
    ensure!(draft_of(&mut uk, &period)? == draft, "the UK draft moved");
    add("uk", result);

    let (lab, keep) = ae_lab(DAY)?;
    let mut ae = UkLab::from_fresh(lab.fresh, keep, DAY)?;
    ae.lab.journal("2030-01-02", "5000", "4000", "100.00", false)?.map_err(|code| format!("a journal: {code}"))?;
    add("ae", beside_fr(&mut ae.lab)?);

    let mut de = de_return_checks::vault("2026-06-10T09:00:00Z", &[])?;
    de_return_checks::domestic(&mut de)?;
    let draft = de_return_checks::draft(&mut de, "2026-03-15")?;
    let result = beside_fr(&mut de.lab)?;
    ensure!(de_return_checks::draft(&mut de, "2026-03-15")? == draft, "the German draft moved");
    add("de", result);
    Ok(steps)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_prepared_return_keeps_its_lines() {
        let mut fr = super::vault().expect("a vault");
        super::march(&mut fr).expect("a month");
        let period = super::month(&mut fr, "2026-03-15").expect("a period");
        let shown = super::draft(&mut fr, "2026-03-15").expect("a draft");
        assert_eq!(fr.lab.outcome(super::CommandName::PrepareReturn, &super::args(&period)), "ok");
        assert_eq!(super::draft(&mut fr, "2026-03-15").expect("a draft").boxes, shown.boxes);
    }
}
