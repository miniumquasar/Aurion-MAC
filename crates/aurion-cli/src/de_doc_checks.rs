//! The checks of S19 on German VAT on documents: a vault created with a signed `de` pack,
//! driven only through `l4.commands.dispatch`. Every expected value is worked by hand from
//! 06_CARTRIDGE_CONTRACT.md (DE-G01 to G05, G08 to G10, G12, G14, G16, G18, as corrected in
//! docs/research/DE.md) in the golden files of the scripts, never from the program's output.
//! Test vaults keep the test base currency; the German amounts are entered in it unchanged
//! (both currencies have two minor units), so every figure is the outline's own.

use aurion_cart_de::{ID, RULES};
use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::posting::{DocumentDates, DocumentId, DocumentType};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, OriginalLineRef, PriceMode, ReferenceDateOverrideInput,
};
use aurion_l2_subledger::open_items::{AllocationReceipt, OpenItemSide};
use aurion_l4_practice::commands::args::{ReverseDocumentArgs, SaveContactArgs, UnallocateArgs};
use aurion_l4_practice::commands::{
    CommandName, InstallPackArgs, ListRuleVersionsArgs, PackRef, PinPackSetArgs, RuleVersionListView,
};
use serde_json::{Value, json};

use crate::ae_checks::{checklist, components, item, posted, trial_balance, uk_checks_date as day};
use crate::compose::FreshLedger;
use crate::de_checks::{de_pack, de_pack_with, set as set_lab};
use crate::s11_checks::{allocate, released, settlement_receipt};
use crate::uk_checks::{UkLab, on, open_sum};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;
type Line<'a> = (&'a str, &'a str, &'a str);

/// The clock of the German cases: after every document of 2026 they enter. A posting defines
/// the return periods of the years around today only, so the clock stays near the documents.
const NOW: &str = "2026-06-10T09:00:00Z";

/// A German vault created at `now` with the signed `de` pack pinned, the test accounts, a
/// customer and a supplier.
fn de_lab(now: &str) -> Result<UkLab, String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = de_pack(1).write(pack_dir.path(), "de.aurpack").0;
    let start = now.parse().map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    UkLab::from_fresh(fresh, Box::new(pack_dir), now)
}

fn set(de: &mut UkLab, key: &str, value: &str) -> String {
    set_lab(&mut de.lab, key, value)
}

/// A German vault whose advance return is monthly: a document needs a return period.
pub(crate) fn monthly(now: &str) -> Result<UkLab, String> {
    let mut de = de_lab(now)?;
    let answer = set(&mut de, "de.ustva_frequency", "monthly");
    ensure!(answer == "ok", "the return frequency is refused: {answer}");
    Ok(de)
}

/// The dates of a document: its own, and the invoice date, the supply date and the day the
/// bill was held when they are given.
pub(crate) fn dated(date: &str, issued: Option<&str>, supplied: Option<&str>, held: Option<&str>) -> Result<DocumentDates, String> {
    let mut dates = on(date)?;
    dates.document_date = issued.map(day).transpose()?;
    dates.supply_date = supplied.map(day).transpose()?;
    dates.received_date = held.map(day).transpose()?;
    Ok(dates)
}

/// The codes of the advance-return periods the components of `document` belong to.
pub(crate) fn periods(de: &mut UkLab, document: DocumentId) -> Result<Value, String> {
    let codes: String = de
        .lab
        .fresh
        .raw()?
        .query_row(
            "SELECT COALESCE(group_concat(DISTINCT period.code), '') \
             FROM l1_tax_component AS component, json_each(component.obligation_periods) AS held \
             JOIN l1_statutory_period AS period \
               ON period.statutory_period_id = CAST(json_extract(held.value, '$.period_id') AS INTEGER) \
             WHERE component.document_id = ?1",
            [document.to_string()],
            |row| row.get(0),
        )
        .map_err(|error| format!("the periods of document {document}: {error}"))?;
    let mut codes: Vec<&str> = codes.split(',').filter(|code| !code.is_empty()).collect();
    codes.sort_unstable();
    Ok(json!(codes))
}

/// The tax reference date of each line of `document`.
pub(crate) fn reference_dates(de: &mut UkLab, document: DocumentId) -> Result<Value, String> {
    let view = de.tax_of(document)?;
    Ok(json!(view
        .reference_dates
        .iter()
        .map(|line| line.reference_date.clone())
        .collect::<Vec<String>>()))
}

/// The totals of a draft as the preview shows them.
pub(crate) fn totals(de: &mut UkLab, kind: DocumentType, mode: PriceMode, dates: DocumentDates, lines: &[Line]) -> Result<Value, String> {
    let args = de.draft(kind, mode, dates, lines)?;
    let (_, preview) = de.preview(&args)?;
    Ok(json!({"net": preview.net_total.text, "tax": preview.tax_total.text, "gross": preview.gross_total.text}))
}

/// Posts a document of `kind`; a refusal is an error naming `what`.
pub(crate) fn post(de: &mut UkLab, kind: DocumentType, dates: DocumentDates, lines: &[Line], what: &str) -> Result<DocumentId, String> {
    let args = de.draft(kind, PriceMode::Exclusive, dates, lines)?;
    Ok(posted(de, &args, what)?.document_id)
}

