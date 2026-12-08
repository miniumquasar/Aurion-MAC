//! `l6.charts.chart_series` (S41): the points of a trend or a comparison chart. Each point is a cell
//! of an L1 statement query (or a ratio of S40) taken as the kernel shows it, with its source; the
//! plot positions are computed here, in the kernel, so the UI does no arithmetic. No smoothing, no
//! interpolation, no figure that is not a source cell.

use aurion_l1_ledger::posting::PresentationSign;
use aurion_l1_ledger::{Date, LedgerConnection};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::compare::{CompareError, PeriodSpec, statement_of};
use crate::ratios::compute_ratios;

/// What a chart plots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ChartSpec {
    /// `line` (a statement row) or `ratio`.
    pub subject: String,
    /// The statement row key, or the ratio id.
    pub key: String,
    /// `profit_and_loss` or `balance_sheet`; ignored for a ratio.
    pub statement: String,
    /// The periods, in the order plotted.
    pub periods: Vec<PeriodSpec>,
    /// An external source; always refused (`NoLicensedSource`).
    pub licensed_source: Option<String>,
}

/// One plotted point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChartPoint {
    /// The period label.
    pub label: String,
    /// The value as text, as the statement query or the ratio shows it.
    pub value: String,
    /// The horizontal position, 0 to 1000.
    pub x: u32,
    /// The vertical position, 0 (top) to 1000.
    pub y: u32,
    /// The source cell.
    pub source: String,
}

/// The series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChartSeries {
    /// What is plotted.
    pub subject: String,
    /// The row key or ratio id.
    pub key: String,
    /// The name shown.
    pub title: String,
    /// The points.
    pub points: Vec<ChartPoint>,
}

fn decimal_of(line: &aurion_l1_ledger::posting::StatementLine) -> Decimal {
    let minor = i128::from(line.amount.minor);
    let signed = if line.presentation_sign == PresentationSign::Negated {
        -minor
    } else {
        minor
    };
    Decimal::from_i128_with_scale(signed, u32::from(line.amount.currency.exponent()))
}

/// `l6.charts.chart_series`.
///
/// # Errors
/// `NoLicensedSource`, `SpecInvalid`, `SliceNotForBalanceSheet`, kernel errors; a ratio that is
/// refused gives `SpecInvalid` for that period.
pub fn chart_series(
    ledger: &LedgerConnection,
    spec: &ChartSpec,
) -> Result<ChartSeries, CompareError> {
    if spec.licensed_source.is_some() {
        return Err(CompareError::NoLicensedSource);
    }
    if spec.periods.is_empty() {
        return Err(CompareError::SpecInvalid);
    }
    let mut raw: Vec<(String, String, Decimal, String)> = Vec::new();
    let mut title = spec.key.clone();
    for period in &spec.periods {
        match spec.subject.as_str() {
            "line" => {
                let statement = statement_of(ledger, &spec.statement, period)?;
                let line = statement
                    .lines
                    .iter()
                    .find(|line| line.cell.row_key == spec.key);
                let (text, value) = line.map_or_else(
                    || ("0.00".to_owned(), Decimal::ZERO),
                    |line| (line.display.text.clone(), decimal_of(line)),
                );
                if let Some(line) = line {
                    title.clone_from(&line.label);
                }
                raw.push((
                    period.label.clone(),
                    text,
                    value,
                    format!("{} {}", spec.statement, spec.key),
                ));
            }
            "ratio" => {
                if period.slice_id.is_some() {
                    return Err(CompareError::SpecInvalid);
                }
                let from: Date = period.from.parse().map_err(|_| CompareError::SpecInvalid)?;
                let to: Date = period.to.parse().map_err(|_| CompareError::SpecInvalid)?;
                let report =
                    compute_ratios(ledger, from, to).map_err(|_| CompareError::SpecInvalid)?;
                let line = report
                    .ratios
                    .iter()
                    .find(|ratio| ratio.id == spec.key)
                    .ok_or(CompareError::SpecInvalid)?;
                let (Some(display), Some(value)) = (&line.display, &line.value) else {
                    return Err(CompareError::SpecInvalid);
                };
                title.clone_from(&line.name);
                raw.push((
                    period.label.clone(),
                    display.clone(),
                    value.parse().map_err(|_| CompareError::SpecInvalid)?,
                    format!("ratio {}", spec.key),
                ));
            }
            _ => return Err(CompareError::SpecInvalid),
        }
    }
    let low = raw
        .iter()
        .map(|point| point.2)
        .min()
        .unwrap_or(Decimal::ZERO);
    let high = raw
        .iter()
        .map(|point| point.2)
        .max()
        .unwrap_or(Decimal::ZERO);
    let last = raw.len().saturating_sub(1);
    let points = raw
        .into_iter()
        .enumerate()
        .map(|(index, (label, value, number, source))| {
            let x = (index * 1000).checked_div(last).unwrap_or(500);
            let y = if high == low {
                500
            } else {
                let share = (number - low) * Decimal::from(1000) / (high - low);
                let rounded =
                    share.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
                1000 - u32::try_from(rounded.mantissa()).unwrap_or(0).min(1000)
            };
            ChartPoint {
                label,
                value,
                x: u32::try_from(x).unwrap_or(0),
                y,
                source,
            }
        })
        .collect();
    Ok(ChartSeries {
        subject: spec.subject.clone(),
        key: spec.key.clone(),
        title,
        points,
    })
}
