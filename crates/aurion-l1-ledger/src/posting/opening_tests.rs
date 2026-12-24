//! Tests of the S12 stage A additions of L1 `posting`: the OpeningBalance document
//! type, numbered in its own journal OB, accepted on AR, AP, Bank and Tax control
//! accounts, and never reversed by L1 `journal` (L2 builds its reversal). L2 builds
//! real opening intents; here the intent is written by hand.

use super::*;
use crate::audit::testing::test_actor;
use crate::testing::{ChartLedger, chart_ledger, date, key, today, utc};

const AT: &str = "2030-01-02T09:00:00Z";

/// An opening balance dated 2030-01-01 over the given accounts and signed amounts.
fn opening(chart: &ChartLedger, postings: &[(&str, i64)]) -> DocumentIntent {
    DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::OpeningBalance,
            book_id: chart.book_id,
            dates: DocumentDates {
                date: date("2030-01-01"),
                document_date: None,
                supply_date: None,
                due_date: None,
                received_date: None,
            },
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "Opening balances".to_owned(),
        },
        lines: postings
            .iter()
            .map(|(account, amount)| IntentLine {
                account_id: chart.account(account),
                amount_minor: *amount,
                narrative: None,
                tracking: Vec::new(),
            })
            .collect(),
        postings: postings
            .iter()
            .map(|(account, amount)| PostingLine {
                account_id: chart.account(account),
                amount_minor: *amount,
            })
            .collect(),
        tax_components: Vec::new(),
        fx: None,
    }
}

fn post(
    chart: &mut ChartLedger,
    intent: DocumentIntent,
    key_text: &str,
) -> Result<CommitReceipt, LedgerError> {
    let validated = validate(&chart.test.ledger, intent, today())?;
    commit(
        &mut chart.test.ledger,
        CommitRequest {
            intent: validated,
            provenance: ProvenanceFacts::authored(&test_actor(), utc(AT)),
        },
        &test_actor(),
        &key(key_text),
        utc(AT),
    )
}

#[test]
fn the_opening_balance_type_has_a_stored_name_and_its_own_journal() {
    assert_eq!(DocumentType::OpeningBalance.as_str(), "opening_balance");
    assert_eq!(
        DocumentType::from_stored("opening_balance"),
        Some(DocumentType::OpeningBalance)
    );
    assert_eq!(
        DocumentType::OpeningBalance.journal_code(),
        Some(crate::journal::OPENING_JOURNAL)
    );
    assert_eq!(crate::journal::OPENING_JOURNAL, "OB");
}

#[test]
fn a_balanced_opening_balance_posts_to_ob_on_every_control_account_kind() {
    let mut chart = chart_ledger();
    // Dr 1000 Bank 500.00, Dr 1100 AR 700.00, Dr 5000 200.00, Cr 2000 AP 300.00,
    // Cr 2200 Tax 100.00, Cr 3000 Capital 1000.00.
    let intent = opening(
        &chart,
        &[
            ("1000", 50_000),
            ("1100", 70_000),
            ("5000", 20_000),
            ("2000", -30_000),
            ("2200", -10_000),
            ("3000", -100_000),
        ],
    );
    let receipt = post(&mut chart, intent, "opening-1").expect("posts");
    assert_eq!(
        (
            receipt.journal_code.as_str(),
            receipt.number,
            receipt.replayed
        ),
        ("OB", 1, false)
    );
}

#[test]
fn an_unbalanced_opening_balance_is_refused_and_writes_nothing() {
    let mut chart = chart_ledger();
    let before = chart.written();
    let intent = opening(&chart, &[("1010", 10_000), ("3000", -9_000)]);
    let refused = post(&mut chart, intent, "opening-unbalanced");
    assert!(
        refused.is_err(),
        "an opening balance that does not balance is refused"
    );
    assert_eq!(chart.written(), before);
}

#[test]
fn a_manual_journal_still_cannot_touch_ar_after_opening_balance_joined_the_rule() {
    let mut chart = chart_ledger();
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
        &key("manual-ar-2"),
        utc(AT),
    );
    assert_eq!(refused, Err(LedgerError::ControlAccountRule));
}

#[test]
fn l1_journal_does_not_reverse_an_opening_balance() {
    let mut chart = chart_ledger();
    let intent = opening(&chart, &[("1010", 10_000), ("3000", -10_000)]);
    let receipt = post(&mut chart, intent, "opening-rev").expect("posts");
    let reversed = crate::journal::reverse_manual_journal(
        &mut chart.test.ledger,
        receipt.document_id,
        Some(date("2030-01-03")),
        &test_actor(),
        &key("opening-rev-r"),
        utc(AT),
    );
    assert_eq!(reversed, Err(LedgerError::NotAManualJournal));
}
