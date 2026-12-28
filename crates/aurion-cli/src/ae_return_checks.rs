//! The checks of S17 on the VAT201 draft: a vault with the `ae` pack at module version 2,
//! driven only through `l4.commands.dispatch`. Every expected value is worked by hand in the
//! golden files of the scripts from AE-G14 to AE-G17 and the box rules of
//! docs/research/AE.md, never from the program's output.
//!
//! AE-G17 by hand. Box 1: Dubai 1000.00 less a credit note of 300.00 = 700.00 (VAT 35.00);
//! Abu Dhabi 100.00 (5.00); a line with no Emirate, 200.00 (10.00), counted in Sharjah, the
//! establishment Emirate. Box 9: 10000.00 + 400.00 less a credit note of 100.00 = 10300.00
//! (515.00). Box 3 1000000.00 (50000.00); Box 6 20000.00 (1000.00). Box 8 = 1 + 3 + 4 + 5 + 6;
//! Box 11 = 9 + 10; Box 14 = 51050.00 - 51515.00 = -465.00.
//!
//! AE-G16 by hand, at 5%: 200000.00 gives 10000.00, at the limit; 0.20 more gives 0.01 more,
//! above it; a late bill of 100.00 takes 5.00 off the net: 10000.01 - 5.00 = 9995.01.

use aurion_cart_ae::ID;
use aurion_l1_ledger::audit::Reason;
use aurion_l1_ledger::period::{StatutoryPeriodState, StatutoryPeriodView};
use aurion_l1_ledger::posting::{DocumentId, DocumentType};
use aurion_l2_subledger::documents::{OriginalLineRef, PriceMode};
use aurion_l4_practice::commands::args::{ListStatutoryPeriodsArgs, TransitionStatutoryPeriodArgs};
use aurion_l4_practice::commands::{CommandName, InstallPackArgs, ReturnArgs, ReturnDraftView};
use serde_json::{Value, json};

use crate::ae_checks::{ae_pack_builder, ae_setting, checklist, item, posted, tracking_value, trial_balance, uk_checks_date};
use crate::compose::FreshLedger;
use crate::de_doc_checks::{dated, periods, refusal};
use crate::period_checks::Lab;
use crate::s11_checks::{bill, draft_of, module_two_lab, period_of, sale};
use crate::uk_checks::{UkLab, on};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;
/// `(account, amount, tax code, Emirate)`; an empty Emirate leaves the line without one.
type Line<'a> = (&'a str, &'a str, &'a str, &'a str);

/// A UAE vault at module version 2, its first VAT period ending 2030-03-31.
pub(crate) fn vault(now: &str, settings: &[(&str, &str)]) -> Result<UkLab, String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = ae_pack_builder().field("module_version", json!(2)).write(folder.path(), "ae.aurpack").0;
    let start = "2030-01-01T09:00:00Z".parse().map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut ae = UkLab::from_fresh(fresh, Box::new(folder), now)?;
    ae.lab.engage()?;
    for (key, value) in [("ae.vat_first_period_end", "2030-03-31")].iter().chain(settings) {
        let answer = ae_setting(&mut ae, key, value);
        ensure!(answer == "ok", "{key} = {value} is refused: {answer}");
    }
    Ok(ae)
}

/// Posts one document; `original` makes it a credit note of that document's first line.
fn post(ae: &mut UkLab, kind: DocumentType, date: &str, lines: &[Line], original: Option<DocumentId>) -> Result<DocumentId, String> {
    let plain: Vec<(&str, &str, &str)> = lines.iter().map(|(account, amount, code, _)| (*account, *amount, *code)).collect();
    let mut args = ae.draft(kind, PriceMode::Exclusive, on(date)?, &plain)?;
    for (at, (_, _, _, emirate)) in lines.iter().enumerate() {
        if !emirate.is_empty() {
            args.draft.lines[at].tracking = vec![tracking_value(ae, "ae.emirate", emirate)?];
        }
    }
    if let Some(document_id) = original {
        args.draft.lines[0].original_line = Some(OriginalLineRef { document_id, line_index: 0 });
    }
    Ok(posted(ae, &args, &format!("the document of {date}"))?.document_id)
}

