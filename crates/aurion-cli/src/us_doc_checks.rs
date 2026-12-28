//! The checks of S28 on sales and use tax on documents in the United States: a vault created
//! with the signed `us` pack and the signed Texas pack pinned beside it, driven only through
//! `l4.commands.dispatch`. Every expected value is worked by hand from
//! 06_CARTRIDGE_CONTRACT.md (US-G01 to US-G13, G16, G17, as docs/research/US.md corrects
//! them) at the rates of the pack, never from the program's output. Test vaults keep the test
//! base currency; the dollar amounts are entered in it unchanged (both have two minor units).

use aurion_cart_us::{ID, REGISTRATIONS};
use aurion_cart_us_sales::tx;
use aurion_l1_ledger::chart::{TrackingCategory, TrackingInput, TrackingValueId};
use aurion_l1_ledger::posting::{DocumentDates, DocumentId, DocumentType};
use aurion_l2_subledger::documents::{OriginalLineRef, PriceMode, ReferenceDateOverrideInput};
use aurion_l2_subledger::open_items::OpenItemSide;
use aurion_l4_practice::commands::args::{ListTrackingArgs, SaveDocumentDraftArgs, SaveTrackingArgs};
use aurion_l4_practice::commands::{CommandName, InstallPackArgs, PackRef, PinPackSetArgs};
use serde_json::{Value, json};

use crate::ae_checks::{checklist, components, item, posted, trial_balance_of};
use crate::bd_doc_checks::booked;
use crate::compose::FreshLedger;
use crate::de_checks::set_of;
use crate::de_doc_checks::{contact_versions, periods, reference_dates, rename_customer, reproduced};
use crate::period_checks::Lab;
use crate::uk_checks::{UkLab, on, open_sum};
use crate::us_checks::{tx_pack, us_pack};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

pub(crate) type Steps = Vec<(String, Value)>;
type Documents = Vec<(&'static str, DocumentId)>;

/// The line facts of one line: `(tracking category, value)`.
pub(crate) type Facts = &'static [(&'static str, &'static str)];

/// `(account code, amount, pack tax code, line facts)`.
pub(crate) type Row<'a> = (&'a str, &'a str, &'a str, Facts);

pub(crate) const SALE: DocumentType = DocumentType::SalesInvoice;
pub(crate) const BILL: DocumentType = DocumentType::PurchaseBill;

const NOW: &str = "2027-01-15T09:00:00Z";

const MONTHLY: &str = "TX 2026-11-01 open monthly by_place austin=2227016+3227999 navarro=4175009 bandera=4010008";
const REMOTE: &str = "TX 2026-11-01 open quarterly single_local";

const AUSTIN_OUTLET: (&str, &str) = ("us.sales.outlet", "austin");
const AUSTIN: (&str, &str) = ("us.sales.dest", "TX 2227016 3227999");
const WAXAHACHIE: (&str, &str) = ("us.sales.dest", "TX 2070014");

pub(crate) const AT_AUSTIN: Facts = &[AUSTIN_OUTLET];
pub(crate) const CERTIFIED: Facts = &[AUSTIN_OUTLET, ("us.sales.attest", "certificate")];
pub(crate) const TO_AUSTIN: Facts = &[AUSTIN];
const INCLUDED: Facts = &[AUSTIN_OUTLET, ("us.sales.attest", "tax_included")];

/// The tracking values the Owner or a Preparer saves for the places of the cases.
const PLACES: [(&str, &str); 9] = [
    ("us.sales.outlet", "austin"),
    ("us.sales.outlet", "navarro"),
    ("us.sales.outlet", "bandera"),
    ("us.sales.dest", "TX 2227016 3227999"),
    ("us.sales.dest", "TX 2070032 5070513"),
    ("us.sales.dest", "TX 2070014"),
    ("us.sales.dest", "TX 2010017 4010008"),
    ("us.sales.dest", "WA"),
    ("us.sales.dest", "TX 2109064 4109000"),
];

fn categories(lab: &mut UkLab) -> Result<Vec<TrackingCategory>, String> {
    lab.lab.send(CommandName::ListTracking, &ListTrackingArgs {})
}

