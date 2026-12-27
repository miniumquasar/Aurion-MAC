//! The checks of S31 on GST on documents: a vault created with a signed `in` pack, driven
//! only through `l4.commands.dispatch`. Every expected value is worked by hand from
//! 06_CARTRIDGE_CONTRACT.md (IN-G05 to IN-G16, IN-G23, IN-G24, IN-G26, as corrected in
//! docs/research/IN.md) in the golden files of the scripts, never from the program's output.
//! Test vaults keep the test base currency; the Indian amounts are entered in it unchanged
//! (both currencies have two minor units).

use aurion_cart_in::{GSTR3B, ID, RULES};
use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::{TrackingCategory, TrackingInput, TrackingValueId};
use aurion_l1_ledger::period::{StatutoryPeriodState, StatutoryPeriodView};
use aurion_l1_ledger::posting::{CommitReceipt, DocumentDates, DocumentId, DocumentType};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, ContactView, OriginalLineRef, PriceMode, ReferenceDateOverrideInput,
};
use aurion_l2_subledger::ids::ContactId;
use aurion_l2_subledger::open_items::OpenItemSide;
use aurion_l4_practice::commands::args::{
    ListContactsArgs, ListStatutoryPeriodsArgs, ListTrackingArgs, SaveContactArgs, SaveDocumentDraftArgs,
    SaveTrackingArgs, TransitionStatutoryPeriodArgs,
};
use aurion_l4_practice::commands::{
    CommandName, InstallPackArgs, ListRuleVersionsArgs, PackRef, PinPackSetArgs, ReturnArgs, ReturnDraftView,
    RuleVersionListView,
};
use serde_json::{Value, json};

use crate::ae_checks::{ae_lab, checklist, components, item, posted, trial_balance_of};
use crate::compose::FreshLedger;
use crate::de_checks::set_of;
use crate::de_doc_checks;
use crate::eu_checks::{eu_lab, eu_pack, install_and_pin};
use crate::fr_checks::fr_lab;
use crate::fr_doc_checks;
use crate::period_checks::Lab;
use crate::de_doc_checks::{contact_versions, dated, periods, reference_dates, rename_customer, reproduced};
use crate::in_checks::{in_pack, in_pack_with};
use crate::s11_checks::{bill as uk_bill, draft_of, module_two_lab, period_of, sale, settlement};
use crate::us_checks::us_lab;
use crate::uk_checks::{UkLab, on, open_sum};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;

/// The line facts of one line: `(tracking category, value)`.
type Facts = &'static [(&'static str, &'static str)];

/// `(account code, amount, pack tax code, line facts)`.
type Row<'a> = (&'a str, &'a str, &'a str, Facts);

const SALE: DocumentType = DocumentType::SalesInvoice;
const BILL: DocumentType = DocumentType::PurchaseBill;

/// The clock of the Indian cases. A posting defines the return periods of the years around
/// today only, so the clock stays near the documents.
const NOW: &str = "2026-06-10T09:00:00Z";

/// The words of the human who overrides a reference date (INV-C12).
const REMOVAL: &str = "goods removed and paid for before the rate change";
const ADVANCE: &str = "advance received 2026-03-28 before the invoice (CGST Act s.13(2))";

/// A registered buyer in Delhi, and a sale to them.
const HOME: Facts = &[("in.recip_state", "07"), ("in.hsn", "8471")];
const SERVICE_HOME: Facts = &[("in.recip_state", "07"), ("in.hsn", "9983")];
const SEEN: Facts = &[("in.itc_2b", "yes")];

struct Parties {
    lab: UkLab,
    buyer: ContactId,
    consumer: ContactId,
    supplier: ContactId,
    abroad: ContactId,
}

