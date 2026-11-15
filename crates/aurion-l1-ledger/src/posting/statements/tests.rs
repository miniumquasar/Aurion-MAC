//! Tests of the statement queries and the drill-down. Amounts are minor
//! units of GBP; `+` is debit, `-` is credit. The figures are worked by hand
//! from JS (07 section 3) and written here before the code that produces
//! them.

use super::*;
use crate::audit::testing::test_actor;
use crate::chart::list_accounts;
use crate::journal::reverse_manual_journal;
use crate::posting::{DocumentFilter, list_documents, trial_balance};
use crate::testing::{ChartLedger, chart_ledger, date, key, utc};

fn range(start: &str, end: &str) -> PeriodSelector {
    PeriodSelector::Range(DateRange {
        start: date(start),
        end: date(end),
    })
}

/// JS posted, nothing else.
fn js() -> ChartLedger {
    let mut chart = chart_ledger();
    chart.post_js();
    chart
}

/// JS posted and J2 reversed on 2030-01-16, the S01 golden data.
fn js_with_reversal() -> ChartLedger {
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
    chart
}

fn pnl(chart: &ChartLedger, selector: &PeriodSelector) -> Statement {
    profit_and_loss(&chart.test.ledger, chart.book_id, selector).expect("a profit and loss")
}

fn sheet(chart: &ChartLedger, as_at: &str) -> Statement {
    balance_sheet(&chart.test.ledger, chart.book_id, date(as_at)).expect("a balance sheet")
}

/// A line as (row key, label, signed minor units, sign, display).
fn row(line: &StatementLine) -> (String, String, i64, PresentationSign, String) {
    assert_eq!(line.amount.currency.alpha3(), "GBP");
    assert_eq!(line.display.currency, "GBP");
    (
        line.cell.row_key.clone(),
        line.label.clone(),
        line.amount.minor,
        line.presentation_sign,
        line.display.text.clone(),
    )
}

fn rows(statement: &Statement) -> Vec<(String, String, i64, PresentationSign, String)> {
    statement.lines.iter().map(row).collect()
}

fn find<'a>(statement: &'a Statement, row_key: &str) -> &'a StatementLine {
    statement
        .lines
        .iter()
        .find(|line| line.cell.row_key == row_key)
        .unwrap_or_else(|| panic!("a line {row_key}"))
}

fn expected(
    key: &str,
    label: &str,
    minor: i64,
    sign: PresentationSign,
    display: &str,
) -> (String, String, i64, PresentationSign, String) {
    (
        key.to_owned(),
        label.to_owned(),
        minor,
        sign,
        display.to_owned(),
    )
}

#[test]
fn inv_l06_the_balance_sheet_of_js_includes_current_earnings() {
    use PresentationSign::{AsIs, Negated};
    let chart = js();
    let statement = sheet(&chart, "2030-01-31");
    assert_eq!(
        rows(&statement),
        [
            expected("1010", "Cash", 680_000, AsIs, "6800.00"),
            expected("total.asset", "Total assets", 680_000, AsIs, "6800.00"),
            expected("total.liability", "Total liabilities", 0, Negated, "0.00"),
            expected("3000", "Capital", -500_000, Negated, "5000.00"),
            expected(
                "current_earnings",
                "Current earnings",
                -180_000,
                Negated,
                "1800.00"
            ),
            expected("total.equity", "Total equity", -680_000, Negated, "6800.00"),
            expected(
                "total.liabilities_and_equity",
                "Total liabilities and equity",
                -680_000,
                Negated,
                "6800.00",
            ),
        ]
    );
    let earnings = statement.current_earnings.expect("current earnings");
    assert_eq!(earnings.minor, -180_000);

    // The current earnings cell equals the profit and loss result.
    let result = pnl(&chart, &range("2030-01-01", "2030-01-31"));
    assert_eq!(find(&result, "result").amount.minor, -180_000);
    assert_eq!(
        find(&statement, "current_earnings").amount,
        find(&result, "result").amount
    );

    // Assets and liabilities-plus-equity cancel.
    let assets = find(&statement, "total.asset").amount.minor;
    let against = find(&statement, "total.liabilities_and_equity")
        .amount
        .minor;
    assert_eq!(assets + against, 0);
}