fn value_id(lab: &mut UkLab, category: &str, value: &str) -> Result<TrackingValueId, String> {
    categories(lab)?
        .iter()
        .find(|have| have.name == category)
        .and_then(|found| found.values.iter().find(|have| have.name == value))
        .map(|have| have.value_id)
        .ok_or_else(|| format!("the book has no value {value} of {category}"))
}

/// A US vault at [`NOW`] with both packs pinned, the monthly registration, the years 2026
/// and 2027 and the places of the cases.
fn settled() -> Result<UkLab, String> {
    settled_of(1)
}

/// [`settled`] with the Texas pack at `module_version`.
pub(crate) fn settled_of(module_version: u64) -> Result<UkLab, String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let us = us_pack(1).write(pack_dir.path(), "us.aurpack").0;
    let texas = tx_pack(1).field("module_version", json!(module_version)).write(pack_dir.path(), "us-sales-tx.aurpack").0;
    let start = "2026-10-01T09:00:00Z".parse().map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[us.as_path(), texas.as_path()], ID)?;
    let mut first = Lab::around(fresh)?;
    let pins = PinPackSetArgs {
        packs: vec![
            PackRef { cartridge_id: ID.to_owned(), pack_version: 1 },
            PackRef { cartridge_id: tx::ID.to_owned(), pack_version: 1 },
        ],
    };
    let outcome = first.outcome(CommandName::PinPackSet, &pins);
    ensure!(outcome == "ok", "the two packs are not pinned: {outcome}");
    let mut lab = UkLab::from_fresh(first.fresh, Box::new(pack_dir), NOW)?;
    register(&mut lab, MONTHLY)?;
    for (start, end) in [("2026-01-01", "2026-12-31"), ("2027-01-01", "2027-12-31")] {
        let outcome = lab.lab.create_year(start, end, false)?;
        ensure!(outcome == "ok", "the year from {start} is refused: {outcome}");
    }
    for (category, value) in PLACES {
        let category_id = categories(&mut lab)?
            .iter()
            .find(|have| have.name == category)
            .map(|have| have.category_id)
            .ok_or_else(|| format!("the vault has no category {category}"))?;
        let saved = lab.lab.outcome(
            CommandName::SaveTracking,
            &SaveTrackingArgs {
                tracking: TrackingInput::Value { value_id: None, category_id, name: value.to_owned(), active: true },
            },
        );
        ensure!(saved == "ok", "{category} {value} is not saved: {saved}");
    }
    Ok(lab)
}

fn register(lab: &mut UkLab, rows: &str) -> Result<(), String> {
    let outcome = set_of(&mut lab.lab, ID, REGISTRATIONS, rows);
    ensure!(outcome == "ok", "the registration is refused: {outcome}");
    Ok(())
}

fn draft(lab: &mut UkLab, kind: DocumentType, mode: PriceMode, dates: DocumentDates, rows: &[Row]) -> Result<SaveDocumentDraftArgs, String> {
    let plain: Vec<(&str, &str, &str)> = rows.iter().map(|row| (row.0, row.1, row.2)).collect();
    let mut args = lab.draft(kind, mode, dates, &plain)?;
    for (line, row) in args.draft.lines.iter_mut().zip(rows) {
        for (category, value) in row.3 {
            line.tracking.push(value_id(lab, category, value)?);
        }
    }
    Ok(args)
}

/// One document of `rows`, without tax in the price.
pub(crate) fn plain(lab: &mut UkLab, kind: DocumentType, date: &str, rows: &[Row]) -> Result<SaveDocumentDraftArgs, String> {
    draft(lab, kind, PriceMode::Exclusive, on(date)?, rows)
}

/// A credit note of 100.00 against line 0 of `original`.
pub(crate) fn credit(lab: &mut UkLab, date: &str, original: DocumentId) -> Result<SaveDocumentDraftArgs, String> {
    let rows: [Row; 1] = [("4000", "100.00", "ustx.s.origin", AT_AUSTIN)];
    let mut args = plain(lab, DocumentType::SalesCreditNote, date, &rows)?;
    if let Some(line) = args.draft.lines.first_mut() {
        line.original_line = Some(OriginalLineRef { document_id: original, line_index: 0 });
    }
    Ok(args)
}