/// The code a document of `kind` is refused with, or `posted`.
pub(crate) fn refusal(de: &mut UkLab, kind: DocumentType, mode: PriceMode, dates: DocumentDates, lines: &[Line]) -> Result<Value, String> {
    let args = de.draft(kind, mode, dates, lines)?;
    Ok(json!(de.try_post(&args)?.err().unwrap_or_else(|| "posted".to_owned())))
}

/// The German fixture month, March 2026, on the agreed basis: two invoices, a bill and the
/// import VAT of a customs notice. Each document is returned with the name its steps use.
pub(crate) fn fixture_month(de: &mut UkLab, steps: &mut Steps) -> Result<Vec<(&'static str, DocumentId)>, String> {
    let mut documents = Vec::new();
    let sale = DocumentType::SalesInvoice;
    let bill = DocumentType::PurchaseBill;
    // DE-G01: net 800,000.00 at the standard rate.
    let one = post(de, sale, on("2026-03-02")?, &[("4000", "800000.00", "de.s.19")], "the DE-G01 invoice")?;
    steps.push(("DE-G01 invoice components".to_owned(), components(de, one)?));
    documents.push(("DE-G01 invoice", one));
    // DE-G14: an exempt supply with deduction, beside a reduced-rate line and a supply whose
    // recipient owes the tax.
    let lines = [("4000", "1000.00", "de.s.ex43"), ("4000", "2000.00", "de.s.7"), ("4000", "3000.00", "de.s.rc")];
    let two = post(de, sale, on("2026-03-05")?, &lines, "the DE-G14 invoice")?;
    steps.push(("DE-G14 invoice components".to_owned(), components(de, two)?));
    documents.push(("DE-G14 invoice", two));
    // DE-G16: a line whose tax is not deductible, beside a deductible line and a land transfer
    // on which the recipient owes the tax.
    let lines = [("5000", "100.00", "de.p.irr"), ("5000", "4000.00", "de.p.19"), ("5000", "1000.00", "de.p.rc.n3")];
    steps.push(("DE-G16 bill, what is owed to the supplier".to_owned(), totals(de, bill, PriceMode::Exclusive, on("2026-03-09")?, &lines)?));
    let three = post(de, bill, on("2026-03-09")?, &lines, "the DE-G16 bill")?;
    steps.push(("DE-G16 bill components".to_owned(), components(de, three)?));
    documents.push(("DE-G16 bill", three));
    // Import VAT: the customs notice of 2026-03-12 assessed 950.00, entered on 2026-03-16.
    let notice = dated("2026-03-16", Some("2026-03-12"), None, None)?;
    let four = post(de, bill, notice, &[("5000", "950.00", "de.p.imp")], "the customs notice")?;
    steps.push((
        "import VAT of a customs notice".to_owned(),
        json!({"components": components(de, four)?, "reference": reference_dates(de, four)?}),
    ));
    documents.push(("customs notice", four));
    Ok(documents)
}

/// The steps of `s19-de-treatments`, as `(step, result)`.
pub fn treatments() -> Result<Steps, String> {
    let mut de = de_lab(NOW)?;
    let mut steps = Vec::new();
    let sale = DocumentType::SalesInvoice;
    // No return frequency: no return period, so the commit is refused.
    let refused = refusal(&mut de, sale, PriceMode::Exclusive, on("2026-03-02")?, &[("4000", "100.00", "de.s.19")])?;
    steps.push(("a sale before the return frequency is set".to_owned(), refused));
    let answer = set(&mut de, "de.ustva_frequency", "monthly");
    steps.push(("Owner sets de.ustva_frequency = monthly".to_owned(), json!(answer)));
    let documents = fixture_month(&mut de, &mut steps)?;
    // Every component is traceable: the module and pin set that decided, and the source of
    // the rule version it names.
    let view = de.tax_of(documents[0].1)?;
    let list: RuleVersionListView = de.lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs {
            rule_id: "de.vat.rate.standard".to_owned(),
        },
    )?;
    let source = list.versions.iter().find(|v| v.version == 3).map(|v| v.source.clone());
    steps.push((
        "the DE-G01 invoice names its module, its pin set and the source of standard-rate version 3".to_owned(),
        json!({"module_versions": view.module_versions, "pin_set_id": view.pin_set_id, "source": source}),
    ));
    steps.push(("March 2026 trial balance".to_owned(), trial_balance(&mut de, "2026-03-01", "2026-03-31")?));
    for (name, document) in &documents {
        steps.push((format!("the {name} belongs to the return of"), periods(&mut de, *document)?));
    }
    // DE-G02: three lines of gross 238,000.00, and the same document entered net (INV-S01).
    let march = on("2026-03-02")?;
    let gross = [("4000", "238000.00", "de.s.19"); 3];
    steps.push(("DE-G02 three lines of gross 238,000.00".to_owned(), totals(&mut de, sale, PriceMode::Inclusive, march, &gross)?));
    let net = [("4000", "200000.00", "de.s.19"); 3];
    steps.push(("DE-G02 three lines of net 200,000.00".to_owned(), totals(&mut de, sale, PriceMode::Exclusive, march, &net)?));
    // DE-G03.
    steps.push((
        "DE-G03 net 6,500,000.00".to_owned(),
        totals(&mut de, sale, PriceMode::Exclusive, march, &[("4000", "6500000.00", "de.s.19")])?,
    ));
    let lines = [
        ("4000", "2000000.00", "de.s.19"),
        ("4000", "1000000.00", "de.s.19"),
        ("4000", "1000000.00", "de.s.19"),
        ("4000", "1000000.00", "de.s.19"),
    ];
    steps.push(("DE-G03 lines of net 2,000,000.00 and three of 1,000,000.00".to_owned(), totals(&mut de, sale, PriceMode::Exclusive, march, &lines)?));
    // DE-G08: half up to the cent.
    for (step, amount, code) in [
        ("DE-G08 net 0.13 at 19%", "0.13", "de.s.19"),
        ("DE-G08 net 0.35 at 19%", "0.35", "de.s.19"),
        ("DE-G08 net 0.50 at 7%", "0.50", "de.s.7"),
    ] {
        let shown = totals(&mut de, sale, PriceMode::Exclusive, march, &[("4000", amount, code)])?;
        steps.push((step.to_owned(), shown["tax"].clone()));
    }
    for (name, document) in &documents {
        let equal = de.reproduce(*document)?.equals_stored;
        steps.push((format!("the {name} reproduces from its stored versions"), json!(equal)));
    }
    steps.extend(advance_override(&mut de)?);
    steps.extend(recipient()?);
    steps.extend(receipts()?);
    steps.extend(small_business()?);
    steps.extend(credit_notes()?);
    Ok(steps)
}

