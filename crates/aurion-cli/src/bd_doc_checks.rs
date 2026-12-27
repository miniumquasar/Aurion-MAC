//! The checks of S34 on VAT on documents in Bangladesh: a vault created with a signed `bd`
//! pack, driven only through `l4.commands.dispatch`. Every expected value is worked by hand
//! from 06_CARTRIDGE_CONTRACT.md (BD-G06 to BD-G14, as docs/research/BD.md corrects them)
//! in the golden files of the scripts, never from the program's output. Test vaults keep the
//! test base currency; the taka amounts are entered in it unchanged (both currencies have two
//! minor units).

use aurion_cart_bd::{ID, RULES};
use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::{TrackingCategory, TrackingValueId};
use aurion_l1_ledger::posting::{CommitReceipt, DocumentDates, DocumentId, DocumentType};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, ContactView, OriginalLineRef, PriceMode, ReferenceDateOverrideInput,
};
use aurion_l2_subledger::ids::ContactId;
use aurion_l2_subledger::open_items::OpenItemSide;
use aurion_l4_practice::commands::args::{ListContactsArgs, ListTrackingArgs, SaveContactArgs, SaveDocumentDraftArgs};
use aurion_l4_practice::commands::{CommandName, InstallPackArgs, PackRef, PinPackSetArgs};
use serde_json::{Value, json};

use crate::ae_checks::{checklist, components, item, posted, trial_balance_of};
use crate::bd_checks::{bd_pack_with, served_vault};
use crate::de_doc_checks::{contact_versions, dated, periods, reference_dates, rename_customer, reproduced};
use crate::s11_checks::settlement;
use crate::uk_checks::{UkLab, on, open_sum};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;
type Documents = Vec<(&'static str, DocumentId)>;

/// The line facts of one line: `(tracking category, value)`.
type Facts = &'static [(&'static str, &'static str)];

/// `(account code, amount, pack tax code, line facts)`.
type Row<'a> = (&'a str, &'a str, &'a str, Facts);

const SALE: DocumentType = DocumentType::SalesInvoice;
const BILL: DocumentType = DocumentType::PurchaseBill;
const NOTE: DocumentType = DocumentType::SalesCreditNote;

/// The clock of the Bangladesh cases: after the first return period and the first monthly
/// one.
const NOW: &str = "2026-11-20T09:00:00Z";

/// The words of the human who overrides a reference date (INV-C12).
const RECEIVED: &str = "payment received 2026-09-25 before the invoice (VAT and SD Act s.33(1))";

const PLAIN: Facts = &[];
/// The attestations of a bill that takes credit.
const ATTESTED: Facts = &[("bd.invoice_complete", "yes"), ("bd.purchase_book", "yes")];
const BANKED: Facts = &[("bd.invoice_complete", "yes"), ("bd.purchase_book", "yes"), ("bd.bank_paid", "yes")];
const NO_BIN: Facts = &[("bd.no_bin", "yes")];

struct Parties {
    lab: UkLab,
    buyer: ContactId,
    consumer: ContactId,
    supplier: ContactId,
    unregistered: ContactId,
}

/// Saves a contact, new or a new version of `id`, and returns its id.
fn contact(lab: &mut UkLab, id: Option<ContactId>, name: &str, bin: Option<&str>) -> Result<ContactId, String> {
    let _: MasterDataReceipt = lab.lab.send(
        CommandName::SaveContact,
        &SaveContactArgs {
            contact: ContactInput {
                country: Some("BD".to_owned()),
                tax_identifier: bin.map(str::to_owned),
                tax_identifier_state: Default::default(),
                party_kind: Default::default(),
                contact_id: id,
                name: name.to_owned(),
                state: ContactState::Active,
            },
        },
    )?;
    let contacts: Vec<ContactView> = lab.lab.send(CommandName::ListContacts, &ListContactsArgs {})?;
    contacts
        .iter()
        .find(|saved| saved.name == name)
        .map(|saved| saved.contact_id)
        .ok_or_else(|| format!("{name} was not saved"))
}