/// A 100.00 sale dated 2026-10-31, before the registration, taxed as of 2026-11-01.
fn overridden(lab: &mut UkLab, reason: &str) -> Result<SaveDocumentDraftArgs, String> {
    let mut args = plain(lab, SALE, "2026-10-31", &[("4000", "100.00", "ustx.s.origin", AT_AUSTIN)])?;
    if let Some(line) = args.draft.lines.first_mut() {
        line.reference_date_override = Some(ReferenceDateOverrideInput {
            date: "2026-11-01".parse().map_err(|error| format!("a date: {error}"))?,
            reason: reason.to_owned(),
        });
    }
    Ok(args)
}

const REASON: &str = "delivered 2026-11-01, after the registration started";

/// Posts `args`, records its components and journal lines as `step` and keeps the document.
fn keep(
    lab: &mut UkLab,
    steps: &mut Steps,
    documents: &mut Documents,
    step: &'static str,
    args: &SaveDocumentDraftArgs,
) -> Result<DocumentId, String> {
    let document = posted(lab, args, step)?.document_id;
    let record = json!({"components": components(lab, document)?, "booked": booked(lab, document)?});
    steps.push((step.to_owned(), record));
    documents.push((step, document));
    Ok(document)
}

fn refuse(lab: &mut UkLab, steps: &mut Steps, step: &str, args: &SaveDocumentDraftArgs) -> Result<(), String> {
    let outcome = lab.try_post(args)?.err().unwrap_or_else(|| "posted".to_owned());
    steps.push((step.to_owned(), json!(outcome)));
    Ok(())
}