/// A payment received before the supply is taxed when it is received (UStG s.13(1) Nr.1(a)
/// S.4): supply and invoice of 2026-04-07, payment of 2026-03-27. The human overrides the
/// line's reference date with a reason; without one the commit is refused (INV-C12).
fn advance_override(de: &mut UkLab) -> Result<Steps, String> {
    advance_override_of(de, "de.s.19", "payment received 2026-03-27 before the supply (UStG s.13(1) Nr.1(a) S.4)")
}

/// The same case for a sales `code` of any cartridge, with the human's `reason`.
pub(crate) fn advance_override_of(de: &mut UkLab, code: &str, reason: &str) -> Result<Steps, String> {
    let mut steps = Vec::new();
    let dates = dated("2026-04-07", Some("2026-04-07"), Some("2026-04-07"), None)?;
    let mut args = de.draft(DocumentType::SalesInvoice, PriceMode::Exclusive, dates, &[("4000", "100.00", code)])?;
    args.draft.lines[0].reference_date_override = Some(ReferenceDateOverrideInput {
        date: day("2026-03-27")?,
        reason: String::new(),
    });
    let before = de.lab.digest()?;
    let unreasoned = de.try_post(&args)?.err().unwrap_or_else(|| "posted".to_owned());
    let unchanged = de.lab.digest()? == before;
    steps.push((
        "an override with no reason".to_owned(),
        json!({"refused": unreasoned, "ledger_unchanged": unchanged}),
    ));
    if let Some(over) = args.draft.lines[0].reference_date_override.as_mut() {
        over.reason = reason.to_owned();
    }
    let advance = posted(de, &args, "the overridden invoice")?.document_id;
    let view = de.tax_of(advance)?;
    let shown: Vec<String> = view
        .reference_dates
        .iter()
        .map(|line| {
            format!(
                "{} computed {} reason {}",
                line.reference_date,
                line.computed_date.as_deref().unwrap_or("-"),
                line.override_reason.as_deref().unwrap_or("-")
            )
        })
        .collect();
    steps.push(("the reference date overridden by a human".to_owned(), json!(shown)));
    steps.push(("the overridden invoice belongs to the return of".to_owned(), periods(de, advance)?));
    Ok(steps)
}

