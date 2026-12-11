//! `l6.ratios.compute_ratios` (S40, D-125): the v1 ratio set over the neutral analysis classes.
//!
//! Every input is the presented balance (balance sheet classes at the period end) or movement
//! (profit and loss classes over the period) of the accounts that carry a class, read from
//! `l1.posting.balance_sheet` and `l1.posting.profit_and_loss`; net result is the `result` line of
//! the profit-and-loss query, not a sum of classes. A ratio is refused with `MissingClass` only
//! when the group of classes of its numerator or its denominator has no account at all, and with
//! `ZeroDenominator` when its denominator is zero; no number and no zero is shown then. Values are
//! `Decimal`, kept unrounded and sent as text; the display is rounded half up to two decimals, days
//! to whole days.

use std::collections::BTreeMap;

use aurion_l1_ledger::chart::{AnalysisClass, ChartFilter, list_accounts};
use aurion_l1_ledger::posting::{
    DateRange, PeriodSelector, PresentationSign, Statement, balance_sheet, profit_and_loss,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use AnalysisClass as C;

/// One account that fed a ratio, so the figure can be traced to a statement row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SourceRow {
    /// `balance_sheet` or `profit_and_loss`.
    pub statement: String,
    /// The account code, the row of the statement.
    pub row_key: String,
    /// The class the account carries.
    pub class: String,
    /// The presented amount, decimal text.
    pub amount: String,
}

/// One ratio of the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RatioLine {
    /// The ratio id.
    pub id: String,
    /// The name.
    pub name: String,
    /// `value` or `refused`.
    pub outcome: String,
    /// The unrounded value, decimal text.
    pub value: Option<String>,
    /// The value as shown: two decimals, days whole.
    pub display: Option<String>,
    /// The numerator, two decimals.
    pub numerator: Option<String>,
    /// The denominator, two decimals.
    pub denominator: Option<String>,
    /// The arithmetic in words.
    pub sentence: Option<String>,
    /// `MissingClass` or `ZeroDenominator` when refused.
    pub error: Option<String>,
    /// For `MissingClass`, the classes of the group that has no account.
    pub classes: Vec<String>,
    /// The accounts the figures come from.
    pub sources: Vec<SourceRow>,
}

/// The ratios of a period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RatioReport {
    /// The first date.
    pub from: String,
    /// The last date.
    pub to: String,
    /// Calendar days in the period.
    pub days: i64,
    /// The ratios, in the order of the set.
    pub ratios: Vec<RatioLine>,
}

/// Why a report could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RatioError {
    /// The period ends before it starts.
    PeriodInvalid,
    /// The kernel refused a statement query.
    Ledger(LedgerError),
}

impl RatioError {
    /// The error name.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Self::PeriodInvalid => "PeriodInvalid".to_owned(),
            Self::Ledger(error) => error.code().to_owned(),
        }
    }
}

impl From<LedgerError> for RatioError {
    fn from(error: LedgerError) -> Self {
        Self::Ledger(error)
    }
}

pub(crate) fn name_of(class: AnalysisClass) -> &'static str {
    match class {
        C::Cash => "cash",
        C::TradeReceivables => "trade_receivables",
        C::Inventory => "inventory",
        C::OtherCurrentAssets => "other_current_assets",
        C::NonCurrentAssets => "non_current_assets",
        C::TradePayables => "trade_payables",
        C::OtherCurrentLiabilities => "other_current_liabilities",
        C::NonCurrentLiabilities => "non_current_liabilities",
        C::Equity => "equity",
        C::Revenue => "revenue",
        C::CostOfSales => "cost_of_sales",
        C::OperatingExpenses => "operating_expenses",
        C::FinanceCosts => "finance_costs",
        C::TaxExpense => "tax_expense",
        C::OtherIncome => "other_income",
    }
}

fn on_balance_sheet(class: AnalysisClass) -> bool {
    matches!(
        class,
        C::Cash
            | C::TradeReceivables
            | C::Inventory
            | C::OtherCurrentAssets
            | C::NonCurrentAssets
            | C::TradePayables
            | C::OtherCurrentLiabilities
            | C::NonCurrentLiabilities
            | C::Equity
    )
}

/// What the accounts of a class add up to.
#[derive(Default)]
struct ClassTotal {
    has_account: bool,
    sum: Decimal,
    sources: Vec<SourceRow>,
}

