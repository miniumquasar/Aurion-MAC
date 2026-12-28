//! The checks of S20 on the German advance-return draft: a vault with the `de` pack at module
//! version 2, driven only through `l4.commands.dispatch`. Every expected value is worked by
//! hand from DE-G13, G14 and G18 and the rules of docs/research/DE.md, in the golden files of
//! the scripts, never from the program's output.

use aurion_cart_de::{ID, RULES};
use aurion_l1_ledger::audit::Reason;
use aurion_l1_ledger::period::{StatutoryPeriodState, StatutoryPeriodView};
use aurion_l1_ledger::posting::{DocumentId, DocumentType};
use aurion_l2_subledger::documents::{OriginalLineRef, PriceMode};
use aurion_l4_practice::commands::args::{ListStatutoryPeriodsArgs, TransitionStatutoryPeriodArgs};
use aurion_l4_practice::commands::{CommandName, InstallPackArgs, ReturnArgs, ReturnDraftView};
use serde_json::{Value, json};

use crate::ae_checks::{ae_lab, posted, trial_balance};
use crate::compose::FreshLedger;
use crate::de_checks::{de_pack_with, set};
use crate::de_doc_checks::{credit_note, dated, periods, post, refusal};
use crate::period_checks::Lab;
use crate::s11_checks::{allocate, bill, draft_of, module_two_lab, period_of, sale, settlement_receipt};
use crate::uk_checks::{UkLab, on};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;
type Line<'a> = (&'a str, &'a str, &'a str);

const NOW: &str = "2026-06-10T09:00:00Z";

fn pack_two() -> aurion_l0_platform::updates::testing::PackBuilder {
    de_pack_with(1, RULES).field("module_version", json!(2))
}

/// A German vault at module version 2, created at `now`, with the given settings.
pub(crate) fn vault(now: &str, settings: &[(&str, &str)]) -> Result<UkLab, String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = pack_two().write(folder.path(), "de.aurpack").0;
    let start = now.parse().map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut de = UkLab::from_fresh(fresh, Box::new(folder), now)?;
    de.lab.engage()?;
    for (key, value) in [("de.ustva_frequency", "monthly")].iter().chain(settings) {
        let answer = set(&mut de.lab, key, value);
        ensure!(answer == "ok", "{key} = {value} is refused: {answer}");
    }
    Ok(de)
}

fn sales(de: &mut UkLab, date: &str, lines: &[Line]) -> Result<DocumentId, String> {
    post(de, DocumentType::SalesInvoice, on(date)?, lines, date)
}

fn bills(de: &mut UkLab, date: &str, lines: &[Line]) -> Result<DocumentId, String> {
    post(de, DocumentType::PurchaseBill, on(date)?, lines, date)
}

/// The monthly period that holds `day`.
fn month(de: &mut UkLab, day: &str) -> Result<StatutoryPeriodView, String> {
    let views: Vec<StatutoryPeriodView> = de.lab.send(
        CommandName::ListStatutoryPeriods,
        &ListStatutoryPeriodsArgs {
            obligation: Some(aurion_cart_de::USTVA.to_owned()),
            containing: Some(day.parse().map_err(|error| format!("a date: {error}"))?),
            state: None,
        },
    )?;
    views.into_iter().next().ok_or_else(|| format!("no return period holds {day}"))
}

fn args(period: &StatutoryPeriodView) -> ReturnArgs {
    ReturnArgs { statutory_period_id: period.statutory_period_id.to_string() }
}

pub(crate) fn draft(de: &mut UkLab, day: &str) -> Result<ReturnDraftView, String> {
    let period = month(de, day)?;
    de.lab.send(CommandName::GetReturnDraft, &args(&period))
}

fn rows(draft: &ReturnDraftView) -> Value {
    json!(draft.boxes.iter().map(|entry| format!("{} {}", entry.box_id, entry.value)).collect::<Vec<_>>())
}

/// The notes after the five that every draft carries.
fn own_notes(draft: &ReturnDraftView) -> Value {
    json!(draft.notes.iter().skip(5).collect::<Vec<_>>())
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
        out.push(format!("{id} {} {kind} {}.{:02}", entry.drill.len(), sum / 100, sum % 100));
    }
    Ok(json!(out))
}