/// DE-G09 and DE-G10: the day the recipient's tax arises, the period it belongs to, and the
/// minimum of s.13b(2) Nr.10.
fn recipient() -> Result<Steps, String> {
    let mut de = monthly(NOW)?;
    let mut steps = Vec::new();
    let bill = DocumentType::PurchaseBill;
    let owed = [("5000", "1000.00", "de.p.rc.nx")];
    let own = [("5000", "1000.00", "de.p.19")];
    // DE-G09: supply 2026-03-15, invoice 2026-03-20.
    let invoiced = dated("2026-03-20", Some("2026-03-20"), Some("2026-03-15"), None)?;
    let one = post(&mut de, bill, invoiced, &owed, "the invoiced supply")?;
    steps.push((
        "DE-G09 supply 2026-03-15, invoice 2026-03-20".to_owned(),
        json!({"reference": reference_dates(&mut de, one)?, "return": periods(&mut de, one)?}),
    ));
    // DE-G09: no invoice; entered on 2026-05-04, after the month that follows the supply.
    let uninvoiced = dated("2026-05-04", None, Some("2026-03-15"), None)?;
    let two = post(&mut de, bill, uninvoiced, &owed, "the supply with no invoice")?;
    steps.push((
        "DE-G09 supply 2026-03-15, no invoice, entered 2026-05-04".to_owned(),
        json!({"reference": reference_dates(&mut de, two)?, "return": periods(&mut de, two)?}),
    ));
    // An invoice of 2026-03-20 held on 2026-04-02: the recipient's tax stays in March, ordinary
    // input tax waits for the bill, and one bill holding both is refused.
    let late = dated("2026-04-02", Some("2026-03-20"), None, Some("2026-04-02"))?;
    let three = post(&mut de, bill, late, &owed, "the late reverse-charge bill")?;
    steps.push(("issued 2026-03-20, held 2026-04-02: the recipient's tax".to_owned(), periods(&mut de, three)?));
    let four = post(&mut de, bill, late, &own, "the late ordinary bill")?;
    steps.push(("issued 2026-03-20, held 2026-04-02: ordinary input tax".to_owned(), periods(&mut de, four)?));
    let both = [owed[0], own[0]];
    steps.push((
        "issued 2026-03-20, held 2026-04-02: both on one bill".to_owned(),
        refusal(&mut de, bill, PriceMode::Exclusive, late, &both)?,
    ));
    // DE-G10: a bill that is the whole transaction, either side of EUR 5,000 net.
    let tenth = on("2026-03-10")?;
    for (step, amount) in [("DE-G10 net 4,999.99", "4999.99"), ("DE-G10 net 5,000.00", "5000.00")] {
        let lines = [("5000", amount, "de.p.rc.n10")];
        let shown = totals(&mut de, bill, PriceMode::Exclusive, tenth, &lines)?;
        let document = post(&mut de, bill, tenth, &lines, step)?;
        steps.push((step.to_owned(), json!({"components": components(&mut de, document)?, "owed": shown["gross"]})));
    }
    // A price that includes tax between 5,000.00 and 5,950.00 cannot be placed.
    steps.push((
        "DE-G10 a price of 5,500.00 that includes tax".to_owned(),
        refusal(&mut de, bill, PriceMode::Inclusive, tenth, &[("5000", "5500.00", "de.p.rc.n10")])?,
    ));
    Ok(steps)
}

/// DE-G12: the receipts basis. Net 1,000.00 at the standard rate defers 190.00; 40% and then
/// 60% of the gross of 1,190.00 release 76.00 and 114.00 (INV-S11). A receipt that is not
/// allocated is listed in the month's checklist with the advance-payment note.
fn receipts() -> Result<Steps, String> {
    let mut de = monthly(NOW)?;
    let mut steps = Vec::new();
    let answer = set(&mut de, "de.taxation_basis", "receipts");
    steps.push(("Owner sets de.taxation_basis = receipts".to_owned(), json!(answer)));
    let invoice = post(&mut de, DocumentType::SalesInvoice, on("2026-03-03")?, &[("4000", "1000.00", "de.s.19")], "the invoice")?;
    steps.push(("DE-G12 invoice components".to_owned(), components(&mut de, invoice)?));
    steps.push(("DE-G12 March 2026 trial balance before any receipt".to_owned(), trial_balance(&mut de, "2026-03-01", "2026-03-31")?));
    let receipt = DocumentType::CustomerReceipt;
    let a = settlement_receipt(&mut de, receipt, "2026-03-10", "476.00")?.document_id;
    let b = settlement_receipt(&mut de, receipt, "2026-04-15", "714.00")?.document_id;
    let one = allocate(&mut de, a, invoice, "476.00", "2026-03-10", "de-g12-1")?;
    let first = one.tax_release.as_ref().ok_or("no release was posted")?.document_id;
    steps.push((
        "DE-G12 allocate 476.00 on 2026-03-10".to_owned(),
        json!({"released": released(&mut de, &one)?, "return": periods(&mut de, first)?}),
    ));
    let two = allocate(&mut de, b, invoice, "714.00", "2026-04-15", "de-g12-2")?;
    let second = two.tax_release.as_ref().ok_or("no release was posted")?.document_id;
    steps.push((
        "DE-G12 allocate 714.00 on 2026-04-15".to_owned(),
        json!({"released": released(&mut de, &two)?, "return": periods(&mut de, second)?}),
    ));
    steps.push(("DE-G12 trial balance to the end of April 2026".to_owned(), trial_balance(&mut de, "2026-03-01", "2026-04-30")?));
    // An advance: a receipt of 119.00 on 2026-04-20 with nothing to allocate it to.
    let c = settlement_receipt(&mut de, receipt, "2026-04-20", "119.00")?;
    let names = [(format!("{}-{}", c.journal_code, c.number), "the receipt of 2026-04-20")];
    let april = checklist(&mut de, "2026-04")?;
    steps.push(("April 2026 checklist, an unallocated receipt".to_owned(), item(&april, "unallocated_receipts_payments", &names)));
    // Un-allocating takes the release back.
    let idempotency_key = de.lab.next_key("de-g12-3")?;
    let undone: AllocationReceipt = de.lab.send(
        CommandName::Unallocate,
        &UnallocateArgs {
            allocation_id: two.allocation_id,
            idempotency_key,
        },
    )?;
    steps.push(("DE-G12 un-allocate the 714.00".to_owned(), released(&mut de, &undone)?));
    Ok(steps)
}

