//! The checklist items, one pass and one fail each, on a ledger with a small chart.

use aurion_l1_ledger::period::{StatutoryPeriodSpec, StatutoryPeriodState, StatutoryTransition};
use aurion_l1_ledger::posting::{DocumentDates, DocumentType, IdempotencyKey, ProvenanceFacts};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, DocumentDraftInput, DraftLine, ManualTaxDeterminer, PriceMode,
    RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, list_contacts, list_tax_codes,
    post, save_contact, save_draft, save_tax_code,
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
        configuration: Default::default(),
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
            supplier_reference: None,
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
                quantity: None,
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

// ---- pack-declared items ----

use aurion_l1_ledger::chart::{TrackingInput, TrackingValueId, list_tracking, save_tracking};

fn contact(b: &mut Bench) -> aurion_l2_subledger::ContactId {
    let at = b.tick();
    save_contact(
        &mut b.ledger,
        &ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: "C".to_owned(),
            state: ContactState::Active,
        },
        &b.actor,
        at,
    )
    .expect("saves");
    list_contacts(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .contact_id
}

/// A category `Project` with the value `Alpha`; returns the value.
fn project_alpha(b: &mut Bench) -> TrackingValueId {
    let at = b.tick();
    save_tracking(
        &mut b.ledger,
        &TrackingInput::Category {
            category_id: None,
            name: "Project".to_owned(),
            active: true,
        },
        &b.actor,
        at,
    )
    .expect("saves");
    let category = list_tracking(&b.ledger).expect("lists")[0].category_id;
    let at = b.tick();
    save_tracking(
        &mut b.ledger,
        &TrackingInput::Value {
            value_id: None,
            category_id: category,
            name: "Alpha".to_owned(),
            active: true,
        },
        &b.actor,
        at,
    )
    .expect("saves");
    list_tracking(&b.ledger).expect("lists")[0].values[0].value_id
}

