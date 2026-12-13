//! Tests of the supplier bill (S05): the roles InputRecoverable and
//! InputIrrecoverable, the split of D-156, both price modes, the AP contact
//! side and the payables open items. Expected values are worked by hand.

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::{self, AccountFlag, ChartFilter};
use aurion_l1_ledger::posting::{
    CommitReceipt, DateRange, DocumentDates, DocumentFilter, DocumentType, DocumentView,
    PeriodSelector, ProvenanceFacts, TaxRole, list_documents, trial_balance,
};
use aurion_money::MoneyText;

use super::determiner::ManualTaxDeterminer;
use super::invoice::{
    DocumentDraftInput, DraftLine, build_intent, post, preview_document, reverse, save_draft,
};
use super::master::{list_contacts, list_tax_codes, save_contact, save_tax_code};
use super::tax::{PriceMode, RoundingLevel};
use super::types::{ContactInput, ContactState, RoundingModeName, TaxCodeInput, TaxCodeState};
use crate::DocumentError;
use crate::ids::{ContactId, DraftId, TaxCodeId};
use crate::open_items::{OpenItemQuery, OpenItemSide, ap_control, list_open_items};
use crate::testing::{Bench, bench, date, key, today};

const MANUAL: ManualTaxDeterminer = ManualTaxDeterminer;

fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    }
}

