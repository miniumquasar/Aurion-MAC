//! `l6.unit_economics.unit_economics`: revenue, gross margin and contribution by the values of one
//! tracking category, over a range of dates inside one fiscal year. Only accounts of the classes
//! revenue, cost of sales and operating expenses count. Total is the profit and loss of those
//! accounts; Not tagged is Total less the tagged lines, so it also holds postings no line carries.
//! Money is summed in whole minor units; only percents are rounded, to hundredths, the midpoint
//! away from zero. Nothing is written, posted or drafted.

use std::collections::BTreeMap;

use aurion_l1_ledger::chart::{
    AccountType, AnalysisClass, ChartFilter, TrackingCategory, TrackingCategoryId, TrackingValueId,
    book, list_accounts, list_tracking,
};
use aurion_l1_ledger::period::{FiscalYearView, list_fiscal_years};
use aurion_l1_ledger::posting::{DateRange, DocumentFilter, DocumentType, list_documents};
use aurion_l1_ledger::{Date, LedgerConnection};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::CommandError;
use aurion_l5_review::matcher::{rounded, two_places};
use aurion_money::{Money, MoneyError, add, sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::spend::money;

/// `unit_economics`: the range of dates, each `YYYY-MM-DD`, and the category, decimal text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct UnitEconomicsArgs {
    /// The first date; absent, with `to`, means the fiscal year to today.
    #[serde(default)]
    pub from: Option<String>,
    /// The last date.
    #[serde(default)]
    pub to: Option<String>,
    /// The tracking category; absent means the first by name.
    #[serde(default)]
    pub category_id: Option<String>,
}

/// A tracking category the screen may pick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackingChoice {
    /// The category, decimal text.
    pub category_id: String,
    /// Its name.
    pub name: String,
}

/// One row: a tracking value, Not tagged or Total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UnitRow {
    /// The tracking value, decimal text; null on Not tagged and Total.
    pub value_id: Option<String>,
    /// The value's name, or "Not tagged" or "Total".
    pub name: String,
    /// Revenue, as a positive amount when earned.
    pub revenue: String,
    /// Cost of sales.
    pub cost_of_sales: String,
    /// Revenue less cost of sales.
    pub gross_margin: String,
    /// Gross margin as a percent of revenue, two places; null when revenue is zero.
    pub gross_margin_percent: Option<String>,
    /// Operating expenses.
    pub other_direct: String,
    /// Gross margin less operating expenses.
    pub contribution: String,
    /// Contribution as a percent of revenue, two places; null when revenue is zero.
    pub contribution_percent: Option<String>,
}

/// The answer of `unit_economics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UnitEconomicsView {
    /// The first date read.
    pub from: String,
    /// The last date read.
    pub to: String,
    /// The base currency.
    pub currency: String,
    /// Every tracking category, in name order; empty when the vault has none.
    pub categories: Vec<TrackingChoice>,
    /// The category read; null only when none exists.
    pub category_id: Option<String>,
    /// Every value of the category, archived ones too, in name order.
    pub rows: Vec<UnitRow>,
    /// Total less the tagged lines.
    pub not_tagged: UnitRow,
    /// The profit and loss of the counted accounts.
    pub total: UnitRow,
    /// Not tagged revenue as a percent of revenue, two places; null when revenue is zero.
    pub not_tagged_share: Option<String>,
}

/// The dates read: both typed, inside one listed year; or none, the year of `today` to `today`,
/// else the last listed year whole.
pub(crate) fn period(
    args: &UnitEconomicsArgs,
    years: &[FiscalYearView],
    today: Date,
) -> Result<(Date, Date), CommandError> {
    let read = |text: &str| text.parse::<Date>().map_err(|_| CommandError::ShapeInvalid);
    match (&args.from, &args.to) {
        (None, None) => years
            .iter()
            .find(|year| year.start <= today && today <= year.end)
            .map(|year| (year.start, today))
            .or_else(|| years.last().map(|year| (year.start, year.end)))
            .ok_or_else(|| CommandError::Other("NotFound".to_owned())),
        (Some(from), Some(to)) => {
            let (from, to) = (read(from)?, read(to)?);
            let inside = years
                .iter()
                .any(|year| year.start <= from && to <= year.end);
            if from <= to && inside {
                Ok((from, to))
            } else {
                Err(CommandError::ShapeInvalid)
            }
        }
        _ => Err(CommandError::ShapeInvalid),
    }
}