/// The quarterly period that holds `day`.
fn quarter(ae: &mut UkLab, day: &str) -> Result<StatutoryPeriodView, String> {
    let views: Vec<StatutoryPeriodView> = ae.lab.send(
        CommandName::ListStatutoryPeriods,
        &ListStatutoryPeriodsArgs {
            obligation: Some(aurion_cart_ae::VAT.to_owned()),
            containing: Some(uk_checks_date(day)?),
            state: None,
        },
    )?;
    views.into_iter().next().ok_or_else(|| format!("no VAT period holds {day}"))
}

fn args(period: &StatutoryPeriodView) -> ReturnArgs {
    ReturnArgs { statutory_period_id: period.statutory_period_id.to_string() }
}

fn draft(ae: &mut UkLab, day: &str) -> Result<ReturnDraftView, String> {
    let period = quarter(ae, day)?;
    ae.lab.send(CommandName::GetReturnDraft, &args(&period))
}

fn rows(draft: &ReturnDraftView) -> Value {
    json!(draft.boxes.iter().map(|entry| format!("{} {}", entry.box_id, entry.value)).collect::<Vec<_>>())
}

/// The boxes of `ids` as `id value`.
fn some_rows(draft: &ReturnDraftView, ids: &[&str]) -> Value {
    json!(draft
        .boxes
        .iter()
        .filter(|entry| ids.contains(&entry.box_id.as_str()))
        .map(|entry| format!("{} {}", entry.box_id, entry.value))
        .collect::<Vec<_>>())
}

/// `id count sum` of the components each box drills to, its tax for a VAT box; boxes made of
/// other boxes and empty boxes are left out.
fn drills(draft: &ReturnDraftView) -> Result<Value, String> {
    let mut out = Vec::new();
    for entry in draft.boxes.iter().filter(|entry| !entry.drill.is_empty()) {
        let mut sum = 0_i64;
        for part in &entry.drill {
            let text = if entry.box_id.ends_with("VAT") { &part.tax } else { &part.base };
            sum += text.replace('.', "").parse::<i64>().map_err(|_| format!("{text} is not an amount"))?;
        }
        let sign = if sum < 0 { "-" } else { "" };
        out.push(format!("{} {} {sign}{}.{:02}", entry.box_id, entry.drill.len(), sum.abs() / 100, sum.abs() % 100));
    }
    Ok(json!(out))
}

/// AE-G17 (with G01, G03, G07, G14, G15): the quarter January to March 2030.
fn fixture_quarter(ae: &mut UkLab) -> Result<(), String> {
    let sold = DocumentType::SalesInvoice;
    let bought = DocumentType::PurchaseBill;
    let first = post(ae, sold, "2030-01-10", &[("4000", "1000.00", "ae.s.std", "dubai")], None)?;
    post(ae, sold, "2030-01-11", &[("4000", "100.00", "ae.s.std", "abu_dhabi")], None)?;
    post(ae, sold, "2030-01-12", &[("4000", "200.00", "ae.s.std", "")], None)?;
    post(
        ae,
        sold,
        "2030-01-15",
        &[
            ("4000", "10000.00", "ae.s.zero", ""),
            ("4000", "10000.00", "ae.s.ex", ""),
            ("4000", "50.00", "ae.s.oos", ""),
            ("4000", "1000.00", "ae.s.dz", ""),
        ],
        None,
    )?;
    post(ae, DocumentType::SalesCreditNote, "2030-02-01", &[("4000", "300.00", "ae.s.std", "dubai")], Some(first))?;
    post(ae, bought, "2030-02-02", &[("5000", "10000.00", "ae.p.std", "")], None)?;
    let second = post(ae, bought, "2030-02-03", &[("5000", "400.00", "ae.p.std", "")], None)?;
    post(ae, DocumentType::PurchaseCreditNote, "2030-02-04", &[("5000", "100.00", "ae.p.std", "")], Some(second))?;
    post(
        ae,
        bought,
        "2030-02-05",
        &[
            ("5000", "300.00", "ae.p.zero", ""),
            ("5000", "300.00", "ae.p.ex", ""),
            ("5000", "300.00", "ae.p.oos", ""),
            ("5000", "300.00", "ae.p.dz", ""),
            ("5000", "80000.00", "ae.p.blk", ""),
        ],
        None,
    )?;
    post(ae, bought, "2030-02-06", &[("5000", "1000000.00", "ae.p.rcs", "")], None)?;
    post(ae, bought, "2030-02-07", &[("5000", "20000.00", "ae.p.rcg", "")], None)?;
    Ok(())
}