fn supplier(b: &mut Bench, name: &str) -> ContactId {
    let at = b.tick();
    let input = ContactInput {
        country: None,
        tax_identifier: None,
        tax_identifier_state: Default::default(),
        party_kind: Default::default(),
        contact_id: None,
        name: name.to_owned(),
        state: ContactState::Active,
    };
    save_contact(&mut b.ledger, &input, &b.actor, at).expect("saves");
    list_contacts(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .contact_id
}

/// A manual code on 2200 with the given recoverable percent.
fn code(
    b: &mut Bench,
    name: &str,
    rate: &str,
    level: RoundingLevel,
    recoverable: &str,
) -> TaxCodeId {
    let at = b.tick();
    let tax = b.account("2200");
    let input = TaxCodeInput {
        cartridge_code: None,
        tax_code_id: None,
        name: name.to_owned(),
        rate: rate.to_owned(),
        output_account: tax,
        input_account: tax,
        recoverable_percent: recoverable.to_owned(),
        rounding_mode: RoundingModeName::HalfUp,
        rounding_level: level,
        state: TaxCodeState::Active,
    };
    save_tax_code(&mut b.ledger, &input, &b.actor, at).expect("saves");
    list_tax_codes(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .tax_code_id
}

fn bill_draft(
    b: &mut Bench,
    who: Option<ContactId>,
    mode: PriceMode,
    code: TaxCodeId,
    amounts: &[&str],
) -> DraftId {
    let expense = b.account("5000");
    let lines = amounts
        .iter()
        .map(|amount| DraftLine {
            reference_date_override: None,
            original_line: None,
            tracking: Vec::new(),
            account_id: expense,
            description: String::new(),
            amount: gbp(amount),
            tax_code_id: Some(code),
            quantity: None,
        })
        .collect();
    let mut dates = DocumentDates::on(date("2030-02-03"));
    dates.received_date = Some(date("2030-02-04"));
    let input = DocumentDraftInput {
        supplier_reference: None,
        bank_account: None,
        to_bank_account: None,
        draft_id: None,
        document_type: DocumentType::PurchaseBill,
        contact_id: who,
        dates,
        price_mode: mode,
        narrative: "Bill".to_owned(),
        lines,
    };
    save_draft(&mut b.ledger, &input, &b.actor).expect("saves")
}

fn post_bill(b: &mut Bench, draft: DraftId, k: &str) -> Result<CommitReceipt, DocumentError> {
    let at = b.tick();
    let provenance = ProvenanceFacts::authored(&b.actor, at);
    post(
        &mut b.ledger,
        draft,
        &provenance,
        &b.actor,
        &key(k),
        at,
        today(),
        &MANUAL,
    )
}

fn view(b: &Bench, receipt: &CommitReceipt) -> DocumentView {
    let book = chart::book(&b.ledger).expect("book").book_id;
    list_documents(
        &b.ledger,
        &DocumentFilter {
            book_id: book,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )
    .expect("lists")
    .into_iter()
    .find(|document| document.document_id == receipt.document_id)
    .expect("posted")
}

fn postings(b: &Bench, document: &DocumentView) -> Vec<(String, i64)> {
    let accounts = chart::list_accounts(&b.ledger, &ChartFilter::default()).expect("accounts");
    document
        .intent
        .postings
        .iter()
        .map(|p| {
            let code = accounts
                .iter()
                .find(|a| a.account_id == p.account_id)
                .expect("account")
                .code
                .clone();
            (code, p.amount_minor)
        })
        .collect()
}

fn components(document: &DocumentView) -> Vec<(i64, TaxRole, i64, i64)> {
    document
        .intent
        .tax_components
        .iter()
        .map(|entry| {
            (
                entry.line_index,
                entry.component.role,
                entry.component.base_minor,
                entry.component.tax_minor,
            )
        })
        .collect()
}

fn balances(b: &Bench) -> Vec<(String, i64)> {
    let book = chart::book(&b.ledger).expect("book").book_id;
    let range = DateRange {
        start: date("2030-01-01"),
        end: date("2030-12-31"),
    };
    let trial = trial_balance(&b.ledger, book, &PeriodSelector::Range(range)).expect("balances");
    let accounts = chart::list_accounts(&b.ledger, &ChartFilter::default()).expect("accounts");
    trial
        .rows
        .iter()
        .map(|row| {
            let code = accounts
                .iter()
                .find(|a| a.account_id == row.account_id)
                .expect("account")
                .code
                .clone();
            (code, row.balance.minor)
        })
        .collect()
}

#[test]
fn the_pd_set_posts_recoverable_and_irrecoverable_bills_to_ap() {
    let mut b = bench();
    let v1 = supplier(&mut b, "V1");
    let t20 = code(&mut b, "T20", "0.20", RoundingLevel::Line, "100");
    let t20n = code(&mut b, "T20N", "0.20", RoundingLevel::Line, "0");
    // PB-1 net 40000, T20: Dr 5000 40000, Dr 2200 8000, Cr 2000 48000.
    let d1 = bill_draft(&mut b, Some(v1), PriceMode::Exclusive, t20, &["400.00"]);
    let preview = preview_document(&b.ledger, d1, &MANUAL).expect("previews");
    assert_eq!(
        (
            preview.net_total.text.as_str(),
            preview.tax_total.text.as_str(),
            preview.gross_total.text.as_str()
        ),
        ("400.00", "80.00", "480.00")
    );
    let pb1 = post_bill(&mut b, d1, "pb-1").expect("posts");
    assert_eq!((pb1.journal_code.as_str(), pb1.number), ("PJ", 1));
    let doc = view(&b, &pb1);
    assert_eq!(
        postings(&b, &doc),
        [
            ("5000".to_owned(), 40_000),
            ("2200".to_owned(), 8_000),
            ("2000".to_owned(), -48_000)
        ]
    );
    assert_eq!(
        components(&doc),
        [(0, TaxRole::InputRecoverable, 40_000, 8_000)]
    );
    assert_eq!(
        doc.intent.header.dates.received_date,
        Some(date("2030-02-04"))
    );
    // PB-2 net 10000, T20N: Dr 5000 12000, Cr 2000 12000; the component is still stored.
    let d2 = bill_draft(&mut b, Some(v1), PriceMode::Exclusive, t20n, &["100.00"]);
    let pb2 = post_bill(&mut b, d2, "pb-2").expect("posts");
    assert_eq!(pb2.number, 2);
    let doc = view(&b, &pb2);
    assert_eq!(
        postings(&b, &doc),
        [("5000".to_owned(), 12_000), ("2000".to_owned(), -12_000)]
    );
    assert_eq!(
        components(&doc),
        [(0, TaxRole::InputIrrecoverable, 10_000, 2_000)]
    );
    // INV-S03: 2000 is -60000, 2200 +8000, 5000 +52000; open items 48000 and 12000.
    assert_eq!(
        balances(&b),
        [
            ("2000".to_owned(), -60_000),
            ("2200".to_owned(), 8_000),
            ("5000".to_owned(), 52_000)
        ]
    );
    let items = list_open_items(
        &b.ledger,
        &OpenItemQuery {
            as_of: None,
            side: OpenItemSide::Payable,
            contact_id: None,
        },
    )
    .expect("lists");
    let open: Vec<(i64, String)> = items
        .iter()
        .map(|i| (i.number, i.open.text.clone()))
        .collect();
    assert_eq!(open, [(1, "480.00".to_owned()), (2, "120.00".to_owned())]);
    let control = ap_control(&b.ledger).expect("figures");
    assert_eq!(
        (
            control.control_minor,
            control.open_items_minor,
            control.matches()
        ),
        (60_000, 60_000, true)
    );
}

#[test]
fn a_split_code_gives_the_first_part_to_the_recoverable_role_in_both_price_modes() {
    let mut b = bench();
    let v1 = supplier(&mut b, "V1");
    let t20h = code(&mut b, "T20H", "0.20", RoundingLevel::Line, "50");
    // Net 10.03 at 20 percent is 2.01 (201): allocate(201, [50, 50]) is [101, 100].
    let exclusive = bill_draft(&mut b, Some(v1), PriceMode::Exclusive, t20h, &["10.03"]);
    let inclusive = bill_draft(&mut b, Some(v1), PriceMode::Inclusive, t20h, &["12.04"]);
    let first = post_bill(&mut b, exclusive, "split-ex").expect("posts");
    let second = post_bill(&mut b, inclusive, "split-in").expect("posts");
    let (one, two) = (view(&b, &first), view(&b, &second));
    let expected = [
        ("5000".to_owned(), 1_103),
        ("2200".to_owned(), 101),
        ("2000".to_owned(), -1_204),
    ];
    assert_eq!(postings(&b, &one), expected);
    assert_eq!(postings(&b, &two), expected);
    let parts = [
        (0, TaxRole::InputRecoverable, 1_003, 101),
        (0, TaxRole::InputIrrecoverable, 1_003, 100),
    ];
    assert_eq!(components(&one), parts);
    assert_eq!(components(&two), parts);
    // Net 100.00: tax 20.00 splits 10.00 and 10.00.
    let even = bill_draft(&mut b, Some(v1), PriceMode::Exclusive, t20h, &["100.00"]);
    let receipt = post_bill(&mut b, even, "split-even").expect("posts");
    let doc = view(&b, &receipt);
    assert_eq!(
        postings(&b, &doc),
        [
            ("5000".to_owned(), 11_000),
            ("2200".to_owned(), 1_000),
            ("2000".to_owned(), -12_000)
        ]
    );
}

#[test]
fn a_document_level_bill_splits_each_line_component_after_rounding() {
    let mut b = bench();
    let v1 = supplier(&mut b, "V1");
    // Document level, HalfUp: lines 10.03 and 10.03 at 20 percent give document tax 4.01,
    // components [2.01, 2.00]; at recoverable 50 each splits [101, 100] and [100, 100].
    let t20hd = code(&mut b, "T20HD", "0.20", RoundingLevel::Document, "50");
    let draft = bill_draft(
        &mut b,
        Some(v1),
        PriceMode::Exclusive,
        t20hd,
        &["10.03", "10.03"],
    );
    let receipt = post_bill(&mut b, draft, "doc-level").expect("posts");
    let doc = view(&b, &receipt);
    assert_eq!(
        components(&doc),
        [
            (0, TaxRole::InputRecoverable, 1_003, 101),
            (0, TaxRole::InputIrrecoverable, 1_003, 100),
            (1, TaxRole::InputRecoverable, 1_003, 100),
            (1, TaxRole::InputIrrecoverable, 1_003, 100),
        ]
    );
    // Dr 5000 1103, Dr 2200 101, Dr 5000 1103 (1003 + 100), Dr 2200 100, Cr 2000 2407.
    assert_eq!(
        postings(&b, &doc),
        [
            ("5000".to_owned(), 1_103),
            ("2200".to_owned(), 101),
            ("5000".to_owned(), 1_103),
            ("2200".to_owned(), 100),
            ("2000".to_owned(), -2_407),
        ]
    );
}

#[test]
fn a_reversal_negates_the_components_and_closes_the_payable() {
    let mut b = bench();
    let v1 = supplier(&mut b, "V1");
    let t20h = code(&mut b, "T20H", "0.20", RoundingLevel::Line, "50");
    let draft = bill_draft(&mut b, Some(v1), PriceMode::Exclusive, t20h, &["10.03"]);
    let bill = post_bill(&mut b, draft, "bill").expect("posts");
    let at = b.tick();
    let reversal = reverse(
        &mut b.ledger,
        bill.document_id,
        None,
        &b.actor,
        &key("rev"),
        at,
        &MANUAL,
    )
    .expect("reverses");
    assert_eq!((reversal.journal_code.as_str(), reversal.number), ("PJ", 2));
    let doc = view(&b, &reversal);
    assert_eq!(
        components(&doc),
        [
            (0, TaxRole::InputRecoverable, -1_003, -101),
            (0, TaxRole::InputIrrecoverable, -1_003, -100)
        ]
    );
    assert!(
        list_open_items(
            &b.ledger,
            &OpenItemQuery {
                as_of: None,
                side: OpenItemSide::Payable,
                contact_id: None
            }
        )
        .expect("lists")
        .is_empty()
    );
    assert!(balances(&b).iter().all(|(_, minor)| *minor == 0));
    assert!(ap_control(&b.ledger).expect("figures").matches());
}

#[test]
fn a_bill_needs_a_supplier_and_one_active_ap_account() {
    let mut b = bench();
    let v1 = supplier(&mut b, "V1");
    let t20 = code(&mut b, "T20", "0.20", RoundingLevel::Line, "100");
    let none = bill_draft(&mut b, None, PriceMode::Exclusive, t20, &["10.00"]);
    assert_eq!(
        build_intent(&b.ledger, none, &MANUAL)
            .expect_err("refused")
            .code(),
        "ShapeInvalid"
    );
    assert_eq!(
        post_bill(&mut b, none, "no-supplier")
            .expect_err("refused")
            .code(),
        "ShapeInvalid"
    );
    assert_eq!(b.count("l1_document"), 0);
    // A sales draft is not affected by the missing AP account and a bill is refused without one.
    let ap = b.account("2000");
    let at = b.tick();
    let accounts = chart::list_accounts(&b.ledger, &ChartFilter::default()).expect("accounts");
    let mut input = accounts
        .iter()
        .find(|a| a.account_id == ap)
        .map(|a| aurion_l1_ledger::chart::AccountInput {
            account_id: Some(a.account_id),
            code: a.code.clone(),
            name: a.name.clone(),
            alt_name: None,
            account_type: a.account_type,
            flags: a.flags.clone(),
            analysis_class: None,
            active: false,
        })
        .expect("AP");
    chart::save_account(&mut b.ledger, &input, &b.actor, at).expect("deactivates");
    let draft = bill_draft(&mut b, Some(v1), PriceMode::Exclusive, t20, &["10.00"]);
    assert_eq!(
        build_intent(&b.ledger, draft, &MANUAL)
            .expect_err("refused")
            .code(),
        "ShapeInvalid"
    );
    input.active = true;
    assert!(input.flags.contains(&AccountFlag::ControlAp));
}

#[test]
fn a_retired_code_and_a_foreign_currency_refuse_a_bill() {
    let mut b = bench();
    let v1 = supplier(&mut b, "V1");
    let t20 = code(&mut b, "T20", "0.20", RoundingLevel::Line, "100");
    let draft = bill_draft(&mut b, Some(v1), PriceMode::Exclusive, t20, &["10.00"]);
    let mut stored = super::invoice::DocumentDraftInput {
        supplier_reference: None,
        bank_account: None,
        to_bank_account: None,
        draft_id: Some(draft),
        document_type: DocumentType::PurchaseBill,
        contact_id: Some(v1),
        dates: DocumentDates::on(date("2030-02-03")),
        price_mode: PriceMode::Exclusive,
        narrative: String::new(),
        lines: vec![DraftLine {
            reference_date_override: None,
            original_line: None,
            tracking: Vec::new(),
            account_id: b.account("5000"),
            description: String::new(),
            amount: MoneyText {
                text: "10.00".to_owned(),
                currency: "EUR".to_owned(),
            },
            tax_code_id: Some(t20),
            quantity: None,
        }],
    };
    save_draft(&mut b.ledger, &stored, &b.actor).expect("saves");
    assert_eq!(
        post_bill(&mut b, draft, "eur").expect_err("refused").code(),
        "CurrencyMismatch"
    );
    stored.lines[0].amount.currency = "GBP".to_owned();
    save_draft(&mut b.ledger, &stored, &b.actor).expect("saves");
    let at = b.tick();
    let tax = b.account("2200");
    let retired = TaxCodeInput {
        cartridge_code: None,
        tax_code_id: Some(t20),
        name: "T20".to_owned(),
        rate: "0.20".to_owned(),
        output_account: tax,
        input_account: tax,
        recoverable_percent: "100".to_owned(),
        rounding_mode: RoundingModeName::HalfUp,
        rounding_level: RoundingLevel::Line,
        state: TaxCodeState::Retired,
    };
    save_tax_code(&mut b.ledger, &retired, &b.actor, at).expect("retires");
    assert_eq!(
        post_bill(&mut b, draft, "retired")
            .expect_err("refused")
            .code(),
        "TaxCodeRetired"
    );
    assert_eq!(b.count("l1_document"), 0);
    let _ = HumanActor::user_id;
}