/// The presented amount of a row in minor units: a negated line turned.
pub(crate) fn presented_minor(statement: &Statement, code: &str) -> Option<i128> {
    statement
        .lines
        .iter()
        .find(|line| line.cell.row_key == code)
        .map(|line| {
            let minor = i128::from(line.amount.minor);
            if line.presentation_sign == PresentationSign::Negated {
                -minor
            } else {
                minor
            }
        })
}

fn presented(statement: &Statement, code: &str, scale: u32) -> Option<Decimal> {
    presented_minor(statement, code).map(|minor| Decimal::from_i128_with_scale(minor, scale))
}

/// A ratio's definition: groups of classes.
struct Def {
    id: &'static str,
    name: &'static str,
    numerator: &'static [AnalysisClass],
    denominator: &'static [AnalysisClass],
}

pub(crate) const CURRENT_ASSETS: &[AnalysisClass] = &[
    C::Cash,
    C::TradeReceivables,
    C::Inventory,
    C::OtherCurrentAssets,
];

pub(crate) const CURRENT_LIABILITIES: &[AnalysisClass] =
    &[C::TradePayables, C::OtherCurrentLiabilities];

const DEFS: [Def; 8] = [
    Def {
        id: "current_ratio",
        name: "Current ratio",
        numerator: CURRENT_ASSETS,
        denominator: CURRENT_LIABILITIES,
    },
    Def {
        id: "quick_ratio",
        name: "Quick ratio",
        numerator: &[C::Cash, C::TradeReceivables, C::OtherCurrentAssets],
        denominator: CURRENT_LIABILITIES,
    },
    Def {
        id: "cash_ratio",
        name: "Cash ratio",
        numerator: &[C::Cash],
        denominator: CURRENT_LIABILITIES,
    },
    Def {
        id: "receivable_days",
        name: "Receivable days",
        numerator: &[C::TradeReceivables],
        denominator: &[C::Revenue],
    },
    Def {
        id: "payable_days",
        name: "Payable days",
        numerator: &[C::TradePayables],
        denominator: &[C::CostOfSales],
    },
    Def {
        id: "gross_margin",
        name: "Gross margin",
        numerator: &[C::Revenue, C::CostOfSales],
        denominator: &[C::Revenue],
    },
    Def {
        id: "net_margin",
        name: "Net margin",
        numerator: &[],
        denominator: &[C::Revenue],
    },
    Def {
        id: "debt_to_equity",
        name: "Debt to equity",
        numerator: &[
            C::TradePayables,
            C::OtherCurrentLiabilities,
            C::NonCurrentLiabilities,
        ],
        denominator: &[C::Equity],
    },
];

fn two(value: Decimal) -> String {
    let rounded = value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    format!("{rounded:.2}")
}

fn whole(value: Decimal) -> String {
    let rounded = value.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    format!("{rounded:.0}")
}