/// Every treatment of the module on real documents, recorded in `steps`; the posted documents
/// are returned with their step names. The registration is left at the single local rate.
fn fixture(lab: &mut UkLab, steps: &mut Steps) -> Result<Documents, String> {
    let mut documents = Vec::new();
    const SPLIT_ENNIS: Facts = &[("us.sales.outlet", "navarro"), ("us.sales.dest", "TX 2070032 5070513")];
    const SPLIT_WAXAHACHIE: Facts = &[("us.sales.outlet", "navarro"), WAXAHACHIE];
    const SPLIT_BANDERA: Facts = &[("us.sales.outlet", "bandera"), ("us.sales.dest", "TX 2010017 4010008")];
    const SHIPPED: Facts = &[("us.sales.dest", "WA"), ("us.sales.attest", "shipped_out")];
    const TO_WA: Facts = &[("us.sales.dest", "WA")];
    const SPLIT_WA: Facts = &[AUSTIN_OUTLET, ("us.sales.dest", "WA")];
    const TO_WAXAHACHIE: Facts = &[WAXAHACHIE];
    let origin = |amount| ("4000", amount, "ustx.s.origin", AT_AUSTIN);
    for (step, date, row) in [
        ("US-G17 a sale of 2026-10-31, before the registration", "2026-10-31", origin("100.00")),
        ("US-G17 a sale of 2026-11-01", "2026-11-01", origin("100.00")),
        ("US-G01 250.00 at the Austin outlet", "2026-11-10", origin("250.00")),
    ] {
        let args = plain(lab, SALE, date, &[row])?;
        keep(lab, steps, &mut documents, step, &args)?;
    }
    let args = draft(lab, SALE, PriceMode::Inclusive, on("2026-11-10")?, &[("4000", "20.00", "ustx.s.origin", INCLUDED)])?;
    keep(lab, steps, &mut documents, "US-G02 20.00 with tax, the written statement attested", &args)?;
    let args = draft(lab, SALE, PriceMode::Inclusive, on("2026-11-10")?, &[origin("20.00")])?;
    refuse(lab, steps, "a price with tax and no written statement", &args)?;
    let args = plain(lab, SALE, "2026-11-10", &[origin("500.00"), ("4000", "50.00", "ustx.s.delivery", &[])])?;
    keep(lab, steps, &mut documents, "US-G03 a sofa of 500.00 and its delivery of 50.00", &args)?;
    for (step, row) in [
        ("US-G04 299.99", origin("299.99")),
        ("US-G13 1,000.00 under a certificate", ("4000", "1000.00", "ustx.s.cert", CERTIFIED)),
        ("US-G05 from Navarro County to Ennis: the city tax does not fit, the district's does", ("4000", "1000.00", "ustx.s.split", SPLIT_ENNIS)),
        ("US-G06 from Navarro County to Waxahachie: the city tax does not fit", ("4000", "1000.00", "ustx.s.split", SPLIT_WAXAHACHIE)),
        ("US-G07 from Bandera County to Bandera", ("4000", "1000.00", "ustx.s.split", SPLIT_BANDERA)),
        ("US-G08 shipped into Austin", ("4000", "100.00", "ustx.s.inbound", TO_AUSTIN)),
        ("shipped out of Texas by the seller", ("4000", "500.00", "ustx.s.out", SHIPPED)),
        ("a sale into a state with no registration", ("4000", "100.00", "ustx.s.inbound", TO_WA)),
    ] {
        let args = plain(lab, SALE, "2026-11-10", &[row])?;
        keep(lab, steps, &mut documents, step, &args)?;
    }
    for (step, row) in [
        ("a certificate sale with no certificate attested", ("4000", "1000.00", "ustx.s.cert", AT_AUSTIN)),
        ("a split sale delivered outside Texas", ("4000", "100.00", "ustx.s.split", SPLIT_WA)),
        ("a remote sale with no election of the single local rate", ("4000", "100.00", "ustx.s.remote", &[])),
    ] {
        let args = plain(lab, SALE, "2026-11-10", &[row])?;
        refuse(lab, steps, step, &args)?;
    }
    let original = named(&documents, "US-G01")?;
    let args = credit(lab, "2026-11-20", original)?;
    keep(lab, steps, &mut documents, "a credit note of 100.00 against US-G01", &args)?;
    let args = overridden(lab, REASON)?;
    keep(lab, steps, &mut documents, "a sale of 2026-10-31 taxed as of 2026-11-01, with a reason", &args)?;

    let buy = |amount, code, facts| ("5000", amount, code, facts);
    for (step, row) in [
        ("US-G11 own use of 1,000.00, no tax charged", buy("1000.00", "ustx.p.use", TO_AUSTIN)),
        ("US-G12 a bill of 500.00 charged at 8.25 percent", buy("500.00", "ustx.p.charged", TO_AUSTIN)),
        ("US-G09 200.00, state tax charged, Waxahachie local use tax", buy("200.00", "ustx.p.use_local", TO_WAXAHACHIE)),
        ("a purchase under a certificate given", buy("100.00", "us.p.cert", TO_AUSTIN)),
        ("a purchase with no tax computed and no destination", buy("100.00", "us.p.at_cost", &[])),
    ] {
        let args = plain(lab, BILL, "2026-11-10", &[row])?;
        keep(lab, steps, &mut documents, step, &args)?;
    }

    register(lab, REMOTE)?;
    let remote: [Row; 1] = [("4000", "100.00", "ustx.s.remote", &[])];
    let args = plain(lab, SALE, "2026-12-31", &remote)?;
    keep(lab, steps, &mut documents, "US-G10 an elected remote sale of 2026-12-31", &args)?;
    let args = plain(lab, SALE, "2027-01-01", &remote)?;
    refuse(lab, steps, "US-G10 the same sale on 2027-01-01", &args)?;
    Ok(documents)
}

fn named(documents: &Documents, step: &str) -> Result<DocumentId, String> {
    documents
        .iter()
        .find(|(name, _)| name.starts_with(step))
        .map(|(_, id)| *id)
        .ok_or_else(|| format!("no document {step}"))
}