/// A Bangladesh vault at [`NOW`] on the served answers, the financial year 2026-27 open, a
/// buyer and a supplier with a BIN and one of each without.
fn settled() -> Result<Parties, String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let fresh = served_vault(pack_dir.path(), NOW)?;
    let mut lab = UkLab::from_fresh(fresh, Box::new(pack_dir), NOW)?;
    let (customer, payee) = (lab.customer, lab.supplier);
    let buyer = contact(&mut lab, Some(customer), "Acme Ltd", Some("000000000-0101"))?;
    let supplier = contact(&mut lab, Some(payee), "Birch Supplies", Some("000000000-0202"))?;
    let consumer = contact(&mut lab, None, "Consumer", None)?;
    let unregistered = contact(&mut lab, None, "Small Trader", None)?;
    let outcome = lab.lab.create_year("2026-07-01", "2027-06-30", false)?;
    ensure!(outcome == "ok", "the year 2026-27 is refused: {outcome}");
    Ok(Parties { lab, buyer, consumer, supplier, unregistered })
}

/// The id of the value `value` of the tracking category `category`.
fn value_id(lab: &mut UkLab, category: &str, value: &str) -> Result<TrackingValueId, String> {
    let categories: Vec<TrackingCategory> = lab.lab.send(CommandName::ListTracking, &ListTrackingArgs {})?;
    categories
        .iter()
        .find(|have| have.name == category)
        .and_then(|found| found.values.iter().find(|have| have.name == value))
        .map(|have| have.value_id)
        .ok_or_else(|| format!("the book has no value {value} of {category}"))
}

fn draft(
    vault: &mut Parties,
    kind: DocumentType,
    who: ContactId,
    mode: PriceMode,
    dates: DocumentDates,
    rows: &[Row],
) -> Result<SaveDocumentDraftArgs, String> {
    let plain: Vec<(&str, &str, &str)> = rows.iter().map(|row| (row.0, row.1, row.2)).collect();
    let mut args = vault.lab.draft(kind, mode, dates, &plain)?;
    args.draft.contact_id = Some(who);
    if matches!(kind, DocumentType::BankSpend | DocumentType::BankReceive) {
        args.draft.bank_account = Some(vault.lab.lab.account("1000")?);
    }
    for (line, row) in args.draft.lines.iter_mut().zip(rows) {
        for (category, value) in row.3 {
            line.tracking.push(value_id(&mut vault.lab, category, value)?);
        }
    }
    Ok(args)
}

/// A sales or purchase credit note of `rows` against line 0 of `original`.
fn note(
    vault: &mut Parties,
    kind: DocumentType,
    who: ContactId,
    date: &str,
    original: DocumentId,
    rows: &[Row],
) -> Result<SaveDocumentDraftArgs, String> {
    let mut args = draft(vault, kind, who, PriceMode::Exclusive, on(date)?, rows)?;
    if let Some(line) = args.draft.lines.first_mut() {
        line.original_line = Some(OriginalLineRef { document_id: original, line_index: 0 });
    }
    Ok(args)
}

/// A 100.00 sale dated 2026-10-10, its tax point entered as 2026-09-25 with `reason`.
fn earlier_tax_point(vault: &mut Parties, reason: &str) -> Result<SaveDocumentDraftArgs, String> {
    let buyer = vault.buyer;
    let rows = [("4000", "100.00", "bd.s.std", PLAIN)];
    let mut args = draft(vault, SALE, buyer, PriceMode::Exclusive, on("2026-10-10")?, &rows)?;
    if let Some(line) = args.draft.lines.first_mut() {
        line.reference_date_override = Some(ReferenceDateOverrideInput {
            date: "2026-09-25".parse().map_err(|error| format!("a date: {error}"))?,
            reason: reason.to_owned(),
        });
    }
    Ok(args)
}

/// The journal lines of `document` as `account amount` in minor units, debits positive, by
/// account code.
pub(crate) fn booked(lab: &mut UkLab, document: DocumentId) -> Result<Value, String> {
    let id: i64 = document.to_string().parse().map_err(|_| "a document id".to_owned())?;
    let lines: String = lab
        .lab
        .fresh
        .raw()?
        .query_row(
            "SELECT COALESCE(group_concat(code || ' ' || amount, ';'), '') FROM (\
               SELECT (SELECT code FROM l1_account_version AS v WHERE v.account_id = p.account_id LIMIT 1) AS code, \
                      SUM(p.amount_minor) AS amount \
               FROM l1_posting AS p WHERE p.document_id = ?1 GROUP BY code ORDER BY code)",
            [id],
            |row| row.get(0),
        )
        .map_err(|error| format!("the postings of document {id}: {error}"))?;
    let mut lines: Vec<&str> = lines.split(';').collect();
    lines.sort_unstable();
    Ok(json!(lines))
}

