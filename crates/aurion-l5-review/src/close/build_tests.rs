//! The checklist items, one pass and one fail each, on a ledger with a small chart.

use aurion_l1_ledger::period::{StatutoryPeriodSpec, StatutoryPeriodState, StatutoryTransition};
use aurion_l1_ledger::posting::{DocumentDates, DocumentType, IdempotencyKey, ProvenanceFacts};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, DocumentDraftInput, DraftLine, ManualTaxDeterminer, PriceMode,
    list_contacts, post, save_contact, save_draft,
};
use aurion_l2_subledger::matching::{
    ReconciliationInput, finalise_reconciliation, save_reconciliation,
};

use super::testing::{Bench, bench, date, gbp, utc};
use super::*;

fn month() -> CloseMonth {
    "2030-02".parse().expect("a month")
}

fn inputs() -> CloseInputs {
    CloseInputs {
        now: utc("2030-03-05T09:00:00Z"),
        backup_max_age_days: 31,
        snapshot: SnapshotStatus::Succeeded,
        rules: Vec::new(),
    }
}

fn build(b: &Bench, inputs: &CloseInputs) -> Checklist {
    build_checklist(&b.ledger, month(), inputs).expect("builds")
}

fn item<'a>(list: &'a Checklist, id: &str) -> &'a ChecklistItem {
    list.items
        .iter()
        .find(|item| item.id == id)
        .expect("an item of the checklist")
}

/// A bench with a recent backup, so only what a test changes can fail.
fn quiet() -> Bench {
    let mut b = bench();
    b.backup_made("2030-02-20T09:00:00Z");
    b
}

/// A customer receipt of 100.00 dated 2030-02-01 into bank 1000.
fn receipt(b: &mut Bench) {
    let at = b.tick();
    save_contact(
        &mut b.ledger,
        &ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: "A".to_owned(),
            state: ContactState::Active,
        },
        &b.actor,
        at,
    )
    .expect("saves");
    let who = list_contacts(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .contact_id;
    let (bank, receivables) = (b.account("1000"), b.account("1100"));
    let draft = save_draft(
        &mut b.ledger,
        &DocumentDraftInput {
            draft_id: None,
            document_type: DocumentType::CustomerReceipt,
            contact_id: Some(who),
            bank_account: Some(bank),
            to_bank_account: None,
            dates: DocumentDates::on(date("2030-02-01")),
            price_mode: PriceMode::Exclusive,
            narrative: "Receipt".to_owned(),
            lines: vec![DraftLine {
                account_id: receivables,
                description: String::new(),
                amount: gbp("100.00"),
                tax_code_id: None,
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
            }],
        },
        &b.actor,
    )
    .expect("saves");
    let at = b.tick();
    post(
        &mut b.ledger,
        draft,
        &ProvenanceFacts::authored(&b.actor, at),
        &b.actor,
        &IdempotencyKey::new("receipt-1").expect("a key"),
        at,
        aurion_l1_ledger::posting::CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    )
    .expect("posts");
}

fn reconcile(b: &mut Bench, on: &str) {
    let bank = b.account("1000");
    let status = save_reconciliation(
        &mut b.ledger,
        &ReconciliationInput {
            reconciliation_id: None,
            bank_account: bank,
            statement_date: date(on),
            statement_balance: gbp("0.00"),
        },
        &b.actor,
    )
    .expect("saves");
    let at = b.tick();
    finalise_reconciliation(&mut b.ledger, status.reconciliation_id, &b.actor, at)
        .expect("finalises");
}

#[test]
fn an_empty_vault_with_a_recent_backup_has_a_clear_checklist_of_ten_items() {
    let b = quiet();
    let list = build(&b, &inputs());
    assert_eq!(list.items.len(), 10);
    assert!(list.is_clear(), "{:?}", list.failing());
    assert!(
        list.items
            .iter()
            .all(|item| item.status == ItemStatus::Pass)
    );
}

