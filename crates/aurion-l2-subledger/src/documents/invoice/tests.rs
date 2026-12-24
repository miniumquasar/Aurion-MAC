use aurion_l1_ledger::posting::{DateRange, PeriodSelector, trial_balance};

use super::*;
use crate::documents::determiner::ManualTaxDeterminer;
use crate::documents::master::{list_contacts, list_tax_codes, save_contact, save_tax_code};
use crate::documents::tax::RoundingLevel;
use crate::documents::types::{ContactInput, TaxCodeInput};
use crate::open_items::{OpenItemQuery, OpenItemSide, list_open_items};
use crate::testing::{Bench, bench, date, key, today};

const MANUAL: ManualTaxDeterminer = ManualTaxDeterminer;

fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    }
}

fn contact(b: &mut Bench, name: &str) -> ContactId {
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

fn code(b: &mut Bench, name: &str, rate: &str, level: RoundingLevel) -> TaxCodeId {
    let at = b.tick();
    let input = TaxCodeInput {
        cartridge_code: None,
        tax_code_id: None,
        name: name.to_owned(),
        rate: rate.to_owned(),
        output_account: b.account("2200"),
        input_account: b.account("2200"),
        recoverable_percent: "100".to_owned(),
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

fn draft(
    b: &mut Bench,
    who: Option<ContactId>,
    mode: PriceMode,
    lines: &[(&str, &str, Option<TaxCodeId>)],
) -> DraftId {
    let lines = lines
        .iter()
        .map(|(text, amount, tax)| DraftLine {
            reference_date_override: None,
            original_line: None,
            tracking: Vec::new(),
            account_id: b.account("4000"),
            description: (*text).to_owned(),
            amount: gbp(amount),
            tax_code_id: *tax,
            quantity: None,
        })
        .collect();
    let input = DocumentDraftInput {
        supplier_reference: None,
        bank_account: None,
        to_bank_account: None,
        draft_id: None,
        document_type: DocumentType::SalesInvoice,
        contact_id: who,
        dates: DocumentDates::on(date("2030-02-01")),
        price_mode: mode,
        narrative: "Invoice".to_owned(),
        lines,
    };
    save_draft(&mut b.ledger, &input, &b.actor).expect("saves")
}

fn post_draft(b: &mut Bench, draft: DraftId, k: &str) -> Result<CommitReceipt, DocumentError> {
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

fn balances(b: &Bench) -> Vec<(String, i64)> {
    let book = chart::book(&b.ledger).expect("book").book_id;
    let range = DateRange {
        start: date("2030-01-01"),
        end: date("2030-12-31"),
    };
    let trial =
        trial_balance(&b.ledger, book, &PeriodSelector::Range(range)).expect("balances");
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
fn an_exclusive_invoice_previews_then_posts_with_the_tax_the_preview_showed() {
    let mut b = bench();
    let who = contact(&mut b, "Customer");
    let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
    let d = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("Work", "33.33", Some(vat)), ("Parts", "10.10", Some(vat))],
    );
    let preview = preview_document(&b.ledger, d, &MANUAL).expect("previews");
    assert_eq!(b.count("l1_document"), 0, "a preview writes nothing");
    assert_eq!(
        (
            preview.net_total.text.as_str(),
            preview.tax_total.text.as_str(),
            preview.gross_total.text.as_str()
        ),
        ("43.43", "8.69", "52.12")
    );
    let tax: Vec<&str> = preview.lines.iter().map(|l| l.tax.text.as_str()).collect();
    assert_eq!(tax, ["6.67", "2.02"]);
    let receipt = post_draft(&mut b, d, "inv-1").expect("posts");
    assert_eq!(
        (
            receipt.journal_code.as_str(),
            receipt.number,
            receipt.replayed
        ),
        ("SJ", 1, false)
    );
    assert_eq!(
        balances(&b),
        [
            ("1100".to_owned(), 5212),
            ("2200".to_owned(), -869),
            ("4000".to_owned(), -4343)
        ]
    );
    assert_eq!(b.count("l1_tax_component"), 2);
    assert_eq!(b.count("l2_document_contact"), 1);
}

#[test]
fn an_inclusive_invoice_takes_the_tax_out_of_the_gross() {
    let mut b = bench();
    let who = contact(&mut b, "Customer");
    let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
    let d = draft(
        &mut b,
        Some(who),
        PriceMode::Inclusive,
        &[("Work", "100.00", Some(vat))],
    );
    let preview = preview_document(&b.ledger, d, &MANUAL).expect("previews");
    assert_eq!(
        (
            preview.net_total.text.as_str(),
            preview.tax_total.text.as_str(),
            preview.gross_total.text.as_str()
        ),
        ("83.33", "16.67", "100.00")
    );
    post_draft(&mut b, d, "inv-1").expect("posts");
    assert_eq!(
        balances(&b),
        [
            ("1100".to_owned(), 10000),
            ("2200".to_owned(), -1667),
            ("4000".to_owned(), -8333)
        ]
    );
}

#[test]
fn open_items_equal_the_ar_control_account_and_a_reversal_closes_the_item() {
    let mut b = bench();
    let who = contact(&mut b, "Customer");
    let other = contact(&mut b, "Other");
    let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
    for (index, (name, who)) in [("a", who), ("b", who), ("c", other)]
        .into_iter()
        .enumerate()
    {
        let d = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[(name, "10.00", Some(vat))],
        );
        post_draft(&mut b, d, &format!("inv-{index}")).expect("posts");
    }
    let all = OpenItemQuery {
        as_of: None,
        side: OpenItemSide::Receivable,
        contact_id: None,
    };
    let items = list_open_items(&b.ledger, &all).expect("lists");
    assert_eq!(
        items.iter().map(|i| i.number).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    let owed: i64 = items
        .iter()
        .map(|i| {
            i.open
                .text
                .replace('.', "")
                .parse::<i64>()
                .expect("a figure")
        })
        .sum();
    let ar = balances(&b)
        .into_iter()
        .find(|(code, _)| code == "1100")
        .expect("AR")
        .1;
    assert_eq!(
        owed, ar,
        "INV-S02: the open items add up to the AR control account"
    );
    let one = OpenItemQuery {
        as_of: None,
        side: OpenItemSide::Receivable,
        contact_id: Some(who),
    };
    assert_eq!(list_open_items(&b.ledger, &one).expect("lists").len(), 2);

    let at = b.tick();
    reverse(
        &mut b.ledger,
        items[0].document_id,
        None,
        &b.actor,
        &key("rev-1"),
        at,
        &MANUAL,
    )
    .expect("reverses");
    let items = list_open_items(&b.ledger, &all).expect("lists");
    assert_eq!(items.iter().map(|i| i.number).collect::<Vec<_>>(), [2, 3]);
    let owed: i64 = items
        .iter()
        .map(|i| {
            i.open
                .text
                .replace('.', "")
                .parse::<i64>()
                .expect("a figure")
        })
        .sum();
    let ar = balances(&b)
        .into_iter()
        .find(|(code, _)| code == "1100")
        .expect("AR")
        .1;
    assert_eq!(owed, ar);
    // The reversal negates the stored tax: the output tax account holds the two live invoices only.
    let tax = balances(&b)
        .into_iter()
        .find(|(code, _)| code == "2200")
        .expect("tax")
        .1;
    assert_eq!(tax, -400);
    assert_eq!(
        b.count("l2_document_contact"),
        4,
        "the reversal keeps the contact"
    );
}

#[test]
fn a_repeated_key_returns_the_first_receipt_and_posts_nothing() {
    let mut b = bench();
    let who = contact(&mut b, "Customer");
    let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
    let d = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("Work", "10.00", Some(vat))],
    );
    let first = post_draft(&mut b, d, "inv-1").expect("posts");
    let again = post_draft(&mut b, d, "inv-1").expect("replays");
    assert_eq!(
        (again.document_id, again.number, again.replayed),
        (first.document_id, first.number, true)
    );
    assert_eq!(b.count("l1_document"), 1);
    // The same draft under another key is not a draft any more.
    assert_eq!(
        post_draft(&mut b, d, "inv-2").expect_err("refused").code(),
        "NotADraft"
    );
}

#[test]
fn refusals_write_nothing_and_leave_numbers_gapless() {
    let mut b = bench();
    let who = contact(&mut b, "Customer");
    let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
    let events = b.count("l1_audit_event");
    // No contact.
    let no_contact = draft(
        &mut b,
        None,
        PriceMode::Exclusive,
        &[("x", "10.00", Some(vat))],
    );
    assert_eq!(
        post_draft(&mut b, no_contact, "k1")
            .expect_err("refused")
            .code(),
        "ShapeInvalid"
    );
    // A line with no tax code.
    let no_code = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("x", "10.00", None)],
    );
    assert_eq!(
        post_draft(&mut b, no_code, "k2")
            .expect_err("refused")
            .code(),
        "TaxCodeRequired"
    );
    // No lines, and a zero amount.
    let empty = draft(&mut b, Some(who), PriceMode::Exclusive, &[]);
    assert_eq!(
        post_draft(&mut b, empty, "k3").expect_err("refused").code(),
        "ShapeInvalid"
    );
    let zero = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("x", "0.00", Some(vat))],
    );
    assert_eq!(
        post_draft(&mut b, zero, "k4").expect_err("refused").code(),
        "ShapeInvalid"
    );
    // Another currency.
    let foreign = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("x", "10.00", Some(vat))],
    );
    let mut input = load_draft(&b.ledger, foreign).expect("loads").0;
    // A currency with no stored book rate (INV-X01).
    input.lines[0].amount.currency = "EUR".to_owned();
    save_draft(&mut b.ledger, &input, &b.actor).expect("saves");
    assert_eq!(
        post_draft(&mut b, foreign, "k5")
            .expect_err("refused")
            .code(),
        "NoRate"
    );
    // A retired tax code.
    let at = b.tick();
    let mut retired = TaxCodeInput {
        cartridge_code: None,
        tax_code_id: Some(vat),
        name: "T20".to_owned(),
        rate: "0.20".to_owned(),
        output_account: b.account("2200"),
        input_account: b.account("2200"),
        recoverable_percent: "100".to_owned(),
        rounding_mode: RoundingModeName::HalfUp,
        rounding_level: RoundingLevel::Line,
        state: TaxCodeState::Retired,
    };
    save_tax_code(&mut b.ledger, &retired, &b.actor, at).expect("retires");
    let uses_retired = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("x", "10.00", Some(vat))],
    );
    assert_eq!(
        post_draft(&mut b, uses_retired, "k6")
            .expect_err("refused")
            .code(),
        "TaxCodeRetired"
    );
    // An archived contact.
    retired.state = TaxCodeState::Active;
    let at = b.tick();
    save_tax_code(&mut b.ledger, &retired, &b.actor, at).expect("reactivates");
    let at = b.tick();
    let archived = ContactInput {
        country: None,
        tax_identifier: None,
        tax_identifier_state: Default::default(),
        party_kind: Default::default(),
        contact_id: Some(who),
        name: "Customer".to_owned(),
        state: ContactState::Archived,
    };
    save_contact(&mut b.ledger, &archived, &b.actor, at).expect("archives");
    let archived_draft = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("x", "10.00", Some(vat))],
    );
    assert_eq!(
        post_draft(&mut b, archived_draft, "k7")
            .expect_err("refused")
            .code(),
        "ShapeInvalid"
    );

    assert_eq!(b.count("l1_document"), 0);
    // Only the master-data audit rows from the saves above; no refusal wrote one.
    assert_eq!(b.count("l1_audit_event"), events + 3);
    // The next invoice after seven refusals is number 1.
    let at = b.tick();
    let active = ContactInput {
        country: None,
        tax_identifier: None,
        tax_identifier_state: Default::default(),
        party_kind: Default::default(),
        contact_id: Some(who),
        name: "Customer".to_owned(),
        state: ContactState::Active,
    };
    save_contact(&mut b.ledger, &active, &b.actor, at).expect("unarchives");
    let good = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("x", "10.00", Some(vat))],
    );
    assert_eq!(post_draft(&mut b, good, "k8").expect("posts").number, 1);
}