/// The steps of `s28-us-treatments`.
pub fn treatments() -> Result<Steps, String> {
    let mut lab = settled()?;
    let mut steps = Vec::new();
    let documents = fixture(&mut lab, &mut steps)?;
    let mut held = Vec::new();
    for name in ["US-G01", "a credit note", "US-G11", "US-G12", "US-G10"] {
        held.push(periods(&mut lab, named(&documents, name)?)?);
    }
    steps.push((
        "return periods: US-G01, the credit note, own use, the charged bill, the remote sale".to_owned(),
        json!(held),
    ));
    let early = reference_dates(&mut lab, named(&documents, "a sale of 2026-10-31 taxed")?)?;
    let noted = reference_dates(&mut lab, named(&documents, "a credit note")?)?;
    steps.push(("reference dates: the override and the credit note".to_owned(), json!([early, noted])));
    let view = lab.tax_of(named(&documents, "US-G01")?)?;
    steps.push(("the invoice names its modules".to_owned(), json!(view.module_versions)));
    let balance = trial_balance_of(&mut lab, "2026-11-01", "2026-11-30", &[])?;
    steps.push(("November 2026 trial balance total".to_owned(), balance["total"].clone()));
    let review = item(&checklist(&mut lab, "2026-11")?, "us.use_tax_review", &[]);
    let flagged: Vec<&str> = review["evidence"]
        .as_array()
        .map(|rows| rows.iter().filter_map(|row| row.as_str()?.rsplit(' ').next()).collect())
        .unwrap_or_default();
    steps.push((
        "November checklist: the purchase with no destination is for review".to_owned(),
        json!({"status": review["status"], "amounts": flagged}),
    ));
    Ok(steps)
}

/// The rules of the Texas pack with a state rate of 7% from 2026-12-01 (test data, not law).
fn with_a_new_rate() -> Result<String, String> {
    let start = tx::RULES
        .find(&format!("\"rule_id\": \"{}\"", tx::RATE_STATE))
        .ok_or("the rule is not in the pack")?;
    let end = start + tx::RULES[start..].find("}]}").ok_or("the rule has no end")? + 1;
    let second = r#"{"version": 2, "valid_from": "2026-12-01", "payload": {"rate": "0.07"}, "source": "TEST DATA, not law"}"#;
    Ok(format!("{}, {second}{}", &tx::RULES[..end], &tx::RULES[end..]))
}

/// The steps of `s28-us-recompute`: documents posted under Texas pack 1 keep their amounts and
/// reproduce after the Owner pins a pack 2 whose state rate differs (INV-C03, INV-C04,
/// INV-L16).
pub fn recompute() -> Result<Steps, String> {
    let mut lab = settled()?;
    let mut steps = Vec::new();
    let documents = fixture(&mut lab, &mut Vec::new())?;
    register(&mut lab, MONTHLY)?;
    let before = trial_balance_of(&mut lab, "2026-11-01", "2026-11-30", &[])?;
    rename_customer(&mut lab, "Acme Texas Inc")?;
    steps.push(("the customer is renamed".to_owned(), contact_versions(&mut lab)?));
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = crate::us_checks::tx_pack_with(2, &with_a_new_rate()?).write(folder.path(), "tx-2.aurpack").0;
    let installed = lab.lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: pack.display().to_string() });
    steps.push(("Texas pack 2 is installed".to_owned(), json!(installed)));
    let pinned = lab.lab.outcome(
        CommandName::PinPackSet,
        &PinPackSetArgs { packs: vec![PackRef { cartridge_id: tx::ID.to_owned(), pack_version: 2 }] },
    );
    steps.push(("the Owner pins it".to_owned(), json!(pinned)));
    let same = trial_balance_of(&mut lab, "2026-11-01", "2026-11-30", &[])? == before;
    steps.push(("the November 2026 trial balance is the same after the upgrade (INV-C03)".to_owned(), json!(same)));
    let mut differing = Vec::new();
    for (name, document) in &documents {
        // A document with no tax computed has nothing to recompute.
        if !lab.tax_of(*document)?.components.is_empty() && !lab.reproduce(*document)?.equals_stored {
            differing.push(*name);
        }
    }
    steps.push(("after the upgrade, documents that do not reproduce".to_owned(), json!({"of": documents.len(), "differing": differing})));
    let own_use = named(&documents, "US-G11")?;
    steps.push(("after the upgrade the own-use bill reproduces".to_owned(), reproduced(&mut lab, own_use)?));
    let mut posted_after = Vec::new();
    for (step, date) in [("pack 2: a sale of 2026-11-30 keeps 6.25 percent", "2026-11-30"), ("pack 2: a sale of 2026-12-01", "2026-12-01")] {
        let args = plain(&mut lab, SALE, date, &[("4000", "100.00", "ustx.s.origin", AT_AUSTIN)])?;
        keep(&mut lab, &mut steps, &mut posted_after, step, &args)?;
    }
    let args = credit(&mut lab, "2026-12-02", named(&documents, "US-G01")?)?;
    keep(&mut lab, &mut steps, &mut posted_after, "pack 2: a credit note against US-G01 keeps its rates", &args)?;
    Ok(steps)
}

