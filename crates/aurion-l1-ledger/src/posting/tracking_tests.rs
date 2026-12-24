//! Tests of the S12 stage F additions of L1 `posting`: tracking values on a line. A value
//! must be an Active value of an Active category, a line holds at most one value per
//! category, the rows are insert-only, and a reversal carries the tracking of the original.

use super::*;
use crate::audit::MasterDataReceipt;
use crate::audit::testing::test_actor;
use crate::chart::{TrackingCategoryId, TrackingInput, TrackingValueId, save_tracking};
use crate::testing::{ChartLedger, chart_ledger, date, key, today, utc};

const AT: &str = "2030-01-02T09:00:00Z";

fn category_id(receipt: &MasterDataReceipt) -> TrackingCategoryId {
    receipt
        .object_ref
        .strip_prefix("tracking_category:")
        .expect("a category ref")
        .parse()
        .expect("an id")
}

fn value_id(receipt: &MasterDataReceipt) -> TrackingValueId {
    receipt
        .object_ref
        .strip_prefix("tracking_value:")
        .expect("a value ref")
        .parse()
        .expect("an id")
}

fn save(chart: &mut ChartLedger, input: &TrackingInput) -> MasterDataReceipt {
    save_tracking(&mut chart.test.ledger, input, &test_actor(), utc(AT)).expect("saves")
}

fn category(chart: &mut ChartLedger, name: &str, active: bool) -> TrackingCategoryId {
    let receipt = save(
        chart,
        &TrackingInput::Category {
            category_id: None,
            name: name.to_owned(),
            active,
        },
    );
    category_id(&receipt)
}

fn value(
    chart: &mut ChartLedger,
    category: TrackingCategoryId,
    name: &str,
    active: bool,
) -> TrackingValueId {
    let receipt = save(
        chart,
        &TrackingInput::Value {
            value_id: None,
            category_id: category,
            name: name.to_owned(),
            active,
        },
    );
    value_id(&receipt)
}

/// A manual-style journal of Dr 6000 / Cr 1000, with the debit line tracked.
fn spend(chart: &ChartLedger, tracking: Vec<TrackingValueId>) -> DocumentIntent {
    let (rent, bank) = (chart.account("6000"), chart.account("1010"));
    DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::ManualJournal,
            book_id: chart.book_id,
            dates: DocumentDates::on(date("2030-01-02")),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "Rent".to_owned(),
        },
        lines: vec![
            IntentLine {
                account_id: rent,
                amount_minor: 12_000,
                narrative: None,
                tracking,
            },
            IntentLine {
                account_id: bank,
                amount_minor: -12_000,
                narrative: None,
                tracking: Vec::new(),
            },
        ],
        postings: vec![
            PostingLine {
                account_id: rent,
                amount_minor: 12_000,
            },
            PostingLine {
                account_id: bank,
                amount_minor: -12_000,
            },
        ],
        tax_components: Vec::new(),
        fx: None,
    }
}