/// DE-G04: a small business. Its sales carry no tax and its purchases recover none; the
/// checklist shows the year's turnover against the limit; from `de.ku_end_date`, the day of
/// the supply that crossed it, sales take the ordinary codes.
fn small_business() -> Result<Steps, String> {
    let mut de = de_lab(NOW)?;
    let mut steps = Vec::new();
    let sale = DocumentType::SalesInvoice;
    let bill = DocumentType::PurchaseBill;
    for (key, value) in [("de.vat_regime", "kleinunternehmer"), ("de.ustva_frequency", "exempt")] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set(&mut de, key, value))));
    }
    let ordinary = [("4000", "100.00", "de.s.19")];
    steps.push((
        "a small business charging the standard rate".to_owned(),
        refusal(&mut de, sale, PriceMode::Exclusive, on("2026-02-10")?, &ordinary)?,
    ));
    // The prior year's 20,000.00 does not count towards 2026.
    post(&mut de, sale, on("2025-06-10")?, &[("4000", "20000.00", "de.s.ku")], "the prior year's sales")?;
    let year = post(&mut de, sale, on("2026-02-10")?, &[("4000", "80000.00", "de.s.ku")], "the year's sales")?;
    steps.push(("DE-G04 sales of 80,000.00 in 2026".to_owned(), components(&mut de, year)?));
    steps.push(("a released business has no return period".to_owned(), periods(&mut de, year)?));
    let plain = post(&mut de, bill, on("2026-02-12")?, &[("5000", "100.00", "de.p.19")], "the bill")?;
    steps.push(("a bill of net 100.00: no input tax is recovered".to_owned(), components(&mut de, plain)?));
    let owed = post(&mut de, bill, on("2026-02-12")?, &[("5000", "1000.00", "de.p.rc.nx")], "the reverse-charge bill")?;
    steps.push(("a reverse-charge bill of net 1,000.00: the tax is owed and not recovered".to_owned(), components(&mut de, owed)?));
    steps.push(("February 2026 trial balance".to_owned(), trial_balance(&mut de, "2026-02-01", "2026-02-28")?));
    let february = checklist(&mut de, "2026-02")?;
    steps.push(("DE-G04 February checklist: 80,000.00 of the limit".to_owned(), item(&february, "de.ku_crossing", &[])));
    // The order of 40,000.00 takes the year to 120,000.00.
    let order = post(&mut de, sale, on("2026-03-17")?, &[("4000", "40000.00", "de.s.ku")], "the order")?;
    let march = checklist(&mut de, "2026-03")?;
    steps.push(("DE-G04 March checklist: the order crosses the limit".to_owned(), item(&march, "de.ku_crossing", &[])));
    // The Owner ends the scheme on the day of that supply and takes up the monthly return.
    for (key, value) in [("de.ku_end_date", "2026-03-17"), ("de.ustva_frequency", "monthly")] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set(&mut de, key, value))));
    }
    let idempotency_key = de.lab.next_key("de-g04")?;
    let reversed = de.lab.outcome(
        CommandName::ReverseDocument,
        &ReverseDocumentArgs {
            document_id: order,
            date: None,
            idempotency_key,
        },
    );
    steps.push(("the order entered without tax is reversed".to_owned(), json!(reversed)));
    let small = [("4000", "40000.00", "de.s.ku")];
    steps.push((
        "DE-G04 the order of 2026-03-17 as a small-business supply".to_owned(),
        refusal(&mut de, sale, PriceMode::Exclusive, on("2026-03-17")?, &small)?,
    ));
    let taxed = post(&mut de, sale, on("2026-03-17")?, &[("4000", "40000.00", "de.s.19")], "the taxed order")?;
    steps.push(("DE-G04 the order of 2026-03-17 at the standard rate".to_owned(), components(&mut de, taxed)?));
    steps.push(("the taxed order belongs to the return of".to_owned(), periods(&mut de, taxed)?));
    let march = checklist(&mut de, "2026-03")?;
    steps.push(("DE-G04 March checklist after the scheme ended".to_owned(), item(&march, "de.ku_crossing", &[])));
    Ok(steps)
}

/// A credit note of `kind` for net 100.00 against line 0 of `original`, dated `date`.
pub(crate) fn credit_note(de: &mut UkLab, kind: DocumentType, account: &str, code: &str, original: DocumentId, date: &str) -> Result<DocumentId, String> {
    let mut note = de.draft(kind, PriceMode::Exclusive, on(date)?, &[(account, "100.00", code)])?;
    note.draft.lines[0].original_line = Some(OriginalLineRef {
        document_id: original,
        line_index: 0,
    });
    Ok(posted(de, &note, "the credit note")?.document_id)
}

