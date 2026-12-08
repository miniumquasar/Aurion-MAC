//! The checks of S41: INV-R14 and the scenario of `s41-chart-equals-statements`. Charts and
//! comparisons go through `l4.commands.dispatch`; the cells they must equal are read from the L1
//! statement queries (the `profit_and_loss` command) and from S40 ratios. The golden file is worked
//! by hand (never from the program's output).

use aurion_l1_ledger::chart::{AccountType, AnalysisClass};
use aurion_l1_ledger::posting::{PeriodSelector, Statement};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{DefineManagementSliceArgs, ProfitAndLossArgs};
use aurion_l6_readmodels::charts::{ChartSeries, ChartSpec};
use aurion_l6_readmodels::commands::PeriodArgs;
use aurion_l6_readmodels::compare::{ComparisonSpec, ComparisonTable, PeriodSpec};
use aurion_l6_readmodels::ratios::RatioReport;
use serde_json::{Value, json};

use crate::harness::{Binding, Slice};
use crate::period_checks::Lab;

/// The bindings of the rows first due at S41.
pub const BINDINGS: &[Binding] = &[Binding {
    id: "INV-R14",
    check: inv_r14,
}];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

fn period(label: &str, from: &str, to: &str) -> PeriodSpec {
    PeriodSpec {
        label: label.to_owned(),
        from: from.to_owned(),
        to: to.to_owned(),
        slice_id: None,
    }
}

fn post(lab: &mut Lab, on: &str, debit: &str, credit: &str, amount: &str) -> Result<(), String> {
    lab.at(&format!("{on}T09:30:00Z"))?;
    lab.journal(on, debit, credit, amount, false)?
        .map(|_| ())
        .map_err(|code| format!("journal {on}: {code}"))
}

fn date_of(text: &str) -> Result<aurion_l1_ledger::Date, String> {
    text.parse().map_err(|error| format!("{text}: {error}"))
}

/// The amount of a row of the profit and loss of `selector`, as the statement query shows it.
fn cell(lab: &mut Lab, selector: PeriodSelector, row: &str) -> Result<Option<String>, String> {
    let statement: Statement =
        lab.send(CommandName::ProfitAndLoss, &ProfitAndLossArgs { selector })?;
    Ok(statement
        .lines
        .iter()
        .find(|line| line.cell.row_key == row)
        .map(|line| line.display.text.clone()))
}

fn range(from: &str, to: &str) -> Result<PeriodSelector, String> {
    Ok(PeriodSelector::Range(
        aurion_l1_ledger::posting::DateRange {
            start: date_of(from)?,
            end: date_of(to)?,
        },
    ))
}

fn chart(
    lab: &mut Lab,
    subject: &str,
    key: &str,
    periods: Vec<PeriodSpec>,
) -> Result<ChartSeries, String> {
    lab.send(
        CommandName::ChartSeries,
        &ChartSpec {
            subject: subject.to_owned(),
            key: key.to_owned(),
            statement: "profit_and_loss".to_owned(),
            periods,
            licensed_source: None,
        },
    )
}

fn values(series: &ChartSeries) -> Vec<String> {
    series
        .points
        .iter()
        .map(|point| point.value.clone())
        .collect()
}

fn positions(series: &ChartSeries) -> Vec<Value> {
    series
        .points
        .iter()
        .map(|point| json!({"x": point.x, "y": point.y}))
        .collect()
}

