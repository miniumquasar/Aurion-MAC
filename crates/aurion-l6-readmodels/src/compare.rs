//! `l6.compare.compare_periods` (S41): one statement over several periods, side by side. Every cell is
//! the cell of an L1 statement query, taken as the kernel wrote it, with the address of the row it
//! came from; nothing is computed here. A comparison against an external source needs a recorded
//! licence, and no command of Horizons 1 to 4 records one, so a spec that names a
//! `licensed_source` is refused with `NoLicensedSource` and the client's own history is offered.

use aurion_l1_ledger::period::ManagementSliceId;
use aurion_l1_ledger::posting::{
    DateRange, PeriodSelector, Statement, balance_sheet, profit_and_loss,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// One period of a comparison: a range of dates, or a management slice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PeriodSpec {
    /// The name shown for the period.
    pub label: String,
    /// The first date (a range).
    pub from: String,
    /// The last date (a range); the as-at date of a balance sheet.
    pub to: String,
    /// A management slice, instead of the dates.
    pub slice_id: Option<String>,
}

/// What is compared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ComparisonSpec {
    /// `year`, `month` or `slice`: what the periods are.
    pub kind: String,
    /// `profit_and_loss` or `balance_sheet`.
    pub statement: String,
    /// The periods, in the order shown.
    pub periods: Vec<PeriodSpec>,
    /// An external source; always refused (`NoLicensedSource`).
    pub licensed_source: Option<String>,
}

/// One cell: the amount as the kernel shows it, and where it comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompareCell {
    /// The period label.
    pub period: String,
    /// The amount as shown by the statement query; none when the row has no posting in the period.
    pub amount: Option<String>,
    /// The statement and the row it is a cell of.
    pub source: String,
}

/// One row of the table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompareRow {
    /// The statement row.
    pub row_key: String,
    /// Its label.
    pub label: String,
    /// One cell per period.
    pub cells: Vec<CompareCell>,
}

/// The comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ComparisonTable {
    /// What the periods are.
    pub kind: String,
    /// The statement.
    pub statement: String,
    /// The period labels.
    pub periods: Vec<String>,
    /// The rows.
    pub rows: Vec<CompareRow>,
}

/// Why a comparison or a chart was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareError {
    /// A licensed source is named and no licence is recorded; the client's own history is offered.
    NoLicensedSource,
    /// The spec holds no period, an unknown kind or statement, a bad date or a bad slice.
    SpecInvalid,
    /// A balance sheet is as at a date, so it has no slice.
    SliceNotForBalanceSheet,
    /// The kernel refused a statement query.
    Ledger(LedgerError),
}

impl CompareError {
    /// The error name.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Self::NoLicensedSource => "NoLicensedSource".to_owned(),
            Self::SpecInvalid => "SpecInvalid".to_owned(),
            Self::SliceNotForBalanceSheet => "SliceNotForBalanceSheet".to_owned(),
            Self::Ledger(error) => error.code().to_owned(),
        }
    }
}

impl From<LedgerError> for CompareError {
    fn from(error: LedgerError) -> Self {
        Self::Ledger(error)
    }
}

fn date(text: &str) -> Result<Date, CompareError> {
    text.parse().map_err(|_| CompareError::SpecInvalid)
}

/// The statement of one period, from the kernel.
///
/// # Errors
/// See [`CompareError`].
pub fn statement_of(
    ledger: &LedgerConnection,
    statement: &str,
    period: &PeriodSpec,
) -> Result<Statement, CompareError> {
    let book = aurion_l1_ledger::chart::book(ledger)?.book_id;
    match (statement, &period.slice_id) {
        ("profit_and_loss", Some(slice)) => {
            let id: ManagementSliceId = slice.parse().map_err(|_| CompareError::SpecInvalid)?;
            Ok(profit_and_loss(ledger, book, &PeriodSelector::Slice(id))?)
        }
        ("profit_and_loss", None) => Ok(profit_and_loss(
            ledger,
            book,
            &PeriodSelector::Range(DateRange {
                start: date(&period.from)?,
                end: date(&period.to)?,
            }),
        )?),
        ("balance_sheet", Some(_)) => Err(CompareError::SliceNotForBalanceSheet),
        ("balance_sheet", None) => Ok(balance_sheet(ledger, book, date(&period.to)?)?),
        _ => Err(CompareError::SpecInvalid),
    }
}

/// `l6.compare.compare_periods`.
///
/// # Errors
/// `NoLicensedSource`, `SpecInvalid`, `SliceNotForBalanceSheet`, kernel errors.
pub fn compare_periods(
    ledger: &LedgerConnection,
    spec: &ComparisonSpec,
) -> Result<ComparisonTable, CompareError> {
    if spec.licensed_source.is_some() {
        return Err(CompareError::NoLicensedSource);
    }
    if spec.periods.is_empty() || !["year", "month", "slice"].contains(&spec.kind.as_str()) {
        return Err(CompareError::SpecInvalid);
    }
    let mut statements = Vec::new();
    for period in &spec.periods {
        statements.push(statement_of(ledger, &spec.statement, period)?);
    }
    let mut rows: Vec<CompareRow> = Vec::new();
    for statement in &statements {
        for line in &statement.lines {
            if !rows.iter().any(|row| row.row_key == line.cell.row_key) {
                rows.push(CompareRow {
                    row_key: line.cell.row_key.clone(),
                    label: line.label.clone(),
                    cells: Vec::new(),
                });
            }
        }
    }
    for row in &mut rows {
        for (period, statement) in spec.periods.iter().zip(&statements) {
            let amount = statement
                .lines
                .iter()
                .find(|line| line.cell.row_key == row.row_key)
                .map(|line| line.display.text.clone());
            row.cells.push(CompareCell {
                period: period.label.clone(),
                amount,
                source: format!("{} {}", spec.statement, row.row_key),
            });
        }
    }
    Ok(ComparisonTable {
        kind: spec.kind.clone(),
        statement: spec.statement.clone(),
        periods: spec
            .periods
            .iter()
            .map(|period| period.label.clone())
            .collect(),
        rows,
    })
}