/// DE-G13 (domestic lines) and DE-G14, March 2026.
pub(crate) fn domestic(de: &mut UkLab) -> Result<(), String> {
    sales(de, "2026-03-02", &[("4000", "10000.00", "de.s.19")])?;
    sales(de, "2026-03-03", &[("4000", "2000.00", "de.s.7")])?;
    sales(de, "2026-03-04", &[("4000", "3000.00", "de.s.rc")])?;
    sales(de, "2026-03-05", &[("4000", "1000.00", "de.s.ex43")])?;
    bills(de, "2026-03-09", &[("5000", "4000.00", "de.p.19")])?;
    bills(de, "2026-03-10", &[("5000", "1000.00", "de.p.rc.n3")])?;
    Ok(())
}

/// The steps of `s20-de-ustva`.
pub fn advance_return() -> Result<Steps, String> {
    let mut steps: Steps = Vec::new();
    let mut add = |step: &str, result: Value| steps.push((step.to_owned(), result));

    let mut de = vault(NOW, &[])?;
    domestic(&mut de)?;
    let march = draft(&mut de, "2026-03-15")?;
    add("DE-G13 and G14: the draft of March 2026", rows(&march));
    add("the lines drill to", drills(&march, &[("81", false), ("Z37", true), ("67", true)])?);
    add("layout in force and notes", json!([march.layout_valid_from, march.notes.len()]));
    add("lines not shown", json!(march.omitted));
    let before = trial_balance(&mut de, "2026-03-01", "2026-03-31")?;
    let period = month(&mut de, "2026-03-15")?;
    add("March 2026 is prepared", json!(de.lab.outcome(CommandName::PrepareReturn, &args(&period))));
    add("March 2026 is now", json!(format!("{:?}", month(&mut de, "2026-03-15")?.state)));
    add("preparing posted nothing", json!(trial_balance(&mut de, "2026-03-01", "2026-03-31")? == before));

    // Cents in the bases, import VAT, tax that is not deductible, a bill below the minimum.
    sales(&mut de, "2026-04-02", &[("4000", "100.25", "de.s.19")])?;
    let corrected = sales(&mut de, "2026-04-03", &[("4000", "100.25", "de.s.19")])?;
    sales(&mut de, "2026-04-04", &[("4000", "10.49", "de.s.7")])?;
    bills(&mut de, "2026-04-06", &[("5000", "950.00", "de.p.imp")])?;
    bills(&mut de, "2026-04-07", &[("5000", "100.00", "de.p.irr")])?;
    bills(&mut de, "2026-04-08", &[("5000", "1000.00", "de.p.rc.n10")])?;
    let april = draft(&mut de, "2026-04-15")?;
    add("April 2026: bases half up to the euro", rows(&april));
    add("April components on no line", own_notes(&april));

    // A credit note of net 40.50 takes May's base below zero.
    let mut note = de.draft(DocumentType::SalesCreditNote, PriceMode::Exclusive, on("2026-05-05")?, &[("4000", "40.50", "de.s.19")])?;
    note.draft.lines[0].original_line = Some(OriginalLineRef { document_id: corrected, line_index: 0 });
    posted(&mut de, &note, "the credit note")?;
    let may = draft(&mut de, "2026-05-15")?;
    add("DE-G18 May 2026: a credit note of 40.50", rows(&may));

    // A supply of 2020 at 16%, corrected in May 2026: Zeile 16.
    let mut old = vault("2020-09-20T09:00:00Z", &[])?;
    let invoice = sales(&mut old, "2020-09-15", &[("4000", "100.00", "de.s.19")])?;
    let early = month(&mut old, "2020-09-15")?;
    add("a period before 2026 has no layout", json!(old.lab.outcome(CommandName::GetReturnDraft, &args(&early))));
    old.lab.at(NOW)?;
    credit_note(&mut old, DocumentType::SalesCreditNote, "4000", "de.s.19", invoice, "2026-05-05")?;
    add("May 2026: a correction of a supply taxed at 16%", rows(&draft(&mut old, "2026-05-15")?));

    // The receipts basis: 476.00 of 1,190.00 received releases 400.00 and 76.00.
    let mut cash = vault(NOW, &[("de.taxation_basis", "receipts")])?;
    let invoice = sales(&mut cash, "2026-03-03", &[("4000", "1000.00", "de.s.19")])?;
    let receipt = settlement_receipt(&mut cash, DocumentType::CustomerReceipt, "2026-03-10", "476.00")?.document_id;
    let made = allocate(&mut cash, receipt, invoice, "476.00", "2026-03-10", "s20-1")?;
    let release = made.tax_release.as_ref().ok_or("no release was posted")?.document_id;
    add("the release belongs to", periods(&mut cash, release)?);
    let march = draft(&mut cash, "2026-03-15")?;
    add("receipts basis, March 2026", rows(&march));
    add("receipts basis: what waits for payment", own_notes(&march));

    // A small business: exempt supplies on Zeile 23, the recipient's tax owed and not deducted.
    let mut small = vault(NOW, &[("de.vat_regime", "kleinunternehmer")])?;
    sales(&mut small, "2026-03-10", &[("4000", "500.00", "de.s.ku")])?;
    bills(&mut small, "2026-03-11", &[("5000", "1000.00", "de.p.rc.nx")])?;
    bills(&mut small, "2026-03-12", &[("5000", "100.00", "de.p.19")])?;
    let march = draft(&mut small, "2026-03-15")?;
    add("small business, March 2026", rows(&march));
    add("small business: components on no line", own_notes(&march));

    // Kz 39: the December return of a monthly filer with the standing extension.
    let mut year = vault(
        "2027-01-05T09:00:00Z",
        &[("de.standing_extension", "true"), ("de.special_prepayment", "2026 1100.00")],
    )?;
    add("a prepayment with no year", json!(set(&mut year.lab, "de.special_prepayment", "1100.00")));
    sales(&mut year, "2026-11-02", &[("4000", "100.00", "de.s.19")])?;
    sales(&mut year, "2026-12-02", &[("4000", "10000.00", "de.s.19")])?;
    let tail = |draft: &ReturnDraftView| {
        json!({
            "lines": draft.boxes.iter().filter(|entry| matches!(entry.box_id.as_str(), "Z48" | "39" | "83"))
                .map(|entry| format!("{} {}", entry.box_id, entry.value)).collect::<Vec<_>>(),
            "Kz 39 listed as not shown": draft.omitted.iter().any(|id| id == "Z49 Kz 39"),
            "own notes": draft.notes.len() - 5,
        })
    };
    add("December 2026 with the 2026 prepayment", tail(&draft(&mut year, "2026-12-15")?));
    add("November 2026 takes none", tail(&draft(&mut year, "2026-11-15")?));
    add("the Owner enters a 2025 amount", json!(set(&mut year.lab, "de.special_prepayment", "2025 1100.00")));
    add("December 2026 with an amount of another year", tail(&draft(&mut year, "2026-12-15")?));
    Ok(steps)
}