/// A posted document of `kind` with one 50.00 line on `account`, dated `on`.
fn posted_line(
    b: &mut Bench,
    kind: DocumentType,
    account: &str,
    dates: DocumentDates,
    tracking: Vec<TrackingValueId>,
    key: &str,
) {
    let who = contact(b);
    let account_id = b.account(account);
    let at = b.tick();
    let tax = b.account("2200");
    save_tax_code(
        &mut b.ledger,
        &TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: format!("Z-{key}"),
            rate: "0.00".to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: RoundingLevel::Line,
            state: TaxCodeState::Active,
        },
        &b.actor,
        at,
    )
    .expect("saves");
    let zero = list_tax_codes(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .tax_code_id;
    let draft = save_draft(
        &mut b.ledger,
        &DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: Some(who),
            bank_account: None,
            to_bank_account: None,
            dates,
            price_mode: PriceMode::Exclusive,
            narrative: "Line".to_owned(),
            lines: vec![DraftLine {
                account_id,
                description: String::new(),
                amount: gbp("50.00"),
                tax_code_id: Some(zero),
                reference_date_override: None,
                original_line: None,
                tracking,
                quantity: None,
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
        &IdempotencyKey::new(key).expect("a key"),
        at,
        aurion_l1_ledger::posting::CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    )
    .expect("posts");
}

fn rule(kind: &str, params: Option<serde_json::Value>) -> PackRule {
    PackRule {
        item_id: format!("pack.{kind}"),
        kind: kind.to_owned(),
        label_key: "label".to_owned(),
        params,
    }
}

fn with(rule: PackRule) -> CloseInputs {
    let mut with = inputs();
    with.rules.push(rule);
    with
}

#[test]
fn a_required_category_fails_an_untagged_sales_line_and_passes_a_tagged_one() {
    let mut b = quiet();
    let alpha = project_alpha(&mut b);
    let required = with(rule(
        KIND_REQUIRED_CATEGORY,
        Some(serde_json::json!({"category": "Project"})),
    ));
    posted_line(
        &mut b,
        DocumentType::SalesInvoice,
        "4000",
        DocumentDates::on(date("2030-02-03")),
        vec![alpha],
        "s1",
    );
    let tagged = build(&b, &required);
    assert_eq!(
        item(&tagged, "pack.RequiredTrackingCategory").status,
        ItemStatus::Pass
    );

    posted_line(
        &mut b,
        DocumentType::SalesInvoice,
        "4000",
        DocumentDates::on(date("2030-02-04")),
        Vec::new(),
        "s2",
    );
    let list = build(&b, &required);
    let required_item = item(&list, "pack.RequiredTrackingCategory");
    assert_eq!(required_item.status, ItemStatus::Fail);
    assert_eq!(required_item.evidence.len(), 1);
    assert_eq!(required_item.evidence[0].amount_minor, Some(-5_000));
    assert!(!list.is_clear());
}

#[test]
fn a_required_category_rule_that_cannot_be_read_fails_instead_of_passing() {
    let b = quiet();
    for params in [None, Some(serde_json::json!({"category": "Nope"}))] {
        let list = build(&b, &with(rule(KIND_REQUIRED_CATEGORY, params)));
        assert_eq!(
            item(&list, "pack.RequiredTrackingCategory").status,
            ItemStatus::Fail
        );
        assert!(!list.is_clear());
    }
}

#[test]
fn an_untagged_line_is_listed_for_review_and_never_stops_the_close() {
    let mut b = quiet();
    posted_line(
        &mut b,
        DocumentType::SalesInvoice,
        "4000",
        DocumentDates::on(date("2030-02-03")),
        Vec::new(),
        "s1",
    );
    let list = build(&b, &with(rule(KIND_UNTAGGED_LINE, None)));
    let untagged = item(&list, "pack.UntaggedLine");
    assert_eq!(untagged.status, ItemStatus::Review);
    assert_eq!(untagged.evidence.len(), 1);
    assert!(list.is_clear());
}

#[test]
fn a_bill_open_longer_than_the_window_is_listed_for_review() {
    let mut b = quiet();
    let mut dates = DocumentDates::on(date("2030-01-05"));
    dates.due_date = Some(date("2030-01-20"));
    posted_line(
        &mut b,
        DocumentType::PurchaseBill,
        "5000",
        dates,
        Vec::new(),
        "p1",
    );
    let long = build(
        &b,
        &with(rule(
            KIND_UNPAID_BILL_WINDOW,
            Some(serde_json::json!({"days": 30})),
        )),
    );
    let listed = item(&long, "pack.UnpaidBillWindow");
    assert_eq!(listed.status, ItemStatus::Review);
    assert_eq!(listed.evidence.len(), 1);
    assert!(long.is_clear());
    let wide = build(
        &b,
        &with(rule(
            KIND_UNPAID_BILL_WINDOW,
            Some(serde_json::json!({"days": 60})),
        )),
    );
    assert_eq!(
        item(&wide, "pack.UnpaidBillWindow").status,
        ItemStatus::Pass
    );
    let bad = build(&b, &with(rule(KIND_UNPAID_BILL_WINDOW, None)));
    assert_eq!(item(&bad, "pack.UnpaidBillWindow").status, ItemStatus::Fail);
}

#[test]
fn a_required_category_can_cover_income_lines_only() {
    let mut b = quiet();
    project_alpha(&mut b);
    let income_only = with(rule(
        KIND_REQUIRED_CATEGORY,
        Some(serde_json::json!({"category": "Project", "account_types": ["income"]})),
    ));
    // An untagged expense line is outside the rule; an untagged income line fails it.
    posted_line(
        &mut b,
        DocumentType::PurchaseBill,
        "5000",
        DocumentDates::on(date("2030-02-03")),
        Vec::new(),
        "p1",
    );
    let list = build(&b, &income_only);
    assert_eq!(item(&list, "pack.RequiredTrackingCategory").status, ItemStatus::Pass);
    posted_line(
        &mut b,
        DocumentType::SalesInvoice,
        "4000",
        DocumentDates::on(date("2030-02-04")),
        Vec::new(),
        "s1",
    );
    let list = build(&b, &income_only);
    let failing = item(&list, "pack.RequiredTrackingCategory");
    assert_eq!(failing.status, ItemStatus::Fail);
    assert_eq!(failing.evidence.len(), 1);
    // An account type the crate does not know makes the rule unreadable: it fails.
    let odd = with(rule(
        KIND_REQUIRED_CATEGORY,
        Some(serde_json::json!({"category": "Project", "account_types": ["asset"]})),
    ));
    assert_eq!(
        item(&build(&b, &odd), "pack.RequiredTrackingCategory").status,
        ItemStatus::Fail
    );
}

#[test]
fn a_window_in_months_runs_to_the_same_day_of_the_later_month() {
    // Worked by hand: a bill due 2029-08-31 has six months until 2030-02-28 (February is
    // shorter), so on the month end 2030-02-28 the window has not yet run; due one day
    // earlier, 2029-08-30, it ran on 2030-02-28 as well (the day does not exist), and due
    // 2029-08-27 it ran on 2030-02-27, before the month end.
    for (due, listed) in [("2029-08-31", 0), ("2029-08-30", 0), ("2029-08-27", 1)] {
        let mut b = quiet();
        let mut dates = DocumentDates::on(date("2029-08-01"));
        dates.due_date = Some(date(due));
        posted_line(&mut b, DocumentType::PurchaseBill, "5000", dates, Vec::new(), "p1");
        let list = build(
            &b,
            &with(rule(
                KIND_UNPAID_BILL_WINDOW,
                Some(serde_json::json!({"months": 6})),
            )),
        );
        assert_eq!(item(&list, "pack.UnpaidBillWindow").evidence.len(), listed, "due {due}");
    }
}