#[test]
fn every_balance_sheet_cell_carries_the_range_from_the_first_date() {
    let chart = js();
    let statement = sheet(&chart, "2030-01-31");
    let from_the_start = range("0001-01-01", "2030-01-31");
    assert_eq!(statement.selector, from_the_start);
    assert_eq!(statement.kind, StatementKind::BalanceSheet);
    for line in &statement.lines {
        assert_eq!(line.cell.selector, from_the_start, "{}", line.cell.row_key);
        assert_eq!(line.cell.kind, StatementKind::BalanceSheet);
    }
}

#[test]
fn profit_and_loss_of_js_has_sections_totals_and_a_result() {
    use PresentationSign::{AsIs, Negated};
    let chart = js();
    let selector = range("2030-01-01", "2030-01-31");
    let statement = pnl(&chart, &selector);
    assert_eq!(
        rows(&statement),
        [
            expected("4000", "Sales", -300_000, Negated, "3000.00"),
            expected("total.income", "Total income", -300_000, Negated, "3000.00"),
            expected("6000", "Rent", 120_000, AsIs, "1200.00"),
            expected("total.expense", "Total expenses", 120_000, AsIs, "1200.00"),
            expected("result", "Result", -180_000, Negated, "1800.00"),
        ]
    );
    assert_eq!(statement.current_earnings, None);
    for line in &statement.lines {
        assert_eq!(line.cell.selector, selector);
        assert_eq!(line.cell.kind, StatementKind::ProfitAndLoss);
    }
}

#[test]
fn an_account_with_a_zero_balance_has_no_line_and_a_zero_total_stays() {
    use PresentationSign::{AsIs, Negated};
    // J2 and its reversal cancel in 6000: no 6000 line, total.expense 0.
    let chart = js_with_reversal();
    let statement = pnl(&chart, &range("2030-01-01", "2030-01-31"));
    assert_eq!(
        rows(&statement),
        [
            expected("4000", "Sales", -300_000, Negated, "3000.00"),
            expected("total.income", "Total income", -300_000, Negated, "3000.00"),
            expected("total.expense", "Total expenses", 0, AsIs, "0.00"),
            expected("result", "Result", -300_000, Negated, "3000.00"),
        ]
    );
}

#[test]
fn a_zero_current_earnings_line_and_field_are_left_out() {
    use PresentationSign::{AsIs, Negated};
    // Only J1 posted by date 2030-01-10: no Income or Expense posting yet.
    let chart = js();
    let statement = sheet(&chart, "2030-01-10");
    assert_eq!(
        rows(&statement),
        [
            expected("1010", "Cash", 500_000, AsIs, "5000.00"),
            expected("total.asset", "Total assets", 500_000, AsIs, "5000.00"),
            expected("total.liability", "Total liabilities", 0, Negated, "0.00"),
            expected("3000", "Capital", -500_000, Negated, "5000.00"),
            expected("total.equity", "Total equity", -500_000, Negated, "5000.00"),
            expected(
                "total.liabilities_and_equity",
                "Total liabilities and equity",
                -500_000,
                Negated,
                "5000.00",
            ),
        ]
    );
    assert_eq!(statement.current_earnings, None);
}

#[test]
fn a_book_with_no_posting_has_zero_totals_and_no_account_line() {
    let chart = chart_ledger();
    let statement = sheet(&chart, "2030-12-31");
    let keys: Vec<String> = statement
        .lines
        .iter()
        .map(|line| line.cell.row_key.clone())
        .collect();
    assert_eq!(
        keys,
        [
            "total.asset",
            "total.liability",
            "total.equity",
            "total.liabilities_and_equity"
        ]
    );
    assert!(statement.lines.iter().all(|line| line.amount.minor == 0));
}