/// DE-G18: credit notes of net 100.00 dated 2026-05-05 reduce the output and the input tax
/// of May 2026.
fn credit_notes() -> Result<Steps, String> {
    let mut de = monthly(NOW)?;
    let mut steps = Vec::new();
    let invoice = post(&mut de, DocumentType::SalesInvoice, on("2026-03-02")?, &[("4000", "1000.00", "de.s.19")], "the invoice")?;
    let note = credit_note(&mut de, DocumentType::SalesCreditNote, "4000", "de.s.19", invoice, "2026-05-05")?;
    steps.push((
        "DE-G18 sales credit note of 2026-05-05".to_owned(),
        json!({"components": components(&mut de, note)?, "return": periods(&mut de, note)?}),
    ));
    let bill = post(&mut de, DocumentType::PurchaseBill, on("2026-03-09")?, &[("5000", "1000.00", "de.p.19")], "the bill")?;
    let note = credit_note(&mut de, DocumentType::PurchaseCreditNote, "5000", "de.p.19", bill, "2026-05-05")?;
    steps.push((
        "DE-G18 purchase credit note of 2026-05-05".to_owned(),
        json!({"components": components(&mut de, note)?, "return": periods(&mut de, note)?}),
    ));
    Ok(steps)
}

/// The versions of a contact as `version name`, oldest first.
pub(crate) fn contact_versions(de: &mut UkLab) -> Result<Value, String> {
    let names: String = de
        .lab
        .fresh
        .raw()?
        .query_row(
            "SELECT group_concat(version || ' ' || name, '; ') FROM \
             (SELECT version, name FROM l2_contact_version WHERE contact_id = ?1 ORDER BY version)",
            [de.customer.to_string()],
            |row| row.get(0),
        )
        .map_err(|error| format!("the versions of the customer: {error}"))?;
    Ok(json!(names.split("; ").collect::<Vec<&str>>()))
}

/// Renames the customer: a new version of the contact, with a master-data audit row.
pub(crate) fn rename_customer(de: &mut UkLab, name: &str) -> Result<i64, String> {
    let rows = "SELECT COUNT(*) FROM l1_audit_event WHERE action = 'MASTER_DATA_CHANGED'";
    let before = de.lab.count(rows)?;
    let _: MasterDataReceipt = de.lab.send(
        CommandName::SaveContact,
        &SaveContactArgs {
            contact: ContactInput {
                country: Some("GB".to_owned()),
                tax_identifier: None,
                tax_identifier_state: Default::default(),
                party_kind: Default::default(),
                contact_id: Some(de.customer),
                name: name.to_owned(),
                state: ContactState::Active,
            },
        },
    )?;
    Ok(de.lab.count(rows)? - before)
}

/// One reproduction as a golden step.
pub(crate) fn reproduced(de: &mut UkLab, document: DocumentId) -> Result<Value, String> {
    let again = de.reproduce(document)?;
    let shown: Vec<String> = again
        .components
        .iter()
        .map(|c| format!("{} {} {} {} {}", c.line_index, c.role, c.base, c.tax, c.rule_version_ids.join(",")))
        .collect();
    Ok(json!({"equals_stored": again.equals_stored, "components": shown}))
}

/// The steps of `s19-de-recompute`, as `(step, result)`. DE-G05: an invoice of 2020-09-15
/// keeps the 16% of its day and the customer's name of the time after the customer is
/// renamed (INV-C04, INV-L16). Documents posted under pack 1 keep their amounts after the
/// Owner pins a pack 2 whose standard rate differs from 2026-05-01 (test data, not law).
pub fn recompute() -> Result<Steps, String> {
    let mut de = monthly("2020-09-20T09:00:00Z")?;
    let mut steps = Vec::new();
    let sale = DocumentType::SalesInvoice;
    let old = post(&mut de, sale, on("2020-09-15")?, &[("4000", "100.00", "de.s.19")], "the invoice of 2020")?;
    steps.push(("DE-G05 an invoice dated 2020-09-15".to_owned(), components(&mut de, old)?));
    let rows = rename_customer(&mut de, "Birch Handel GmbH")?;
    steps.push((
        "DE-G05 the customer is renamed".to_owned(),
        json!({"master_data_rows": rows, "versions": contact_versions(&mut de)?}),
    ));
    steps.push(("DE-G05 the invoice of 2020 reproduces".to_owned(), reproduced(&mut de, old)?));
    de.lab.at(NOW)?;
    // DE-G18: the rate of a credit note is the original supply's.
    let note = credit_note(&mut de, DocumentType::SalesCreditNote, "4000", "de.s.19", old, "2026-05-05")?;
    steps.push((
        "DE-G18 a credit note of 2026-05-05 against the invoice of 2020".to_owned(),
        json!({"components": components(&mut de, note)?, "return": periods(&mut de, note)?}),
    ));
    let invoice_lines = [("4000", "100.00", "de.s.19"), ("4000", "100.00", "de.s.7")];
    let invoice = post(&mut de, sale, on("2026-05-06")?, &invoice_lines, "the invoice")?;
    steps.push(("pack 1: an invoice dated 2026-05-06".to_owned(), components(&mut de, invoice)?));
    let bill_lines = [("5000", "4000.00", "de.p.19"), ("5000", "1000.00", "de.p.rc.nx")];
    let bill = post(&mut de, DocumentType::PurchaseBill, on("2026-05-07")?, &bill_lines, "the bill")?;
    steps.push(("pack 1: a bill dated 2026-05-07".to_owned(), components(&mut de, bill)?));
    let balance_before = trial_balance(&mut de, "2026-05-01", "2026-05-31")?;
    // Pack 2: the same rules with a fourth standard-rate version from 2026-05-01.
    let third = r#"{"version": 3, "valid_from": "2021-01-01", "payload": {"rate": "0.19"}, "source": "[01 §7.7 #42 s.12(1)][01 §7.7 #72]"}"#;
    let fourth = r#"{"version": 4, "valid_from": "2026-05-01", "payload": {"rate": "0.25"}, "source": "TEST DATA, not law"}"#;
    let rules = RULES.replacen(third, &format!("{third},\n    {fourth}"), 1);
    ensure!(rules != RULES, "the standard-rate version was not found in the pack's rules");
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = de_pack_with(2, &rules).write(folder.path(), "de-2.aurpack").0;
    let installed = de.lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: pack.display().to_string() });
    steps.push(("pack 2 is installed".to_owned(), json!(installed)));
    let pinned = de.lab.outcome(
        CommandName::PinPackSet,
        &PinPackSetArgs {
            packs: vec![PackRef {
                cartridge_id: ID.to_owned(),
                pack_version: 2,
            }],
        },
    );
    steps.push(("the Owner pins pack 2".to_owned(), json!(pinned)));
    let same = trial_balance(&mut de, "2026-05-01", "2026-05-31")? == balance_before;
    steps.push(("the May 2026 trial balance is the same after the upgrade (INV-C03)".to_owned(), json!(same)));
    for (step, document) in [("invoice of 2020", old), ("invoice", invoice), ("bill", bill)] {
        steps.push((format!("after the upgrade the {step} reproduces"), reproduced(&mut de, document)?));
    }
    let later = post(&mut de, sale, on("2026-05-06")?, &invoice_lines, "the later invoice")?;
    steps.push(("pack 2: the same invoice entered again".to_owned(), components(&mut de, later)?));
    let pins = [de.tax_of(invoice)?.pin_set_id, de.tax_of(later)?.pin_set_id];
    steps.push(("the pin set each invoice names".to_owned(), json!(pins)));
    Ok(steps)
}