#[test]
fn the_same_data_gives_the_same_digest_and_new_data_changes_it() {
    let mut b = quiet();
    let first = build(&b, &inputs());
    assert_eq!(first.digest, build(&b, &inputs()).digest);
    b.draft_journal("2030-02-10", &[("5000", "10.00"), ("4000", "-10.00")]);
    assert_ne!(first.digest, build(&b, &inputs()).digest);
}

#[test]
fn a_bank_account_with_postings_not_reconciled_to_month_end_fails_until_it_is() {
    let mut b = quiet();
    receipt(&mut b);
    let list = build(&b, &inputs());
    let bank = item(&list, item_ids::BANK_RECONCILED);
    assert_eq!(bank.status, ItemStatus::Fail);
    assert_eq!(bank.evidence.len(), 1);
    assert!(bank.evidence[0].note.contains("1000 reconciled to never"));

    reconcile(&mut b, "2030-02-15");
    assert_eq!(
        item(&build(&b, &inputs()), item_ids::BANK_RECONCILED).status,
        ItemStatus::Fail,
        "a statement before the month end is not enough"
    );
    reconcile(&mut b, "2030-02-28");
    assert_eq!(
        item(&build(&b, &inputs()), item_ids::BANK_RECONCILED).status,
        ItemStatus::Pass
    );
}

#[test]
fn a_draft_dated_in_the_month_fails_and_one_dated_after_it_does_not() {
    let mut b = quiet();
    b.draft_journal("2030-03-02", &[("5000", "10.00"), ("4000", "-10.00")]);
    assert_eq!(
        item(&build(&b, &inputs()), item_ids::NO_DRAFTS).status,
        ItemStatus::Pass
    );
    b.draft_journal("2030-02-10", &[("5000", "10.00"), ("4000", "-10.00")]);
    let list = build(&b, &inputs());
    let drafts = item(&list, item_ids::NO_DRAFTS);
    assert_eq!(drafts.status, ItemStatus::Fail);
    assert_eq!(drafts.evidence.len(), 1);
    assert!(
        drafts.evidence[0]
            .object_ref
            .starts_with("manual_journal_draft:")
    );
}

#[test]
fn an_unallocated_receipt_is_listed_for_review_with_the_cartridge_note_and_never_stops_the_close() {
    let mut b = quiet();
    receipt(&mut b);
    reconcile(&mut b, "2030-02-28");
    let mut with_note = inputs();
    with_note.rules.push(PackRule {
        item_id: "unallocated".to_owned(),
        kind: KIND_UNALLOCATED.to_owned(),
        label_key: "uk.unallocated.note".to_owned(),
        params: None,
    });
    let list = build(&b, &with_note);
    let unallocated = item(&list, item_ids::UNALLOCATED);
    assert_eq!(unallocated.status, ItemStatus::Review);
    assert_eq!(unallocated.evidence.len(), 1);
    assert!(unallocated.evidence[0].note.contains("uk.unallocated.note"));
    assert_eq!(unallocated.evidence[0].amount_minor, Some(-10_000));
    assert!(list.is_clear(), "{:?}", list.failing());
    assert!(
        item(&list, item_ids::CONTROL_EQUALS_OPEN_ITEMS)
            .evidence
            .is_empty(),
        "control and open items agree"
    );
}

#[test]
fn a_suspense_balance_fails_and_a_cleared_one_passes() {
    let mut b = quiet();
    b.post_journal("2030-02-10", &[("9999", "5.00"), ("4000", "-5.00")], "j1");
    let list = build(&b, &inputs());
    let suspense = item(&list, item_ids::SUSPENSE_ZERO);
    assert_eq!(suspense.status, ItemStatus::Fail);
    assert_eq!(suspense.evidence[0].amount_minor, Some(500));
    b.post_journal("2030-02-20", &[("9999", "-5.00"), ("4000", "5.00")], "j2");
    assert_eq!(
        item(&build(&b, &inputs()), item_ids::SUSPENSE_ZERO).status,
        ItemStatus::Pass
    );
}

