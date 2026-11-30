//! Tests of validate, commit, reversal, the trial balance and the document
//! list. Amounts are minor units of GBP; `+` is debit, `-` is credit.

use super::*;
use crate::audit::testing::test_actor;
use crate::audit::{AuditFilter, AuditRange, list_events, verify_chain};
use crate::canonical::sha256_hex;
use crate::chart::{AccountInput, ChartFilter, list_accounts, save_account};
use crate::journal::{build_manual_journal, reverse_manual_journal};
use crate::testing::{ChartLedger, chart_ledger, date, key, today, utc};

fn authored(at: &str) -> ProvenanceFacts {
    ProvenanceFacts::authored(&test_actor(), utc(at))
}

fn validated(chart: &ChartLedger, input: &crate::journal::ManualJournalInput) -> ValidatedIntent {
    let intent = build_manual_journal(&chart.test.ledger, input).expect("builds");
    validate(&chart.test.ledger, intent, today()).expect("validates")
}

fn commit_at(
    chart: &mut ChartLedger,
    input: &crate::journal::ManualJournalInput,
    key_text: &str,
    at: &str,
) -> Result<CommitReceipt, LedgerError> {
    let request = CommitRequest {
        intent: validated(chart, input),
        provenance: authored(at),
    };
    commit(
        &mut chart.test.ledger,
        request,
        &test_actor(),
        &key(key_text),
        utc(at),
    )
}

fn january(chart: &ChartLedger) -> TrialBalance {
    trial_balance(
        &chart.test.ledger,
        chart.book_id,
        &PeriodSelector::Range(DateRange {
            start: date("2030-01-01"),
            end: date("2030-01-31"),
        }),
    )
    .expect("a trial balance")
}

/// The rows of a trial balance as (account code, signed minor units).
fn by_code(chart: &ChartLedger, balance: &TrialBalance) -> Vec<(String, i64)> {
    let accounts = list_accounts(&chart.test.ledger, &ChartFilter::default()).expect("lists");
    balance
        .rows
        .iter()
        .map(|row| {
            let code = accounts
                .iter()
                .find(|account| account.account_id == row.account_id)
                .expect("an account")
                .code
                .clone();
            assert_eq!(row.balance.currency.alpha3(), "GBP");
            (code, row.balance.minor)
        })
        .collect()
}

fn all_documents(chart: &ChartLedger) -> Vec<DocumentView> {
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
}

#[test]
fn validate_names_the_general_journal_for_a_manual_journal() {
    let chart = chart_ledger();
    let intent = build_manual_journal(&chart.test.ledger, &chart.j1()).expect("builds");
    let validated = validate(&chart.test.ledger, intent.clone(), today()).expect("validates");
    assert_eq!(validated.intent(), &intent);
    let code: String = chart
        .test
        .ledger
        .connection
        .query_row(
            "SELECT code FROM l1_journal WHERE journal_id = ?1",
            [validated.journal_id().0],
            |row| row.get(0),
        )
        .expect("the journal");
    assert_eq!(code, "GJ");
}

#[test]
fn validate_refuses_an_inactive_or_unknown_account_and_an_empty_intent() {
    let mut chart = chart_ledger();
    let intent = build_manual_journal(&chart.test.ledger, &chart.j2()).expect("builds");

    let mut unknown = intent.clone();
    unknown.postings[0].account_id = "99".parse().expect("an id");
    assert_eq!(
        validate(&chart.test.ledger, unknown, today()),
        Err(LedgerError::NotFound)
    );
    let mut unknown_line = intent.clone();
    unknown_line.lines[1].account_id = "99".parse().expect("an id");
    assert_eq!(
        validate(&chart.test.ledger, unknown_line, today()),
        Err(LedgerError::NotFound)
    );

    let mut empty = intent.clone();
    empty.postings.clear();
    assert_eq!(
        validate(&chart.test.ledger, empty, today()),
        Err(LedgerError::ShapeInvalid)
    );

    let mut other_book = intent.clone();
    other_book.header.book_id = "9".parse().expect("an id");
    assert_eq!(
        validate(&chart.test.ledger, other_book, today()),
        Err(LedgerError::NotFound)
    );

    // Deactivate 6000 (Rent): J2 can no longer be validated.
    let rent = list_accounts(&chart.test.ledger, &ChartFilter::default())
        .expect("lists")
        .into_iter()
        .find(|account| account.code == "6000")
        .expect("6000");
    let deactivated = AccountInput {
        account_id: Some(rent.account_id),
        code: rent.code,
        name: rent.name,
        alt_name: rent.alt_name,
        account_type: rent.account_type,
        flags: rent.flags,
        analysis_class: rent.analysis_class,
        active: false,
    };
    save_account(
        &mut chart.test.ledger,
        &deactivated,
        &test_actor(),
        utc("2030-01-02T09:00:00Z"),
    )
    .expect("deactivates");
    assert_eq!(
        validate(&chart.test.ledger, intent, today()),
        Err(LedgerError::AccountInactive)
    );
}

#[test]
fn an_intent_that_claims_to_be_a_reversal_is_not_validated() {
    // A reversal is built only by `commit_reversal`, from the stored
    // original; a hand-made intent cannot take that path around its rules.
    let mut chart = chart_ledger();
    let receipts = chart.post_js();
    let intent = build_manual_journal(&chart.test.ledger, &chart.j2()).expect("builds");

    let mut flagged = intent.clone();
    flagged.header.reversal = true;
    assert_eq!(
        validate(&chart.test.ledger, flagged, today()),
        Err(LedgerError::ShapeInvalid)
    );
    let mut linked = intent;
    linked.header.reverses_document_id = Some(receipts[0].document_id);
    assert_eq!(
        validate(&chart.test.ledger, linked, today()),
        Err(LedgerError::ShapeInvalid)
    );
}

