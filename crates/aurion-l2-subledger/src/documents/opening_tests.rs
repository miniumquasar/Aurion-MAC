//! The opening balance builder and the open items it creates (S12, D-61, INV-S02, INV-S03).

use aurion_l1_ledger::chart;
use aurion_l1_ledger::posting::{
    CommitReceipt, DocumentDates, DocumentFilter, DocumentType, ProvenanceFacts, list_documents,
};
use aurion_l1_ledger::LedgerError;
use aurion_money::MoneyText;

use super::*;
use crate::DocumentError;
use crate::ids::ContactId;
use crate::open_items::{
    AllocationInput, OpenItemQuery, OpenItemSide, ap_control, ar_control, list_open_items,
};
use crate::testing::{Bench, bench, date, key, today};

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

fn line(b: &Bench, code: &str, side: BalanceSide, amount: &str) -> OpeningLineInput {
    OpeningLineInput {
        account_id: b.account(code),
        side,
        amount: gbp(amount),
        description: String::new(),
        contact_id: None,
        reference: None,
        due_date: None,
    }
}

fn open_line(
    b: &Bench,
    code: &str,
    side: BalanceSide,
    amount: &str,
    who: ContactId,
    reference: &str,
) -> OpeningLineInput {
    OpeningLineInput {
        contact_id: Some(who),
        reference: Some(reference.to_owned()),
        due_date: Some(date("2030-01-31")),
        ..line(b, code, side, amount)
    }
}

fn input(lines: Vec<OpeningLineInput>) -> OpeningBalanceInput {
    OpeningBalanceInput {
        date: date("2030-01-01"),
        narrative: "Opening balances".to_owned(),
        lines,
    }
}

fn post_it(
    b: &mut Bench,
    input: &OpeningBalanceInput,
    k: &str,
) -> Result<CommitReceipt, DocumentError> {
    let at = b.tick();
    let provenance = ProvenanceFacts::authored(&b.actor, at);
    post_opening(&mut b.ledger, input, &provenance, &b.actor, &key(k), at, today())
}

/// The balances of the book at the start: bank 10000.00, receivables 3000.00 for A and
/// 2000.00 for B less a credit of 500.00 for A, payables 4000.00 for C, capital the rest.
fn standard(b: &mut Bench) -> (OpeningBalanceInput, [ContactId; 3]) {
    let a = contact(b, "A");
    let bb = contact(b, "B");
    let c = contact(b, "C");
    let lines = vec![
        line(b, "1000", BalanceSide::Debit, "10000.00"),
        open_line(b, "1100", BalanceSide::Debit, "3000.00", a, "INV-9"),
        open_line(b, "1100", BalanceSide::Debit, "2000.00", bb, "INV-12"),
        open_line(b, "1100", BalanceSide::Credit, "500.00", a, "CN-2"),
        open_line(b, "2000", BalanceSide::Credit, "4000.00", c, "BILL-7"),
        line(b, "3000", BalanceSide::Credit, "10500.00"),
    ];
    (input(lines), [a, bb, c])
}

fn items(b: &Bench, side: OpenItemSide) -> Vec<(Option<i64>, ContactId, String)> {
    list_open_items(
        &b.ledger,
        &OpenItemQuery {
            side,
            contact_id: None,
            as_of: None,
        },
    )
    .expect("lists")
    .into_iter()
    .map(|item| (item.line_index, item.contact_id, item.open.text))
    .collect()
}

#[test]
fn an_opening_balance_posts_in_journal_ob_and_each_control_line_is_one_open_item() {
    let mut b = bench();
    let (opening, [a, bb, c]) = standard(&mut b);
    let receipt = post_it(&mut b, &opening, "ob-1").expect("posts");
    let documents = list_documents(
        &b.ledger,
        &DocumentFilter {
            book_id: chart::book(&b.ledger).expect("book").book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )
    .expect("lists");
    let posted = documents
        .iter()
        .find(|document| document.document_id == receipt.document_id)
        .expect("the document");
    assert_eq!(posted.journal_code, "OB");
    assert_eq!(posted.intent.header.document_type, DocumentType::OpeningBalance);
    // No suspense or balancing line was generated: one posting per line typed.
    assert_eq!(posted.intent.postings.len(), 6);
    assert_eq!(posted.intent.lines.len(), 6);
    assert_eq!(
        items(&b, OpenItemSide::Receivable),
        vec![
            (Some(1), a, "3000.00".to_owned()),
            (Some(2), bb, "2000.00".to_owned()),
            (Some(3), a, "-500.00".to_owned()),
        ]
    );
    assert_eq!(
        items(&b, OpenItemSide::Payable),
        vec![(Some(4), c, "4000.00".to_owned())]
    );
    // INV-S02 and INV-S03: the control accounts equal the open items, 127000-style, here 4500.00.
    let ar = ar_control(&b.ledger).expect("ar");
    assert!(ar.matches());
    assert_eq!(ar.control_minor, 450_000);
    let ap = ap_control(&b.ledger).expect("ap");
    assert!(ap.matches());
    assert_eq!(ap.control_minor, 400_000);
    // The reference and due date are kept per line.
    let listed = list_open_items(
        &b.ledger,
        &OpenItemQuery {
            side: OpenItemSide::Receivable,
            contact_id: Some(bb),
            as_of: None,
        },
    )
    .expect("lists");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].reference.as_deref(), Some("INV-12"));
    assert_eq!(listed[0].due_date, Some(date("2030-01-31")));
}