#[test]
fn the_queries_write_nothing() {
    let chart = js_with_reversal();
    let before = chart.written();
    let selector = range("2030-01-01", "2030-01-31");
    let statement = pnl(&chart, &selector);
    sheet(&chart, "2030-01-31");
    for line in &statement.lines {
        drill_down(
            &chart.test.ledger,
            chart.book_id,
            &DrillTarget::Cell(line.cell.clone()),
        )
        .expect("drills");
    }
    assert_eq!(chart.written(), before);
}

/// The signed sum of the drilled postings.
fn drilled_sum(result: &DrillResult) -> i64 {
    result
        .postings
        .iter()
        .map(|posting| posting.line.amount_minor)
        .sum()
}

#[test]
fn display_is_the_cell_negated_exactly_when_the_sign_says_negated() {
    for chart in [js(), js_with_reversal()] {
        for statement in [
            pnl(&chart, &range("2030-01-01", "2030-01-31")),
            sheet(&chart, "2030-01-31"),
        ] {
            for line in &statement.lines {
                let parsed = aurion_money::parse(&line.display).expect("display parses");
                let wanted = match line.presentation_sign {
                    PresentationSign::AsIs => line.amount.minor,
                    PresentationSign::Negated => -line.amount.minor,
                };
                assert_eq!(parsed.minor, wanted, "{}", line.cell.row_key);
            }
        }
    }
}

#[test]
fn inv_l08_every_cell_equals_the_signed_sum_of_its_drilled_postings() {
    for chart in [js(), js_with_reversal()] {
        let selector = range("2030-01-01", "2030-01-31");
        for statement in [pnl(&chart, &selector), sheet(&chart, "2030-01-31")] {
            for line in &statement.lines {
                let drilled = drill_down(
                    &chart.test.ledger,
                    chart.book_id,
                    &DrillTarget::Cell(line.cell.clone()),
                )
                .expect("drills");
                assert_eq!(
                    drilled_sum(&drilled),
                    line.amount.minor,
                    "{:?} {}",
                    statement.kind,
                    line.cell.row_key
                );
            }
        }

        // A trial-balance cell drills through its account and selector.
        let balance =
            trial_balance(&chart.test.ledger, chart.book_id, &selector).expect("a balance");
        for row in &balance.rows {
            let drilled = drill_down(
                &chart.test.ledger,
                chart.book_id,
                &DrillTarget::Account(row.account_id, selector),
            )
            .expect("drills");
            assert_eq!(drilled_sum(&drilled), row.balance.minor);
        }
    }
}

#[test]
fn inv_l08_each_report_line_equals_the_trial_balance_of_its_accounts() {
    let chart = js_with_reversal();
    let selector = range("2030-01-01", "2030-01-31");
    let balance = trial_balance(&chart.test.ledger, chart.book_id, &selector).expect("a balance");
    let accounts = list_accounts(&chart.test.ledger, &ChartFilter::default()).expect("lists");
    let signed = |code: &str| -> i64 {
        let account = accounts
            .iter()
            .find(|account| account.code == code)
            .expect("an account");
        balance
            .rows
            .iter()
            .find(|row| row.account_id == account.account_id)
            .map_or(0, |row| row.balance.minor)
    };
    let statement = sheet(&chart, "2030-01-31");
    assert_eq!(find(&statement, "1010").amount.minor, signed("1010"));
    assert_eq!(find(&statement, "3000").amount.minor, signed("3000"));
    assert_eq!(
        find(&statement, "current_earnings").amount.minor,
        signed("4000") + signed("6000")
    );
    let result = pnl(&chart, &selector);
    assert_eq!(find(&result, "4000").amount.minor, signed("4000"));
    assert_eq!(
        find(&result, "result").amount.minor,
        signed("4000") + signed("5000") + signed("6000")
    );
}