pub fn chart_equals_statements() -> Result<Value, String> {
    use AccountType as T;
    use AnalysisClass as C;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s41-chart-equals-statements"));
    out.insert("note".to_owned(), json!("Revenue of the neutral chart: 4000.00 in January 2030 and 500.00 in February (4500.00 for the year and for the slice 20 January to 12 February). The month trend, the year chart, the slice comparison and the ratio chart show the cells of the statement queries and of the S40 ratios, with positions 0 to 1000 worked from the lowest and the highest value; a licensed source is refused; a balance sheet has no slice. On the United Kingdom vault revenue is 3000.00 in February and 700.00 in March."));

    let mut lab = Lab::new(None)?;
    for (code, account_type, class) in [
        ("1010", T::Asset, C::Cash),
        ("1150", T::Asset, C::TradeReceivables),
        ("2050", T::Liability, C::TradePayables),
        ("2300", T::Liability, C::OtherCurrentLiabilities),
        ("3000", T::Equity, C::Equity),
        ("4000", T::Income, C::Revenue),
        ("5000", T::Expense, C::CostOfSales),
        ("6000", T::Expense, C::OperatingExpenses),
    ] {
        lab.class_account(code, account_type, class)?;
    }
    lab.js()?;
    post(&mut lab, "2030-01-25", "1150", "4000", "1000.00")?;
    post(&mut lab, "2030-01-26", "5000", "2050", "400.00")?;
    post(&mut lab, "2030-01-27", "5000", "1010", "200.00")?;
    post(&mut lab, "2030-02-10", "1150", "4000", "500.00")?;
    post(&mut lab, "2030-02-15", "5000", "2050", "100.00")?;
    lab.at("2030-03-01T09:00:00Z")?;
    let slice: aurion_l1_ledger::period::ManagementSliceId = lab.send(
        CommandName::DefineManagementSlice,
        &DefineManagementSliceArgs {
            name: "20 Jan to 12 Feb".to_owned(),
            start: date_of("2030-01-20")?,
            end: date_of("2030-02-12")?,
        },
    )?;

    // Months.
    let months = vec![
        period("January", "2030-01-01", "2030-01-31"),
        period("February", "2030-02-01", "2030-02-28"),
    ];
    let trend = chart(&mut lab, "line", "4000", months.clone())?;
    let january = cell(&mut lab, range("2030-01-01", "2030-01-31")?, "4000")?;
    let february = cell(&mut lab, range("2030-02-01", "2030-02-28")?, "4000")?;
    out.insert(
        "month_trend".to_owned(),
        json!({"values": values(&trend), "positions": positions(&trend),
               "equal_to_the_statement_cells": Some(values(&trend)) == january.clone().zip(february.clone()).map(|(a, b)| vec![a, b]),
               "sources": trend.points.iter().map(|point| point.source.clone()).collect::<Vec<_>>()}),
    );

    // The year.
    let year = chart(
        &mut lab,
        "line",
        "4000",
        vec![period("2030", "2030-01-01", "2030-12-31")],
    )?;
    let year_cell = cell(&mut lab, range("2030-01-01", "2030-12-31")?, "4000")?;
    out.insert(
        "year_chart".to_owned(),
        json!({"values": values(&year), "positions": positions(&year),
               "equal_to_the_statement_cell": Some(values(&year)) == year_cell.map(|a| vec![a])}),
    );

    // A management slice against a month, as a comparison table.
    let mut by_slice = period("Slice", "2030-01-20", "2030-02-12");
    by_slice.slice_id = Some(slice.to_string());
    let table: ComparisonTable = lab.send(
        CommandName::ComparePeriods,
        &ComparisonSpec {
            kind: "slice".to_owned(),
            statement: "profit_and_loss".to_owned(),
            periods: vec![by_slice.clone(), months[0].clone()],
            licensed_source: None,
        },
    )?;
    let slice_cell = cell(&mut lab, PeriodSelector::Slice(slice), "4000")?;
    let row = table
        .rows
        .iter()
        .find(|row| row.row_key == "4000")
        .ok_or("no revenue row")?;
    out.insert(
        "slice_comparison".to_owned(),
        json!({"periods": table.periods,
               "revenue": row.cells.iter().map(|c| c.amount.clone()).collect::<Vec<_>>(),
               "equal_to_the_statement_cells": row.cells[0].amount == slice_cell && row.cells[1].amount == january,
               "every_cell_has_a_source": table.rows.iter().all(|r| r.cells.iter().all(|c| !c.source.is_empty()))}),
    );
    let slice_chart = chart(&mut lab, "line", "4000", vec![by_slice, months[0].clone()])?;
    out.insert("slice_chart_values".to_owned(), json!(values(&slice_chart)));

    // A ratio over the two months.
    let ratio = chart(&mut lab, "ratio", "gross_margin", months.clone())?;
    let jan_ratios: RatioReport = lab.send(
        CommandName::ComputeRatios,
        &PeriodArgs {
            from: "2030-01-01".to_owned(),
            to: "2030-01-31".to_owned(),
        },
    )?;
    let feb_ratios: RatioReport = lab.send(
        CommandName::ComputeRatios,
        &PeriodArgs {
            from: "2030-02-01".to_owned(),
            to: "2030-02-28".to_owned(),
        },
    )?;
    let shown = |report: &RatioReport| {
        report
            .ratios
            .iter()
            .find(|r| r.id == "gross_margin")
            .and_then(|r| r.display.clone())
    };
    out.insert(
        "ratio_chart".to_owned(),
        json!({"values": values(&ratio), "positions": positions(&ratio),
               "equal_to_the_ratios": Some(values(&ratio)) == shown(&jan_ratios).zip(shown(&feb_ratios)).map(|(a, b)| vec![a, b])}),
    );

    // Refusals; nothing is written.
    let digest = lab.digest()?;
    let licensed = lab.outcome(
        CommandName::ComparePeriods,
        &ComparisonSpec {
            kind: "year".to_owned(),
            statement: "profit_and_loss".to_owned(),
            periods: months.clone(),
            licensed_source: Some("industry benchmark".to_owned()),
        },
    );
    let licensed_chart = lab.outcome(
        CommandName::ChartSeries,
        &ChartSpec {
            subject: "line".to_owned(),
            key: "4000".to_owned(),
            statement: "profit_and_loss".to_owned(),
            periods: months.clone(),
            licensed_source: Some("industry benchmark".to_owned()),
        },
    );
    let mut sliced = period("Slice", "2030-01-20", "2030-02-12");
    sliced.slice_id = Some(slice.to_string());
    let sheet_slice = lab.outcome(
        CommandName::ComparePeriods,
        &ComparisonSpec {
            kind: "slice".to_owned(),
            statement: "balance_sheet".to_owned(),
            periods: vec![sliced],
            licensed_source: None,
        },
    );
    out.insert(
        "refusals".to_owned(),
        json!({"licensed_comparison": licensed, "licensed_chart": licensed_chart,
               "balance_sheet_slice": sheet_slice, "posting_digest_unchanged": lab.digest()? == digest}),
    );

    // The United Kingdom vault, from the same code path.
    let mut uk = crate::uk_checks::UkLab::new()?;
    uk.lab.class_account("1015", T::Asset, C::Cash)?;
    post(&mut uk.lab, "2030-02-12", "1015", "4000", "3000.00")?;
    post(&mut uk.lab, "2030-03-05", "1015", "4000", "700.00")?;
    uk.lab.at("2030-04-01T09:00:00Z")?;
    let uk_months = vec![
        period("February", "2030-02-01", "2030-02-28"),
        period("March", "2030-03-01", "2030-03-31"),
    ];
    let uk_trend = chart(&mut uk.lab, "line", "4000", uk_months)?;
    let feb = cell(&mut uk.lab, range("2030-02-01", "2030-02-28")?, "4000")?;
    let mar = cell(&mut uk.lab, range("2030-03-01", "2030-03-31")?, "4000")?;
    out.insert(
        "united_kingdom".to_owned(),
        json!({"values": values(&uk_trend),
               "equal_to_the_statement_cells": Some(values(&uk_trend)) == feb.zip(mar).map(|(a, b)| vec![a, b])}),
    );
    Ok(Value::Object(out))
}

/// INV-R14 chart_values_equal_statement_cells.
fn inv_r14(_slice: Slice) -> Result<(), String> {
    let v = chart_equals_statements()?;
    for (key, flag) in [
        ("month_trend", "equal_to_the_statement_cells"),
        ("year_chart", "equal_to_the_statement_cell"),
        ("slice_comparison", "equal_to_the_statement_cells"),
        ("ratio_chart", "equal_to_the_ratios"),
        ("united_kingdom", "equal_to_the_statement_cells"),
    ] {
        ensure!(v[key][flag] == json!(true), "{key}: {}", v[key]);
    }
    ensure!(
        v["refusals"]["licensed_comparison"] == "NoLicensedSource"
            && v["refusals"]["licensed_chart"] == "NoLicensedSource"
            && v["refusals"]["posting_digest_unchanged"] == json!(true),
        "the refusals: {}",
        v["refusals"]
    );
    Ok(())
}