/// Posts `args`, records its components and journal lines as `step` and keeps the document.
fn keep(
    vault: &mut Parties,
    steps: &mut Steps,
    documents: &mut Documents,
    step: &'static str,
    args: &SaveDocumentDraftArgs,
) -> Result<CommitReceipt, String> {
    let receipt = posted(&mut vault.lab, args, step)?;
    let document = receipt.document_id;
    let record = json!({"components": components(&mut vault.lab, document)?, "booked": booked(&mut vault.lab, document)?});
    steps.push((step.to_owned(), record));
    documents.push((step, document));
    Ok(receipt)
}

/// The code `args` is refused with, or `posted`, as `step`.
fn refuse(vault: &mut Parties, steps: &mut Steps, step: &str, args: &SaveDocumentDraftArgs) -> Result<(), String> {
    let outcome = vault.lab.try_post(args)?.err().unwrap_or_else(|| "posted".to_owned());
    steps.push((step.to_owned(), json!(outcome)));
    Ok(())
}

/// One document of one line.
#[derive(Clone, Copy)]
struct One {
    kind: DocumentType,
    who: ContactId,
    date: &'static str,
    mode: PriceMode,
    row: Row<'static>,
}

fn one(vault: &mut Parties, doc: One) -> Result<SaveDocumentDraftArgs, String> {
    draft(vault, doc.kind, doc.who, doc.mode, on(doc.date)?, &[doc.row])
}

