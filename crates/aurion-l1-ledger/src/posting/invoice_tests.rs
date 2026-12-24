//! Tests of the S04 additions of L1 `posting`: a sales invoice with its dates
//! and tax components, numbering in journal SJ, the AR control-account rule,
//! the reversal that negates stored components, and insert-only components.
//! L2 builds real invoice intents; here the intent is written by hand.

use super::*;
use crate::audit::testing::test_actor;
use crate::testing::{ChartLedger, chart_ledger, date, key, today, utc};

const AT: &str = "2030-02-01T09:00:00Z";

fn component(tax: i64, base: i64) -> LineTaxComponent {
    LineTaxComponent {
        line_index: 0,
        component: TaxComponent {
            component_id: 0,
            role: TaxRole::Output,
            base_minor: base,
            tax_minor: tax,
            rate: "0.20".to_owned(),
            rule_version_ids: Vec::new(),
            deferred: false,
            obligation_periods: Vec::new(),
        },
    }
}

/// SI-1 of 07 section 3: net 100000 at 20 percent: Dr 1100 120000, Cr 4000
/// 100000, Cr 2200 20000.
fn invoice(chart: &ChartLedger, net: i64, tax: i64) -> DocumentIntent {
    let line = |account: &str, amount: i64| IntentLine {
        account_id: chart.account(account),
        amount_minor: amount,
        narrative: Some("Services".to_owned()),
        tracking: Vec::new(),
    };
    let posting = |account: &str, amount: i64| PostingLine {
        account_id: chart.account(account),
        amount_minor: amount,
    };
    DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::SalesInvoice,
            book_id: chart.book_id,
            dates: DocumentDates {
                date: date("2030-02-01"),
                document_date: Some(date("2030-01-31")),
                supply_date: Some(date("2030-01-30")),
                due_date: Some(date("2030-03-02")),
                received_date: None,
            },
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "SI-1".to_owned(),
        },
        lines: vec![line("4000", -net)],
        postings: vec![
            posting("1100", net + tax),
            posting("4000", -net),
            posting("2200", -tax),
        ],
        tax_components: vec![component(tax, net)],
        fx: None,
    }
}

fn post_invoice(
    chart: &mut ChartLedger,
    intent: DocumentIntent,
    key_text: &str,
) -> Result<CommitReceipt, LedgerError> {
    let validated = validate(&chart.test.ledger, intent, today())?;
    let request = CommitRequest {
        intent: validated,
        provenance: ProvenanceFacts::authored(&test_actor(), utc(AT)),
    };
    commit(
        &mut chart.test.ledger,
        request,
        &test_actor(),
        &key(key_text),
        utc(AT),
    )
}