fn transition(period: &StatutoryPeriodView, to: StatutoryPeriodState, reason: Option<&str>) -> TransitionStatutoryPeriodArgs {
    TransitionStatutoryPeriodArgs {
        statutory_period_id: period.statutory_period_id,
        to,
        reason: reason.and_then(|text| Reason::new(text).ok()),
    }
}

/// The steps of `s20-de-finalised-refused`.
pub fn finalised() -> Result<Steps, String> {
    let mut de = vault(NOW, &[])?;
    let original = sales(&mut de, "2026-03-02", &[("4000", "1000.00", "de.s.19")])?;
    let march = month(&mut de, "2026-03-15")?;
    let mut steps: Steps = Vec::new();
    let mut add = |step: &str, result: Value| steps.push((step.to_owned(), result));
    add("March 2026 is prepared", json!(de.lab.outcome(CommandName::PrepareReturn, &args(&march))));
    let done = transition(&march, StatutoryPeriodState::Finalised, None);
    add("March 2026 is finalised", json!(de.lab.outcome(CommandName::TransitionStatutoryPeriod, &done)));
    let before = de.lab.digest()?;
    let sale = [("4000", "100.00", "de.s.19")];
    let bought = [("5000", "100.00", "de.p.19")];
    let owed = [("5000", "100.00", "de.p.rc.nx")];
    add("a sale dated 2026-03-20", refusal(&mut de, DocumentType::SalesInvoice, PriceMode::Exclusive, on("2026-03-20")?, &sale)?);
    add("a bill dated 2026-03-20", refusal(&mut de, DocumentType::PurchaseBill, PriceMode::Exclusive, on("2026-03-20")?, &bought)?);
    let late = dated("2026-04-02", Some("2026-03-25"), Some("2026-03-25"), Some("2026-04-02"))?;
    add(
        "the recipient's tax of a March invoice entered in April",
        refusal(&mut de, DocumentType::PurchaseBill, PriceMode::Exclusive, late, &owed)?,
    );
    add("the refusals changed nothing", json!(de.lab.digest()? == before));
    add(
        "ordinary input tax of a March supply held in April",
        refusal(&mut de, DocumentType::PurchaseBill, PriceMode::Exclusive, late, &bought)?,
    );
    let note = credit_note(&mut de, DocumentType::SalesCreditNote, "4000", "de.s.19", original, "2026-04-02")?;
    add("a credit note of 2026-04-02 against the March sale belongs to", periods(&mut de, note)?);
    let base = draft(&mut de, "2026-03-15")?.boxes.into_iter().find(|entry| entry.box_id == "81").map(|entry| entry.value);
    add("Kz 81 of March 2026 is still", json!(base));
    let reopen = transition(&march, StatutoryPeriodState::Open, Some("corrected return: a sale was missed"));
    add("the Owner reopens March 2026 with a reason", json!(de.lab.outcome(CommandName::TransitionStatutoryPeriod, &reopen)));
    add("a sale dated 2026-03-20 after the reopening", refusal(&mut de, DocumentType::SalesInvoice, PriceMode::Exclusive, on("2026-03-20")?, &sale)?);
    Ok(steps)
}