/// Every treatment of the module on real documents, recorded in `steps`; the posted
/// documents are returned with their step names.
fn fixture(vault: &mut Parties, steps: &mut Steps) -> Result<Documents, String> {
    let mut documents = Vec::new();
    let (buyer, consumer, supplier, unregistered) = (vault.buyer, vault.consumer, vault.supplier, vault.unregistered);
    let sale = |amount, code| One {
        kind: SALE,
        who: buyer,
        date: "2026-10-10",
        mode: PriceMode::Exclusive,
        row: ("4000", amount, code, PLAIN),
    };
    let inclusive = |amount| One { mode: PriceMode::Inclusive, ..sale(amount, "bd.s.std") };
    for (step, doc) in [
        ("BD-G06 a sale of 1,000.00, price without tax", sale("1000.00", "bd.s.std")),
        ("BD-G06 the same sale, price with tax 1,150.00", inclusive("1150.00")),
        ("BD-G07 115.00 with tax", inclusive("115.00")),
        ("BD-G08 a zero-rated export of 10,000.00", sale("10000.00", "bd.s.zero")),
        ("BD-G08 an exempt supply of 10,000.00", sale("10000.00", "bd.s.ex")),
    ] {
        let args = one(vault, doc)?;
        keep(vault, steps, &mut documents, step, &args)?;
    }
    let rows = [
        ("4000", "1000.00", "bd.s.red.5", PLAIN),
        ("4000", "1000.00", "bd.s.red.7_5", PLAIN),
        ("4000", "1000.00", "bd.s.red.10", PLAIN),
    ];
    let args = draft(vault, SALE, buyer, PriceMode::Exclusive, on("2026-10-10")?, &rows)?;
    keep(vault, steps, &mut documents, "reduced rates 5%, 7.5% and 10% on 1,000.00 each", &args)?;
    let late = dated("2026-11-02", Some("2026-11-02"), Some("2026-10-30"), None)?;
    let args = draft(vault, SALE, buyer, PriceMode::Exclusive, late, &[("4000", "100.00", "bd.s.std", PLAIN)])?;
    keep(vault, steps, &mut documents, "BD-G09 supplied 2026-10-30, invoiced 2026-11-02", &args)?;
    let args = one(vault, One { date: "2026-08-15", ..sale("100.00", "bd.s.std") })?;
    keep(vault, steps, &mut documents, "a sale of 2026-08-15, in the first return period", &args)?;
    let args = earlier_tax_point(vault, RECEIVED)?;
    keep(vault, steps, &mut documents, "the tax point of an earlier receipt, entered with a reason", &args)?;

    // The recipient: a buyer without a BIN.
    let to_consumer = |amount, facts| One { who: consumer, row: ("4000", amount, "bd.s.std", facts), ..sale(amount, "bd.s.std") };
    let args = one(vault, to_consumer("100000.00", NO_BIN))?;
    let large = keep(vault, steps, &mut documents, "100,000.00 to a buyer attested to have no BIN", &args)?.document_id;
    let args = one(vault, to_consumer("25000.00", PLAIN))?;
    keep(vault, steps, &mut documents, "25,000.00 to a buyer without a BIN, not above the limit", &args)?;
    let args = one(vault, to_consumer("25000.01", PLAIN))?;
    refuse(vault, steps, "25,000.01 to a buyer without a BIN, not attested", &args)?;
    let args = one(vault, to_consumer("25000.01", NO_BIN))?;
    keep(vault, steps, &mut documents, "25,000.01 to a buyer attested to have no BIN", &args)?;
    let credit = |vault: &mut Parties, amount: &'static str, facts: Facts| {
        note(vault, NOTE, consumer, "2026-10-15", large, &[("4000", amount, "bd.s.std", facts)])
    };
    let args = credit(vault, "33333.33", PLAIN)?;
    keep(vault, steps, &mut documents, "BD-G14 a credit note with VAT of 5,000.00, buyer without a BIN", &args)?;
    let args = credit(vault, "33333.40", PLAIN)?;
    refuse(vault, steps, "BD-G14 VAT of 5,000.01, not attested", &args)?;
    let args = credit(vault, "33333.40", NO_BIN)?;
    keep(vault, steps, &mut documents, "BD-G14 VAT of 5,000.01, the buyer attested to have no BIN", &args)?;

    // Purchases.
    let buy = |amount, code, facts| One {
        kind: BILL,
        who: supplier,
        date: "2026-10-12",
        mode: PriceMode::Exclusive,
        row: ("5000", amount, code, facts),
    };
    let args = one(vault, buy("10000.00", "bd.p.std", ATTESTED))?;
    let g10 = keep(vault, steps, &mut documents, "BD-G10 a bill of 10,000.00 with its conditions attested", &args)?.document_id;
    let incomplete: Facts = &[("bd.invoice_complete", "no"), ("bd.purchase_book", "yes")];
    let args = one(vault, buy("10000.00", "bd.p.std", incomplete))?;
    refuse(vault, steps, "BD-G11 the invoice is not complete", &args)?;
    let args = one(vault, One { who: unregistered, ..buy("10000.00", "bd.p.std", ATTESTED) })?;
    refuse(vault, steps, "BD-G11 a supplier without a BIN", &args)?;
    let args = one(vault, buy("10000.00", "bd.p.blk", PLAIN))?;
    keep(vault, steps, &mut documents, "BD-G11 coded as blocked credit instead", &args)?;
    let args = one(vault, buy("100000.00", "bd.p.std", ATTESTED))?;
    keep(vault, steps, &mut documents, "BD-G12 a bill of 100,000.00 with no bank attestation", &args)?;
    let args = one(vault, buy("100000.01", "bd.p.std", ATTESTED))?;
    refuse(vault, steps, "BD-G12 a bill of 100,000.01 with no bank attestation", &args)?;
    for (step, doc) in [
        ("BD-G12 100,000.01 paid through a bank", buy("100000.01", "bd.p.std", BANKED)),
        ("BD-G13 inputs for a supply below 15%", buy("10000.00", "bd.p.nc", PLAIN)),
        ("inputs at the reduced rate of 7.5%", buy("1000.00", "bd.p.red.7_5", ATTESTED)),
        ("an exempt input", buy("500.00", "bd.p.ex", PLAIN)),
        (
            "money spent, price with tax",
            One { kind: DocumentType::BankSpend, mode: PriceMode::Inclusive, ..buy("1150.00", "bd.p.std", ATTESTED) },
        ),
        ("money received, price with tax", One { kind: DocumentType::BankReceive, ..inclusive("1150.00") }),
    ] {
        let args = one(vault, doc)?;
        keep(vault, steps, &mut documents, step, &args)?;
    }
    let args = note(vault, DocumentType::PurchaseCreditNote, supplier, "2026-10-18", g10, &[("5000", "2000.00", "bd.p.std", PLAIN)])?;
    keep(vault, steps, &mut documents, "a purchase credit note of 2,000.00", &args)?;
    Ok(documents)
}

fn named(documents: &Documents, step: &str) -> Result<DocumentId, String> {
    documents
        .iter()
        .find(|(name, _)| name.starts_with(step))
        .map(|(_, id)| *id)
        .ok_or_else(|| format!("no document {step}"))
}