/// The canonical JSON of J1 as posted in the test below, written out by
/// hand: the document header, the lines and the postings, each with every
/// non-null column of its stored row. Its SHA-256 was taken with Python's
/// `hashlib`, not with this crate.
const J1_PAYLOAD: &str = concat!(
    r#"{"header":{"adjustment":false,"approved_at":"2030-01-05T09:00:00Z","#,
    r#""approved_by":"1","book_id":"1","date":"2030-01-05","decision":"authored","#,
    r#""document_id":"1","document_type":"manual_journal","idempotency_key":"K-J1","#,
    r#""journal_id":"1","narrative":"J1","number":1,"origin":"human","reversal":false},"#,
    r#""lines":[{"account_id":"2","amount_minor":"500000","document_id":"1","line_index":0},"#,
    r#"{"account_id":"7","amount_minor":"-500000","document_id":"1","line_index":1}],"#,
    r#""postings":[{"account_id":"2","amount_minor":"500000","document_id":"1","posting_index":0},"#,
    r#"{"account_id":"7","amount_minor":"-500000","document_id":"1","posting_index":1}]}"#
);
const J1_PAYLOAD_DIGEST: &str = "28ff969e0e60ee458f1c40c719abb48909b9567ebe700d2373fa9f276eb14f1f";