/// `l6.ratios.compute_ratios` for the period `from` to `to`, both dates included.
///
/// # Errors
/// `PeriodInvalid` when `to` is before `from`; kernel errors.
pub fn compute_ratios(
    ledger: &LedgerConnection,
    from: Date,
    to: Date,
) -> Result<RatioReport, RatioError> {
    let days = to.days_since(from) + 1;
    if days < 1 {
        return Err(RatioError::PeriodInvalid);
    }
    let book = aurion_l1_ledger::chart::book(ledger)?;
    let scale = u32::from(book.base_currency.exponent());
    let sheet = balance_sheet(ledger, book.book_id, to)?;
    let range = DateRange {
        start: from,
        end: to,
    };
    let result = profit_and_loss(ledger, book.book_id, &PeriodSelector::Range(range))?;
    let accounts = list_accounts(ledger, &ChartFilter::default())?;

    let mut totals: BTreeMap<AnalysisClass, ClassTotal> = BTreeMap::new();
    for account in &accounts {
        let Some(class) = account.analysis_class else {
            continue;
        };
        let (statement, which) = if on_balance_sheet(class) {
            (&sheet, "balance_sheet")
        } else {
            (&result, "profit_and_loss")
        };
        let amount = presented(statement, &account.code, scale).unwrap_or(Decimal::ZERO);
        let total = totals.entry(class).or_default();
        total.has_account = true;
        total.sum += amount;
        total.sources.push(SourceRow {
            statement: which.to_owned(),
            row_key: account.code.clone(),
            class: name_of(class).to_owned(),
            amount: two(amount),
        });
    }
    let net_result = presented(&result, "result", scale).unwrap_or(Decimal::ZERO);
    let group = |classes: &[AnalysisClass]| -> (bool, Decimal) {
        let present = classes
            .iter()
            .any(|class| totals.get(class).is_some_and(|total| total.has_account));
        let sum = classes
            .iter()
            .filter_map(|class| totals.get(class))
            .map(|total| total.sum)
            .sum();
        (present, sum)
    };
    let sources_of = |classes: &[AnalysisClass]| -> Vec<SourceRow> {
        classes
            .iter()
            .filter_map(|class| totals.get(class))
            .flat_map(|total| total.sources.clone())
            .collect()
    };

    let mut ratios = Vec::new();
    for def in &DEFS {
        let mut line = RatioLine {
            id: def.id.to_owned(),
            name: def.name.to_owned(),
            outcome: "refused".to_owned(),
            value: None,
            display: None,
            numerator: None,
            denominator: None,
            sentence: None,
            error: None,
            classes: Vec::new(),
            sources: Vec::new(),
        };
        let (numerator_present, mut numerator) = group(def.numerator);
        let (denominator_present, denominator) = group(def.denominator);
        let net_margin = def.id == "net_margin";
        let mut missing: Vec<AnalysisClass> = Vec::new();
        if !net_margin && !numerator_present {
            missing.extend(def.numerator);
        }
        if !denominator_present {
            missing.extend(def.denominator);
        }
        if !missing.is_empty() {
            line.error = Some("MissingClass".to_owned());
            line.classes = missing
                .iter()
                .map(|class| name_of(*class).to_owned())
                .collect();
            ratios.push(line);
            continue;
        }
        if net_margin {
            numerator = net_result;
        }
        if def.id == "gross_margin" {
            // Revenue less cost of sales: the cost of sales group is part of the numerator only.
            let (_, revenue) = group(&[C::Revenue]);
            let (_, cost) = group(&[C::CostOfSales]);
            numerator = revenue - cost;
        }
        if denominator.is_zero() {
            line.error = Some("ZeroDenominator".to_owned());
            line.sources = sources_of(def.denominator);
            ratios.push(line);
            continue;
        }
        let days_text = days.to_string();
        let days_value = Decimal::from(days);
        let (value, display, sentence) = match def.id {
            "receivable_days" | "payable_days" => {
                let value = numerator * days_value / denominator;
                let what = if def.id == "receivable_days" {
                    ("Trade receivables", "revenue")
                } else {
                    ("Trade payables", "cost of sales")
                };
                (
                    value,
                    whole(value),
                    format!(
                        "{} of {} divided by {} of {}, times {days_text} days in the period, is {} days.",
                        what.0,
                        two(numerator),
                        what.1,
                        two(denominator),
                        whole(value)
                    ),
                )
            }
            id => {
                let value = numerator / denominator;
                let words = match id {
                    "current_ratio" => ("Current assets", "current liabilities"),
                    "quick_ratio" => ("Current assets less inventory", "current liabilities"),
                    "cash_ratio" => ("Cash", "current liabilities"),
                    "gross_margin" => ("Revenue less cost of sales", "revenue"),
                    "net_margin" => ("Net result", "revenue"),
                    _ => ("Total liabilities", "equity"),
                };
                (
                    value,
                    two(value),
                    format!(
                        "{} of {} divided by {} of {} is {}.",
                        words.0,
                        two(numerator),
                        words.1,
                        two(denominator),
                        two(value)
                    ),
                )
            }
        };
        line.outcome = "value".to_owned();
        line.value = Some(value.normalize().to_string());
        line.display = Some(display);
        line.numerator = Some(two(numerator));
        line.denominator = Some(two(denominator));
        line.sentence = Some(sentence);
        let mut sources = sources_of(def.numerator);
        sources.extend(sources_of(def.denominator));
        line.sources = sources;
        ratios.push(line);
    }
    Ok(RatioReport {
        from: from.to_string(),
        to: to.to_string(),
        days,
        ratios,
    })
}