#[test]
fn an_unbalanced_opening_balance_is_refused_and_writes_nothing() {
    let mut b = bench();
    let (mut opening, _) = standard(&mut b);
    opening.lines.pop();
    opening
        .lines
        .push(line(&b, "3000", BalanceSide::Credit, "10499.99"));
    let result = post_it(&mut b, &opening, "ob-bad");
    assert!(matches!(
        result,
        Err(DocumentError::Ledger(LedgerError::Unbalanced))
    ));
    assert_eq!(b.count("l1_document"), 0);
    assert_eq!(b.count("l2_opening_line"), 0);
}

#[test]
fn a_control_line_needs_an_active_contact_and_other_lines_take_none() {
    let mut b = bench();
    let (mut opening, [a, ..]) = standard(&mut b);
    opening.lines[1].contact_id = None;
    assert!(matches!(
        post_it(&mut b, &opening, "ob-no-contact"),
        Err(DocumentError::Ledger(LedgerError::ShapeInvalid))
    ));
    let (mut opening, _) = standard(&mut b);
    opening.lines[0].contact_id = Some(a);
    assert!(matches!(
        post_it(&mut b, &opening, "ob-bank-contact"),
        Err(DocumentError::Ledger(LedgerError::ShapeInvalid))
    ));
    assert_eq!(b.count("l1_document"), 0);
}

#[test]
fn a_payment_allocates_to_one_opening_line_and_an_unallocation_restores_it() {
    let mut b = bench();
    let (opening, [a, bb, _]) = standard(&mut b);
    let ob = post_it(&mut b, &opening, "ob-1").expect("posts").document_id;
    // A receipt of 1200.00 from A.
    let (bank, receivables) = (b.account("1000"), b.account("1100"));
    let draft = save_draft(
        &mut b.ledger,
        &DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: DocumentType::CustomerReceipt,
            contact_id: Some(a),
            bank_account: Some(bank),
            to_bank_account: None,
            dates: DocumentDates::on(date("2030-02-01")),
            price_mode: PriceMode::Exclusive,
            narrative: "Receipt".to_owned(),
            lines: vec![DraftLine {
                account_id: receivables,
                description: String::new(),
                amount: gbp("1200.00"),
                tax_code_id: None,
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                quantity: None,
            }],
        },
        &b.actor,
    )
    .expect("saves");
    let at = b.tick();
    let receipt = post(
        &mut b.ledger,
        draft,
        &ProvenanceFacts::authored(&b.actor, at),
        &b.actor,
        &key("rcpt-1"),
        at,
        today(),
        &ManualTaxDeterminer,
    )
    .expect("posts")
    .document_id;
    let allocate = |b: &mut Bench, to_line: i64, amount: &str, k: &str| {
        let at = b.tick();
        crate::open_items::allocate(
            &mut b.ledger,
            &AllocationInput {
                from: receipt,
                to: ob,
                amount: gbp(amount),
                date: date("2030-02-01"),
                from_line: None,
                to_line: Some(to_line),
            },
            &b.actor,
            &key(k),
            at,
        )
    };
    // The receipt is A's: B's line refuses it, and the whole document is no item.
    assert!(allocate(&mut b, 2, "100.00", "al-b").is_err());
    assert!(allocate(&mut b, 1, "3000.01", "al-big").is_err());
    let made = allocate(&mut b, 1, "1200.00", "al-1").expect("allocates");
    assert_eq!(
        items(&b, OpenItemSide::Receivable),
        vec![
            (Some(1), a, "1800.00".to_owned()),
            (Some(2), bb, "2000.00".to_owned()),
            (Some(3), a, "-500.00".to_owned()),
        ]
    );
    assert!(ar_control(&b.ledger).expect("ar").matches());
    let at = b.tick();
    crate::open_items::unallocate(&mut b.ledger, made.allocation_id, &b.actor, &key("un-1"), at)
        .expect("unallocates");
    // The receipt is unallocated again, so it is an open item of its own beside the lines.
    let after = items(&b, OpenItemSide::Receivable);
    assert!(after.contains(&(Some(1), a, "3000.00".to_owned())));
    assert!(after.contains(&(None, a, "-1200.00".to_owned())));
    // The opening balance has no live allocations again, so it can be reversed.
    assert!(ar_control(&b.ledger).expect("ar").matches());
}

