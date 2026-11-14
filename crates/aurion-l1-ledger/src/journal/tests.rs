//! Tests of the manual-journal intent, the draft and its posting, and the
//! reversal of a manual journal.

use aurion_money::MoneyText;

use super::*;
use crate::audit::testing::test_actor;
use crate::audit::{AuditFilter, list_events};
use crate::posting::{
    Decision, DocumentFilter, DocumentType, DocumentView, Origin, list_documents,
};
use crate::testing::{ChartLedger, chart_ledger, date, key, today, utc};

fn documents(chart: &ChartLedger) -> Vec<DocumentView> {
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

fn drafts(chart: &ChartLedger) -> Vec<ManualJournalDraftView> {
    list_manual_journal_drafts(&chart.test.ledger, chart.book_id).expect("lists")
}

fn save(
    chart: &mut ChartLedger,
    input: &ManualJournalInput,
    draft_id: Option<ManualJournalDraftId>,
) -> Result<ManualJournalDraftId, LedgerError> {
    save_manual_journal_draft(&mut chart.test.ledger, input, draft_id, &test_actor())
}

fn post(
    chart: &mut ChartLedger,
    draft_id: ManualJournalDraftId,
    key_text: &str,
    at: &str,
) -> Result<CommitReceipt, LedgerError> {
    post_manual_journal_draft(
        &mut chart.test.ledger,
        draft_id,
        today(),
        &test_actor(),
        &key(key_text),
        utc(at),
    )
}

#[test]
fn a_manual_journal_becomes_an_intent_with_one_posting_per_line() {
    let chart = chart_ledger();
    let mut input = chart.j1();
    input.lines[0].narrative = Some("cash in".to_owned());
    let intent = build_manual_journal(&chart.test.ledger, &input).expect("builds");

    assert_eq!(intent.header.document_type, DocumentType::ManualJournal);
    assert_eq!(intent.header.book_id, chart.book_id);
    assert_eq!(intent.header.dates.date, date("2030-01-05"));
    assert!(!intent.header.adjustment);
    assert!(!intent.header.reversal);
    assert_eq!(intent.header.reverses_document_id, None);
    assert_eq!(intent.header.narrative, "J1");

    assert_eq!(intent.lines.len(), 2);
    assert_eq!(intent.lines[0].account_id, chart.account("1010"));
    assert_eq!(intent.lines[0].amount_minor, 500_000);
    assert_eq!(intent.lines[0].narrative.as_deref(), Some("cash in"));
    assert_eq!(intent.lines[1].account_id, chart.account("3000"));
    assert_eq!(intent.lines[1].amount_minor, -500_000);
    assert_eq!(intent.lines[1].narrative, None);

    assert_eq!(intent.postings.len(), 2);
    for (posting, line) in intent.postings.iter().zip(&intent.lines) {
        assert_eq!(posting.account_id, line.account_id);
        assert_eq!(posting.amount_minor, line.amount_minor);
    }

    // Building writes nothing.
    assert_eq!(chart.count("l1_document"), 0);
    assert_eq!(chart.count("l1_manual_journal_draft"), 0);
}

#[test]
fn an_unbalanced_or_empty_journal_gives_no_intent() {
    let chart = chart_ledger();
    // INV-L01: Dr 6000 10000, Cr 1010 9999.
    let unbalanced = chart.journal(
        "2030-01-15",
        &[("6000", "100.00"), ("1010", "-99.99")],
        "short",
    );
    assert_eq!(
        build_manual_journal(&chart.test.ledger, &unbalanced),
        Err(LedgerError::Unbalanced)
    );
    let one_sided = chart.journal("2030-01-15", &[("6000", "100.00")], "one line");
    assert_eq!(
        build_manual_journal(&chart.test.ledger, &one_sided),
        Err(LedgerError::Unbalanced)
    );
    let empty = chart.journal("2030-01-15", &[], "no lines");
    assert_eq!(
        build_manual_journal(&chart.test.ledger, &empty),
        Err(LedgerError::ShapeInvalid)
    );
    // Three lines that sum to zero balance.
    let split = chart.journal(
        "2030-01-15",
        &[("6000", "70.00"), ("5000", "30.00"), ("1010", "-100.00")],
        "split",
    );
    let intent = build_manual_journal(&chart.test.ledger, &split).expect("builds");
    assert_eq!(
        intent
            .postings
            .iter()
            .map(|posting| posting.amount_minor)
            .sum::<i64>(),
        0
    );
}

#[test]
fn an_amount_is_read_by_the_money_parser_in_the_base_currency() {
    let chart = chart_ledger();
    let with_amount = |text: &str, currency: &str| {
        let mut input = chart.j1();
        input.lines[0].amount = MoneyText {
            text: text.to_owned(),
            currency: currency.to_owned(),
        };
        build_manual_journal(&chart.test.ledger, &input).map(|_| ())
    };
    let code = |result: Result<(), LedgerError>| result.expect_err("refused").code().to_owned();

    assert_eq!(code(with_amount("5000.001", "GBP")), "TooManyDecimals");
    assert_eq!(code(with_amount("5,000.00", "GBP")), "InvalidAmount");
    assert_eq!(code(with_amount("", "GBP")), "InvalidAmount");
    assert_eq!(code(with_amount("+5000.00", "GBP")), "InvalidAmount");
    assert_eq!(code(with_amount("5000.00", "ZZZ")), "UnknownCurrency");
    assert_eq!(
        code(with_amount("5000.00", "USD")),
        "CurrencyMismatch",
        "a line in another currency than the book's"
    );
    assert_eq!(code(with_amount("92233720368547758.08", "GBP")), "Overflow");
    assert_eq!(with_amount("5000.00", "GBP"), Ok(()));
    assert_eq!(
        with_amount("5000", "GBP"),
        Ok(()),
        "whole units are money text"
    );

    // Lines whose sum is far outside the range do not wrap round to a
    // balance: the sum is taken in 128 bits, and it is not zero.
    let huge = chart.journal(
        "2030-01-15",
        &[
            ("6000", "92233720368547758.07"),
            ("5000", "92233720368547758.07"),
            ("1010", "0.02"),
        ],
        "huge",
    );
    assert_eq!(
        build_manual_journal(&chart.test.ledger, &huge),
        Err(LedgerError::Unbalanced),
        "in 64 bits these three amounts would wrap to zero"
    );
}

#[test]
fn a_journal_of_an_unknown_book_gives_no_intent() {
    let chart = chart_ledger();
    let mut input = chart.j1();
    input.book_id = "9".parse().expect("an id");
    assert_eq!(
        build_manual_journal(&chart.test.ledger, &input),
        Err(LedgerError::NotFound)
    );
}

#[test]
fn a_draft_is_saved_updated_and_listed_without_an_audit_row() {
    let mut chart = chart_ledger();
    let audit_rows = chart.count("l1_audit_event");

    // A draft need not balance, and may have no lines yet.
    let rough = chart.journal("2030-01-15", &[("6000", "100.00")], "rough");
    let first = save(&mut chart, &rough, None).expect("saves");
    assert_eq!(first.to_string(), "1");
    let empty = chart.journal("2030-01-16", &[], "empty");
    let second = save(&mut chart, &empty, None).expect("saves");
    assert_eq!(second.to_string(), "2");

    assert_eq!(
        drafts(&chart),
        [
            ManualJournalDraftView {
                draft_id: first,
                input: rough.clone(),
            },
            ManualJournalDraftView {
                draft_id: second,
                input: empty,
            },
        ]
    );

    // Saving with the id updates that row and no other.
    let j2 = chart.j2();
    assert_eq!(save(&mut chart, &j2, Some(first)), Ok(first));
    let listed = drafts(&chart);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].input, j2);
    assert_eq!(listed[1].draft_id, second);

    assert_eq!(chart.count("l1_audit_event"), audit_rows, "no audit row");
    assert_eq!(chart.count("l1_document"), 0);
}