/// INV-C04 for `us-sales-tx`: every taxed document of the fixture reproduces from the rule
/// versions it stored.
pub(crate) fn c04_us() -> Result<(), String> {
    let mut lab = settled()?;
    for (name, document) in fixture(&mut lab, &mut Vec::new())? {
        if !lab.tax_of(document)?.components.is_empty() {
            ensure!(lab.reproduce(document)?.equals_stored, "{name} does not reproduce");
        }
    }
    Ok(())
}

/// INV-C12 for `us-sales-tx`: an override of the reference date needs a reason, changes
/// nothing when refused, and is stored with the date the cartridge computed.
pub(crate) fn c12_us() -> Result<(), String> {
    let mut lab = settled()?;
    let unreasoned = overridden(&mut lab, "")?;
    let before = lab.lab.digest()?;
    let outcome = lab.try_post(&unreasoned)?.err();
    ensure!(outcome.as_deref() == Some("ReasonRequired"), "an override with no reason ended {outcome:?}");
    ensure!(lab.lab.digest()? == before, "a refused override changed the ledger");
    let args = overridden(&mut lab, REASON)?;
    let document = posted(&mut lab, &args, "the overridden invoice")?.document_id;
    let view = lab.tax_of(document)?;
    let stored: Vec<(&str, Option<&str>, Option<&str>)> = view
        .reference_dates
        .iter()
        .map(|line| (line.reference_date.as_str(), line.computed_date.as_deref(), line.override_reason.as_deref()))
        .collect();
    ensure!(stored == [("2026-11-01", Some("2026-10-31"), Some(REASON))], "the override stored {stored:?}");
    Ok(())
}

/// INV-S02, S03, S10 and L16 with United States documents. Worked by hand at 8.25%: an
/// invoice of 100.00 is 108.25, a credit note of 100.00 against a second invoice of 200.00
/// (216.50) is 108.25, so the receivable control is 216.50. An own-use bill of 60.00 owes the
/// vendor 60.00 and a charged bill of 40.00 owes 43.30: the payable control is -103.30.
pub(crate) fn gates_us() -> Result<(), String> {
    let mut lab = settled()?;
    let sale = |amount| [("4000", amount, "ustx.s.origin", AT_AUSTIN)];
    let args = plain(&mut lab, SALE, "2026-11-02", &sale("200.00"))?;
    let second = posted(&mut lab, &args, "the invoice of 200.00")?;
    let args = plain(&mut lab, SALE, "2026-11-03", &sale("100.00"))?;
    let invoice = posted(&mut lab, &args, "the invoice of 100.00")?;
    let args = credit(&mut lab, "2026-11-15", second.document_id)?;
    let note = posted(&mut lab, &args, "the credit note")?;
    let control = lab.lab.posting_of(&invoice, "1100")? + lab.lab.posting_of(&second, "1100")? + lab.lab.posting_of(&note, "1100")?;
    ensure!(control == 21_650, "the receivable control is {control}, not 21650");
    let open = open_sum(&mut lab, OpenItemSide::Receivable)?;
    ensure!(open == 21_650, "the receivable open items are {open}, not 21650");
    let args = plain(&mut lab, BILL, "2026-11-05", &[("5000", "60.00", "ustx.p.use", TO_AUSTIN)])?;
    let own_use = posted(&mut lab, &args, "the own-use bill")?;
    let args = plain(&mut lab, BILL, "2026-11-05", &[("5000", "40.00", "ustx.p.charged", TO_AUSTIN)])?;
    let charged = posted(&mut lab, &args, "the charged bill")?;
    let control = lab.lab.posting_of(&own_use, "2000")? + lab.lab.posting_of(&charged, "2000")?;
    ensure!(control == -10_330, "the payable control is {control}, not -10330");
    let open = open_sum(&mut lab, OpenItemSide::Payable)?;
    ensure!(open == 10_330, "the payable open items are {open}, not 10330");
    // INV-S10: the control accounts take no manual journal.
    for (debit, credit) in [("1100", "4000"), ("5000", "2000")] {
        let refused = lab.lab.journal("2026-11-20", debit, credit, "100.00", false)?.err();
        ensure!(refused.as_deref() == Some("ControlAccountRule"), "a manual journal Dr {debit} Cr {credit} ended {refused:?}");
    }
    // INV-L16: the rename is a new version and one master-data row; the earlier ones stay.
    let rows = rename_customer(&mut lab, "Acme Texas Inc")?;
    ensure!(rows == 1, "renaming the customer wrote {rows} master-data rows");
    Ok(())
}