/// Installs the `de` pack in another country's vault, then prepares a German month in a vault
/// of its own: the other ledger's digest does not move (INV-C06).
/// `[install, the digest is unchanged]`.
fn beside_de(lab: &mut Lab) -> Result<Value, String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let path = pack_two().write(folder.path(), "de.aurpack").0;
    let before = lab.digest()?;
    let installed = lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: path.display().to_string() });
    let mut german = vault(NOW, &[])?;
    domestic(&mut german)?;
    let march = month(&mut german, "2026-03-15")?;
    let prepared = german.lab.outcome(CommandName::PrepareReturn, &args(&march));
    ensure!(prepared == "ok", "the German month is not prepared: {prepared}");
    Ok(json!([installed, lab.digest()? == before]))
}

/// The steps of `s20-other-vaults-unmoved`.
pub fn other_vaults() -> Result<Steps, String> {
    const DAY: &str = "2030-01-02T09:00:00Z";
    let mut steps: Steps = Vec::new();
    let mut add = |vault: &str, result: Value| {
        steps.push((format!("{vault}: de is installed; after a German month the ledger and the draft are as before"), result));
    };

    let mut uk = module_two_lab()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    bill(&mut uk, "2030-02-20", "100.00")?;
    let period = period_of(&mut uk, "2030-02-15")?;
    let draft = draft_of(&mut uk, &period)?;
    let result = beside_de(&mut uk.lab)?;
    ensure!(draft_of(&mut uk, &period)? == draft, "the UK draft moved");
    add("uk", result);

    let (lab, keep) = ae_lab(DAY)?;
    let mut ae = UkLab::from_fresh(lab.fresh, keep, DAY)?;
    ae.lab.journal("2030-01-02", "5000", "4000", "100.00", false)?.map_err(|code| format!("a journal: {code}"))?;
    add("ae", beside_de(&mut ae.lab)?);
    Ok(steps)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_prepared_return_keeps_its_lines() {
        let mut de = super::vault(super::NOW, &[]).expect("a vault");
        super::domestic(&mut de).expect("a month");
        let march = super::month(&mut de, "2026-03-15").expect("a period");
        let shown = super::draft(&mut de, "2026-03-15").expect("a draft");
        let prepared = de.lab.outcome(super::CommandName::PrepareReturn, &super::args(&march));
        assert_eq!(prepared, "ok");
        assert_eq!(super::draft(&mut de, "2026-03-15").expect("a draft").boxes, shown.boxes);
    }
}