/// Saves a contact, new or a new version of `id`, and returns its id.
fn contact(
    lab: &mut UkLab,
    id: Option<ContactId>,
    name: &str,
    country: &str,
    identifier: Option<&str>,
) -> Result<ContactId, String> {
    let _: MasterDataReceipt = lab.lab.send(
        CommandName::SaveContact,
        &SaveContactArgs {
            contact: ContactInput {
                country: Some(country.to_owned()),
                tax_identifier: identifier.map(str::to_owned),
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

/// An Indian vault created at `now` with the signed `in` pack pinned, the test accounts, a
/// registered buyer and supplier in Delhi, a consumer and a supplier abroad. No setting is
/// set.
fn in_vault(now: &str, module: u64) -> Result<Parties, String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = in_pack(1).field("module_version", json!(module)).write(pack_dir.path(), "in.aurpack").0;
    let start = now.parse().map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut lab = UkLab::from_fresh(fresh, Box::new(pack_dir), now)?;
    let (customer, payee) = (lab.customer, lab.supplier);
    let buyer = contact(&mut lab, Some(customer), "Acme Ltd", "IN", Some("07AAAAA0000A1Z5"))?;
    let supplier = contact(&mut lab, Some(payee), "Birch Supplies", "IN", Some("07BBBBB0000B1Z5"))?;
    let consumer = contact(&mut lab, None, "Consumer", "IN", None)?;
    let abroad = contact(&mut lab, None, "Overseas Ltd", "US", None)?;
    Ok(Parties { lab, buyer, consumer, supplier, abroad })
}

fn set(parties: &mut Parties, key: &str, value: &str) -> String {
    set_of(&mut parties.lab.lab, ID, key, value)
}

/// The financial years of the cases. The pack numbers per fiscal year, so a posting needs
/// one.
const YEARS: [(&str, &str); 2] = [("2025-04-01", "2026-03-31"), ("2026-04-01", "2027-03-31")];

/// The fixture vault: registered in Delhi since 2017, up to five crore, both years open.
fn settled(now: &str) -> Result<Parties, String> {
    settled_of(now, 1)
}

/// [`settled`] on the given module version.
fn settled_of(now: &str, module: u64) -> Result<Parties, String> {
    let mut vault = registered_of(now, module)?;
    for (start, end) in YEARS {
        let outcome = vault.lab.lab.create_year(start, end, false)?;
        ensure!(outcome == "ok", "the year {start} is refused: {outcome}");
    }
    Ok(vault)
}

/// [`settled`] with no fiscal year yet.
fn registered(now: &str) -> Result<Parties, String> {
    registered_of(now, 1)
}

fn registered_of(now: &str, module: u64) -> Result<Parties, String> {
    let mut vault = in_vault(now, module)?;
    for (key, value) in [
        ("in.reg_state", "07"),
        ("in.aato_band", "2025-26=le_5cr;2026-27=le_5cr"),
        ("in.gst.reg_from", "2017-07-01"),
    ] {
        let answer = set(&mut vault, key, value);
        ensure!(answer == "ok", "{key} is refused: {answer}");
    }
    Ok(vault)
}

/// The id of the value `value` of the tracking category `category`; a classification code
/// the book does not have yet is created, as its user would.
fn value_id(lab: &mut UkLab, category: &str, value: &str) -> Result<TrackingValueId, String> {
    loop {
        let categories: Vec<TrackingCategory> = lab.lab.send(CommandName::ListTracking, &ListTrackingArgs {})?;
        let found = categories
            .iter()
            .find(|have| have.name == category)
            .ok_or_else(|| format!("the book has no category {category}"))?;
        if let Some(have) = found.values.iter().find(|have| have.name == value) {
            return Ok(have.value_id);
        }
        ensure!(category == "in.hsn", "{category} has no value {value}");
        let _: Value = lab.lab.send(
            CommandName::SaveTracking,
            &SaveTrackingArgs {
                tracking: TrackingInput::Value {
                    value_id: None,
                    category_id: found.category_id,
                    name: value.to_owned(),
                    active: true,
                },
            },
        )?;
    }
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

fn post(vault: &mut Parties, kind: DocumentType, who: ContactId, date: &str, rows: &[Row]) -> Result<CommitReceipt, String> {
    let args = draft(vault, kind, who, PriceMode::Exclusive, on(date)?, rows)?;
    posted(&mut vault.lab, &args, "a document")
}

/// The code a document is refused with, or `posted`.
fn refusal(vault: &mut Parties, kind: DocumentType, who: ContactId, dates: DocumentDates, rows: &[Row]) -> Result<Value, String> {
    let args = draft(vault, kind, who, PriceMode::Exclusive, dates, rows)?;
    Ok(json!(vault.lab.try_post(&args)?.err().unwrap_or_else(|| "posted".to_owned())))
}

/// The journal lines of `document` as `account amount` in minor units, debits positive, by
/// account code.
fn booked(vault: &mut Parties, document: DocumentId) -> Result<Value, String> {
    let id: i64 = document.to_string().parse().map_err(|_| "a document id".to_owned())?;
    let lines: String = vault
        .lab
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

/// A posted document as a golden step: its components and its journal lines.
fn record(vault: &mut Parties, document: DocumentId) -> Result<Value, String> {
    Ok(json!({"components": components(&mut vault.lab, document)?, "booked": booked(vault, document)?}))
}

/// A sales or purchase credit note of `rows` against line 0 of `original`.
fn note(
    vault: &mut Parties,
    kind: DocumentType,
    who: ContactId,
    date: &str,
    original: Option<DocumentId>,
    rows: &[Row],
) -> Result<SaveDocumentDraftArgs, String> {
    let mut args = draft(vault, kind, who, PriceMode::Exclusive, on(date)?, rows)?;
    if let (Some(document_id), Some(line)) = (original, args.draft.lines.first_mut()) {
        line.original_line = Some(OriginalLineRef { document_id, line_index: 0 });
    }
    Ok(args)
}

/// The fixture month, April 2026: every treatment a month of this module can hold. Each
/// document is recorded as a step and returned with its step's name.
fn fixture_month(vault: &mut Parties, steps: &mut Steps) -> Result<Vec<(&'static str, DocumentId)>, String> {
    let mut documents = Vec::new();
    let (buyer, consumer, supplier, abroad) = (vault.buyer, vault.consumer, vault.supplier, vault.abroad);
    let sales: [(&str, ContactId, Vec<Row>); 9] = [
        ("IN-G05 goods, Schedule II, intra-State", buyer, vec![("4000", "1000.00", "in.s.sch2", HOME)]),
        (
            "IN-G06 shipped to another State",
            buyer,
            vec![("4000", "1000.00", "in.s.sch2", &[("in.recip_state", "07"), ("in.ship_to", "04"), ("in.hsn", "8471")])],
        ),
        (
            "IN-G06 billed to, shipped to",
            buyer,
            vec![(
                "4000",
                "1000.00",
                "in.s.sch2",
                &[("in.recip_state", "07"), ("in.ship_to", "04"), ("in.btst", "yes"), ("in.hsn", "8471")],
            )],
        ),
        (
            "IN-G06 an unregistered buyer, another ship-to",
            consumer,
            vec![("4000", "1000.00", "in.s.sch2", &[("in.recip_state", "07"), ("in.ship_to", "04")])],
        ),
        (
            "an unregistered buyer in Chandigarh",
            consumer,
            vec![("4000", "1000.00", "in.s.sch2", &[("in.recip_state", "04"), ("in.pos", "04")])],
        ),
        (
            "IN-G07 a service to a registered buyer in Chandigarh",
            buyer,
            vec![("4000", "1000.00", "in.s.srv.18", &[("in.recip_state", "04"), ("in.hsn", "9983")])],
        ),
        ("a 5% service, intra-State", buyer, vec![("4000", "1000.00", "in.s.srv.5", SERVICE_HOME)]),
        (
            "zero-rated, nil-rated and exempt",
            buyer,
            vec![("4000", "500.00", "in.s.zero", HOME), ("4000", "500.00", "in.s.nil", HOME), ("4000", "500.00", "in.s.ex", HOME)],
        ),
        (
            "Schedules I to VI",
            buyer,
            ["in.s.sch1", "in.s.sch2", "in.s.sch3", "in.s.sch4", "in.s.sch5", "in.s.sch6"]
                .into_iter()
                .map(|code| ("4000", "1000.00", code, HOME))
                .collect(),
        ),
    ];
    for (name, who, rows) in sales {
        let document = post(vault, SALE, who, "2026-04-02", &rows)?.document_id;
        steps.push((name.to_owned(), record(vault, document)?));
        documents.push((name, document));
    }
    let purchases: [(&str, ContactId, Row); 7] = [
        ("an intra-State bill", supplier, ("5000", "1000.00", "in.p.intra.sch2", SEEN)),
        ("an inter-State bill", supplier, ("5000", "1000.00", "in.p.inter.sch2", SEEN)),
        ("IN-G10 a five-seat car", supplier, ("5000", "1000.00", "in.p.blk.intra.sch2", &[])),
        ("IN-G09 a service from abroad", abroad, ("5000", "100000.00", "in.p.rc.imp.srv.18", &[])),
        ("a notified supply, intra-State", supplier, ("5000", "1000.00", "in.p.rc.dom.intra.srv.5", &[])),
        ("a notified supply, inter-State", supplier, ("5000", "1000.00", "in.p.rc.dom.inter.sch2", &[])),
        ("an untaxed bill", supplier, ("5000", "500.00", "in.p.nil", &[])),
    ];
    for (name, who, row) in purchases {
        let document = post(vault, BILL, who, "2026-04-03", &[row])?.document_id;
        steps.push((name.to_owned(), record(vault, document)?));
        documents.push((name, document));
    }
    for (name, kind, who, row) in [
        ("money spent, price with tax", DocumentType::BankSpend, supplier, ("5000", "1180.00", "in.p.intra.sch2", SEEN)),
        (
            "money received, price with tax",
            DocumentType::BankReceive,
            buyer,
            ("4000", "1180.00", "in.s.srv.18", SERVICE_HOME),
        ),
    ] {
        let args = draft(vault, kind, who, PriceMode::Inclusive, on("2026-04-06")?, &[row])?;
        let document = posted(&mut vault.lab, &args, name)?.document_id;
        steps.push((name.to_owned(), record(vault, document)?));
        documents.push((name, document));
    }
    Ok(documents)
}

fn totals(vault: &mut Parties, mode: PriceMode, row: Row) -> Result<Value, String> {
    let buyer = vault.buyer;
    let args = draft(vault, SALE, buyer, mode, on("2026-04-07")?, &[row])?;
    let (_, preview) = vault.lab.preview(&args)?;
    Ok(json!({"net": preview.net_total.text, "tax": preview.tax_total.text, "gross": preview.gross_total.text}))
}

/// The steps of `s31-in-treatments`, as `(step, result)`.
pub fn treatments() -> Result<Steps, String> {
    let mut vault = in_vault(NOW, 1)?;
    for (start, end) in YEARS {
        vault.lab.lab.create_year(start, end, false)?;
    }
    let mut steps = Vec::new();
    let (buyer, consumer, supplier, abroad) = (vault.buyer, vault.consumer, vault.supplier, vault.abroad);
    let april = on("2026-04-02")?;
    let plain: [Row; 1] = [("4000", "100.00", "in.s.sch2", HOME)];
    steps.push(("a sale before any setting".to_owned(), refusal(&mut vault, SALE, buyer, april, &plain)?));
    for (key, value) in [("in.reg_state", "07"), ("in.aato_band", "2025-26=le_5cr;2026-27=le_5cr")] {
        steps.push((format!("Owner sets {key} = {value}"), json!(set(&mut vault, key, value))));
    }
    steps.push(("a sale before the registration starts".to_owned(), refusal(&mut vault, SALE, buyer, april, &plain)?));
    steps.push(("Owner sets in.gst.reg_from = 2017-07-01".to_owned(), json!(set(&mut vault, "in.gst.reg_from", "2017-07-01"))));
    let documents = fixture_month(&mut vault, &mut steps)?;
    // Every component is traceable: the module that decided and the source of the version.
    let view = vault.lab.tax_of(documents[0].1)?;
    let list: RuleVersionListView = vault.lab.lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs { rule_id: "in.cgst.sch2".to_owned() },
    )?;
    steps.push((
        "the IN-G05 invoice names its module and the source of its central rate".to_owned(),
        json!({
            "module_versions": view.module_versions,
            "source_is_the_notification": list.versions.iter().any(|v| v.version == 1 && v.source.contains("Notification 09/2025-Central Tax (Rate)")),
        }),
    ));
    let month = trial_balance_of(&mut vault.lab, "2026-04-01", "2026-04-30", &[])?;
    steps.push(("April 2026 trial balance total".to_owned(), month["total"].clone()));
    for (name, document) in &documents {
        steps.push((format!("{name}: return"), periods(&mut vault.lab, *document)?));
    }
    let mut equal = Vec::new();
    for (name, document) in &documents {
        if !vault.lab.reproduce(*document)?.equals_stored {
            equal.push(*name);
        }
    }
    steps.push(("documents of the month that do not reproduce".to_owned(), json!(equal)));

    // What is refused, and the human's entries.
    for (name, kind, who, row) in [
        ("an unregistered inter-State sale with no place entered", SALE, consumer, ("4000", "100.00", "in.s.sch2", &[("in.recip_state", "04")] as Facts)),
        ("Schedule VII in April 2026", SALE, buyer, ("4000", "100.00", "in.s.sch7", HOME)),
        ("a taxed sale to a contact abroad", SALE, abroad, ("4000", "100.00", "in.s.sch2", HOME)),
        ("a registered buyer and no classification code", SALE, buyer, ("4000", "100.00", "in.s.sch2", &[("in.recip_state", "07")] as Facts)),
        ("a bill not seen in GSTR-2B", BILL, supplier, ("5000", "100.00", "in.p.intra.sch2", &[] as Facts)),
        ("an import of a service from a supplier in India", BILL, supplier, ("5000", "100.00", "in.p.rc.imp.srv.18", &[] as Facts)),
        (
            "IN-G08 an entered place that differs, not marked human",
            SALE,
            buyer,
            ("4000", "1000.00", "in.s.sch2", &[("in.recip_state", "07"), ("in.pos", "04"), ("in.pos_src", "derived"), ("in.hsn", "8471")] as Facts),
        ),
    ] {
        let answer = refusal(&mut vault, kind, who, april, &[row])?;
        steps.push((name.to_owned(), answer));
    }
    let human: [Row; 1] = [(
        "4000",
        "1000.00",
        "in.s.sch2",
        &[("in.recip_state", "07"), ("in.pos", "04"), ("in.pos_src", "human"), ("in.hsn", "8471")],
    )];
    let chosen = post(&mut vault, SALE, buyer, "2026-04-07", &human)?.document_id;
    steps.push(("IN-G08 the place marked human".to_owned(), record(&mut vault, chosen)?));

    let gross: Row = ("4000", "1180.00", "in.s.sch2", HOME);
    steps.push(("IN-G11 a price of 1,180.00 that includes tax".to_owned(), totals(&mut vault, PriceMode::Inclusive, gross)?));
    for amount in ["1006.00", "1005.00"] {
        let document = post(&mut vault, SALE, buyer, "2026-04-07", &[("4000", amount, "in.s.sch2", HOME)])?.document_id;
        steps.push((format!("IN-G23 net {amount}: the document"), record(&mut vault, document)?));
        steps.push((format!("IN-G23 net {amount}: totals"), totals(&mut vault, PriceMode::Exclusive, ("4000", amount, "in.s.sch2", HOME))?));
    }

    // IN-G03: the digits of the classification code follow the band of the invoice's year.
    for (band, code, facts) in [
        ("gt_5cr", "4 digits", HOME),
        ("gt_5cr", "6 digits", &[("in.recip_state", "07"), ("in.hsn", "847130")] as Facts),
    ] {
        let value = format!("2025-26=le_5cr;2026-27={band}");
        let answer = set(&mut vault, "in.aato_band", &value);
        ensure!(answer == "ok", "the band is refused: {answer}");
        let outcome = refusal(&mut vault, SALE, buyer, april, &[("4000", "100.00", "in.s.sch2", facts)])?;
        steps.push((format!("IN-G03 {band} with {code}"), outcome));
    }

    steps.extend(credit_notes()?);
    steps.extend(cutoffs()?);
    steps.extend(straddle_and_advance()?);
    Ok(steps)
}

/// Credit notes of net 100.00 dated 2026-05-05 against April documents, and IN-G13.
fn credit_notes() -> Result<Steps, String> {
    let mut vault = settled(NOW)?;
    let mut steps = Vec::new();
    let (buyer, supplier) = (vault.buyer, vault.supplier);
    let sale = post(&mut vault, SALE, buyer, "2026-04-02", &[("4000", "1000.00", "in.s.sch2", HOME)])?.document_id;
    let bill = post(&mut vault, BILL, supplier, "2026-04-03", &[("5000", "1000.00", "in.p.intra.sch2", SEEN)])?.document_id;
    let credit = DocumentType::SalesCreditNote;
    let reversed: Row = ("4000", "100.00", "in.s.sch2", &[("in.recip_state", "07"), ("in.cn_rev", "yes")]);
    let unattested: Row = ("4000", "100.00", "in.s.sch2", &[("in.recip_state", "07")]);
    for (name, original, row) in [
        ("a credit note with no reversal attested", Some(sale), unattested),
        ("a credit note that names no invoice", None, reversed),
    ] {
        let args = note(&mut vault, credit, buyer, "2026-05-05", original, &[row])?;
        let outcome = vault.lab.try_post(&args)?.err().unwrap_or_else(|| "posted".to_owned());
        steps.push((name.to_owned(), json!(outcome)));
    }
    for (name, kind, who, original, row) in [
        ("sales credit note of 2026-05-05", credit, buyer, sale, reversed),
        (
            "purchase credit note of 2026-05-05",
            DocumentType::PurchaseCreditNote,
            supplier,
            bill,
            ("5000", "100.00", "in.p.intra.sch2", &[] as Facts),
        ),
    ] {
        let args = note(&mut vault, kind, who, "2026-05-05", Some(original), &[row])?;
        let document = posted(&mut vault.lab, &args, name)?.document_id;
        steps.push((name.to_owned(), record(&mut vault, document)?));
        steps.push((format!("{name}: return"), periods(&mut vault.lab, document)?));
    }
    // IN-G13: from 2025-10-01 a registered recipient must have reversed the credit.
    let early = post(&mut vault, SALE, buyer, "2025-09-25", &[("4000", "1000.00", "in.s.sch2", HOME)])?.document_id;
    for (answer, facts) in [
        ("no", &[("in.recip_state", "07"), ("in.cn_rev", "no")] as Facts),
        ("yes", &[("in.recip_state", "07"), ("in.cn_rev", "yes")] as Facts),
    ] {
        let args = note(&mut vault, credit, buyer, "2025-10-01", Some(early), &[("4000", "100.00", "in.s.sch2", facts)])?;
        let outcome = vault.lab.try_post(&args)?.map_or_else(|code| code, |_| "posted".to_owned());
        steps.push((format!("IN-G13 a credit note of 2025-10-01, in.cn_rev {answer}"), json!(outcome)));
    }
    Ok(steps)
}

/// IN-G12 and IN-G14: the cut-off, the earlier of 30 November and the annual return.
fn cutoffs() -> Result<Steps, String> {
    let mut vault = settled(NOW)?;
    let mut steps = Vec::new();
    let (buyer, supplier) = (vault.buyer, vault.supplier);
    let sale = post(&mut vault, SALE, buyer, "2026-03-10", &[("4000", "1000.00", "in.s.sch2", HOME)])?.document_id;
    let row: Row = ("4000", "100.00", "in.s.sch2", &[("in.recip_state", "07"), ("in.cn_rev", "yes")]);
    let bought: [Row; 1] = [("5000", "1000.00", "in.p.intra.sch2", SEEN)];
    let credit = |vault: &mut Parties, date: &str| -> Result<Value, String> {
        let args = note(vault, DocumentType::SalesCreditNote, buyer, date, Some(sale), &[row])?;
        Ok(json!(vault.lab.try_post(&args)?.map_or_else(|code| code, |_| "posted".to_owned())))
    };
    let booked_on = |date: &str| dated(date, Some("2026-03-10"), None, None);
    steps.push(("IN-G12 a credit note of 2026-12-01 for a 2025-26 invoice".to_owned(), credit(&mut vault, "2026-12-01")?));
    steps.push((
        "IN-G14 a bill of 2026-03-10 booked 2026-12-01".to_owned(),
        refusal(&mut vault, BILL, supplier, booked_on("2026-12-01")?, &bought)?,
    ));
    steps.push((
        "Owner sets in.gst.annual_return_on = 2025-26=2026-10-15".to_owned(),
        json!(set(&mut vault, "in.gst.annual_return_on", "2025-26=2026-10-15")),
    ));
    steps.push(("IN-G12 a credit note of 2026-11-01 after that return".to_owned(), credit(&mut vault, "2026-11-01")?));
    steps.push((
        "IN-G14 the bill booked 2026-11-01".to_owned(),
        refusal(&mut vault, BILL, supplier, booked_on("2026-11-01")?, &bought)?,
    ));
    let args = draft(&mut vault, BILL, supplier, PriceMode::Exclusive, booked_on("2026-10-14")?, &bought)?;
    let document = posted(&mut vault.lab, &args, "the bill booked in time")?.document_id;
    steps.push(("IN-G14 the bill booked 2026-10-14".to_owned(), record(&mut vault, document)?));
    Ok(steps)
}

/// The draft of IN-G15, Schedule VII goods supplied 2026-01-30 and invoiced 2026-02-02,
/// overridden to the day of supply with `reason`.
fn removal(vault: &mut Parties, reason: Option<&str>) -> Result<SaveDocumentDraftArgs, String> {
    let buyer = vault.buyer;
    let dates = dated("2026-02-02", Some("2026-02-02"), Some("2026-01-30"), None)?;
    let mut args = draft(vault, SALE, buyer, PriceMode::Exclusive, dates, &[("4000", "1000.00", "in.s.sch7", HOME)])?;
    if let (Some(reason), Some(line)) = (reason, args.draft.lines.first_mut()) {
        line.reference_date_override = Some(ReferenceDateOverrideInput {
            date: "2026-01-30".parse().map_err(|error| format!("a date: {error}"))?,
            reason: reason.to_owned(),
        });
    }
    Ok(args)
}

/// The reference date, the computed date and the reason each line of `document` stored.
fn overridden(vault: &mut Parties, document: DocumentId) -> Result<Value, String> {
    let view = vault.lab.tax_of(document)?;
    Ok(json!(view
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
        .collect::<Vec<String>>()))
}

/// IN-G15, IN-G24 (rewritten as a service, IN.md) and IN-G16.
fn straddle_and_advance() -> Result<Steps, String> {
    let mut vault = settled(NOW)?;
    let mut steps = Vec::new();
    let (buyer, supplier) = (vault.buyer, vault.supplier);
    for (name, reason) in [
        ("IN-G15 across the end of Schedule VII, no override", None),
        ("IN-G15 an override with no reason", Some("")),
    ] {
        let args = removal(&mut vault, reason)?;
        let outcome = vault.lab.try_post(&args)?.map_or_else(|code| code, |_| "posted".to_owned());
        steps.push((name.to_owned(), json!(outcome)));
    }
    let args = removal(&mut vault, Some(REMOVAL))?;
    let goods = posted(&mut vault.lab, &args, "the overridden invoice")?.document_id;
    steps.push(("IN-G15 overridden to the day of supply".to_owned(), record(&mut vault, goods)?));
    steps.push(("IN-G15 the stored dates".to_owned(), overridden(&mut vault, goods)?));
    steps.push(("IN-G15 return".to_owned(), periods(&mut vault.lab, goods)?));

    // An advance of 2026-03-28 for a service invoiced 2026-04-05.
    settlement(&mut vault.lab, DocumentType::CustomerReceipt, "2026-03-28", "1180.00")?;
    let row: [Row; 1] = [("4000", "1000.00", "in.s.srv.18", SERVICE_HOME)];
    let mut args = draft(&mut vault, SALE, buyer, PriceMode::Exclusive, on("2026-04-05")?, &row)?;
    let (_, preview) = vault.lab.preview(&args)?;
    steps.push(("IN-G24 the computed reference date".to_owned(), json!(preview.lines[0].reference_date)));
    if let Some(line) = args.draft.lines.first_mut() {
        line.reference_date_override = Some(ReferenceDateOverrideInput {
            date: "2026-03-28".parse().map_err(|error| format!("a date: {error}"))?,
            reason: ADVANCE.to_owned(),
        });
    }
    let service = posted(&mut vault.lab, &args, "the advance's invoice")?.document_id;
    steps.push(("IN-G24 the stored dates".to_owned(), overridden(&mut vault, service)?));
    steps.push(("IN-G24 return".to_owned(), periods(&mut vault.lab, service)?));

    // IN-G16: a bill of 2025-10-01 still unpaid at the end of April 2026.
    let old = post(&mut vault, BILL, supplier, "2025-10-01", &[("5000", "100.00", "in.p.intra.sch2", SEEN)])?;
    let label = format!("{}-{}", old.journal_code, old.number);
    let march = checklist(&mut vault.lab, "2026-03")?;
    let receipts = item(&march, "unallocated_receipts_payments", &[]);
    steps.push((
        "IN-G24 March checklist: the receipt with no invoice".to_owned(),
        json!({
            "status": receipts["status"],
            "names_the_service_rule": receipts["evidence"][0].as_str().is_some_and(|row| row.contains("s.13(2)")),
        }),
    ));
    let april = checklist(&mut vault.lab, "2026-04")?;
    steps.push((
        "IN-G16 April checklist: bills past 180 days".to_owned(),
        item(&april, "in.unpaid_bill", &[(label, "the bill of 2025")]),
    ));
    Ok(steps)
}

/// The steps of `s31-in-numbering` (IN-G26, INV-L09 across the change of financial year).
pub fn numbering() -> Result<Steps, String> {
    let mut vault = registered(NOW)?;
    let mut steps = Vec::new();
    let buyer = vault.buyer;
    for (start, end) in YEARS {
        steps.push((format!("the financial year {start} to {end}"), json!(vault.lab.lab.create_year(start, end, false)?)));
    }
    let row: [Row; 1] = [("4000", "100.00", "in.s.sch2", HOME)];
    let mut numbers = Vec::new();
    for date in ["2026-03-30", "2026-03-31", "2026-04-01", "2026-04-02", "2026-03-29"] {
        let receipt = post(&mut vault, SALE, buyer, date, &row)?;
        let number = format!("{}/{}/{}", receipt.journal_code, receipt.number_prefix.unwrap_or_default(), receipt.number);
        steps.push((format!("an invoice dated {date}"), json!(number)));
        numbers.push(number);
        if date == "2026-04-01" {
            // A refused document takes no number.
            let refused = refusal(&mut vault, SALE, buyer, on("2026-04-01")?, &[("4000", "100.00", "in.s.sch7", HOME)])?;
            steps.push(("a refused invoice between".to_owned(), refused));
        }
    }
    let longest = numbers.iter().map(String::len).max().unwrap_or(0);
    numbers.sort_unstable();
    numbers.dedup();
    steps.push(("distinct numbers, and no more than 16 characters".to_owned(), json!([numbers.len(), longest <= 16])));
    Ok(steps)
}

/// The rules of the pack with a second Schedule II central rate from 2026-05-01 (test data,
/// not law).
fn with_a_new_rate() -> Result<String, String> {
    let start = RULES.find("\"rule_id\": \"in.cgst.sch2\"").ok_or("the rule is not in the pack")?;
    let end = start + RULES[start..].find("\n  ]},").ok_or("the rule has no end")?;
    let second = r#"{"version": 2, "valid_from": "2026-05-01", "payload": {"rate": "0.10"}, "source": "TEST DATA, not law"}"#;
    Ok(format!("{},\n    {second}{}", &RULES[..end], &RULES[end..]))
}

/// The steps of `s31-in-recompute`: documents posted under pack 1 keep their amounts and
/// reproduce after the Owner pins a pack 2 whose central rate differs (INV-C03, INV-C04,
/// INV-L16).
pub fn recompute() -> Result<Steps, String> {
    let mut vault = settled(NOW)?;
    let mut steps = Vec::new();
    let documents = fixture_month(&mut vault, &mut Vec::new())?;
    let buyer = vault.buyer;
    let row: [Row; 1] = [("4000", "100.00", "in.s.sch2", HOME)];
    let april = post(&mut vault, SALE, buyer, "2026-04-02", &row)?.document_id;
    steps.push(("pack 1: an invoice dated 2026-04-02".to_owned(), record(&mut vault, april)?));
    let before = trial_balance_of(&mut vault.lab, "2026-04-01", "2026-04-30", &[])?;
    // The buyer keeps their State and identifier under the new name.
    contact(&mut vault.lab, Some(buyer), "Acme India Pvt Ltd", "IN", Some("07AAAAA0000A1Z5"))?;
    steps.push(("the customer is renamed".to_owned(), contact_versions(&mut vault.lab)?));
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = in_pack_with(2, &with_a_new_rate()?).write(folder.path(), "in-2.aurpack").0;
    let installed = vault.lab.lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: pack.display().to_string() });
    steps.push(("pack 2 is installed".to_owned(), json!(installed)));
    let pinned = vault.lab.lab.outcome(
        CommandName::PinPackSet,
        &PinPackSetArgs {
            packs: vec![PackRef { cartridge_id: ID.to_owned(), pack_version: 2 }],
        },
    );
    steps.push(("the Owner pins pack 2".to_owned(), json!(pinned)));
    let same = trial_balance_of(&mut vault.lab, "2026-04-01", "2026-04-30", &[])? == before;
    steps.push(("the April 2026 trial balance is the same after the upgrade (INV-C03)".to_owned(), json!(same)));
    let mut differing = Vec::new();
    for (name, document) in &documents {
        if !vault.lab.reproduce(*document)?.equals_stored {
            differing.push(*name);
        }
    }
    steps.push((
        "after the upgrade, documents of the month that do not reproduce".to_owned(),
        json!({"of": documents.len(), "differing": differing}),
    ));
    steps.push(("after the upgrade the invoice reproduces".to_owned(), reproduced(&mut vault.lab, april)?));
    // Sold 2026-04-28, invoiced 2026-05-06: two central rates, so a person says which day.
    let across = dated("2026-05-06", Some("2026-05-06"), Some("2026-04-28"), None)?;
    steps.push(("pack 2: supplied before the change, invoiced after it".to_owned(), refusal(&mut vault, SALE, buyer, across, &row)?));
    let later = post(&mut vault, SALE, buyer, "2026-05-06", &row)?.document_id;
    steps.push(("pack 2: an invoice dated 2026-05-06".to_owned(), record(&mut vault, later)?));
    Ok(steps)
}

/// INV-C04 for `in`: every document of the fixture month reproduces from the rule versions
/// it stored.
pub(crate) fn c04_in() -> Result<(), String> {
    let mut vault = settled(NOW)?;
    for (name, document) in fixture_month(&mut vault, &mut Vec::new())? {
        ensure!(vault.lab.reproduce(document)?.equals_stored, "{name} does not reproduce");
    }
    Ok(())
}

/// INV-C12 for `in`: an override of the reference date needs a reason, changes nothing when
/// refused, and is stored with the date the cartridge computed.
pub(crate) fn c12_in() -> Result<(), String> {
    let mut vault = settled(NOW)?;
    let unreasoned = removal(&mut vault, Some(""))?;
    let before = vault.lab.lab.digest()?;
    let outcome = vault.lab.try_post(&unreasoned)?.err();
    ensure!(outcome.as_deref() == Some("ReasonRequired"), "an override with no reason ended {outcome:?}");
    ensure!(vault.lab.lab.digest()? == before, "a refused override changed the ledger");
    let args = removal(&mut vault, Some(REMOVAL))?;
    let document = posted(&mut vault.lab, &args, "the overridden invoice")?.document_id;
    let stored = overridden(&mut vault, document)?;
    let expected = json!([format!("2026-01-30 computed 2026-01-30 reason {REMOVAL}")]);
    ensure!(stored == expected, "the override stored {stored}");
    ensure!(reference_dates(&mut vault.lab, document)? == json!(["2026-01-30"]), "the reference date is not stored");
    Ok(())
}

/// INV-S02, S03, S10 and L16 with Indian documents. Worked by hand at 9% + 9%: an invoice
/// of 100.00 is 118.00, a credit note of 40.00 against it 47.20 and a second invoice of
/// 10.00 is 11.80, so the receivable control is 82.60 and equals the open items. A bill of
/// 60.00 is 70.80 and a purchase credit note of 12.00 is 14.16: the payable control is
/// -56.64.
pub(crate) fn gates_in() -> Result<(), String> {
    let mut vault = settled(NOW)?;
    let (buyer, supplier) = (vault.buyer, vault.supplier);
    let reversed: Facts = &[("in.recip_state", "07"), ("in.cn_rev", "yes"), ("in.hsn", "8471")];
    let invoice = post(&mut vault, SALE, buyer, "2026-04-02", &[("4000", "100.00", "in.s.sch2", HOME)])?;
    let second = post(&mut vault, SALE, buyer, "2026-04-20", &[("4000", "10.00", "in.s.sch2", HOME)])?;
    let args = note(&mut vault, DocumentType::SalesCreditNote, buyer, "2026-04-15", Some(invoice.document_id), &[("4000", "40.00", "in.s.sch2", reversed)])?;
    let credit = posted(&mut vault.lab, &args, "the credit note")?;
    let lab = &vault.lab.lab;
    let control = lab.posting_of(&invoice, "1100")? + lab.posting_of(&second, "1100")? + lab.posting_of(&credit, "1100")?;
    ensure!(control == 8_260, "the receivable control is {control}, not 8260");
    let open = open_sum(&mut vault.lab, OpenItemSide::Receivable)?;
    ensure!(open == 8_260, "the receivable open items are {open}, not 8260");
    let bill = post(&mut vault, BILL, supplier, "2026-04-05", &[("5000", "60.00", "in.p.intra.sch2", SEEN)])?;
    let args = note(&mut vault, DocumentType::PurchaseCreditNote, supplier, "2026-04-18", Some(bill.document_id), &[("5000", "12.00", "in.p.intra.sch2", &[])])?;
    let credit = posted(&mut vault.lab, &args, "the purchase credit note")?;
    let control = vault.lab.lab.posting_of(&bill, "2000")? + vault.lab.lab.posting_of(&credit, "2000")?;
    ensure!(control == -5_664, "the payable control is {control}, not -5664");
    let open = open_sum(&mut vault.lab, OpenItemSide::Payable)?;
    ensure!(open == 5_664, "the payable open items are {open}, not 5664");
    // INV-S10: the control accounts of a cartridge vault take no manual journal.
    for (debit, credit) in [("1100", "4000"), ("5000", "2000")] {
        let refused = vault.lab.lab.journal("2026-04-25", debit, credit, "100.00", false)?.err();
        ensure!(
            refused.as_deref() == Some("ControlAccountRule"),
            "a manual journal Dr {debit} Cr {credit} ended {refused:?}"
        );
    }
    // INV-L16: the rename is a new version and one master-data row; the earlier ones stay.
    let rows = rename_customer(&mut vault.lab, "Acme India Pvt Ltd")?;
    ensure!(rows == 1, "renaming the customer wrote {rows} master-data rows");
    let versions = contact_versions(&mut vault.lab)?;
    ensure!(
        versions == json!(["1 Acme Ltd", "2 Acme Ltd", "3 Acme India Pvt Ltd"]),
        "the customer's versions are {versions}"
    );
    Ok(())
}

/// INV-S01(in): for every `in` code, entering the gross of an exclusive document as an
/// inclusive one gives the same net, tax and gross, on two-line documents of `1..=nets`
/// cents a line. Schedule VII is swept in January 2026, while it was in force. The whole
/// rounding cycle of every rate is swept in the cartridge's own golden case IN-G11.
pub fn inv_s01_in(nets: i64) -> Result<(), String> {
    let mut vault = settled(NOW)?;
    for code in aurion_cart_in::modules::v1::tax_codes() {
        let id = code.code.as_str();
        let (kind, account, who) = if code.sales {
            (SALE, "4000", vault.buyer)
        } else if id.starts_with("in.p.rc.imp") {
            (BILL, "5000", vault.abroad)
        } else {
            (BILL, "5000", vault.supplier)
        };
        let facts: Facts = if code.sales { HOME } else { SEEN };
        let date = if id.ends_with("sch7") { "2026-01-15" } else { "2026-04-02" };
        for net in 1..=nets {
            let amount = format!("{}.{:02}", net / 100, net % 100);
            let rows = [(account, amount.as_str(), id, facts), (account, amount.as_str(), id, facts)];
            let args = draft(&mut vault, kind, who, PriceMode::Exclusive, on(date)?, &rows)?;
            let (_, exclusive) = vault.lab.preview(&args)?;
            let grosses: Vec<String> = exclusive.lines.iter().map(|line| line.gross.text.clone()).collect();
            let rows = [(account, grosses[0].as_str(), id, facts), (account, grosses[1].as_str(), id, facts)];
            let args = draft(&mut vault, kind, who, PriceMode::Inclusive, on(date)?, &rows)?;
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

// The GSTR-3B draft (S32), on module version 2.

/// The return period of `code` (`2026-04`).
fn gstr3b_period(vault: &mut Parties, code: &str) -> Result<ReturnArgs, String> {
    let views: Vec<StatutoryPeriodView> = vault.lab.lab.send(
        CommandName::ListStatutoryPeriods,
        &ListStatutoryPeriodsArgs {
            obligation: Some(GSTR3B.to_owned()),
            containing: Some(format!("{code}-15").parse().map_err(|error| format!("a date: {error}"))?),
            state: None,
        },
    )?;
    let view = views.first().ok_or_else(|| format!("no return period {code}"))?;
    Ok(ReturnArgs { statutory_period_id: view.statutory_period_id.to_string() })
}

fn return_draft(vault: &mut Parties, code: &str) -> Result<ReturnDraftView, String> {
    let args = gstr3b_period(vault, code)?;
    vault.lab.lab.send(CommandName::GetReturnDraft, &args)
}

/// `box amount` of every box shown.
fn boxes(draft: &ReturnDraftView, rows: &[&str]) -> Vec<String> {
    draft
        .boxes
        .iter()
        .filter(|entry| rows.is_empty() || rows.iter().any(|row| entry.box_id.starts_with(row)))
        .map(|entry| format!("{} {}", entry.box_id, entry.value))
        .collect()
}

/// The boxes whose amount is not the sum of their components: a `.value` box sums bases,
/// every other box sums tax.
fn unsummed(draft: &ReturnDraftView) -> Result<Vec<String>, String> {
    let minor = |text: &str| text.replace('.', "").parse::<i64>().map_err(|_| format!("{text} is not an amount"));
    let mut wrong = Vec::new();
    for entry in &draft.boxes {
        let base = entry.box_id.split('/').next().is_some_and(|id| id.ends_with(".value"));
        let mut sum = 0;
        for part in &entry.drill {
            sum += minor(if base { &part.base } else { &part.tax })?;
        }
        if sum != minor(&entry.value)? {
            wrong.push(entry.box_id.clone());
        }
    }
    Ok(wrong)
}

/// IN-G17: April 2026 of a Delhi vault, without the import of goods, which is not built.
fn return_month(vault: &mut Parties) -> Result<(), String> {
    let (buyer, consumer, supplier, abroad) = (vault.buyer, vault.consumer, vault.supplier, vault.abroad);
    const PLACE_06: Facts = &[("in.recip_state", "06"), ("in.pos", "06"), ("in.hsn", "8471")];
    let sales: [(ContactId, Row); 8] = [
        (buyer, ("4000", "10000.00", "in.s.sch2", HOME)),
        (consumer, ("4000", "2010.00", "in.s.sch1", HOME)),
        (buyer, ("4000", "20000.00", "in.s.sch2", &[("in.recip_state", "27"), ("in.hsn", "8471")])),
        (consumer, ("4000", "1000.00", "in.s.sch2", PLACE_06)),
        (consumer, ("4000", "510.00", "in.s.sch1", &[("in.recip_state", "09"), ("in.pos", "09"), ("in.hsn", "8471")])),
        (abroad, ("4000", "30000.00", "in.s.zero", HOME)),
        (buyer, ("4000", "700.00", "in.s.nil", HOME)),
        (buyer, ("4000", "300.00", "in.s.ex", HOME)),
    ];
    let mut posted_sales = Vec::new();
    for (who, row) in sales {
        posted_sales.push(post(vault, SALE, who, "2026-04-02", &[row])?.document_id);
    }
    let note_row: [Row; 1] = [("4000", "100.00", "in.s.sch2", PLACE_06)];
    let args = note(vault, DocumentType::SalesCreditNote, consumer, "2026-04-10", posted_sales.get(3).copied(), &note_row)?;
    posted(&mut vault.lab, &args, "the credit note")?;
    let bills: [(ContactId, Row); 7] = [
        (supplier, ("5000", "4000.00", "in.p.intra.sch2", SEEN)),
        (supplier, ("5000", "6000.00", "in.p.inter.sch2", SEEN)),
        (supplier, ("5000", "5000.00", "in.p.blk.intra.srv.18", &[])),
        (abroad, ("5000", "8000.00", "in.p.rc.imp.srv.18", &[])),
        (supplier, ("5000", "3000.00", "in.p.rc.dom.intra.srv.18", &[])),
        (supplier, ("5000", "1510.00", "in.p.rc.dom.inter.srv.5", &[])),
        (supplier, ("5000", "900.00", "in.p.nil", &[])),
    ];
    for (who, row) in bills {
        post(vault, BILL, who, "2026-04-03", &[row])?;
    }
    Ok(())
}

/// The steps of `s32-in-gstr3b` (IN-G17, IN-G25).
pub fn gstr3b() -> Result<Steps, String> {
    let mut vault = settled_of(NOW, 2)?;
    vault.lab.lab.engage()?;
    let mut steps = Vec::new();
    return_month(&mut vault)?;
    let april = return_draft(&mut vault, "2026-04")?;
    steps.push(("IN-G17 April 2026: the draft, box by box".to_owned(), json!(boxes(&april, &[]))));
    steps.push(("the boxes not built are listed, not shown".to_owned(), json!(april.omitted)));
    steps.push(("the layout of April 2026".to_owned(), json!([april.layout_valid_from, april.notes.first()])));
    steps.push(("boxes that are not the sum of their components".to_owned(), json!(unsummed(&april)?)));

    let (buyer, consumer) = (vault.buyer, vault.consumer);
    let may: [(ContactId, &str, Facts); 3] = [
        (consumer, "1000.00", &[("in.recip_state", "29"), ("in.pos", "29")]),
        (consumer, "500.00", &[("in.recip_state", "33"), ("in.pos", "33")]),
        (buyer, "2000.00", &[("in.recip_state", "29"), ("in.hsn", "8471")]),
    ];
    let mut documents = Vec::new();
    for (who, net, facts) in may {
        documents.push(post(&mut vault, SALE, who, "2026-05-04", &[("4000", net, "in.s.sch2", facts)])?.document_id);
    }
    let draft = return_draft(&mut vault, "2026-05")?;
    let shown = boxes(&draft, &["3.1(a).value", "3.1(a).igst", "3.2.unregistered"]);
    steps.push(("IN-G25 May 2026: rows 3.1(a) and 3.2".to_owned(), json!(shown)));
    contact(&mut vault.lab, Some(consumer), "Consumer", "IN", Some("29CCCCC0000C1Z5"))?;
    let after = return_draft(&mut vault, "2026-05")?;
    steps.push(("the consumer registers: the May draft is unchanged".to_owned(), json!(after.boxes == draft.boxes)));
    let mut differing = 0;
    for document in documents {
        differing += usize::from(!vault.lab.reproduce(document)?.equals_stored);
    }
    steps.push(("May documents that do not reproduce after that".to_owned(), json!(differing)));

    let args = gstr3b_period(&mut vault, "2026-04")?;
    steps.push(("April 2026 is prepared".to_owned(), json!(vault.lab.lab.outcome(CommandName::PrepareReturn, &args))));
    let november = return_draft(&mut vault, "2026-11")?;
    steps.push(("the layout of November 2026".to_owned(), json!([november.layout_valid_from, november.notes.first()])));

    let mut old = settled(NOW)?;
    let buyer = old.buyer;
    post(&mut old, SALE, buyer, "2026-04-02", &[("4000", "100.00", "in.s.sch2", HOME)])?;
    let args = gstr3b_period(&mut old, "2026-04")?;
    steps.push((
        "a vault on module version 1 has no return map".to_owned(),
        json!(old.lab.lab.outcome(CommandName::GetReturnDraft, &args)),
    ));
    Ok(steps)
}

/// The steps of `s32-in-finalised` (IN-G19).
pub fn finalised() -> Result<Steps, String> {
    let mut vault = settled_of(NOW, 2)?;
    vault.lab.lab.engage()?;
    let mut steps = Vec::new();
    let (buyer, supplier) = (vault.buyer, vault.supplier);
    post(&mut vault, SALE, buyer, "2026-04-02", &[("4000", "1000.00", "in.s.sch2", HOME)])?;
    let args = gstr3b_period(&mut vault, "2026-04")?;
    steps.push(("April 2026 is prepared".to_owned(), json!(vault.lab.lab.outcome(CommandName::PrepareReturn, &args))));
    let finalise = TransitionStatutoryPeriodArgs {
        statutory_period_id: args.statutory_period_id.parse().map_err(|_| "a period id".to_owned())?,
        to: StatutoryPeriodState::Finalised,
        reason: None,
    };
    let outcome = vault.lab.lab.outcome(CommandName::TransitionStatutoryPeriod, &finalise);
    steps.push(("the Owner finalises April 2026".to_owned(), json!(outcome)));
    let before = vault.lab.lab.digest()?;
    let late = dated("2026-05-04", Some("2026-05-04"), Some("2026-04-28"), None)?;
    for (name, kind, who, dates, row) in [
        ("IN-G19 a sale dated 2026-04-20", SALE, buyer, on("2026-04-20")?, ("4000", "100.00", "in.s.sch2", HOME)),
        ("IN-G19 a nil-rated sale dated 2026-04-20", SALE, buyer, on("2026-04-20")?, ("4000", "100.00", "in.s.nil", HOME)),
        ("IN-G19 a bill dated 2026-04-20", BILL, supplier, on("2026-04-20")?, ("5000", "100.00", "in.p.intra.sch2", SEEN)),
        ("IN-G19 a sale of 2026-05-04 of goods supplied 2026-04-28", SALE, buyer, late, ("4000", "100.00", "in.s.sch2", HOME)),
    ] {
        steps.push((name.to_owned(), refusal(&mut vault, kind, who, dates, &[row])?));
    }
    steps.push(("the refusals changed nothing".to_owned(), json!(vault.lab.lab.digest()? == before)));
    let next = refusal(&mut vault, SALE, buyer, on("2026-05-04")?, &[("4000", "100.00", "in.s.sch2", HOME)])?;
    steps.push(("a sale dated 2026-05-04".to_owned(), next));
    let april = return_draft(&mut vault, "2026-04")?;
    let still = april.boxes.iter().find(|entry| entry.box_id == "3.1(a).value").map(|entry| entry.value.clone());
    steps.push(("row 3.1(a) of April 2026 is still".to_owned(), json!(still)));
    Ok(steps)
}

/// Installs the `in` pack in another country's vault, then pins and runs an Indian month in
/// a vault of its own: the other ledger's digest does not move (INV-C06).
/// `[install outcome, the digest is unchanged]`.
fn beside_india(lab: &mut Lab) -> Result<Value, String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = in_pack(1).field("module_version", json!(2)).write(folder.path(), "in.aurpack").0;
    let before = lab.digest()?;
    let installed = lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: pack.display().to_string() });
    let mut india = settled_of(NOW, 2)?;
    india.lab.lab.engage()?;
    return_month(&mut india)?;
    let args = gstr3b_period(&mut india, "2026-04")?;
    let prepared = india.lab.lab.outcome(CommandName::PrepareReturn, &args);
    ensure!(prepared == "ok", "the Indian month is not prepared: {prepared}");
    Ok(json!([installed, lab.digest()? == before]))
}

/// The vault with the test accounts added and one journal of 100.00 posted.
fn with_a_journal((lab, keep): (Lab, Box<dyn std::any::Any>), now: &str) -> Result<UkLab, String> {
    let mut vault = UkLab::from_fresh(lab.fresh, keep, now)?;
    vault.lab.journal("2030-01-02", "5000", "4000", "100.00", false)?.map_err(|code| format!("a journal: {code}"))?;
    Ok(vault)
}

/// The steps of `s32-other-vaults-unmoved` (IN-G22).
pub fn other_vaults() -> Result<Steps, String> {
    const DAY: &str = "2030-01-02T09:00:00Z";
    let mut steps = Vec::new();
    let mut add = |vault: &str, result: Value| {
        steps.push((
            format!("{vault}: in is installed; after an Indian month the ledger and the draft are as before"),
            result,
        ));
    };

    let mut uk = module_two_lab()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    uk_bill(&mut uk, "2030-02-20", "100.00")?;
    let period = period_of(&mut uk, "2030-02-15")?;
    let draft = draft_of(&mut uk, &period)?;
    let result = beside_india(&mut uk.lab)?;
    ensure!(draft_of(&mut uk, &period)? == draft, "the UK draft moved");
    add("uk", result);

    let mut ae = with_a_journal(ae_lab(DAY)?, DAY)?;
    add("ae", beside_india(&mut ae.lab)?);

    let mut de = de_doc_checks::monthly(NOW)?;
    de_doc_checks::fixture_month(&mut de, &mut Vec::new())?;
    add("de", beside_india(&mut de.lab)?);

    let mut fr = fr_doc_checks::monthly(NOW)?;
    fr_doc_checks::fixture_month(&mut fr, &mut Vec::new())?;
    add("fr", beside_india(&mut fr.lab)?);

    let mut german = with_a_journal(eu_lab(DAY)?, DAY)?;
    add("de+eu", beside_india(&mut german.lab)?);

    let (mut french, keep) = fr_lab(DAY)?;
    let pinned = install_and_pin(&mut french, "fr", &eu_pack(1), 1)?;
    ensure!(pinned == ("ok".to_owned(), "ok".to_owned()), "the eu pack in a French vault: {pinned:?}");
    let mut french = with_a_journal((french, keep), DAY)?;
    add("fr+eu", beside_india(&mut french.lab)?);

    let mut us = with_a_journal(us_lab(DAY)?, DAY)?;
    add("us+us-sales-tx", beside_india(&mut us.lab)?);
    Ok(steps)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_in_sweep_of_inv_s01_holds() {
        assert_eq!(super::inv_s01_in(3), Ok(()));
    }

    #[test]
    fn the_gates_hold_with_indian_documents() {
        assert_eq!(super::gates_in(), Ok(()));
    }

    #[test]
    fn indian_documents_reproduce_and_overrides_need_a_reason() {
        assert_eq!(super::c04_in(), Ok(()));
        assert_eq!(super::c12_in(), Ok(()));
    }
}