#[test]
fn drilled_postings_come_in_date_document_and_posting_order_with_each_document_once() {
    let chart = js_with_reversal();
    let selector = range("2030-01-01", "2030-01-31");
    let cash = chart.account("1010");
    let drilled = drill_down(
        &chart.test.ledger,
        chart.book_id,
        &DrillTarget::Account(cash, selector),
    )
    .expect("drills");
    let order: Vec<(String, u32)> = drilled
        .postings
        .iter()
        .map(|posting| {
            (
                posting.reference.document_id.to_string(),
                posting.reference.posting_index,
            )
        })
        .collect();
    // Documents by date: 1 (01-05), 2 (01-15), 4 (01-16, the reversal),
    // 3 (01-20).
    assert_eq!(
        order,
        [
            ("1".to_owned(), 0),
            ("2".to_owned(), 1),
            ("4".to_owned(), 1),
            ("3".to_owned(), 0)
        ]
    );
    let documents: Vec<String> = drilled
        .documents
        .iter()
        .map(|document| document.document_id.to_string())
        .collect();
    assert_eq!(documents, ["1", "2", "4", "3"]);
    for posting in &drilled.postings {
        assert_eq!(posting.line.account_id, cash);
    }
}

#[test]
fn a_document_drill_returns_all_its_postings() {
    let chart = js();
    let documents = list_documents(
        &chart.test.ledger,
        &DocumentFilter {
            book_id: chart.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )
    .expect("lists");
    let j2 = documents[1].document_id;
    let drilled = drill_down(
        &chart.test.ledger,
        chart.book_id,
        &DrillTarget::Document(j2),
    )
    .expect("drills");
    assert_eq!(drilled.postings.len(), 2);
    assert_eq!(drilled_sum(&drilled), 0);
    assert_eq!(drilled.documents.len(), 1);
    assert_eq!(drilled.documents[0].document_id, j2);
}

#[test]
fn a_drill_of_something_that_is_not_there_is_not_found() {
    let chart = js();
    let selector = range("2030-01-01", "2030-01-31");
    let unknown_cell = StatementCellRef {
        kind: StatementKind::BalanceSheet,
        row_key: "9999".to_owned(),
        selector,
    };
    // An Income account is not a balance-sheet line.
    let wrong_section = StatementCellRef {
        kind: StatementKind::BalanceSheet,
        row_key: "4000".to_owned(),
        selector,
    };
    for target in [
        DrillTarget::Cell(unknown_cell),
        DrillTarget::Cell(wrong_section),
        DrillTarget::Document(DocumentId(99)),
        DrillTarget::Account(AccountId(99), selector),
    ] {
        assert_eq!(
            drill_down(&chart.test.ledger, chart.book_id, &target),
            Err(LedgerError::NotFound),
            "{target:?}"
        );
    }
    assert_eq!(
        profit_and_loss(&chart.test.ledger, BookId(99), &selector),
        Err(LedgerError::NotFound)
    );
}

#[test]
fn display_text_has_the_decimals_of_the_currency() {
    let text =
        |minor: i64, exponent: u8, negate: bool| display_text(minor, exponent, negate, "X").text;
    assert_eq!(text(-180_000, 2, true), "1800.00");
    assert_eq!(text(5, 2, false), "0.05");
    assert_eq!(text(-5, 2, false), "-0.05");
    assert_eq!(text(0, 2, true), "0.00");
    assert_eq!(text(7, 0, false), "7");
    assert_eq!(text(-12_345, 3, false), "-12.345");
    assert_eq!(text(4_000, 4, false), "0.4000");
    // The least minor-unit count negates without overflow.
    assert_eq!(text(i64::MIN, 2, true), "92233720368547758.08");
    assert_eq!(text(i64::MIN, 2, false), "-92233720368547758.08");
}

#[test]
fn a_statement_survives_its_serde_form() {
    let chart = js();
    let statement = sheet(&chart, "2030-01-31");
    let text = serde_json::to_string(&statement).expect("serialises");
    let back: Statement = serde_json::from_str(&text).expect("deserialises");
    assert_eq!(back, statement);
    let drilled = drill_down(
        &chart.test.ledger,
        chart.book_id,
        &DrillTarget::Cell(find(&statement, "total.asset").cell.clone()),
    )
    .expect("drills");
    let text = serde_json::to_string(&drilled).expect("serialises");
    let back: DrillResult = serde_json::from_str(&text).expect("deserialises");
    assert_eq!(back, drilled);
}