#[test]
fn a_draft_save_names_a_known_draft_and_book() {
    let mut chart = chart_ledger();
    let j1 = chart.j1();
    assert_eq!(
        save(&mut chart, &j1, Some("42".parse().expect("an id"))),
        Err(LedgerError::NotFound)
    );
    let mut other_book = chart.j1();
    other_book.book_id = "9".parse().expect("an id");
    assert_eq!(
        save(&mut chart, &other_book, None),
        Err(LedgerError::NotFound)
    );
    assert_eq!(chart.count("l1_manual_journal_draft"), 0);
    assert_eq!(
        list_manual_journal_drafts(&chart.test.ledger, "9".parse().expect("an id")),
        Ok(Vec::new())
    );
}

#[test]
fn posting_a_draft_commits_it_and_marks_it_posted() {
    let mut chart = chart_ledger();
    let j1 = chart.j1();
    let draft_id = save(&mut chart, &j1, None).expect("saves");
    let receipt = post(&mut chart, draft_id, "K-J1", "2030-01-05T09:00:00Z").expect("posts");

    assert_eq!(receipt.document_id.to_string(), "1");
    assert_eq!(receipt.journal_code, "GJ");
    assert_eq!(receipt.number, 1);
    assert_eq!(receipt.audit_seq, 12);
    assert!(!receipt.replayed);

    assert_eq!(drafts(&chart), [], "a posted draft is no longer listed");
    let posted = documents(&chart);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].document_id, receipt.document_id);
    assert_eq!(posted[0].intent.header.narrative, "J1");
    assert_eq!(posted[0].provenance.origin, Origin::Human);
    assert_eq!(posted[0].provenance.decision, Decision::Authored);
    assert_eq!(posted[0].provenance.source_ref, None);
    assert_eq!(posted[0].provenance.approved_by, test_actor().user_id());
    assert_eq!(
        posted[0].provenance.approved_at,
        utc("2030-01-05T09:00:00Z")
    );
    assert_eq!(posted[0].provenance.guardrails_clear, None);

    let events = list_events(&chart.test.ledger, &AuditFilter::default()).expect("lists");
    let last = events.last().expect("an audit row");
    assert_eq!(last.action.as_str(), "DOCUMENT_POSTED");
    assert_eq!(last.object_ref, "document:1");
    assert_eq!(last.utc, utc("2030-01-05T09:00:00Z"));
}