/// The steps of `s17-ae-vat201`.
pub fn vat201() -> Result<Steps, String> {
    let mut steps: Steps = Vec::new();
    let mut add = |step: &str, result: Value| steps.push((step.to_owned(), result));
    let mut ae = vault("2030-04-10T09:00:00Z", &[("ae.establishment_emirate", "sharjah")])?;
    fixture_quarter(&mut ae)?;
    let shown = draft(&mut ae, "2030-02-15")?;
    add("AE-G17: the VAT201 draft of the quarter ending 2030-03-31", rows(&shown));
    add("the boxes drill to", drills(&shown)?);
    add("layout in force and boxes not drafted", json!([shown.layout_valid_from, shown.omitted]));
    let before = trial_balance(&mut ae, "2030-01-01", "2030-03-31")?;
    let period = quarter(&mut ae, "2030-02-15")?;
    add("the quarter is prepared", json!(ae.lab.outcome(CommandName::PrepareReturn, &args(&period))));
    add("the quarter is now", json!(format!("{:?}", quarter(&mut ae, "2030-02-15")?.state)));
    add("preparing posted nothing", json!(trial_balance(&mut ae, "2030-01-01", "2030-03-31")? == before));
    let done = transition(&period, StatutoryPeriodState::Finalised, None);
    add("the Owner finalises it", json!(ae.lab.outcome(CommandName::TransitionStatutoryPeriod, &done)));
    ae.lab.at("2030-09-02T09:00:00Z")?;
    let august = checklist(&mut ae, "2030-08")?;
    add("AE-G17: the unpaid-bill flag of August 2030", json!(item(&august, "ae.unpaid_bill", &[])["status"]));
    Ok(steps)
}

fn transition(period: &StatutoryPeriodView, to: StatutoryPeriodState, reason: Option<&str>) -> TransitionStatutoryPeriodArgs {
    TransitionStatutoryPeriodArgs {
        statutory_period_id: period.statutory_period_id,
        to,
        reason: reason.and_then(|text| Reason::new(text).ok()),
    }
}

/// The notes on routed tax, with the amounts.
fn routed_notes(draft: &ReturnDraftView) -> Value {
    json!(draft
        .notes
        .iter()
        .filter(|note| note.starts_with("Unresolved") || note.starts_with("Voluntary"))
        .map(|note| {
            let kind = note.split([':', ' ']).next().unwrap_or_default();
            let tail = note.rsplit_once("net VAT").map_or("", |(_, tail)| tail);
            let amount = tail.split_whitespace().find(|word| word.starts_with(|c: char| c == '-' || c.is_ascii_digit()));
            format!("{kind} {}", amount.unwrap_or_default().trim_end_matches('.'))
        })
        .collect::<Vec<_>>())
}