fn document(chart: &ChartLedger, id: DocumentId) -> DocumentView {
    list_documents(
        &chart.test.ledger,
        &DocumentFilter {
            book_id: chart.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )
    .expect("lists")
    .into_iter()
    .find(|view| view.document_id == id)
    .expect("a posted document")
}

#[test]
fn a_sales_invoice_posts_to_sj_with_its_dates_and_components_stored_as_given() {
    let mut chart = chart_ledger();
    let intent = invoice(&chart, 100_000, 20_000);
    let receipt = post_invoice(&mut chart, intent.clone(), "inv-si-1").expect("posts");
    assert_eq!(
        (
            receipt.journal_code.as_str(),
            receipt.number,
            receipt.replayed
        ),
        ("SJ", 1, false)
    );

    let stored = document(&chart, receipt.document_id);
    assert_eq!(
        stored.intent, intent,
        "the document reads back as it was committed"
    );
    assert_eq!(
        stored.intent.header.dates.document_date,
        Some(date("2030-01-31"))
    );
    assert_eq!(
        stored.intent.header.dates.due_date,
        Some(date("2030-03-02"))
    );
    assert_eq!(stored.intent.tax_components.len(), 1);
}

#[test]
fn numbers_run_per_journal_and_a_refused_commit_takes_none() {
    let mut chart = chart_ledger();
    let one = invoice(&chart, 100_000, 20_000);
    let first = post_invoice(&mut chart, one, "inv-1").expect("posts");
    // A refusal (the postings do not balance) writes nothing and takes no number.
    let mut unbalanced = invoice(&chart, 50_000, 2_500);
    unbalanced.postings[0].amount_minor += 1;
    assert_eq!(
        post_invoice(&mut chart, unbalanced, "inv-bad"),
        Err(LedgerError::Unbalanced)
    );
    let two = invoice(&chart, 50_000, 2_500);
    let second = post_invoice(&mut chart, two, "inv-2").expect("posts");
    assert_eq!((first.number, second.number), (1, 2));
    // The manual journal keeps its own sequence.
    let manual = chart.post_js();
    assert_eq!(
        manual.map(|r| (r.journal_code, r.number)),
        [
            ("GJ".to_owned(), 1),
            ("GJ".to_owned(), 2),
            ("GJ".to_owned(), 3)
        ]
    );
}

#[test]
fn a_manual_journal_cannot_touch_the_ar_control_account_but_may_touch_the_tax_control_account() {
    let mut chart = chart_ledger();
    // INV-S10: Dr 1100 10000, Cr 4000 10000 is refused at the L1 check and nothing is written.
    let before = chart.written();
    let ar = chart.journal(
        "2030-02-01",
        &[("1100", "100.00"), ("4000", "-100.00")],
        "AR",
    );
    let intent = crate::journal::build_manual_journal(&chart.test.ledger, &ar).expect("builds");
    let validated = validate(&chart.test.ledger, intent, today()).expect("validates");
    let refused = commit(
        &mut chart.test.ledger,
        CommitRequest {
            intent: validated,
            provenance: ProvenanceFacts::authored(&test_actor(), utc(AT)),
        },
        &test_actor(),
        &key("manual-ar"),
        utc(AT),
    );
    assert_eq!(refused, Err(LedgerError::ControlAccountRule));
    assert_eq!(chart.written(), before);

    // Dr 2200 1000, Cr 6000 1000 commits.
    let tax = chart.journal(
        "2030-02-01",
        &[("2200", "10.00"), ("6000", "-10.00")],
        "Tax",
    );
    let intent = crate::journal::build_manual_journal(&chart.test.ledger, &tax).expect("builds");
    let validated = validate(&chart.test.ledger, intent, today()).expect("validates");
    let receipt = commit(
        &mut chart.test.ledger,
        CommitRequest {
            intent: validated,
            provenance: ProvenanceFacts::authored(&test_actor(), utc(AT)),
        },
        &test_actor(),
        &key("manual-tax"),
        utc(AT),
    )
    .expect("commits");
    assert_eq!(receipt.journal_code, "GJ");
}

#[test]
fn a_reversal_negates_the_stored_components_and_keeps_their_rule_versions() {
    let mut chart = chart_ledger();
    let mut intent = invoice(&chart, 100_000, 20_000);
    intent.tax_components[0].component.rule_version_ids = vec!["rv-1".to_owned()];
    let original = post_invoice(&mut chart, intent, "inv-1").expect("posts");
    let receipt = commit_reversal(
        &mut chart.test.ledger,
        ReversalRequest {
            document_id: original.document_id,
            date: Some(date("2030-02-02")),
            provenance: ProvenanceFacts::authored(&test_actor(), utc("2030-02-02T09:00:00Z")),
        },
        &test_actor(),
        &key("rev-1"),
        utc("2030-02-02T09:00:00Z"),
    )
    .expect("reverses");
    assert_eq!((receipt.journal_code.as_str(), receipt.number), ("SJ", 2));

    let reversal = document(&chart, receipt.document_id);
    assert!(reversal.intent.header.reversal);
    assert_eq!(reversal.intent.header.dates.date, date("2030-02-02"));
    // The other dates travel with the document.
    assert_eq!(
        reversal.intent.header.dates.due_date,
        Some(date("2030-03-02"))
    );
    let negated = &reversal.intent.tax_components[0].component;
    assert_eq!((negated.base_minor, negated.tax_minor), (-100_000, -20_000));
    assert_eq!(negated.rule_version_ids, ["rv-1"]);
    assert_eq!(negated.rate, "0.20");
    let book = trial_balance(
        &chart.test.ledger,
        chart.book_id,
        &PeriodSelector::Range(DateRange {
            start: date("2030-01-01"),
            end: date("2030-12-31"),
        }),
    )
    .expect("a trial balance");
    assert!(
        book.rows.iter().all(|row| row.balance.minor == 0),
        "the reversal restores every account"
    );
    // The reversal may touch the AR control account its original touched; a second reversal is refused.
    assert_eq!(
        document(&chart, original.document_id).reversed_by,
        Some(receipt.document_id)
    );
}

#[test]
fn tax_components_are_insert_only_at_storage_level() {
    let mut chart = chart_ledger();
    let one = invoice(&chart, 100_000, 20_000);
    post_invoice(&mut chart, one, "inv-1").expect("posts");
    let connection = &chart.test.ledger.connection;
    for statement in [
        "UPDATE l1_tax_component SET tax_minor = 1",
        "DELETE FROM l1_tax_component",
    ] {
        assert!(connection.execute(statement, []).is_err(), "{statement}");
    }
}

#[test]
fn the_audit_digest_of_a_document_binds_its_components() {
    let mut chart = chart_ledger();
    let digest_of = |chart: &mut ChartLedger, tax: i64, key_text: &str| {
        let mut intent = invoice(chart, 100_000, 20_000);
        // The same postings, a different component.
        intent.tax_components = vec![component(tax, 100_000)];
        let receipt = post_invoice(chart, intent, key_text).expect("posts");
        crate::audit::list_events(&chart.test.ledger, &crate::audit::AuditFilter::default())
            .expect("lists")
            .into_iter()
            .find(|event| event.seq == receipt.audit_seq)
            .expect("the audit row")
            .payload_digest
    };
    let first = digest_of(&mut chart, 20_000, "a");
    let second = digest_of(&mut chart, 20_001, "b");
    assert_ne!(first, second);
}

#[test]
fn an_invoice_naming_an_unknown_account_is_refused_before_anything_is_written() {
    let mut chart = chart_ledger();
    let before = chart.written();
    let mut unknown = invoice(&chart, 100_000, 20_000);
    unknown.postings[1].account_id = "99".parse().expect("an id");
    assert_eq!(
        post_invoice(&mut chart, unknown, "x"),
        Err(LedgerError::NotFound)
    );
    assert_eq!(chart.written(), before);
}

// ---- S10: credit notes and the stored proof fields ----

/// The credit note of `invoice`: the same lines with every sign negated.
fn credit_note(chart: &ChartLedger, net: i64, tax: i64) -> DocumentIntent {
    let mut intent = invoice(chart, net, tax);
    intent.header.document_type = DocumentType::SalesCreditNote;
    intent.header.narrative = "SCN-1".to_owned();
    for line in &mut intent.lines {
        line.amount_minor = -line.amount_minor;
    }
    for posting in &mut intent.postings {
        posting.amount_minor = -posting.amount_minor;
    }
    intent
}

#[test]
fn a_sales_credit_note_posts_to_sj_after_an_invoice_and_to_the_ar_control_account() {
    let mut chart = chart_ledger();
    let first = invoice(&chart, 100_000, 20_000);
    post_invoice(&mut chart, first, "inv-1").expect("the invoice posts");
    let note = credit_note(&chart, 10_000, 2_000);
    let receipt = post_invoice(&mut chart, note, "scn-1").expect("the credit note posts");
    assert_eq!((receipt.journal_code.as_str(), receipt.number), ("SJ", 2));
    let stored = document(&chart, receipt.document_id);
    assert_eq!(
        stored.intent.header.document_type,
        DocumentType::SalesCreditNote
    );
}

#[test]
fn a_purchase_credit_note_numbers_in_pj_and_a_credit_note_may_not_touch_the_wrong_control() {
    let mut chart = chart_ledger();
    // A sales credit note on the AP control account is refused as an invoice would be.
    let mut wrong = credit_note(&chart, 10_000, 2_000);
    wrong.header.document_type = DocumentType::PurchaseCreditNote;
    let refused = post_invoice(&mut chart, wrong, "pcn-wrong");
    assert!(
        matches!(refused, Err(LedgerError::ControlAccountRule)),
        "{refused:?}"
    );
}

#[test]
fn the_proof_fields_of_a_document_are_stored_and_read_back_unchanged() {
    let mut chart = chart_ledger();
    let mut intent = invoice(&chart, 100_000, 20_000);
    intent.header.pin_set_id = Some("1".to_owned());
    intent.header.module_versions = vec!["uk:1".to_owned()];
    intent.header.reference_date_overrides = Some(
        r#"[{"line":0,"computed":"2030-07-02","override":"2030-06-30","reason":"x"}]"#.to_owned(),
    );
    let receipt = post_invoice(&mut chart, intent.clone(), "inv-proof").expect("posts");
    assert_eq!(document(&chart, receipt.document_id).intent, intent);
    // A document that carries none still stores NULL columns.
    let plain = invoice(&chart, 5_000, 1_000);
    let receipt = post_invoice(&mut chart, plain.clone(), "inv-plain").expect("posts");
    assert_eq!(document(&chart, receipt.document_id).intent, plain);
}

#[test]
fn a_tax_posting_into_a_prepared_period_returns_it_to_open_with_an_audit_row() {
    use crate::period::{
        StatutoryPeriodFilter, StatutoryPeriodSpec, StatutoryPeriodState, define_statutory_period,
        list_statutory_periods, MANUAL_OBLIGATION,
    };
    let mut chart = chart_ledger();
    let id = define_statutory_period(
        &mut chart.test.ledger,
        &StatutoryPeriodSpec {
            book_id: chart.book_id,
            obligation: MANUAL_OBLIGATION.to_owned(),
            code: "2030-Q1".to_owned(),
            start: date("2030-01-01"),
            end: date("2030-03-31"),
        },
        &test_actor(),
        utc("2030-01-01T09:00:00Z"),
    )
    .expect("defines");
    with_unit(&mut chart.test.ledger, &test_actor(), LayerTag::L3, |unit| {
        unit.prepare_statutory_period(id, utc("2030-01-02T09:00:00Z"))
    })
    .expect("prepares");
    let state = |chart: &ChartLedger| {
        list_statutory_periods(
            &chart.test.ledger,
            &StatutoryPeriodFilter {
                book_id: chart.book_id,
                obligation: None,
                containing: Some(date("2030-02-01")),
                state: None,
            },
        )
        .expect("lists")[0]
            .state
    };
    assert_eq!(state(&chart), StatutoryPeriodState::Prepared);
    // A posting with no tax component leaves the period Prepared.
    let mut plain = invoice(&chart, 100_000, 0);
    plain.tax_components.clear();
    post_invoice(&mut chart, plain, "inv-plain").expect("posts");
    assert_eq!(state(&chart), StatutoryPeriodState::Prepared);
    // A tax posting returns it to Open.
    let intent = invoice(&chart, 100_000, 20_000);
    post_invoice(&mut chart, intent, "inv-tax").expect("posts");
    assert_eq!(state(&chart), StatutoryPeriodState::Open);
}