/// INV-C04 for `de`: every document of the fixture month reproduces from the rule versions
/// it stored.
// shortcut: `reproduce` recomputes with the cartridge's default settings, so this covers the
// agreed basis only; a receipts-basis or small-business document needs the settings of its
// day stored with it before it can be checked.
pub(crate) fn c04_de() -> Result<(), String> {
    let mut de = monthly(NOW)?;
    for (name, document) in fixture_month(&mut de, &mut Vec::new())? {
        ensure!(de.reproduce(document)?.equals_stored, "the {name} does not reproduce");
    }
    Ok(())
}

/// INV-C12 for `de`: an override of the reference date needs a reason, and is stored with
/// the date the cartridge computed.
pub(crate) fn c12_de() -> Result<(), String> {
    let mut de = monthly(NOW)?;
    let steps = advance_override(&mut de)?;
    let expected = [
        json!({"refused": "ReasonRequired", "ledger_unchanged": true}),
        json!(["2026-03-27 computed 2026-04-07 reason payment received 2026-03-27 before the supply (UStG s.13(1) Nr.1(a) S.4)"]),
        json!(["2026-03"]),
    ];
    let results: Vec<&Value> = steps.iter().map(|(_, result)| result).collect();
    ensure!(results == expected.iter().collect::<Vec<_>>(), "the override ended {results:?}");
    Ok(())
}

/// INV-S02, S03, S10 and L16 with German documents. Worked by hand at 19%: an invoice of
/// 100.00 is 119.00, a credit note of 40.00 against it 47.60 and a second invoice of 10.00
/// is 11.90, so the receivable control is 83.30 and equals the open items. A bill of 60.00
/// is 71.40 and a purchase credit note of 12.00 is 14.28: the payable control is -57.12. A
/// manual journal on a control account is refused; renaming the customer writes a version
/// and one master-data row.
pub(crate) fn gates_de() -> Result<(), String> {
    gates_of(&mut monthly(NOW)?, "de.s.19", "de.p.19", 8_330, 5_712, "Birch Handel GmbH")
}