#[test]
fn commit_writes_the_document_its_lines_its_postings_and_one_audit_row() {
    let mut chart = chart_ledger();
    let before = chart.written();
    let j1 = chart.j1();
    let receipt = commit_at(&mut chart, &j1, "K-J1", "2030-01-05T09:00:00Z").expect("commits");

    assert_eq!(
        receipt,
        CommitReceipt {
            document_id: "1".parse().expect("an id"),
            journal_code: "GJ".to_owned(),
            number: 1,
            number_prefix: None,
            audit_seq: 12,
            replayed: false,
        }
    );
    let after = chart.written();
    assert_eq!(after[0] - before[0], 1, "one document");
    assert_eq!(after[1] - before[1], 2, "two lines");
    assert_eq!(after[2] - before[2], 2, "two postings");
    assert_eq!(after[3] - before[3], 1, "one audit row");

    let sum: i64 = chart
        .test
        .ledger
        .connection
        .query_row("SELECT SUM(amount_minor) FROM l1_posting", [], |row| {
            row.get(0)
        })
        .expect("sums");
    assert_eq!(sum, 0, "the postings of a commit sum to zero");
    let transaction_columns: i64 = chart
        .test
        .ledger
        .connection
        .query_row(
            "SELECT COUNT(*) FROM l1_posting \
             WHERE txn_currency IS NOT NULL OR txn_amount_minor IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .expect("counts");
    assert_eq!(transaction_columns, 0, "the transaction columns stay NULL");
    let opaque_columns: i64 = chart
        .test
        .ledger
        .connection
        .query_row(
            "SELECT COUNT(*) FROM l1_document WHERE pin_set_id IS NOT NULL \
             OR module_versions IS NOT NULL OR reference_date_overrides IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .expect("counts");
    assert_eq!(
        opaque_columns, 0,
        "nothing writes the opaque header columns"
    );

    let events = list_events(&chart.test.ledger, &AuditFilter::default()).expect("lists");
    let posted = events.last().expect("an audit row");
    assert_eq!(posted.seq, 12);
    assert_eq!(posted.action.as_str(), "DOCUMENT_POSTED");
    assert_eq!(posted.object_ref, "document:1");
    assert_eq!(posted.utc, utc("2030-01-05T09:00:00Z"));
    assert_eq!(posted.actor, test_actor().actor_ref());
    assert_eq!(sha256_hex(J1_PAYLOAD.as_bytes()), J1_PAYLOAD_DIGEST);
    assert_eq!(posted.payload_digest, J1_PAYLOAD_DIGEST);
    assert!(
        verify_chain(&chart.test.ledger, &AuditRange::ALL)
            .expect("verifies")
            .ok
    );
}

#[test]
fn an_unbalanced_posting_set_is_refused_at_commit_and_writes_nothing() {
    let mut chart = chart_ledger();
    let before = chart.written();

    // A hand-made intent whose postings do not sum to zero: it passes
    // validate, which checks accounts, and is refused by commit.
    let mut intent = build_manual_journal(&chart.test.ledger, &chart.j2()).expect("builds");
    intent.postings[1].amount_minor = -119_999;
    intent.lines[1].amount_minor = -119_999;
    let request = CommitRequest {
        intent: validate(&chart.test.ledger, intent, today()).expect("validates"),
        provenance: authored("2030-01-15T09:00:00Z"),
    };
    assert_eq!(
        commit(
            &mut chart.test.ledger,
            request,
            &test_actor(),
            &key("K-J2"),
            utc("2030-01-15T09:00:00Z"),
        ),
        Err(LedgerError::Unbalanced)
    );
    assert_eq!(
        chart.written(),
        before,
        "no document, line, posting or audit row"
    );

    // The key was not used up, and the next number is still 1.
    let j2 = chart.j2();
    let receipt = commit_at(&mut chart, &j2, "K-J2", "2030-01-15T09:00:00Z").expect("commits");
    assert_eq!(receipt.number, 1);
    assert!(!receipt.replayed);
}

#[test]
fn a_posting_sum_that_would_wrap_to_zero_is_unbalanced() {
    // In 64 bits MAX + MAX + 2 wraps round to zero. The sum is taken in 128
    // bits, so the set is what it is: unbalanced.
    let mut chart = chart_ledger();
    let mut intent = build_manual_journal(&chart.test.ledger, &chart.j2()).expect("builds");
    let extra = intent.postings[0].clone();
    intent.postings[0].amount_minor = i64::MAX;
    intent.postings[1].amount_minor = i64::MAX;
    intent.postings.push(PostingLine {
        amount_minor: 2,
        ..extra
    });
    let request = CommitRequest {
        intent: validate(&chart.test.ledger, intent, today()).expect("validates"),
        provenance: authored("2030-01-15T09:00:00Z"),
    };
    assert_eq!(
        commit(
            &mut chart.test.ledger,
            request,
            &test_actor(),
            &key("K"),
            utc("2030-01-15T09:00:00Z"),
        ),
        Err(LedgerError::Unbalanced)
    );
    assert_eq!(chart.count("l1_document"), 0);
}

#[test]
fn numbers_run_per_journal_from_one_without_a_gap() {
    let mut chart = chart_ledger();
    let receipts = chart.post_js();
    assert_eq!(
        receipts
            .iter()
            .map(|receipt| receipt.number)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(
        receipts
            .iter()
            .map(|receipt| receipt.audit_seq)
            .collect::<Vec<_>>(),
        [12, 13, 14]
    );
    for receipt in &receipts {
        assert_eq!(receipt.journal_code, "GJ");
    }
}

#[test]
fn a_repeated_key_returns_the_first_receipt_and_writes_nothing() {
    let mut chart = chart_ledger();
    let j2 = chart.j2();
    let first = commit_at(&mut chart, &j2, "K1", "2030-01-15T09:00:00Z").expect("commits");
    let written = chart.written();

    let again = commit_at(&mut chart, &j2, "K1", "2030-01-16T09:00:00Z").expect("replays");
    assert_eq!(
        again,
        CommitReceipt {
            replayed: true,
            ..first.clone()
        }
    );
    assert_eq!(
        chart.written(),
        written,
        "one document, one number, one audit row"
    );

    // The key answers with the first receipt even for another journal.
    let j3 = chart.j3();
    let other = commit_at(&mut chart, &j3, "K1", "2030-01-20T09:00:00Z").expect("replays");
    assert_eq!(other.document_id, first.document_id);
    assert!(other.replayed);
    assert_eq!(chart.written(), written);

    // A new key posts a new document with the next number.
    let next = commit_at(&mut chart, &j3, "K2", "2030-01-20T09:00:00Z").expect("commits");
    assert_eq!(next.number, 2);
    assert!(!next.replayed);
}

#[test]
fn commit_refuses_the_provenance_combinations_of_d62() {
    let mut chart = chart_ledger();
    let j1 = chart.j1();
    let at = "2030-01-05T09:00:00Z";
    let human = authored(at);
    let refused: Vec<(&str, ProvenanceFacts)> = vec![
        (
            "human with a source",
            ProvenanceFacts {
                source_ref: Some("proposal:1".to_owned()),
                ..human.clone()
            },
        ),
        (
            "human accepted unchanged",
            ProvenanceFacts {
                decision: Decision::AcceptedUnchanged,
                ..human.clone()
            },
        ),
        (
            "human accepted edited",
            ProvenanceFacts {
                decision: Decision::AcceptedEdited,
                ..human.clone()
            },
        ),
        (
            "human with a guardrail result",
            ProvenanceFacts {
                guardrails_clear: Some(true),
                ..human.clone()
            },
        ),
        (
            "rule without a source",
            ProvenanceFacts {
                origin: Origin::Rule,
                decision: Decision::AcceptedUnchanged,
                guardrails_clear: Some(true),
                ..human.clone()
            },
        ),
        (
            "rule authored",
            ProvenanceFacts {
                origin: Origin::Rule,
                source_ref: Some("proposal:1".to_owned()),
                guardrails_clear: Some(false),
                ..human.clone()
            },
        ),
        (
            "rule without a guardrail result",
            ProvenanceFacts {
                origin: Origin::Rule,
                source_ref: Some("proposal:1".to_owned()),
                decision: Decision::AcceptedEdited,
                ..human.clone()
            },
        ),
        (
            "model without a source",
            ProvenanceFacts {
                origin: Origin::Model,
                decision: Decision::AcceptedUnchanged,
                ..human.clone()
            },
        ),
        (
            "model authored",
            ProvenanceFacts {
                origin: Origin::Model,
                source_ref: Some("proposal:1".to_owned()),
                ..human.clone()
            },
        ),
        (
            "model with a guardrail result",
            ProvenanceFacts {
                origin: Origin::Model,
                source_ref: Some("proposal:1".to_owned()),
                decision: Decision::AcceptedUnchanged,
                guardrails_clear: Some(false),
                ..human.clone()
            },
        ),
    ];
    for (case, provenance) in refused {
        let request = CommitRequest {
            intent: validated(&chart, &j1),
            provenance,
        };
        assert_eq!(
            commit(
                &mut chart.test.ledger,
                request,
                &test_actor(),
                &key("K"),
                utc(at),
            ),
            Err(LedgerError::ProvenanceInvalid),
            "{case}"
        );
    }
    assert_eq!(chart.count("l1_document"), 0, "nothing written");

    // The accepted combinations: human authored; rule and model accepted
    // with a source, a rule also with its guardrail result.
    let accepted: Vec<(&str, ProvenanceFacts)> = vec![
        ("K-human", human.clone()),
        (
            "K-rule",
            ProvenanceFacts {
                origin: Origin::Rule,
                source_ref: Some("proposal:1".to_owned()),
                decision: Decision::AcceptedUnchanged,
                guardrails_clear: Some(false),
                group_ref: Some("batch:1".to_owned()),
                ..human.clone()
            },
        ),
        (
            "K-model",
            ProvenanceFacts {
                origin: Origin::Model,
                source_ref: Some("proposal:2".to_owned()),
                decision: Decision::AcceptedEdited,
                ..human.clone()
            },
        ),
    ];
    for (key_text, provenance) in accepted {
        let request = CommitRequest {
            intent: validated(&chart, &j1),
            provenance: provenance.clone(),
        };
        let receipt = commit(
            &mut chart.test.ledger,
            request,
            &test_actor(),
            &key(key_text),
            utc(at),
        )
        .expect(key_text);
        let stored = all_documents(&chart)
            .into_iter()
            .find(|document| document.document_id == receipt.document_id)
            .expect("the document");
        assert_eq!(stored.provenance, provenance, "{key_text}");
    }
}

#[test]
fn the_trial_balance_of_js_is_the_figures_of_inv_l02() {
    let mut chart = chart_ledger();
    chart.post_js();
    let balance = january(&chart);
    assert_eq!(
        by_code(&chart, &balance),
        [
            ("1010".to_owned(), 680_000),
            ("3000".to_owned(), -500_000),
            ("4000".to_owned(), -300_000),
            ("6000".to_owned(), 120_000),
        ]
    );
    assert_eq!(balance.total.minor, 0);
    assert_eq!(balance.total.currency.alpha3(), "GBP");
    assert_eq!(balance.book_id, chart.book_id);
}

#[test]
fn the_trial_balance_counts_postings_dated_within_the_range_both_ends_included() {
    let mut chart = chart_ledger();
    chart.post_js();
    let range = |start: &str, end: &str| {
        let balance = trial_balance(
            &chart.test.ledger,
            chart.book_id,
            &PeriodSelector::Range(DateRange {
                start: date(start),
                end: date(end),
            }),
        )
        .expect("a trial balance");
        assert_eq!(balance.total.minor, 0, "{start} to {end}");
        by_code(&chart, &balance)
    };

    // J1 is dated 2030-01-05, J2 2030-01-15, J3 2030-01-20.
    assert_eq!(
        range("2030-01-05", "2030-01-05"),
        [("1010".to_owned(), 500_000), ("3000".to_owned(), -500_000)],
        "a one-day range holds the journal of that day"
    );
    assert_eq!(
        range("2030-01-06", "2030-01-15"),
        [("1010".to_owned(), -120_000), ("6000".to_owned(), 120_000)],
        "the end date is included, the day before the start is not"
    );
    assert_eq!(
        range("2030-01-15", "2030-01-19"),
        [("1010".to_owned(), -120_000), ("6000".to_owned(), 120_000)],
        "the start date is included, the day after the end is not"
    );
    assert_eq!(
        range("0001-01-01", "2030-01-19"),
        [
            ("1010".to_owned(), 380_000),
            ("3000".to_owned(), -500_000),
            ("6000".to_owned(), 120_000),
        ],
        "a range from 0001-01-01 gives balances at its end date"
    );
    assert_eq!(range("2030-02-01", "2030-12-31"), Vec::new());
    assert_eq!(
        range("2030-01-31", "2030-01-01"),
        Vec::new(),
        "a range that ends before it starts holds nothing"
    );
}

#[test]
fn an_account_whose_postings_cancel_still_has_a_row() {
    let mut chart = chart_ledger();
    let receipts = chart.post_js();
    reverse_manual_journal(
        &mut chart.test.ledger,
        receipts[1].document_id,
        Some(date("2030-01-16")),
        &test_actor(),
        &key("K-R2"),
        utc("2030-01-25T09:00:00Z"),
    )
    .expect("reverses J2");
    assert_eq!(
        by_code(&chart, &january(&chart)),
        [
            ("1010".to_owned(), 800_000),
            ("3000".to_owned(), -500_000),
            ("4000".to_owned(), -300_000),
            ("6000".to_owned(), 0),
        ]
    );
}

#[test]
fn the_trial_balance_of_an_unknown_book_is_not_found() {
    let chart = chart_ledger();
    assert_eq!(
        trial_balance(
            &chart.test.ledger,
            "9".parse().expect("an id"),
            &PeriodSelector::Range(DateRange {
                start: date("2030-01-01"),
                end: date("2030-01-31"),
            }),
        ),
        Err(LedgerError::NotFound)
    );
}

/// The canonical JSON of the reversal of J1 in the test below, by hand; its
/// SHA-256 from Python's `hashlib`.
const R1_PAYLOAD: &str = concat!(
    r#"{"header":{"adjustment":false,"approved_at":"2030-01-07T09:00:00Z","#,
    r#""approved_by":"1","book_id":"1","date":"2030-01-06","decision":"authored","#,
    r#""document_id":"2","document_type":"manual_journal","idempotency_key":"K-R1","#,
    r#""journal_id":"1","narrative":"J1","number":2,"origin":"human","reversal":true,"#,
    r#""reverses_document_id":"1"},"#,
    r#""lines":[{"account_id":"2","amount_minor":"-500000","document_id":"2","line_index":0},"#,
    r#"{"account_id":"7","amount_minor":"500000","document_id":"2","line_index":1}],"#,
    r#""postings":[{"account_id":"2","amount_minor":"-500000","document_id":"2","posting_index":0},"#,
    r#"{"account_id":"7","amount_minor":"500000","document_id":"2","posting_index":1}]}"#
);
const R1_PAYLOAD_DIGEST: &str = "7ce3e007c0dd53223b91e3d2b9c8c9d16b70345e794daee41436d3e89c616e41";

#[test]
fn a_reversal_is_a_new_document_that_negates_the_original_exactly() {
    let mut chart = chart_ledger();
    let j1 = chart.j1();
    let original = commit_at(&mut chart, &j1, "K-J1", "2030-01-05T09:00:00Z").expect("commits");
    let original_view = all_documents(&chart).remove(0);
    let before = chart.written();

    let request = ReversalRequest {
        document_id: original.document_id,
        date: Some(date("2030-01-06")),
        provenance: authored("2030-01-07T09:00:00Z"),
    };
    let receipt = commit_reversal(
        &mut chart.test.ledger,
        request,
        &test_actor(),
        &key("K-R1"),
        utc("2030-01-07T09:00:00Z"),
    )
    .expect("reverses");
    assert_eq!(
        receipt,
        CommitReceipt {
            document_id: "2".parse().expect("an id"),
            journal_code: "GJ".to_owned(),
            number: 2,
            number_prefix: None,
            audit_seq: 13,
            replayed: false,
        }
    );
    let after = chart.written();
    assert_eq!(
        [
            after[0] - before[0],
            after[1] - before[1],
            after[2] - before[2],
            after[3] - before[3]
        ],
        [1, 2, 2, 1]
    );

    let documents = all_documents(&chart);
    assert_eq!(documents.len(), 2);
    let (first, reversal) = (&documents[0], &documents[1]);

    // The original is untouched, and now reads as reversed through the link.
    assert_eq!(first.intent, original_view.intent);
    assert_eq!(first.provenance, original_view.provenance);
    assert_eq!(first.number, 1);
    assert_eq!(first.reversed_by, Some(receipt.document_id));

    assert_eq!(reversal.document_id, receipt.document_id);
    assert_eq!(reversal.journal_code, "GJ");
    assert_eq!(reversal.number, 2);
    assert_eq!(reversal.reversed_by, None);
    let header = &reversal.intent.header;
    assert_eq!(header.document_type, DocumentType::ManualJournal);
    assert!(header.reversal);
    assert_eq!(header.reverses_document_id, Some(original.document_id));
    assert_eq!(header.dates.date, date("2030-01-06"));
    assert_eq!(header.narrative, "J1");
    assert_eq!(header.adjustment, first.intent.header.adjustment);
    assert_eq!(reversal.provenance, authored("2030-01-07T09:00:00Z"));
    for (index, posting) in reversal.intent.postings.iter().enumerate() {
        assert_eq!(posting.account_id, first.intent.postings[index].account_id);
        assert_eq!(
            posting.amount_minor,
            -first.intent.postings[index].amount_minor
        );
    }
    for (index, line) in reversal.intent.lines.iter().enumerate() {
        assert_eq!(line.account_id, first.intent.lines[index].account_id);
        assert_eq!(line.amount_minor, -first.intent.lines[index].amount_minor);
    }

    let events = list_events(&chart.test.ledger, &AuditFilter::default()).expect("lists");
    let reversed = events.last().expect("an audit row");
    assert_eq!(reversed.seq, 13);
    assert_eq!(reversed.action.as_str(), "DOCUMENT_REVERSED");
    assert_eq!(reversed.object_ref, "document:2");
    assert_eq!(reversed.utc, utc("2030-01-07T09:00:00Z"));
    assert_eq!(sha256_hex(R1_PAYLOAD.as_bytes()), R1_PAYLOAD_DIGEST);
    assert_eq!(reversed.payload_digest, R1_PAYLOAD_DIGEST);

    // The position is restored: every account of the pair is back at zero.
    assert_eq!(
        by_code(&chart, &january(&chart)),
        [("1010".to_owned(), 0), ("3000".to_owned(), 0)]
    );
}

#[test]
fn a_reversal_without_a_date_takes_the_date_of_the_original() {
    let mut chart = chart_ledger();
    let receipts = chart.post_js();
    let request = ReversalRequest {
        document_id: receipts[2].document_id,
        date: None,
        provenance: authored("2030-01-25T09:00:00Z"),
    };
    let receipt = commit_reversal(
        &mut chart.test.ledger,
        request,
        &test_actor(),
        &key("K-R3"),
        utc("2030-01-25T09:00:00Z"),
    )
    .expect("reverses J3");
    let reversal = all_documents(&chart)
        .into_iter()
        .find(|document| document.document_id == receipt.document_id)
        .expect("the reversal");
    assert_eq!(reversal.intent.header.dates.date, date("2030-01-20"));
    assert_eq!(reversal.number, 4);
}

#[test]
fn a_document_is_reversed_at_most_once_and_a_reversal_never() {
    let mut chart = chart_ledger();
    let receipts = chart.post_js();
    let reverse = |chart: &mut ChartLedger, document_id: DocumentId, key_text: &str| {
        commit_reversal(
            &mut chart.test.ledger,
            ReversalRequest {
                document_id,
                date: None,
                provenance: authored("2030-01-25T09:00:00Z"),
            },
            &test_actor(),
            &key(key_text),
            utc("2030-01-25T09:00:00Z"),
        )
    };
    let reversal = reverse(&mut chart, receipts[1].document_id, "K-R2").expect("reverses J2");
    let written = chart.written();

    assert_eq!(
        reverse(&mut chart, receipts[1].document_id, "K-R2-again"),
        Err(LedgerError::AlreadyReversed)
    );
    assert_eq!(
        reverse(&mut chart, reversal.document_id, "K-RR"),
        Err(LedgerError::ReversalOfReversal)
    );
    assert_eq!(
        reverse(&mut chart, "99".parse().expect("an id"), "K-none"),
        Err(LedgerError::NotFound)
    );
    assert_eq!(chart.written(), written, "nothing written");

    // The same key returns the first receipt of the reversal.
    let again = reverse(&mut chart, receipts[1].document_id, "K-R2").expect("replays");
    assert_eq!(
        again,
        CommitReceipt {
            replayed: true,
            ..reversal
        }
    );
    assert_eq!(chart.written(), written);

    // Storage holds the rule as well: one reversal per original.
    let raw = chart.test.raw();
    let duplicate = raw.execute(
        "INSERT INTO l1_document (book_id, journal_id, number, document_type, date, \
         adjustment, reversal, reverses_document_id, narrative, origin, decision, \
         approved_by, approved_at, idempotency_key) \
         VALUES (1, 1, 99, 'manual_journal', '2030-01-25', 0, 1, ?1, 'x', 'human', \
         'authored', 1, '2030-01-25T09:00:00Z', 'raw')",
        [receipts[1].document_id.0],
    );
    assert!(duplicate.is_err());
}

#[test]
fn a_reversal_refuses_invalid_provenance() {
    let mut chart = chart_ledger();
    let receipts = chart.post_js();
    let written = chart.written();
    let request = ReversalRequest {
        document_id: receipts[0].document_id,
        date: None,
        provenance: ProvenanceFacts {
            decision: Decision::AcceptedEdited,
            ..authored("2030-01-25T09:00:00Z")
        },
    };
    assert_eq!(
        commit_reversal(
            &mut chart.test.ledger,
            request,
            &test_actor(),
            &key("K-R1"),
            utc("2030-01-25T09:00:00Z"),
        ),
        Err(LedgerError::ProvenanceInvalid)
    );
    assert_eq!(chart.written(), written);
}

#[test]
fn posted_documents_lines_and_postings_cannot_be_updated_or_deleted() {
    let mut chart = chart_ledger();
    chart.post_js();
    let written = chart.written();
    let raw = chart.test.raw();
    for statement in [
        "UPDATE l1_posting SET amount_minor = 1 WHERE document_id = 2 AND posting_index = 0",
        "DELETE FROM l1_posting WHERE document_id = 2",
        "UPDATE l1_line SET amount_minor = 1 WHERE document_id = 2 AND line_index = 0",
        "DELETE FROM l1_line WHERE document_id = 2",
        "UPDATE l1_document SET origin = 'rule' WHERE document_id = 2",
        "UPDATE l1_document SET date = '2031-01-01' WHERE document_id = 2",
        "UPDATE l1_document SET narrative = 'x' WHERE document_id = 2",
        "DELETE FROM l1_document WHERE document_id = 2",
    ] {
        let refused = raw.execute(statement, []).expect_err(statement);
        assert!(refused.to_string().contains("insert-only"), "{refused}");
    }
    drop(raw);
    assert_eq!(chart.written(), written);
}

#[test]
fn documents_are_listed_with_numbers_and_filtered() {
    let mut chart = chart_ledger();
    let receipts = chart.post_js();
    let documents = all_documents(&chart);
    assert_eq!(
        documents
            .iter()
            .map(|document| (document.journal_code.as_str(), document.number))
            .collect::<Vec<_>>(),
        [("GJ", 1), ("GJ", 2), ("GJ", 3)]
    );
    let j2 = &documents[1];
    assert_eq!(j2.document_id, receipts[1].document_id);
    assert_eq!(j2.intent.header.narrative, "J2");
    assert_eq!(j2.intent.header.dates.date, date("2030-01-15"));
    assert!(!j2.intent.header.reversal);
    assert_eq!(j2.provenance.origin, Origin::Human);
    assert_eq!(j2.provenance.decision, Decision::Authored);
    assert_eq!(j2.provenance.approved_by, test_actor().user_id());
    assert_eq!(j2.provenance.approved_at, utc("2030-01-15T09:00:00Z"));
    assert_eq!(
        j2.intent
            .postings
            .iter()
            .map(|posting| posting.amount_minor)
            .collect::<Vec<_>>(),
        [120_000, -120_000]
    );
    assert_eq!(j2.intent.lines.len(), 2);

    let filtered = |filter: DocumentFilter| -> Vec<i64> {
        list_documents(&chart.test.ledger, &filter)
            .expect("lists")
            .iter()
            .map(|document| document.number)
            .collect()
    };
    let all = DocumentFilter {
        book_id: chart.book_id,
        document_type: None,
        journal_code: None,
        range: None,
    };
    assert_eq!(
        filtered(DocumentFilter {
            document_type: Some(DocumentType::ManualJournal),
            journal_code: Some("GJ".to_owned()),
            ..all.clone()
        }),
        [1, 2, 3]
    );
    assert_eq!(
        filtered(DocumentFilter {
            journal_code: Some("SJ".to_owned()),
            ..all.clone()
        }),
        Vec::<i64>::new()
    );
    assert_eq!(
        filtered(DocumentFilter {
            range: Some(DateRange {
                start: date("2030-01-15"),
                end: date("2030-01-20"),
            }),
            ..all.clone()
        }),
        [2, 3],
        "both ends of the range are included"
    );
    assert_eq!(
        filtered(DocumentFilter {
            range: Some(DateRange {
                start: date("2030-01-06"),
                end: date("2030-01-14"),
            }),
            ..all.clone()
        }),
        Vec::<i64>::new()
    );
    assert_eq!(
        filtered(DocumentFilter {
            book_id: "9".parse().expect("an id"),
            ..all
        }),
        Vec::<i64>::new()
    );
}

#[test]
fn amounts_and_ids_cross_serde_as_text() {
    let mut chart = chart_ledger();
    chart.post_js();
    let balance = january(&chart);
    let json = serde_json::to_string(&balance).expect("serialises");
    assert_eq!(
        json,
        concat!(
            r#"{"book_id":"1","selector":{"range":{"start":"2030-01-01","end":"2030-01-31"}},"#,
            r#""rows":[{"account_id":"2","balance":{"minor":"680000","currency":"GBP"}},"#,
            r#"{"account_id":"7","balance":{"minor":"-500000","currency":"GBP"}},"#,
            r#"{"account_id":"9","balance":{"minor":"-300000","currency":"GBP"}},"#,
            r#"{"account_id":"11","balance":{"minor":"120000","currency":"GBP"}}],"#,
            r#""total":{"minor":"0","currency":"GBP"}}"#
        )
    );
    let back: TrialBalance = serde_json::from_str(&json).expect("deserialises");
    assert_eq!(back, balance);

    let document = all_documents(&chart).remove(0);
    let json = serde_json::to_string(&document).expect("serialises");
    assert!(json.contains(r#""amount_minor":"500000""#), "{json}");
    assert!(json.contains(r#""amount_minor":"-500000""#), "{json}");
    let back: DocumentView = serde_json::from_str(&json).expect("deserialises");
    assert_eq!(back, document);

    // A JSON number is not an amount, and neither is text outside the form.
    for minor in [
        "5", "\"05\"", "\"-0\"", "\"1.0\"", "\"+5\"", "\"\"", "\" 5\"",
    ] {
        let text = format!(r#"{{"account_id":"2","amount_minor":{minor}}}"#);
        assert!(
            serde_json::from_str::<PostingLine>(&text).is_err(),
            "{text}"
        );
    }
    let zero: PostingLine =
        serde_json::from_str(r#"{"account_id":"2","amount_minor":"0"}"#).expect("zero");
    assert_eq!(zero.amount_minor, 0);
    let least: PostingLine =
        serde_json::from_str(r#"{"account_id":"2","amount_minor":"-9223372036854775808"}"#)
            .expect("the least amount");
    assert_eq!(least.amount_minor, i64::MIN);
}

#[test]
fn an_idempotency_key_is_not_empty() {
    assert_eq!(IdempotencyKey::new(""), Err(LedgerError::ShapeInvalid));
    assert_eq!(key("K1").as_str(), "K1");
    assert!(serde_json::from_str::<IdempotencyKey>("\"\"").is_err());
    let read: IdempotencyKey = serde_json::from_str("\"K1\"").expect("a key");
    assert_eq!(read, key("K1"));
}

#[cfg(feature = "test-fixtures")]
#[test]
fn a_commit_that_fails_before_its_audit_row_leaves_nothing() {
    use crate::fixtures::{FaultPoint, ledger_digest};

    let mut chart = chart_ledger();
    chart.post_js();
    let written = chart.written();
    let digest = ledger_digest(&chart.test.ledger).expect("a digest");

    chart.test.ledger.arm(FaultPoint::CommitBeforeAudit);
    let fourth = chart.journal(
        "2030-01-22",
        &[("5000", "10.00"), ("1010", "-10.00")],
        "fourth",
    );
    let failed = commit_at(&mut chart, &fourth, "K-4", "2030-01-22T09:00:00Z").expect_err("fails");
    assert_eq!(failed.code(), "StorageFailed");
    assert_eq!(chart.written(), written, "no document and no audit row");
    assert_eq!(ledger_digest(&chart.test.ledger).expect("a digest"), digest);
    assert!(
        verify_chain(&chart.test.ledger, &AuditRange::ALL)
            .expect("verifies")
            .ok
    );

    // The fault fires once: the same commit then succeeds with the number
    // the failed one did not take.
    let receipt = commit_at(&mut chart, &fourth, "K-4", "2030-01-22T09:00:00Z").expect("commits");
    assert_eq!(receipt.number, 4);
    assert_eq!(receipt.audit_seq, 15);
    assert!(!receipt.replayed);
    assert_ne!(ledger_digest(&chart.test.ledger).expect("a digest"), digest);
}

#[test]
fn replace_cannot_rewrite_a_posted_row() {
    // SQLite's REPLACE conflict resolution deletes the conflicting row
    // without firing a DELETE trigger, so insert-only tables refuse an
    // insert that would take the place of a stored row.
    let mut chart = chart_ledger();
    chart.post_js();
    let j2 = chart.j2();
    let draft =
        crate::journal::save_manual_journal_draft(&mut chart.test.ledger, &j2, None, &test_actor())
            .expect("a fourth, unposted draft");
    let written = chart.written();
    let before = january(&chart);

    let raw = chart.test.raw();
    let document = "book_id, journal_id, number, document_type, date, adjustment, reversal, \
                    narrative, origin, decision, approved_by, approved_at, idempotency_key";
    let insert_only = [
        "INSERT OR REPLACE INTO l1_posting (document_id, posting_index, account_id, amount_minor) \
         VALUES (2, 0, 11, 777)"
            .to_owned(),
        "REPLACE INTO l1_line (document_id, line_index, account_id, amount_minor) \
         VALUES (2, 0, 11, 777)"
            .to_owned(),
        // The same id, the same number in the journal, and the same key
        // each name the stored J2.
        format!(
            "INSERT OR REPLACE INTO l1_document (document_id, {document}) VALUES (2, 1, 1, 9, \
             'manual_journal', '2031-01-01', 0, 0, 'forged', 'human', 'authored', 1, \
             '2030-01-15T09:00:00Z', 'K-other')"
        ),
        format!(
            "INSERT OR REPLACE INTO l1_document ({document}) VALUES (1, 1, 2, \
             'manual_journal', '2031-01-01', 0, 0, 'forged', 'human', 'authored', 1, \
             '2030-01-15T09:00:00Z', 'K-other')"
        ),
        format!(
            "INSERT OR REPLACE INTO l1_document ({document}) VALUES (1, 1, 9, \
             'manual_journal', '2031-01-01', 0, 0, 'forged', 'human', 'authored', 1, \
             '2030-01-15T09:00:00Z', 'K-J2')"
        ),
        "REPLACE INTO l1_audit_event (seq, utc, actor, action, object_ref, payload_digest, \
         prev_hash, hash) VALUES (12, '2031-01-01T00:00:00Z', 'x', 'DOCUMENT_POSTED', \
         'document:1', 'x', 'x', 'x')"
            .to_owned(),
        "INSERT OR REPLACE INTO l1_account_version (account_id, version, code, name, \
         account_type, suspense, retained_earnings, restricted_equity, active) \
         VALUES (11, 1, '6000', 'Forged history', 'income', 0, 0, 0, 1)"
            .to_owned(),
        "INSERT OR REPLACE INTO l1_account (account_id, book_id) VALUES (11, 1)".to_owned(),
        "INSERT OR REPLACE INTO l1_journal (journal_id, book_id, code, name) \
         VALUES (1, 1, 'GJ', 'Forged')"
            .to_owned(),
        "INSERT OR REPLACE INTO l1_journal (book_id, code, name) VALUES (1, 'GJ', 'Forged')"
            .to_owned(),
        "INSERT OR REPLACE INTO l1_book (book_id, entity_id, base_currency) VALUES (1, 1, 'USD')"
            .to_owned(),
        "INSERT OR REPLACE INTO l1_entity (entity_id, name) VALUES (1, 'Forged')".to_owned(),
    ];
    for statement in &insert_only {
        let refused = raw.execute(statement, []).expect_err(statement);
        assert!(
            refused.to_string().contains("insert-only"),
            "{statement}: {refused}"
        );
    }
    // A posted draft is as immutable as its document; an unposted one is
    // still the user's to change.
    let refused = raw
        .execute(
            "INSERT OR REPLACE INTO l1_manual_journal_draft (draft_id, book_id, input) \
             VALUES (2, 1, '{}')",
            [],
        )
        .expect_err("a posted draft");
    assert!(refused.to_string().contains("immutable"), "{refused}");
    raw.execute(
        "INSERT OR REPLACE INTO l1_manual_journal_draft (draft_id, book_id, input) \
         VALUES (?1, 1, '{}')",
        [draft.0],
    )
    .expect("an unposted draft may be replaced");
    drop(raw);

    assert_eq!(chart.written(), written);
    assert_eq!(january(&chart), before);
    assert_eq!(january(&chart).total.minor, 0);
    assert!(
        verify_chain(&chart.test.ledger, &AuditRange::ALL)
            .expect("verifies")
            .ok
    );
}

#[test]
fn the_least_amount_is_refused_because_it_could_never_be_reversed() {
    // i64::MIN has no negation in range. Its postings can balance
    // (MIN + MAX + 1 = 0), but the document could not be reversed.
    let mut chart = chart_ledger();
    let mut intent = build_manual_journal(&chart.test.ledger, &chart.j2()).expect("builds");
    let extra = intent.postings[0].clone();
    intent.postings[0].amount_minor = i64::MIN;
    intent.postings[1].amount_minor = i64::MAX;
    intent.postings.push(PostingLine {
        amount_minor: 1,
        ..extra
    });
    intent.lines[0].amount_minor = 1;
    intent.lines[1].amount_minor = -1;
    let request = CommitRequest {
        intent: validate(&chart.test.ledger, intent.clone(), today()).expect("validates"),
        provenance: authored("2030-01-15T09:00:00Z"),
    };
    let refused = commit(
        &mut chart.test.ledger,
        request,
        &test_actor(),
        &key("K"),
        utc("2030-01-15T09:00:00Z"),
    )
    .expect_err("refused");
    assert_eq!(refused.code(), "Overflow");

    // The same holds for a line, which a reversal negates as well.
    let mut by_line = build_manual_journal(&chart.test.ledger, &chart.j2()).expect("builds");
    by_line.lines[0].amount_minor = i64::MIN;
    let request = CommitRequest {
        intent: validate(&chart.test.ledger, by_line, today()).expect("validates"),
        provenance: authored("2030-01-15T09:00:00Z"),
    };
    let refused = commit(
        &mut chart.test.ledger,
        request,
        &test_actor(),
        &key("K"),
        utc("2030-01-15T09:00:00Z"),
    )
    .expect_err("refused");
    assert_eq!(refused.code(), "Overflow");
    assert_eq!(chart.count("l1_document"), 0);
}

#[test]
fn a_sum_that_fits_is_never_an_overflow_whatever_the_order() {
    // Sums are taken in 128 bits: only a final sum outside the range of
    // the type is an overflow, never a value on the way to it.
    let mut chart = chart_ledger();
    let most = "92233720368547758.07";
    for (index, lines) in [
        [("1010", most), ("3000", "-92233720368547758.07")],
        [("1010", "0.01"), ("4000", "-0.01")],
        [("1010", "-0.05"), ("4000", "0.05")],
    ]
    .iter()
    .enumerate()
    {
        let journal = chart.journal("2030-01-05", lines, "large");
        chart
            .post(&journal, &format!("K-{index}"), "2030-01-05T09:00:00Z")
            .expect("posts");
    }
    // 1010 is at i64::MAX - 4: on the way there its running sum passed
    // i64::MAX, whatever order the rows are read in.
    assert_eq!(
        by_code(&chart, &january(&chart)),
        [
            ("1010".to_owned(), i64::MAX - 4),
            ("3000".to_owned(), -i64::MAX),
            ("4000".to_owned(), 4),
        ]
    );
    assert_eq!(january(&chart).total.minor, 0);

    // A journal whose lines pass the range on the way to zero balances.
    let wide = chart.journal(
        "2030-01-06",
        &[
            ("5000", most),
            ("5000", "0.01"),
            ("6000", "-0.01"),
            ("6000", "-92233720368547758.07"),
        ],
        "wide",
    );
    build_manual_journal(&chart.test.ledger, &wide).expect("balances in any order");

    // A balance that itself leaves the range is an overflow.
    let again = chart.journal(
        "2030-01-07",
        &[("1010", most), ("3000", "-92233720368547758.07")],
        "twice",
    );
    chart
        .post(&again, "K-twice", "2030-01-07T09:00:00Z")
        .expect("posts");
    let refused = trial_balance(
        &chart.test.ledger,
        chart.book_id,
        &PeriodSelector::Range(DateRange {
            start: date("2030-01-01"),
            end: date("2030-01-31"),
        }),
    )
    .expect_err("the balance of 1010 is outside the range");
    assert_eq!(refused.code(), "Overflow");
}

#[test]
fn commit_checks_the_accounts_again_inside_its_transaction() {
    // A validated intent can be held while the chart changes: the commit
    // is refused when an account it posts to is no longer active.
    let mut chart = chart_ledger();
    let j2 = chart.j2();
    let intent = validated(&chart, &j2);
    let rent = list_accounts(&chart.test.ledger, &ChartFilter::default())
        .expect("lists")
        .into_iter()
        .find(|account| account.code == "6000")
        .expect("6000");
    save_account(
        &mut chart.test.ledger,
        &AccountInput {
            account_id: Some(rent.account_id),
            code: rent.code,
            name: rent.name,
            alt_name: rent.alt_name,
            account_type: rent.account_type,
            flags: rent.flags,
            analysis_class: rent.analysis_class,
            active: false,
        },
        &test_actor(),
        utc("2030-01-02T09:00:00Z"),
    )
    .expect("deactivates");
    let written = chart.written();
    let request = CommitRequest {
        intent,
        provenance: authored("2030-01-15T09:00:00Z"),
    };
    assert_eq!(
        commit(
            &mut chart.test.ledger,
            request,
            &test_actor(),
            &key("K-J2"),
            utc("2030-01-15T09:00:00Z"),
        ),
        Err(LedgerError::AccountInactive)
    );
    assert_eq!(chart.written(), written);
}