#[test]
fn a_posted_draft_is_not_a_draft() {
    let mut chart = chart_ledger();
    let j2 = chart.j2();
    let draft_id = save(&mut chart, &j2, None).expect("saves");
    post(&mut chart, draft_id, "K-J2", "2030-01-15T09:00:00Z").expect("posts");
    let written = chart.written();
    let stored: String = chart
        .test
        .ledger
        .connection
        .query_row(
            "SELECT input FROM l1_manual_journal_draft WHERE draft_id = ?1",
            [draft_id.0],
            |row| row.get(0),
        )
        .expect("the draft row");

    // Saving it again is refused and leaves it unchanged.
    let j3 = chart.j3();
    assert_eq!(
        save(&mut chart, &j3, Some(draft_id)),
        Err(LedgerError::NotADraft)
    );
    // Posting it again under a new key is refused.
    assert_eq!(
        post(&mut chart, draft_id, "K-other", "2030-01-16T09:00:00Z"),
        Err(LedgerError::NotADraft)
    );
    assert_eq!(chart.written(), written, "nothing written");
    let unchanged: String = chart
        .test
        .ledger
        .connection
        .query_row(
            "SELECT input FROM l1_manual_journal_draft WHERE draft_id = ?1",
            [draft_id.0],
            |row| row.get(0),
        )
        .expect("the draft row");
    assert_eq!(unchanged, stored);

    // Storage holds the rule as well.
    let raw = chart.test.raw();
    for statement in [
        "UPDATE l1_manual_journal_draft SET input = '{}' WHERE draft_id = 1",
        "DELETE FROM l1_manual_journal_draft WHERE draft_id = 1",
    ] {
        let refused = raw.execute(statement, []).expect_err(statement);
        assert!(refused.to_string().contains("immutable"), "{refused}");
    }
}

#[test]
fn posting_a_draft_twice_with_one_key_posts_once() {
    // INV-L14: draft J2, key K1, commit twice.
    let mut chart = chart_ledger();
    let j2 = chart.j2();
    let draft_id = save(&mut chart, &j2, None).expect("saves");
    let first = post(&mut chart, draft_id, "K1", "2030-01-15T09:00:00Z").expect("posts");
    let written = chart.written();

    let second = post(&mut chart, draft_id, "K1", "2030-01-16T09:00:00Z").expect("replays");
    assert_eq!(
        second,
        CommitReceipt {
            replayed: true,
            ..first
        }
    );
    assert_eq!(
        chart.written(),
        written,
        "one document, one number, one posting set, one audit row"
    );
}