/// The second quarter: its figures, its notes and the flag in the checklist of June 2030.
fn second_quarter(ae: &mut UkLab) -> Result<Value, String> {
    let shown = draft(ae, "2030-05-15")?;
    let june = checklist(ae, "2030-06")?;
    let flag = june.items.iter().find(|item| item.id == "ae.voluntary_disclosure");
    Ok(json!({
        "boxes": some_rows(&shown, &["1b", "1b VAT", "1 VAT/not entered", "9", "9 VAT"]),
        "routed": routed_notes(&shown),
        "checklist": flag.map(|item| {
            let amounts: Vec<Option<i64>> = item.evidence.iter().map(|row| row.amount_minor).collect();
            json!({"status": format!("{:?}", item.status), "amounts": amounts})
        }),
    }))
}

/// The steps of `s17-ae-late-document` (AE-G16).
pub fn late_document() -> Result<Steps, String> {
    const SALE: DocumentType = DocumentType::SalesInvoice;
    let mut steps: Steps = Vec::new();
    let mut add = |step: &str, result: Value| steps.push((step.to_owned(), result));
    let mut ae = vault("2030-03-01T09:00:00Z", &[])?;
    let original = post(&mut ae, SALE, "2030-02-01", &[("4000", "100.00", "ae.s.std", "dubai")], None)?;
    let first = quarter(&mut ae, "2030-02-15")?;
    add("the first quarter is prepared", json!(ae.lab.outcome(CommandName::PrepareReturn, &args(&first))));
    let done = transition(&first, StatutoryPeriodState::Finalised, None);
    add("the Owner finalises it", json!(ae.lab.outcome(CommandName::TransitionStatutoryPeriod, &done)));
    ae.lab.at("2030-07-02T09:00:00Z")?;
    let plain = [("4000", "100.00", "ae.s.std")];
    add("a sale dated 2030-03-20", refusal(&mut ae, SALE, PriceMode::Exclusive, on("2030-03-20")?, &plain)?);
    let late = dated("2030-04-05", None, Some("2030-03-20"), None)?;
    let entered = |ae: &mut UkLab, amount: &str| -> Result<Value, String> {
        let mut args = ae.draft(SALE, PriceMode::Exclusive, late, &[("4000", amount, "ae.s.std")])?;
        args.draft.lines[0].tracking = vec![tracking_value(ae, "ae.emirate", "dubai")?];
        let document = posted(ae, &args, "the late sale")?.document_id;
        periods(ae, document)
    };
    let sent = entered(&mut ae, "200000.00")?;
    add("a sale supplied 2030-03-20 and dated 2030-04-05 belongs to", sent);
    add("AE-G16: net VAT of 10000.00 routed", second_quarter(&mut ae)?);
    entered(&mut ae, "0.20")?;
    add("AE-G16: net VAT of 10000.01 routed", second_quarter(&mut ae)?);
    let held = dated("2030-04-06", Some("2030-03-25"), None, Some("2030-03-25"))?;
    let bought = ae.draft(DocumentType::PurchaseBill, PriceMode::Exclusive, held, &[("5000", "100.00", "ae.p.std")])?;
    let bought = posted(&mut ae, &bought, "the late bill")?.document_id;
    add("a bill held 2030-03-25 and entered 2030-04-06 belongs to", periods(&mut ae, bought)?);
    add("its input tax takes the routed net below the limit", second_quarter(&mut ae)?);
    let note = post(&mut ae, DocumentType::SalesCreditNote, "2030-04-08", &[("4000", "100.00", "ae.s.std", "dubai")], Some(original))?;
    add("a credit note of 2030-04-08 against the first sale belongs to", periods(&mut ae, note)?);
    add("Box 1b of the first quarter is still", some_rows(&draft(&mut ae, "2030-02-15")?, &["1b", "1b VAT"]));
    let reopen = transition(&first, StatutoryPeriodState::Open, Some("corrected return: a sale was missed"));
    add("the Owner reopens the first quarter with a reason", json!(ae.lab.outcome(CommandName::TransitionStatutoryPeriod, &reopen)));
    let after = post(&mut ae, SALE, "2030-03-20", &[("4000", "100.00", "ae.s.std", "dubai")], None)?;
    add("a sale dated 2030-03-20 after the reopening belongs to", periods(&mut ae, after)?);
    Ok(steps)
}