fn post(
    chart: &mut ChartLedger,
    tracking: Vec<TrackingValueId>,
    key_text: &str,
) -> Result<CommitReceipt, LedgerError> {
    let intent = spend(chart, tracking);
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

fn tracking_rows(chart: &ChartLedger) -> i64 {
    chart
        .test
        .ledger
        .connection
        .query_row("SELECT COUNT(*) FROM l1_line_tracking", [], |row| row.get(0))
        .expect("counts")
}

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

#[test]
fn a_line_with_an_active_value_posts_and_reads_back_with_it() {
    let mut chart = chart_ledger();
    let department = category(&mut chart, "Department", true);
    let sales = value(&mut chart, department, "Sales", true);
    let receipt = post(&mut chart, vec![sales], "t-1").expect("posts");
    assert!(!receipt.replayed);
    assert_eq!(tracking_rows(&chart), 1);
    let stored = documents(&chart).remove(0);
    assert_eq!(stored.intent.lines[0].tracking, vec![sales]);
    assert!(stored.intent.lines[1].tracking.is_empty());
}

#[test]
fn an_archived_value_is_refused_and_nothing_is_written() {
    let mut chart = chart_ledger();
    let department = category(&mut chart, "Department", true);
    let sales = value(&mut chart, department, "Sales", true);
    save(
        &mut chart,
        &TrackingInput::Value {
            value_id: Some(sales),
            category_id: department,
            name: "Sales".to_owned(),
            active: false,
        },
    );
    assert_eq!(
        post(&mut chart, vec![sales], "t-2"),
        Err(LedgerError::ShapeInvalid)
    );
    assert_eq!((tracking_rows(&chart), documents(&chart).len()), (0, 0));
}

#[test]
fn a_value_of_an_archived_category_is_refused() {
    let mut chart = chart_ledger();
    let department = category(&mut chart, "Department", true);
    let sales = value(&mut chart, department, "Sales", true);
    save(
        &mut chart,
        &TrackingInput::Category {
            category_id: Some(department),
            name: "Department".to_owned(),
            active: false,
        },
    );
    assert_eq!(
        post(&mut chart, vec![sales], "t-3"),
        Err(LedgerError::ShapeInvalid)
    );
    assert_eq!(documents(&chart).len(), 0);
}

#[test]
fn an_unknown_value_and_two_values_of_one_category_are_refused() {
    let mut chart = chart_ledger();
    let department = category(&mut chart, "Department", true);
    let (sales, support) = (
        value(&mut chart, department, "Sales", true),
        value(&mut chart, department, "Support", true),
    );
    let unknown: TrackingValueId = "99".parse().expect("an id");
    assert_eq!(
        post(&mut chart, vec![unknown], "t-4"),
        Err(LedgerError::ShapeInvalid)
    );
    assert_eq!(
        post(&mut chart, vec![sales, support], "t-5"),
        Err(LedgerError::ShapeInvalid)
    );
    assert_eq!(
        post(&mut chart, vec![sales, sales], "t-6"),
        Err(LedgerError::ShapeInvalid)
    );
    assert_eq!(documents(&chart).len(), 0);
}

#[test]
fn values_of_two_categories_post_together() {
    let mut chart = chart_ledger();
    let department = category(&mut chart, "Department", true);
    let region = category(&mut chart, "Region", true);
    let sales = value(&mut chart, department, "Sales", true);
    let north = value(&mut chart, region, "North", true);
    post(&mut chart, vec![sales, north], "t-7").expect("posts");
    let stored = documents(&chart).remove(0);
    assert_eq!(stored.intent.lines[0].tracking, vec![sales, north]);
}

#[test]
fn a_reversal_carries_the_tracking_of_the_original_even_after_the_value_is_archived() {
    let mut chart = chart_ledger();
    let department = category(&mut chart, "Department", true);
    let sales = value(&mut chart, department, "Sales", true);
    let original = post(&mut chart, vec![sales], "t-8").expect("posts");
    save(
        &mut chart,
        &TrackingInput::Value {
            value_id: Some(sales),
            category_id: department,
            name: "Sales".to_owned(),
            active: false,
        },
    );
    commit_reversal(
        &mut chart.test.ledger,
        ReversalRequest {
            document_id: original.document_id,
            date: Some(date("2030-01-03")),
            provenance: ProvenanceFacts::authored(&test_actor(), utc(AT)),
        },
        &test_actor(),
        &key("t-8-r"),
        utc(AT),
    )
    .expect("reverses");
    let all = documents(&chart);
    assert_eq!(all[1].intent.lines[0].tracking, vec![sales]);
    assert_eq!(all[1].intent.lines[0].amount_minor, -12_000);
    assert_eq!(tracking_rows(&chart), 2);
}

#[test]
fn a_line_tracking_row_cannot_be_changed_or_removed() {
    let mut chart = chart_ledger();
    let department = category(&mut chart, "Department", true);
    let sales = value(&mut chart, department, "Sales", true);
    post(&mut chart, vec![sales], "t-9").expect("posts");
    let raw = chart.test.raw();
    for statement in [
        "UPDATE l1_line_tracking SET value_id = 2",
        "DELETE FROM l1_line_tracking",
    ] {
        assert!(raw.execute(statement, []).is_err(), "{statement}");
    }
    assert_eq!(tracking_rows(&chart), 1);
}

#[test]
fn an_untracked_document_writes_no_tracking_row() {
    let mut chart = chart_ledger();
    post(&mut chart, Vec::new(), "t-10").expect("posts");
    assert_eq!(tracking_rows(&chart), 0);
}