#[test]
fn a_draft_that_cannot_be_posted_stays_a_draft_and_nothing_is_written() {
    let mut chart = chart_ledger();
    let written = chart.written();

    let unbalanced = chart.journal(
        "2030-01-15",
        &[("6000", "100.00"), ("1010", "-99.99")],
        "short",
    );
    let draft_id = save(&mut chart, &unbalanced, None).expect("saves");
    assert_eq!(
        post(&mut chart, draft_id, "K", "2030-01-15T09:00:00Z"),
        Err(LedgerError::Unbalanced)
    );
    assert_eq!(chart.written(), written, "no document, number or audit row");
    assert_eq!(drafts(&chart).len(), 1, "the draft is still a draft");

    // Corrected, the same draft posts under the same key with number 1.
    let balanced = chart.journal(
        "2030-01-15",
        &[("6000", "100.00"), ("1010", "-100.00")],
        "right",
    );
    save(&mut chart, &balanced, Some(draft_id)).expect("updates");
    let receipt = post(&mut chart, draft_id, "K", "2030-01-15T09:00:00Z").expect("posts");
    assert_eq!(receipt.number, 1);
    assert!(!receipt.replayed);

    assert_eq!(
        post(
            &mut chart,
            "42".parse().expect("an id"),
            "K-none",
            "2030-01-15T09:00:00Z"
        ),
        Err(LedgerError::NotFound)
    );
}

#[test]
fn a_draft_on_an_inactive_or_unknown_account_is_refused_at_posting() {
    let mut chart = chart_ledger();
    let mut unknown = chart.j1();
    unknown.lines[0].account_id = "99".parse().expect("an id");
    let draft_id = save(&mut chart, &unknown, None).expect("a draft may name any account");
    assert_eq!(
        post(&mut chart, draft_id, "K", "2030-01-05T09:00:00Z"),
        Err(LedgerError::NotFound)
    );
    assert_eq!(chart.count("l1_document"), 0);
}