#[test]
fn a_manual_journal_to_a_tax_account_in_the_month_is_listed_with_its_note() {
    let mut b = quiet();
    b.post_journal(
        "2030-03-10",
        &[("5000", "10.00"), ("2200", "-10.00")],
        "later",
    );
    assert_eq!(
        item(&build(&b, &inputs()), item_ids::TAX_MANUAL_JOURNALS).status,
        ItemStatus::Pass,
        "a journal dated after the month is not listed"
    );
    b.post_journal("2030-02-10", &[("5000", "10.00"), ("2200", "-10.00")], "in");
    let mut with_note = inputs();
    with_note.rules.push(PackRule {
        item_id: "tax-journals".to_owned(),
        kind: KIND_TAX_JOURNALS.to_owned(),
        label_key: "uk.tax_journal.note".to_owned(),
        params: None,
    });
    let list = build(&b, &with_note);
    let tax = item(&list, item_ids::TAX_MANUAL_JOURNALS);
    assert_eq!(tax.status, ItemStatus::Review);
    assert_eq!(tax.evidence.len(), 1);
    assert_eq!(tax.evidence[0].amount_minor, Some(-1_000));
    assert!(tax.evidence[0].note.contains("uk.tax_journal.note"));
    assert!(list.is_clear());
}

#[test]
fn an_open_statutory_period_ending_in_the_month_fails_until_it_is_finalised() {
    let mut b = quiet();
    let book = aurion_l1_ledger::chart::book(&b.ledger)
        .expect("a book")
        .book_id;
    let at = b.tick();
    let id = aurion_l1_ledger::period::define_statutory_period(
        &mut b.ledger,
        &StatutoryPeriodSpec {
            book_id: book,
            obligation: "vat".to_owned(),
            code: "2030-Q1".to_owned(),
            start: date("2030-01-01"),
            end: date("2030-02-28"),
        },
        &b.actor,
        at,
    )
    .expect("defines");
    let list = build(&b, &inputs());
    assert_eq!(
        item(&list, item_ids::STATUTORY_PERIOD).status,
        ItemStatus::Fail
    );
    let at = b.tick();
    aurion_l1_ledger::period::transition_statutory_period(
        &mut b.ledger,
        &StatutoryTransition {
            statutory_period_id: id,
            to: StatutoryPeriodState::Finalised,
            reason: None,
        },
        &b.actor,
        at,
    )
    .expect("finalises");
    assert_eq!(
        item(&build(&b, &inputs()), item_ids::STATUTORY_PERIOD).status,
        ItemStatus::Pass
    );
}

#[test]
fn the_backup_must_exist_and_be_no_older_than_the_limit() {
    let mut b = bench();
    let none = build(&b, &inputs());
    let missing = item(&none, item_ids::BACKUP_AGE);
    assert_eq!(missing.status, ItemStatus::Fail);
    assert!(missing.evidence[0].note.contains("no backup"));

    b.backup_made("2030-01-01T09:00:00Z");
    let old = build(&b, &inputs());
    let aged = item(&old, item_ids::BACKUP_AGE);
    assert_eq!(aged.status, ItemStatus::Fail);
    assert_eq!(aged.evidence[0].amount_minor, Some(63));

    b.backup_made("2030-03-01T09:00:00Z");
    assert_eq!(
        item(&build(&b, &inputs()), item_ids::BACKUP_AGE).status,
        ItemStatus::Pass
    );
}

#[test]
fn a_failed_closing_snapshot_fails_and_a_missing_record_does_not() {
    let b = quiet();
    let mut failed = inputs();
    failed.snapshot = SnapshotStatus::Failed("disk full".to_owned());
    let list = build(&b, &failed);
    let snapshot = item(&list, item_ids::CLOSING_SNAPSHOT);
    assert_eq!(snapshot.status, ItemStatus::Fail);
    assert_eq!(snapshot.evidence[0].note, "disk full");
    let mut none = inputs();
    none.snapshot = SnapshotStatus::NoRecord;
    assert!(build(&b, &none).is_clear());
}