/// The column an account's class counts in: revenue, cost of sales or other direct expenses.
pub(crate) fn bucket(class: Option<AnalysisClass>) -> Option<usize> {
    match class? {
        AnalysisClass::Revenue => Some(0),
        AnalysisClass::CostOfSales => Some(1),
        AnalysisClass::OperatingExpenses => Some(2),
        _ => None,
    }
}

fn each(
    left: [Money; 3],
    right: [Money; 3],
    op: fn(Money, Money) -> Result<Money, MoneyError>,
) -> Result<[Money; 3], MoneyError> {
    let ([l0, l1, l2], [r0, r1, r2]) = (left, right);
    Ok([op(l0, r0)?, op(l1, r1)?, op(l2, r2)?])
}

/// `part` as a percent of `whole`, two places, the midpoint away from zero; the true signed ratio.
pub(crate) fn percent(part: Money, whole: Money) -> Option<String> {
    if whole.minor == 0 {
        return None;
    }
    let whole = i128::from(whole.minor);
    Some(two_places(rounded(
        i128::from(part.minor) * 10_000 * whole.signum(),
        whole.abs(),
    )))
}

/// The category of `id`, or the first by name when `id` is absent; `None` only when none exists.
pub(crate) fn chosen<'a>(
    categories: &'a [TrackingCategory],
    id: Option<&str>,
) -> Result<Option<&'a TrackingCategory>, CommandError> {
    match id {
        None => Ok(categories.first()),
        Some(text) => {
            let wanted = text
                .parse::<TrackingCategoryId>()
                .map_err(|_| CommandError::ShapeInvalid)?;
            categories
                .iter()
                .find(|category| category.category_id == wanted)
                .map(Some)
                .ok_or_else(|| CommandError::Other("NotFound".to_owned()))
        }
    }
}

/// A row from raw sums, debit positive, in the order revenue, cost of sales, other direct.
fn row(name: &str, value_id: Option<String>, raw: [Money; 3]) -> Result<UnitRow, MoneyError> {
    let [income, cost_of_sales, other_direct] = raw;
    let zero = Money {
        minor: 0,
        currency: income.currency,
    };
    let revenue = sub(zero, income)?;
    let gross_margin = sub(revenue, cost_of_sales)?;
    let contribution = sub(gross_margin, other_direct)?;
    Ok(UnitRow {
        value_id,
        name: name.to_owned(),
        revenue: money_text(revenue).text,
        cost_of_sales: money_text(cost_of_sales).text,
        gross_margin: money_text(gross_margin).text,
        gross_margin_percent: percent(gross_margin, revenue),
        other_direct: money_text(other_direct).text,
        contribution: money_text(contribution).text,
        contribution_percent: percent(contribution, revenue),
    })
}