/// The same documents with the codes of any cartridge: `receivable` and `payable` are the
/// control balances its rate gives, `renamed` the customer's new name.
pub(crate) fn gates_of(de: &mut UkLab, sale: &str, bought: &str, receivable: i64, payable: i64, renamed: &str) -> Result<(), String> {
    let sales: [(&str, &str); 2] = [("2026-03-02", "100.00"), ("2026-03-20", "10.00")];
    let mut control = 0;
    let mut first = None;
    for (date, net) in sales {
        let args = de.draft(DocumentType::SalesInvoice, PriceMode::Exclusive, on(date)?, &[("4000", net, sale)])?;
        let receipt = posted(de, &args, "an invoice")?;
        control += de.lab.posting_of(&receipt, "1100")?;
        first.get_or_insert(receipt.document_id);
    }
    let invoice = first.ok_or("no invoice was posted")?;
    let mut note = de.draft(DocumentType::SalesCreditNote, PriceMode::Exclusive, on("2026-03-15")?, &[("4000", "40.00", sale)])?;
    note.draft.lines[0].original_line = Some(OriginalLineRef { document_id: invoice, line_index: 0 });
    let credit = posted(de, &note, "the credit note")?;
    control += de.lab.posting_of(&credit, "1100")?;
    ensure!(control == receivable, "the receivable control is {control}, not {receivable}");
    let open = open_sum(de, OpenItemSide::Receivable)?;
    ensure!(open == receivable, "the receivable open items are {open}, not {receivable}");
    let args = de.draft(DocumentType::PurchaseBill, PriceMode::Exclusive, on("2026-03-05")?, &[("5000", "60.00", bought)])?;
    let bill = posted(de, &args, "the bill")?;
    let mut note = de.draft(DocumentType::PurchaseCreditNote, PriceMode::Exclusive, on("2026-03-18")?, &[("5000", "12.00", bought)])?;
    note.draft.lines[0].original_line = Some(OriginalLineRef { document_id: bill.document_id, line_index: 0 });
    let credit = posted(de, &note, "the purchase credit note")?;
    let control = de.lab.posting_of(&bill, "2000")? + de.lab.posting_of(&credit, "2000")?;
    ensure!(control == -payable, "the payable control is {control}, not -{payable}");
    let open = open_sum(de, OpenItemSide::Payable)?;
    ensure!(open == payable, "the payable open items are {open}, not {payable}");
    // INV-S10: the control accounts of a cartridge vault take no manual journal.
    for (debit, credit) in [("1100", "4000"), ("5000", "2000")] {
        let refused = de.lab.journal("2026-03-25", debit, credit, "100.00", false)?.err();
        ensure!(
            refused.as_deref() == Some("ControlAccountRule"),
            "a manual journal Dr {debit} Cr {credit} ended {refused:?}"
        );
    }
    // INV-L16: the rename is a second version and one master-data row; the first stays.
    let rows = rename_customer(de, renamed)?;
    ensure!(rows == 1, "renaming the customer wrote {rows} master-data rows");
    let versions = contact_versions(de)?;
    ensure!(
        versions == json!(["1 Acme Ltd", format!("2 {renamed}")]),
        "the customer's versions are {versions}"
    );
    Ok(())
}

/// INV-S01(de): for every `de` code, entering the gross of an exclusive document as an
/// inclusive one gives the same net, tax and gross. The sweep is `1..=nets` cents on
/// two-line documents: invoices for the sales codes, bills for the purchase codes. Every
/// rate is a whole percent, so the rounding of both modes repeats every 100 cents of the
/// document's net: 150 cents a line covers three cycles. The small-business code is swept
/// under that scheme, where it is the only sales code; gas and heat on a day its rule was
/// in force.
pub fn inv_s01_de(nets: i64) -> Result<(), String> {
    let mut de = monthly(NOW)?;
    for small in [false, true] {
        if small {
            let answer = set(&mut de, "de.vat_regime", "kleinunternehmer");
            ensure!(answer == "ok", "the small-business scheme is refused: {answer}");
        }
        for code in aurion_cart_de::modules::v1::tax_codes() {
            if small != (code.code == "de.s.ku") {
                continue;
            }
            let date = if code.code == "de.s.7gh" { "2023-03-01" } else { "2026-03-02" };
            sweep_code(&mut de, code.sales, &code.code, date, nets)?;
        }
    }
    Ok(())
}

/// INV-S01 for one code: for each net of `1..=nets` cents, a two-line document entered net
/// and the same document entered at the grosses the first one shows have equal totals.
pub(crate) fn sweep_code(de: &mut UkLab, sales: bool, code: &str, date: &str, nets: i64) -> Result<(), String> {
    let (kind, account) = if sales {
        (DocumentType::SalesInvoice, "4000")
    } else {
        (DocumentType::PurchaseBill, "5000")
    };
    for net in 1..=nets {
        let amount = format!("{}.{:02}", net / 100, net % 100);
        let args = de.draft(kind, PriceMode::Exclusive, on(date)?, &[(account, &amount, code), (account, &amount, code)])?;
        let (_, exclusive) = de.preview(&args)?;
        let grosses: Vec<String> = exclusive.lines.iter().map(|line| line.gross.text.clone()).collect();
        let args = de.draft(kind, PriceMode::Inclusive, on(date)?, &[(account, &grosses[0], code), (account, &grosses[1], code)])?;
        let (_, inclusive) = de.preview(&args)?;
        ensure!(
            exclusive.net_total == inclusive.net_total
                && exclusive.tax_total == inclusive.tax_total
                && exclusive.gross_total == inclusive.gross_total,
            "{code} N={amount}: exclusive {}+{}={} but inclusive {}+{}={}",
            exclusive.net_total.text,
            exclusive.tax_total.text,
            exclusive.gross_total.text,
            inclusive.net_total.text,
            inclusive.tax_total.text,
            inclusive.gross_total.text
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_de_sweep_of_inv_s01_holds() {
        assert_eq!(super::inv_s01_de(25), Ok(()));
    }

    #[test]
    fn the_gates_hold_with_german_documents() {
        assert_eq!(super::gates_de(), Ok(()));
    }

    #[test]
    fn german_documents_reproduce_and_overrides_need_a_reason() {
        assert_eq!(super::c04_de(), Ok(()));
        assert_eq!(super::c12_de(), Ok(()));
    }
}