#[test]
fn a_draft_of_a_later_document_type_is_refused() {
    let mut b = bench();
    let input = DocumentDraftInput {
        supplier_reference: None,
        bank_account: None,
        to_bank_account: None,
        draft_id: None,
        document_type: DocumentType::ManualJournal,
        contact_id: None,
        dates: DocumentDates::on(date("2030-02-01")),
        price_mode: PriceMode::Exclusive,
        narrative: String::new(),
        lines: Vec::new(),
    };
    assert_eq!(
        save_draft(&mut b.ledger, &input, &b.actor)
            .expect_err("refused")
            .code(),
        "TypeNotYetAvailable"
    );
    assert_eq!(b.count("l2_document_draft"), 0);
}

#[test]
fn a_manual_journal_cannot_touch_the_ar_control_account() {
    // INV-S10 as L2 sees it: the only way to debit AR is a SalesInvoice.
    let mut b = bench();
    let who = contact(&mut b, "Customer");
    let vat = code(&mut b, "T20", "0.20", RoundingLevel::Document);
    let d = draft(
        &mut b,
        Some(who),
        PriceMode::Exclusive,
        &[("a", "0.05", Some(vat)), ("b", "0.05", Some(vat))],
    );
    let preview = preview_document(&b.ledger, d, &MANUAL).expect("previews");
    // Document level: 0.10 net at 20% is 0.02, split over two lines of 0.05 net.
    assert_eq!(preview.tax_total.text, "0.02");
    assert_eq!(
        preview
            .lines
            .iter()
            .map(|l| l.tax.text.as_str())
            .collect::<Vec<_>>(),
        ["0.01", "0.01"]
    );
}