/// The steps of `s34-bd-treatments`.
pub fn treatments() -> Result<Steps, String> {
    let mut vault = settled()?;
    let mut steps = Vec::new();
    let documents = fixture(&mut vault, &mut steps)?;
    let supplier = vault.supplier;
    let before_july = dated("2026-07-05", Some("2026-06-30"), None, None)?;
    let args = draft(&mut vault, BILL, supplier, PriceMode::Exclusive, before_july, &[("5000", "100.00", "bd.p.std", ATTESTED)])?;
    refuse(&mut vault, &mut steps, "a bill of an invoice dated 2026-06-30", &args)?;
    let mut held = Vec::new();
    for name in [
        "BD-G06 a sale",
        "BD-G09",
        "a sale of 2026-08-15",
        "the tax point",
        "BD-G10",
        "BD-G14 a credit note",
    ] {
        held.push(periods(&mut vault.lab, named(&documents, name)?)?);
    }
    steps.push((
        "return periods: BD-G06, BD-G09, August, the earlier tax point, the bill, the credit note".to_owned(),
        json!(held),
    ));
    let late = reference_dates(&mut vault.lab, named(&documents, "BD-G09")?)?;
    let early = reference_dates(&mut vault.lab, named(&documents, "the tax point")?)?;
    steps.push(("reference dates: BD-G09 and the earlier tax point".to_owned(), json!([late, early])));
    let view = vault.lab.tax_of(named(&documents, "BD-G06 a sale")?)?;
    steps.push(("the invoice names its module".to_owned(), json!(view.module_versions)));
    let balance = trial_balance_of(&mut vault.lab, "2026-10-01", "2026-10-31", &[])?;
    steps.push(("October 2026 trial balance total".to_owned(), balance["total"].clone()));
    settlement(&mut vault.lab, DocumentType::CustomerReceipt, "2026-10-05", "100.00")?;
    let receipts = item(&checklist(&mut vault.lab, "2026-10")?, "unallocated_receipts_payments", &[]);
    let names_the_rule = receipts["evidence"][0].as_str().is_some_and(|row| row.contains("s.33(1)"));
    steps.push((
        "October checklist: the receipt with no invoice names the tax point rule".to_owned(),
        json!(names_the_rule),
    ));
    Ok(steps)
}

/// The rules of the pack with a second standard rate from 2026-11-01 (test data, not law).
fn with_a_new_rate() -> Result<String, String> {
    let start = RULES.find("\"rule_id\": \"bd.vat.rate.standard\"").ok_or("the rule is not in the pack")?;
    let end = start + RULES[start..].find("\n  ]},").ok_or("the rule has no end")?;
    let second = r#"{"version": 2, "valid_from": "2026-11-01", "payload": {"rate": "0.10"}, "source": "TEST DATA, not law"}"#;
    Ok(format!("{},\n    {second}{}", &RULES[..end], &RULES[end..]))
}

/// The steps of `s34-bd-recompute`: documents posted under pack 1 keep their amounts and
/// reproduce after the Owner pins a pack 2 whose standard rate differs (INV-C03, INV-C04,
/// INV-L16).
pub fn recompute() -> Result<Steps, String> {
    let mut vault = settled()?;
    let mut steps = Vec::new();
    let documents = fixture(&mut vault, &mut Vec::new())?;
    let buyer = vault.buyer;
    let row: [Row; 1] = [("4000", "100.00", "bd.s.std", PLAIN)];
    let args = draft(&mut vault, SALE, buyer, PriceMode::Exclusive, on("2026-10-20")?, &row)?;
    let mut posted_after = Vec::new();
    let old = keep(&mut vault, &mut steps, &mut posted_after, "pack 1: an invoice dated 2026-10-20", &args)?.document_id;
    let before = trial_balance_of(&mut vault.lab, "2026-10-01", "2026-10-31", &[])?;
    contact(&mut vault.lab, Some(buyer), "Acme Bangladesh Ltd", Some("000000000-0101"))?;
    steps.push(("the customer is renamed".to_owned(), contact_versions(&mut vault.lab)?));
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = bd_pack_with(2, &with_a_new_rate()?).write(folder.path(), "bd-2.aurpack").0;
    let installed = vault.lab.lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: pack.display().to_string() });
    steps.push(("pack 2 is installed".to_owned(), json!(installed)));
    let pinned = vault.lab.lab.outcome(
        CommandName::PinPackSet,
        &PinPackSetArgs {
            packs: vec![PackRef { cartridge_id: ID.to_owned(), pack_version: 2 }],
        },
    );
    steps.push(("the Owner pins pack 2".to_owned(), json!(pinned)));
    let same = trial_balance_of(&mut vault.lab, "2026-10-01", "2026-10-31", &[])? == before;
    steps.push(("the October 2026 trial balance is the same after the upgrade (INV-C03)".to_owned(), json!(same)));
    let mut differing = Vec::new();
    for (name, document) in &documents {
        if !vault.lab.reproduce(*document)?.equals_stored {
            differing.push(*name);
        }
    }
    steps.push((
        "after the upgrade, documents that do not reproduce".to_owned(),
        json!({"of": documents.len(), "differing": differing}),
    ));
    steps.push(("after the upgrade the invoice reproduces".to_owned(), reproduced(&mut vault.lab, old)?));
    let across = dated("2026-11-05", Some("2026-11-05"), Some("2026-10-28"), None)?;
    let args = draft(&mut vault, SALE, buyer, PriceMode::Exclusive, across, &row)?;
    keep(&mut vault, &mut steps, &mut posted_after, "pack 2: supplied 2026-10-28, invoiced 2026-11-05, takes the old rate", &args)?;
    let args = draft(&mut vault, SALE, buyer, PriceMode::Exclusive, on("2026-11-05")?, &row)?;
    keep(&mut vault, &mut steps, &mut posted_after, "pack 2: an invoice dated 2026-11-05", &args)?;
    Ok(steps)
}