/// Installs the `ae` pack in another country's vault, then prepares a UAE quarter in a vault
/// of its own with that pack pinned.
fn beside_ae(lab: &mut Lab) -> Result<(String, bool), String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let path = ae_pack_builder().field("module_version", json!(2)).write(folder.path(), "ae.aurpack").0;
    let before = lab.digest()?;
    let installed = lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: path.display().to_string() });
    let mut uae = vault("2030-04-10T09:00:00Z", &[("ae.establishment_emirate", "sharjah")])?;
    fixture_quarter(&mut uae)?;
    let period = quarter(&mut uae, "2030-02-15")?;
    let prepared = uae.lab.outcome(CommandName::PrepareReturn, &args(&period));
    ensure!(prepared == "ok", "the UAE quarter is not prepared: {prepared}");
    Ok((installed, lab.digest()? == before))
}

/// The steps of `s17-other-vaults-unmoved` (INV-C06).
pub fn other_vaults() -> Result<Steps, String> {
    let mut uk = module_two_lab()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    bill(&mut uk, "2030-02-20", "100.00")?;
    let period = period_of(&mut uk, "2030-02-15")?;
    let draft_before = draft_of(&mut uk, &period)?;
    let balance = |uk: &mut UkLab| -> Result<Value, String> { trial_balance(uk, "2030-01-01", "2030-03-31") };
    let aged = |uk: &mut UkLab| -> Result<Value, String> {
        let open = |side: &str| json!({"side": side, "as_of": "2030-03-31"});
        let receivable: Value = uk.lab.send(CommandName::AgedList, &open("receivable"))?;
        let payable: Value = uk.lab.send(CommandName::AgedList, &open("payable"))?;
        Ok(json!([receivable, payable]))
    };
    let (trial_before, aged_before) = (balance(&mut uk)?, aged(&mut uk)?);
    let (installed, same) = beside_ae(&mut uk.lab)?;
    Ok([
        ("uk: ae is installed", json!(installed)),
        ("uk: after ae is pinned and used elsewhere the ledger digest is as before", json!(same)),
        ("uk: the trial balance is as before", json!(balance(&mut uk)? == trial_before)),
        ("uk: receivables and payables are as before", json!(aged(&mut uk)? == aged_before)),
        ("uk: the return draft is as before", json!(draft_of(&mut uk, &period)? == draft_before)),
    ]
    .into_iter()
    .map(|(step, result)| (step.to_owned(), result))
    .collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_prepared_return_keeps_its_boxes_and_a_version_1_vault_has_none() {
        let mut ae = super::vault("2030-04-10T09:00:00Z", &[]).expect("a vault");
        super::fixture_quarter(&mut ae).expect("a quarter");
        let period = super::quarter(&mut ae, "2030-02-15").expect("a period");
        let shown = super::draft(&mut ae, "2030-02-15").expect("a draft");
        let prepared = ae.lab.outcome(super::CommandName::PrepareReturn, &super::args(&period));
        assert_eq!(prepared, "ok");
        assert_eq!(super::draft(&mut ae, "2030-02-15").expect("a draft").boxes, shown.boxes);

        let (mut old, _keep) = crate::ae_checks::ae_lab("2030-02-10T09:00:00Z").expect("a vault");
        let args = super::ListStatutoryPeriodsArgs { obligation: None, containing: None, state: None };
        let views: Vec<super::StatutoryPeriodView> = old.send(super::CommandName::ListStatutoryPeriods, &args).expect("periods");
        assert!(views.is_empty());
    }
}