/// `l6.unit_economics.unit_economics` over the range of `args`, or the fiscal year to `today`, by
/// the values of the category of `args`, or the first. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for one date without the other, a date that does not read, dates out of order
/// or outside one fiscal year, or a category id that is not one; `Other("NotFound")` when no
/// fiscal year is listed for a range left out, or for an unknown category; `Other` with the code
/// of a refused sum; kernel errors.
pub fn unit_economics(
    ledger: &LedgerConnection,
    args: &UnitEconomicsArgs,
    today: Date,
) -> Result<UnitEconomicsView, CommandError> {
    let book = book(ledger)?;
    let base = book.base_currency;
    let years = list_fiscal_years(ledger, book.book_id)?.years;
    let (from, to) = period(args, &years, today)?;
    let range = DateRange {
        start: from,
        end: to,
    };

    let categories = list_tracking(ledger)?;
    let category = chosen(&categories, args.category_id.as_deref())?;

    let accounts = list_accounts(ledger, &ChartFilter::default())?;
    // A balance-sheet account may carry one of these classes too; only profit and loss counts.
    let columns: BTreeMap<_, _> = accounts
        .iter()
        .filter(|account| {
            matches!(account.account_type, AccountType::Income | AccountType::Expense)
        })
        .filter_map(|account| Some((account.account_id, bucket(account.analysis_class)?)))
        .collect();

    let zero = Money {
        minor: 0,
        currency: base,
    };
    let zeros = [zero; 3];
    let put = |sums: &mut [Money; 3], column: usize, amount: Money| -> Result<(), CommandError> {
        if let Some(sum) = sums.get_mut(column) {
            *sum = add(*sum, amount).map_err(money)?;
        }
        Ok(())
    };

    // Total sums the postings of the same documents the profit and loss reads, by account id:
    // a join on codes would match its fixed rows `total.income`, `total.expense` and `result`.
    // shortcut: reads every document of the period; sum in SQL if that gets slow.
    let mut total = zeros;
    let mut tagged: BTreeMap<TrackingValueId, [Money; 3]> = BTreeMap::new();
    let filter = DocumentFilter {
        book_id: book.book_id,
        document_type: None,
        journal_code: None,
        range: Some(range),
    };
    for document in list_documents(ledger, &filter)? {
        if document.intent.header.document_type == DocumentType::YearEndClose {
            continue;
        }
        for posting in &document.intent.postings {
            if let Some(column) = columns.get(&posting.account_id) {
                let amount = Money {
                    minor: posting.amount_minor,
                    currency: base,
                };
                put(&mut total, *column, amount)?;
            }
        }
        if let Some(category) = category {
            for line in &document.intent.lines {
                let Some(column) = columns.get(&line.account_id) else {
                    continue;
                };
                let value = line.tracking.iter().find(|value| {
                    category
                        .values
                        .iter()
                        .any(|known| known.value_id == **value)
                });
                if let Some(value) = value {
                    let amount = Money {
                        minor: line.amount_minor,
                        currency: base,
                    };
                    put(tagged.entry(*value).or_insert(zeros), *column, amount)?;
                }
            }
        }
    }

    let mut sum_tagged = zeros;
    for sums in tagged.values() {
        sum_tagged = each(sum_tagged, *sums, add).map_err(money)?;
    }
    let not = each(total, sum_tagged, sub).map_err(money)?;
    let mut rows = Vec::new();
    for value in category.iter().flat_map(|category| &category.values) {
        let raw = tagged.get(&value.value_id).copied().unwrap_or(zeros);
        rows.push(row(&value.name, Some(value.value_id.to_string()), raw).map_err(money)?);
    }
    let [not_revenue, _, _] = not;
    let [total_revenue, _, _] = total;

    Ok(UnitEconomicsView {
        from: from.to_string(),
        to: to.to_string(),
        currency: base.alpha3().to_owned(),
        categories: categories
            .iter()
            .map(|category| TrackingChoice {
                category_id: category.category_id.to_string(),
                name: category.name.clone(),
            })
            .collect(),
        category_id: category.map(|category| category.category_id.to_string()),
        rows,
        not_tagged: row("Not tagged", None, not).map_err(money)?,
        total: row("Total", None, total).map_err(money)?,
        not_tagged_share: percent(not_revenue, total_revenue),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::MoneyText;

    fn gbp(text: &str) -> Money {
        aurion_money::parse(&MoneyText {
            text: text.to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("an amount")
    }

    fn figures(raw: [&str; 3]) -> UnitRow {
        row("A", None, raw.map(gbp)).expect("a row")
    }

    #[test]
    fn unit_economics_figures() {
        let plain = figures(["-1000.00", "400.00", "100.00"]);
        assert_eq!(
            [
                plain.revenue.as_str(),
                plain.cost_of_sales.as_str(),
                plain.gross_margin.as_str(),
                plain.gross_margin_percent.as_deref().unwrap_or("none"),
                plain.other_direct.as_str(),
                plain.contribution.as_str(),
                plain.contribution_percent.as_deref().unwrap_or("none"),
            ],
            ["1000.00", "400.00", "600.00", "60.00", "100.00", "500.00", "50.00"]
        );

        // -0.01 of 8.00 is -0.125%: the midpoint goes away from zero.
        let loss = figures(["-8.00", "8.01", "0.00"]);
        assert_eq!(loss.gross_margin, "-0.01");
        assert_eq!(loss.gross_margin_percent.as_deref(), Some("-0.13"));
        assert_eq!(loss.contribution_percent.as_deref(), Some("-0.13"));

        let no_revenue = figures(["0.00", "50.00", "0.00"]);
        assert_eq!(no_revenue.gross_margin, "-50.00");
        assert_eq!(no_revenue.gross_margin_percent, None);
        assert_eq!(no_revenue.contribution_percent, None);

        let total = ["-1000.00", "400.00", "100.00"].map(gbp);
        let tagged = ["-600.00", "300.00", "0.00"].map(gbp);
        let not = each(total, tagged, sub).expect("a difference");
        assert_eq!(not, ["-400.00", "100.00", "100.00"].map(gbp));
        assert_eq!(percent(gbp("-400.00"), gbp("-1000.00")).as_deref(), Some("40.00"));
    }
}
