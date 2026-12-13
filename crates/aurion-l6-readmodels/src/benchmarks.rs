//! `l6.benchmarks.benchmarks`: a peer data set a person saved, set against the ratios of these
//! books for a fiscal year. The data sets are the records L5 keeps; the ratios are the ratios
//! report's, as it shows them. Each ratio is placed between the quartiles by exact comparison:
//! nothing is rounded here, and there is no score or probability. Nothing is written, posted,
//! drafted or approved.

use std::str::FromStr;

use aurion_l1_ledger::LedgerConnection;
use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::period::list_fiscal_years;
use aurion_l4_practice::commands::CommandError;
use aurion_l5_review::matcher::{
    BenchmarkRecord, BenchmarkRow, benchmark_version, stored_benchmarks,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::ratios::{RatioReport, compute_ratios};
use crate::valuation::{kernel, l5};

/// What a ratio the book cannot compute shows as its position.
const NOT_COMPUTABLE: &str = "Not computable";

/// `benchmarks`: the fiscal year, and the data set and version to set against it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BenchmarksArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// The data set, decimal text; absent compares nothing.
    #[serde(default)]
    pub benchmark_id: Option<String>,
    /// Its version, decimal text; absent means the latest.
    #[serde(default)]
    pub version: Option<String>,
}

/// One ratio of the data set beside the book's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BenchmarkLine {
    /// The ratio id.
    pub ratio_id: String,
    /// Its name.
    pub ratio_name: String,
    /// The book's ratio as the ratios report shows it; absent when it cannot be computed.
    pub book: Option<String>,
    /// The peers' lower quartile.
    pub lower: String,
    /// The peers' median.
    pub median: String,
    /// The peers' upper quartile.
    pub upper: String,
    /// Where the book's ratio falls between the quartiles, or "Not computable".
    pub position: String,
}

/// The answer of `benchmarks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BenchmarksView {
    /// The fiscal year.
    pub fiscal_year_id: String,
    /// Its first day.
    pub from: String,
    /// Its last day.
    pub to: String,
    /// The latest version of every data set, in id order.
    pub sets: Vec<BenchmarkRecord>,
    /// The book's ratios for the year.
    pub ratios: RatioReport,
    /// The version of the data set set against the book; absent when none is chosen.
    pub chosen: Option<BenchmarkRecord>,
    /// The chosen data set's versions, latest first; empty when none is chosen.
    pub versions: Vec<String>,
    /// The chosen version's ratios beside the book's, in its order; empty when none is chosen.
    pub lines: Vec<BenchmarkLine>,
}

/// Where `value` falls: a value on a quartile takes the band above it.
fn position(value: Decimal, lower: Decimal, median: Decimal, upper: Decimal) -> &'static str {
    if value < lower {
        "Below lower quartile"
    } else if value < median {
        "Lower quartile to median"
    } else if value <= upper {
        "Median to upper quartile"
    } else {
        "Above upper quartile"
    }
}

fn decimal(text: &str) -> Result<Decimal, CommandError> {
    Decimal::from_str(text).map_err(|_| CommandError::ShapeInvalid)
}

fn line(row: &BenchmarkRow, ratios: &RatioReport) -> Result<BenchmarkLine, CommandError> {
    let ratio = ratios.ratios.iter().find(|line| line.id == row.ratio_id);
    let ratio_name = ratio.map_or_else(|| row.ratio_id.clone(), |line| line.name.clone());
    let book = ratio.and_then(|line| line.display.clone());
    let band = match &book {
        None => NOT_COMPUTABLE,
        Some(shown) => position(
            decimal(shown)?,
            decimal(&row.lower)?,
            decimal(&row.median)?,
            decimal(&row.upper)?,
        ),
    };
    Ok(BenchmarkLine {
        ratio_id: row.ratio_id.clone(),
        ratio_name,
        book,
        lower: row.lower.clone(),
        median: row.median.clone(),
        upper: row.upper.clone(),
        position: band.to_owned(),
    })
}

/// `l6.benchmarks.benchmarks` for a fiscal year and, when one is named, a version of a data set.
/// Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for a year, data set or version that is not a number, or a figure that does
/// not read; `Other("NotFound")` for an unknown year, data set or version; `Other` with the code
/// of the kernel error that refused a query.
pub fn benchmarks(
    ledger: &LedgerConnection,
    input: &BenchmarksArgs,
) -> Result<BenchmarksView, CommandError> {
    let not_found = || CommandError::Other("NotFound".to_owned());
    let wanted = input
        .fiscal_year_id
        .parse::<i64>()
        .map_err(|_| CommandError::ShapeInvalid)?;
    let book = book(ledger).map_err(kernel)?;
    let years = list_fiscal_years(ledger, book.book_id)
        .map_err(kernel)?
        .years;
    let year = years
        .iter()
        .find(|year| year.fiscal_year_id.to_string() == wanted.to_string())
        .ok_or_else(not_found)?;
    let ratios = compute_ratios(ledger, year.start, year.end)
        .map_err(|error| CommandError::Other(error.code()))?;
    let sets = stored_benchmarks(ledger).map_err(l5)?;
    let (chosen, versions, lines) = match &input.benchmark_id {
        None => (None, Vec::new(), Vec::new()),
        Some(text) => {
            let id = text
                .parse::<i64>()
                .map_err(|_| CommandError::ShapeInvalid)?;
            let latest = sets
                .iter()
                .find(|set| set.benchmark_id == id.to_string())
                .ok_or_else(not_found)?;
            let chosen = match &input.version {
                None => latest.clone(),
                Some(text) => {
                    let version = text
                        .parse::<u32>()
                        .map_err(|_| CommandError::ShapeInvalid)?;
                    benchmark_version(ledger, id, version)
                        .map_err(l5)?
                        .ok_or_else(not_found)?
                }
            };
            let versions = (1..=latest.version)
                .rev()
                .map(|version| version.to_string())
                .collect();
            let lines = chosen
                .set
                .rows
                .iter()
                .map(|row| line(row, &ratios))
                .collect::<Result<_, _>>()?;
            (Some(chosen), versions, lines)
        }
    };
    Ok(BenchmarksView {
        fiscal_year_id: wanted.to_string(),
        from: year.start.to_string(),
        to: year.end.to_string(),
        sets,
        ratios,
        chosen,
        versions,
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: &str, quartiles: [&str; 3]) -> &'static str {
        let [lower, median, upper] = quartiles.map(|text| decimal(text).expect("a decimal"));
        position(decimal(value).expect("a decimal"), lower, median, upper)
    }

    #[test]
    fn a_figure_on_a_quartile_takes_the_band_above_it() {
        let spread = ["1.00", "1.50", "2.00"];
        assert_eq!(at("0.99", spread), "Below lower quartile");
        assert_eq!(at("1.00", spread), "Lower quartile to median");
        assert_eq!(at("1.49", spread), "Lower quartile to median");
        assert_eq!(at("1.50", spread), "Median to upper quartile");
        assert_eq!(at("2.00", spread), "Median to upper quartile");
        assert_eq!(at("2.01", spread), "Above upper quartile");
        let flat = ["1.00", "1.00", "1.00"];
        assert_eq!(at("0.99", flat), "Below lower quartile");
        assert_eq!(at("1.00", flat), "Median to upper quartile");
        assert_eq!(at("1.01", flat), "Above upper quartile");
    }
}