/// INV-C04 for `bd`: every document of the fixture reproduces from the rule versions it
/// stored.
pub(crate) fn c04_bd() -> Result<(), String> {
    let mut vault = settled()?;
    for (name, document) in fixture(&mut vault, &mut Vec::new())? {
        ensure!(vault.lab.reproduce(document)?.equals_stored, "{name} does not reproduce");
    }
    Ok(())
}

/// INV-C12 for `bd`: an override of the reference date needs a reason, changes nothing when
/// refused, and is stored with the date the cartridge computed.
pub(crate) fn c12_bd() -> Result<(), String> {
    let mut vault = settled()?;
    let unreasoned = earlier_tax_point(&mut vault, "")?;
    let before = vault.lab.lab.digest()?;
    let outcome = vault.lab.try_post(&unreasoned)?.err();
    ensure!(outcome.as_deref() == Some("ReasonRequired"), "an override with no reason ended {outcome:?}");
    ensure!(vault.lab.lab.digest()? == before, "a refused override changed the ledger");
    let args = earlier_tax_point(&mut vault, RECEIVED)?;
    let document = posted(&mut vault.lab, &args, "the overridden invoice")?.document_id;
    let view = vault.lab.tax_of(document)?;
    let stored: Vec<(&str, Option<&str>, Option<&str>)> = view
        .reference_dates
        .iter()
        .map(|line| (line.reference_date.as_str(), line.computed_date.as_deref(), line.override_reason.as_deref()))
        .collect();
    ensure!(
        stored == [("2026-09-25", Some("2026-10-10"), Some(RECEIVED))],
        "the override stored {stored:?}"
    );
    Ok(())
}