#[test]
fn a_manual_journal_is_reversed_through_the_posting_kernel() {
    // INV-L04: J1 and J3 posted, then J2, so that J2 is GJ number 3.
    let mut chart = chart_ledger();
    let (j1, j2, j3) = (chart.j1(), chart.j2(), chart.j3());
    chart.post(&j1, "K-J1", "2030-01-05T09:00:00Z").expect("J1");
    let third = chart.post(&j3, "K-J3", "2030-01-20T09:00:00Z").expect("J3");
    let second = chart.post(&j2, "K-J2", "2030-01-15T09:00:00Z").expect("J2");
    assert_eq!(second.number, 3);

    let reversal = reverse_manual_journal(
        &mut chart.test.ledger,
        second.document_id,
        Some(date("2030-01-16")),
        &test_actor(),
        &key("K-R2"),
        utc("2030-01-25T09:00:00Z"),
    )
    .expect("reverses J2");
    assert_eq!(reversal.journal_code, "GJ");
    assert_eq!(reversal.number, 4);
    assert!(!reversal.replayed);

    let all = documents(&chart);
    let reversed = all
        .iter()
        .find(|document| document.document_id == reversal.document_id)
        .expect("the reversal");
    assert!(reversed.intent.header.reversal);
    assert_eq!(
        reversed.intent.header.reverses_document_id,
        Some(second.document_id)
    );
    assert_eq!(reversed.intent.header.dates.date, date("2030-01-16"));
    assert_eq!(
        reversed
            .intent
            .postings
            .iter()
            .map(|posting| (posting.account_id, posting.amount_minor))
            .collect::<Vec<_>>(),
        [
            (chart.account("6000"), -120_000),
            (chart.account("1010"), 120_000)
        ]
    );
    assert_eq!(reversed.provenance.origin, Origin::Human);
    assert_eq!(reversed.provenance.decision, Decision::Authored);
    assert_eq!(reversed.provenance.approved_at, utc("2030-01-25T09:00:00Z"));
    let original = all
        .iter()
        .find(|document| document.document_id == second.document_id)
        .expect("J2");
    assert_eq!(original.reversed_by, Some(reversal.document_id));

    let events = list_events(&chart.test.ledger, &AuditFilter::default()).expect("lists");
    let reversals: Vec<_> = events
        .iter()
        .filter(|event| event.action.as_str() == "DOCUMENT_REVERSED")
        .collect();
    assert_eq!(reversals.len(), 1, "one DOCUMENT_REVERSED audit row");
    assert_eq!(
        reversals[0].object_ref,
        format!("document:{}", reversal.document_id)
    );

    // A second reversal, and a reversal of the reversal, write nothing.
    let written = chart.written();
    assert_eq!(
        reverse_manual_journal(
            &mut chart.test.ledger,
            second.document_id,
            None,
            &test_actor(),
            &key("K-R2b"),
            utc("2030-01-26T09:00:00Z"),
        ),
        Err(LedgerError::AlreadyReversed)
    );
    assert_eq!(
        reverse_manual_journal(
            &mut chart.test.ledger,
            reversal.document_id,
            None,
            &test_actor(),
            &key("K-RR"),
            utc("2030-01-26T09:00:00Z"),
        ),
        Err(LedgerError::ReversalOfReversal)
    );
    assert_eq!(
        reverse_manual_journal(
            &mut chart.test.ledger,
            "99".parse().expect("an id"),
            None,
            &test_actor(),
            &key("K-none"),
            utc("2030-01-26T09:00:00Z"),
        ),
        Err(LedgerError::NotFound)
    );
    assert_eq!(chart.written(), written);

    // With no date given, J3's reversal is dated the original date.
    let undated = reverse_manual_journal(
        &mut chart.test.ledger,
        third.document_id,
        None,
        &test_actor(),
        &key("K-R3"),
        utc("2030-01-26T09:00:00Z"),
    )
    .expect("reverses J3");
    let undated = documents(&chart)
        .into_iter()
        .find(|document| document.document_id == undated.document_id)
        .expect("the reversal of J3");
    assert_eq!(undated.intent.header.dates.date, date("2030-01-20"));
}

#[test]
fn a_draft_input_has_the_wire_names_of_the_contract() {
    let chart = chart_ledger();
    let json = serde_json::to_string(&chart.j1()).expect("serialises");
    assert_eq!(
        json,
        concat!(
            r#"{"book_id":"1","dates":{"date":"2030-01-05"},"adjustment":false,"#,
            r#""lines":[{"account_id":"2","amount":{"text":"5000.00","currency":"GBP"}},"#,
            r#"{"account_id":"7","amount":{"text":"-5000.00","currency":"GBP"}}],"#,
            r#""narrative":"J1"}"#
        )
    );
    let back: ManualJournalInput = serde_json::from_str(&json).expect("deserialises");
    assert_eq!(back, chart.j1());
}

#[test]
fn the_least_amount_gives_no_intent() {
    // -92233720368547758.08 is i64::MIN minor units: money text, but an
    // amount whose reversal would be out of range.
    let chart = chart_ledger();
    let least = chart.journal(
        "2030-01-15",
        &[
            ("3000", "-92233720368547758.08"),
            ("1010", "92233720368547758.07"),
            ("1010", "0.01"),
        ],
        "least",
    );
    assert_eq!(
        build_manual_journal(&chart.test.ledger, &least)
            .expect_err("refused")
            .code(),
        "Overflow"
    );
}

#[test]
fn an_amount_with_an_unknown_field_is_not_a_line() {
    let line = r#"{"account_id":"2","amount":{"text":"1.00","currency":"GBP"}}"#;
    let read: LineInput = serde_json::from_str(line).expect("a line");
    assert_eq!(read.amount.text, "1.00");
    for extra in [
        r#"{"account_id":"2","amount":{"text":"1.00","currency":"GBP","rate":"9"}}"#,
        r#"{"account_id":"2","amount":{"text":"1.00","currency":"GBP","minor":"100"}}"#,
        r#"{"account_id":"2","amount":{"text":"1.00"}}"#,
        r#"{"account_id":"2","amount":"1.00"}"#,
    ] {
        assert!(serde_json::from_str::<LineInput>(extra).is_err(), "{extra}");
    }
}