#[test]
fn an_opening_credit_settles_an_opening_debit_of_the_same_contact() {
    let mut b = bench();
    let (opening, [a, bb, _]) = standard(&mut b);
    let ob = post_it(&mut b, &opening, "ob-1").expect("posts").document_id;
    let at = b.tick();
    crate::open_items::allocate(
        &mut b.ledger,
        &AllocationInput {
            from: ob,
            to: ob,
            amount: gbp("500.00"),
            date: date("2030-02-01"),
            from_line: Some(3),
            to_line: Some(1),
        },
        &b.actor,
        &key("al-ob"),
        at,
    )
    .expect("allocates");
    assert_eq!(
        items(&b, OpenItemSide::Receivable),
        vec![
            (Some(1), a, "2500.00".to_owned()),
            (Some(2), bb, "2000.00".to_owned()),
        ]
    );
    assert!(ar_control(&b.ledger).expect("ar").matches());
}

#[test]
fn reversing_an_opening_balance_closes_its_items_and_a_live_allocation_blocks_it() {
    let mut b = bench();
    let (opening, _) = standard(&mut b);
    let ob = post_it(&mut b, &opening, "ob-1").expect("posts").document_id;
    let at = b.tick();
    crate::open_items::allocate(
        &mut b.ledger,
        &AllocationInput {
            from: ob,
            to: ob,
            amount: gbp("500.00"),
            date: date("2030-02-01"),
            from_line: Some(3),
            to_line: Some(1),
        },
        &b.actor,
        &key("al-ob"),
        at,
    )
    .expect("allocates");
    let at = b.tick();
    assert!(matches!(
        reverse(&mut b.ledger, ob, None, &b.actor, &key("rev-1"), at, &ManualTaxDeterminer),
        Err(DocumentError::LiveAllocations)
    ));
    let live = crate::open_items::allocation_rows(&b.ledger).expect("rows")[0].id;
    let at = b.tick();
    crate::open_items::unallocate(
        &mut b.ledger,
        crate::ids::AllocationId::from_row(live),
        &b.actor,
        &key("un-ob"),
        at,
    )
    .expect("unallocates");
    let at = b.tick();
    reverse(&mut b.ledger, ob, None, &b.actor, &key("rev-2"), at, &ManualTaxDeterminer)
        .expect("reverses");
    assert!(items(&b, OpenItemSide::Receivable).is_empty());
    assert!(items(&b, OpenItemSide::Payable).is_empty());
    assert!(ar_control(&b.ledger).expect("ar").matches());
    assert!(ap_control(&b.ledger).expect("ap").matches());
}

#[test]
fn a_repeated_key_returns_the_first_receipt_and_stores_no_second_set_of_lines() {
    let mut b = bench();
    let (opening, _) = standard(&mut b);
    let first = post_it(&mut b, &opening, "ob-1").expect("posts");
    let again = post_it(&mut b, &opening, "ob-1").expect("replays");
    assert_eq!(first.document_id, again.document_id);
    assert_eq!(b.count("l2_opening_line"), 4);
    assert_eq!(b.count("l1_document"), 1);
}

#[test]
fn a_second_opening_under_a_new_key_is_refused_until_the_first_is_reversed() {
    let mut b = bench();
    let (opening, _) = standard(&mut b);
    assert!(!has_live_opening(&b.ledger).expect("reads"));
    let ob = post_it(&mut b, &opening, "ob-1").expect("posts").document_id;
    assert!(has_live_opening(&b.ledger).expect("reads"));
    assert!(matches!(
        post_it(&mut b, &opening, "ob-2"),
        Err(DocumentError::OpeningAlreadyPosted)
    ));
    assert_eq!(b.count("l1_document"), 1);
    let at = b.tick();
    reverse(&mut b.ledger, ob, None, &b.actor, &key("rev-1"), at, &ManualTaxDeterminer)
        .expect("reverses");
    assert!(!has_live_opening(&b.ledger).expect("reads"));
    post_it(&mut b, &opening, "ob-3").expect("posts once the first is reversed");
}