/// INV-S01(us-sales-tx): for every code, entering the gross of an exclusive document as an
/// inclusive one gives the same net, tax and gross, on two-line documents of `1..=nets`
/// cents a line. A purchase code whose tax the buyer owes keeps the price as the net.
pub fn inv_s01_us(nets: i64) -> Result<(), String> {
    const SPLIT: Facts = &[("us.sales.outlet", "bandera"), ("us.sales.dest", "TX 2010017 4010008"), ("us.sales.attest", "tax_included")];
    const ORIGIN: Facts = INCLUDED;
    const INBOUND: Facts = &[AUSTIN, ("us.sales.attest", "tax_included")];
    const REMOTE_FACTS: Facts = &[("us.sales.attest", "tax_included")];
    const CERT: Facts = &[AUSTIN_OUTLET, ("us.sales.attest", "certificate")];
    const OUT: Facts = &[("us.sales.dest", "WA"), ("us.sales.attest", "shipped_out")];
    let mut lab = settled()?;
    let codes = aurion_cart_us_sales::modules::v1::tax_codes();
    for code in codes {
        let id = code.code.as_str();
        register(&mut lab, if id == "ustx.s.remote" { REMOTE } else { MONTHLY })?;
        let (kind, account, facts) = match id {
            "ustx.s.split" => (SALE, "4000", SPLIT),
            "ustx.s.inbound" => (SALE, "4000", INBOUND),
            "ustx.s.remote" => (SALE, "4000", REMOTE_FACTS),
            "ustx.s.cert" => (SALE, "4000", CERT),
            "ustx.s.out" => (SALE, "4000", OUT),
            _ if code.sales => (SALE, "4000", ORIGIN),
            _ => (BILL, "5000", TO_AUSTIN),
        };
        for net in 1..=nets {
            let amount = format!("{}.{:02}", net / 100, net % 100);
            // A delivery charge takes the tax of the items it delivers.
            let first = if id == "ustx.s.delivery" { "ustx.s.origin" } else { id };
            let rows = [(account, amount.as_str(), first, facts), (account, amount.as_str(), id, facts)];
            let args = plain(&mut lab, kind, "2026-11-02", &rows)?;
            let (_, exclusive) = lab.preview(&args)?;
            // Self-assessed use tax is beside the price: the gross of such a line is what the
            // vendor is owed.
            let grosses: Vec<String> = exclusive.lines.iter().map(|line| line.gross.text.clone()).collect();
            let rows = [(account, grosses[0].as_str(), first, facts), (account, grosses[1].as_str(), id, facts)];
            let args = draft(&mut lab, kind, PriceMode::Inclusive, on("2026-11-02")?, &rows)?;
            let (_, inclusive) = lab.preview(&args)?;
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