/// INV-S02, S03, S10 and L16 with Bangladesh documents. Worked by hand at 15%: an invoice of
/// 100.00 is 115.00, a credit note of 40.00 against it 46.00 and a second invoice of 10.00
/// is 11.50, so the receivable control is 80.50 and equals the open items. A bill of 60.00
/// is 69.00 and a purchase credit note of 12.00 is 13.80: the payable control is -55.20.
pub(crate) fn gates_bd() -> Result<(), String> {
    let mut vault = settled()?;
    let (buyer, supplier) = (vault.buyer, vault.supplier);
    let sale = |amount| One {
        kind: SALE,
        who: buyer,
        date: "2026-10-02",
        mode: PriceMode::Exclusive,
        row: ("4000", amount, "bd.s.std", PLAIN),
    };
    let args = one(&mut vault, sale("100.00"))?;
    let invoice = posted(&mut vault.lab, &args, "the invoice")?;
    let args = one(&mut vault, One { date: "2026-10-20", ..sale("10.00") })?;
    let second = posted(&mut vault.lab, &args, "the second invoice")?;
    let args = note(&mut vault, NOTE, buyer, "2026-10-15", invoice.document_id, &[("4000", "40.00", "bd.s.std", PLAIN)])?;
    let credit = posted(&mut vault.lab, &args, "the credit note")?;
    let lab = &vault.lab.lab;
    let control = lab.posting_of(&invoice, "1100")? + lab.posting_of(&second, "1100")? + lab.posting_of(&credit, "1100")?;
    ensure!(control == 8_050, "the receivable control is {control}, not 8050");
    let open = open_sum(&mut vault.lab, OpenItemSide::Receivable)?;
    ensure!(open == 8_050, "the receivable open items are {open}, not 8050");
    let buy = One {
        kind: BILL,
        who: supplier,
        date: "2026-10-05",
        mode: PriceMode::Exclusive,
        row: ("5000", "60.00", "bd.p.std", ATTESTED),
    };
    let args = one(&mut vault, buy)?;
    let bill = posted(&mut vault.lab, &args, "the bill")?;
    let args = note(&mut vault, DocumentType::PurchaseCreditNote, supplier, "2026-10-18", bill.document_id, &[("5000", "12.00", "bd.p.std", PLAIN)])?;
    let credit = posted(&mut vault.lab, &args, "the purchase credit note")?;
    let control = vault.lab.lab.posting_of(&bill, "2000")? + vault.lab.lab.posting_of(&credit, "2000")?;
    ensure!(control == -5_520, "the payable control is {control}, not -5520");
    let open = open_sum(&mut vault.lab, OpenItemSide::Payable)?;
    ensure!(open == 5_520, "the payable open items are {open}, not 5520");
    // INV-S10: the control accounts of a cartridge vault take no manual journal.
    for (debit, credit) in [("1100", "4000"), ("5000", "2000")] {
        let refused = vault.lab.lab.journal("2026-10-25", debit, credit, "100.00", false)?.err();
        ensure!(
            refused.as_deref() == Some("ControlAccountRule"),
            "a manual journal Dr {debit} Cr {credit} ended {refused:?}"
        );
    }
    // INV-L16: the rename is a new version and one master-data row; the earlier ones stay.
    let rows = rename_customer(&mut vault.lab, "Acme Bangladesh Ltd")?;
    ensure!(rows == 1, "renaming the customer wrote {rows} master-data rows");
    let versions = contact_versions(&mut vault.lab)?;
    ensure!(
        versions == json!(["1 Acme Ltd", "2 Acme Ltd", "3 Acme Bangladesh Ltd"]),
        "the customer's versions are {versions}"
    );
    Ok(())
}

/// INV-S01(bd): for every `bd` code, entering the gross of an exclusive document as an
/// inclusive one gives the same net, tax and gross, on two-line documents of `1..=nets`
/// paisa a line. Whole rounding cycles are swept in the cartridge's golden case BD-G07.
pub fn inv_s01_bd(nets: i64) -> Result<(), String> {
    let mut vault = settled()?;
    for code in aurion_cart_bd::modules::v1::tax_codes() {
        let id = code.code.as_str();
        let (kind, account, who, facts) = if code.sales {
            (SALE, "4000", vault.buyer, PLAIN)
        } else {
            (BILL, "5000", vault.supplier, ATTESTED)
        };
        for net in 1..=nets {
            let amount = format!("{}.{:02}", net / 100, net % 100);
            let rows = [(account, amount.as_str(), id, facts), (account, amount.as_str(), id, facts)];
            let args = draft(&mut vault, kind, who, PriceMode::Exclusive, on("2026-10-02")?, &rows)?;
            let (_, exclusive) = vault.lab.preview(&args)?;
            let grosses: Vec<String> = exclusive.lines.iter().map(|line| line.gross.text.clone()).collect();
            let rows = [(account, grosses[0].as_str(), id, facts), (account, grosses[1].as_str(), id, facts)];
            let args = draft(&mut vault, kind, who, PriceMode::Inclusive, on("2026-10-02")?, &rows)?;
            let (_, inclusive) = vault.lab.preview(&args)?;
            ensure!(
                exclusive.net_total == inclusive.net_total
                    && exclusive.tax_total == inclusive.tax_total
                    && exclusive.gross_total == inclusive.gross_total,
                "{id} N={amount}: exclusive {}+{}={} but inclusive {}+{}={}",
                exclusive.net_total.text,
                exclusive.tax_total.text,
                exclusive.gross_total.text,
                inclusive.net_total.text,
                inclusive.tax_total.text,
                inclusive.gross_total.text
            );
        }
    }
    Ok(())
}
