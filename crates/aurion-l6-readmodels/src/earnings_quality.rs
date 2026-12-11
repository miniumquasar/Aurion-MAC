//! `l6.earnings_quality.earnings_quality`: the Altman Z'' score and the Beneish M-score of a
//! fiscal year, read from the statements, the neutral analysis classes, the cash flow statement
//! and the accounts L5 keeps mapped to depreciation, property, plant and equipment and selling and
//! administrative expenses. Every figure is exact: money in minor units and ratios in integers,
//! each variable rounded once to four places and each score once to two, the midpoint away from
//! zero. Nothing is reclassified and nothing is written.

use aurion_l1_ledger::chart::{
    Account, AccountFlag, AccountType, AnalysisClass, Book, ChartFilter, book, list_accounts,
};
use aurion_l1_ledger::period::{FiscalYearView, list_fiscal_years};
use aurion_l1_ledger::posting::{
    DateRange, PeriodSelector, Statement, balance_sheet, profit_and_loss,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::CommandError;
use aurion_l5_review::matcher::{EarningsMapRecord, rounded, stored_earnings_map};
use aurion_money::{Money, MoneyError, MoneyText, add};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::cash_flow::{CashFlowError, CashFlowSection, cash_flow};
use crate::ratios::{CURRENT_ASSETS, CURRENT_LIABILITIES, name_of, presented_minor};

/// What a figure reads when it has no value.
const UNCOMPUTABLE: &str = "cannot be computed";

/// One, at four places.
const SCALE: i128 = 10_000;

const ALTMAN_BASIS: &str = "Z'' = 6.56 x1 + 3.26 x2 + 6.72 x3 + 1.05 x4; safe above 2.60, \
                            grey 1.10 to 2.60, distress below 1.10.";

const BENEISH_BASIS: &str = "M = -4.840 + 0.920 dsri + 0.528 gmi + 0.404 aqi + 0.892 sgi \
                             + 0.115 depi - 0.172 sgai - 0.327 lvgi + 4.679 tata; \
                             flagged above -1.78.";

/// `earnings_quality`: the fiscal year, decimal text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct EarningsQualityArgs {
    /// The fiscal year.
    pub fiscal_year_id: String,
}

/// What a score says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum QualityVerdict {
    /// Z'' above 2.60.
    Safe,
    /// Z'' from 1.10 to 2.60.
    Grey,
    /// Z'' below 1.10.
    Distress,
    /// M above -1.78.
    Flagged,
    /// M at -1.78 or below.
    NotFlagged,
}

/// One input of a variable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct QualityInput {
    /// What it is and when: `{name} at {end}` or `{name}, {start} to {end}`.
    pub label: String,
    /// The amount.
    pub amount: String,
}

/// One variable of a score.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct QualityVariable {
    /// The id, such as `x1` or `dsri`.
    pub id: String,
    /// The name.
    pub name: String,
    /// Its weight in the score.
    pub coefficient: String,
    /// The ratio in words.
    pub formula: String,
    /// Four places, or `cannot be computed`.
    pub value: String,
    /// The inputs that have an amount.
    pub inputs: Vec<QualityInput>,
    /// Why it has no value.
    pub missing: Option<String>,
}

/// One score.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct QualityScore {
    /// Two places, or `cannot be computed`.
    pub value: String,
    /// The sum with its coefficients and its cut-offs.
    pub basis: String,
    /// What the shown score says; absent when it has no value.
    pub verdict: Option<QualityVerdict>,
    /// Why it has no value: the distinct reasons of its variables.
    pub reason: Option<String>,
    /// The variables, in the order of the sum.
    pub variables: Vec<QualityVariable>,
}

/// The answer of `earnings_quality`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarningsQualityView {
    /// The fiscal year.
    pub fiscal_year_id: String,
    /// Its first day.
    pub from: String,
    /// Its last day.
    pub to: String,
    /// The base currency.
    pub currency: String,
    /// The prior year, `{start} to {end}`, when a listed year ends the day before `from`.
    pub prior: Option<String>,
    /// The Altman Z'' score.
    pub altman: QualityScore,
    /// The Beneish M-score.
    pub beneish: QualityScore,
    /// The account mapping the scores read, when one is saved.
    pub map: Option<EarningsMapRecord>,
}

/// The inputs: at the year end the first nine, over the year the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    Ca,
    Cl,
    Ta,
    Tl,
    Te,
    Re,
    R,
    L,
    P,
    S,
    C,
    Fc,
    Tax,
    Ni,
    D,
    G,
    Cfo,
}

const INPUTS: usize = 17;

impl Input {
    fn name(self) -> &'static str {
        match self {
            Input::Ca => "Current assets",
            Input::Cl => "Current liabilities",
            Input::Ta => "Total assets",
            Input::Tl => "Total liabilities",
            Input::Te => "Total equity",
            Input::Re => "Retained earnings",
            Input::R => "Trade receivables",
            Input::L => "Non-current liabilities",
            Input::P => "Property, plant and equipment",
            Input::S => "Revenue",
            Input::C => "Cost of sales",
            Input::Fc => "Finance costs",
            Input::Tax => "Tax expense",
            Input::Ni => "Net result",
            Input::D => "Depreciation",
            Input::G => "Selling and administrative expenses",
            Input::Cfo => "Operating cash flow",
        }
    }
}

/// One fiscal year: each input in the order of [`Input`], its amount or why it is missing.
struct Year {
    start: Date,
    end: Date,
    inputs: [Result<Money, String>; INPUTS],
}

impl Year {
    fn at(&self, name: &str) -> String {
        format!("{name} at {}", self.end)
    }

    fn over(&self, name: &str) -> String {
        format!("{name}, {} to {}", self.start, self.end)
    }

    fn label(&self, input: Input) -> String {
        if (input as usize) <= Input::P as usize {
            self.at(input.name())
        } else {
            self.over(input.name())
        }
    }

    fn get(&self, input: Input) -> &Result<Money, String> {
        &self.inputs[input as usize]
    }
}

fn kernel(error: impl Into<LedgerError>) -> CommandError {
    CommandError::Other(error.into().code().to_owned())
}

/// `value` at `scale` places, as text.
pub(crate) fn places(value: i128, scale: u32) -> Result<String, MoneyError> {
    Decimal::try_from_i128_with_scale(value, scale)
        .map(|value| value.to_string())
        .map_err(|_| MoneyError::Overflow)
}

/// 10⁴·a·b over c·d, rounded once, the midpoint away from zero: a ratio at four places. The
/// divisor is made above nil by turning both signs; a nil one is named by the caller first.
fn ratio4(a: i128, b: i128, c: i128, d: i128) -> Result<i128, MoneyError> {
    let overflow = MoneyError::Overflow;
    let mut n = a
        .checked_mul(b)
        .and_then(|ab| ab.checked_mul(SCALE))
        .ok_or(overflow)?;
    let mut m = c.checked_mul(d).ok_or(overflow)?;
    if m < 0 {
        n = n.checked_neg().ok_or(overflow)?;
        m = m.checked_neg().ok_or(overflow)?;
    }
    // `rounded` works out 2·|n| + m and divides by 2·m.
    n.checked_abs()
        .and_then(|v| v.checked_mul(2))
        .and_then(|v| v.checked_add(m))
        .and(m.checked_mul(2))
        .filter(|_| m > 0)
        .ok_or(overflow)?;
    Ok(rounded(n, m))
}

/// A score at two places: the constant and each weight (thousandths) times its variable (four
/// places), over 10⁵, rounded once. A shown variable fits 96 bits, so the sum cannot overflow.
fn score(constant: i128, terms: &[(i128, i128)]) -> i128 {
    let sum: i128 = terms.iter().map(|(weight, value)| weight * value).sum();
    rounded(constant * SCALE + sum, 100_000)
}

fn zone(z: i128) -> QualityVerdict {
    if z > 260 {
        QualityVerdict::Safe
    } else if z >= 110 {
        QualityVerdict::Grey
    } else {
        QualityVerdict::Distress
    }
}

fn flag(m: i128) -> QualityVerdict {
    if m > -178 {
        QualityVerdict::Flagged
    } else {
        QualityVerdict::NotFlagged
    }
}

/// What a variable is: its id, its name, its weight in thousandths and its formula in words.
type Head = (&'static str, &'static str, i128, &'static str);

/// A variable with its weight and value when it has one. It is missing at `gate` when given, else
/// at its first missing input, else at its first nil divisor factor (`divisors` names them);
/// else it is `ratio4` of the terms `terms` makes of the inputs' minor units, in their order.
fn variable(
    (id, name, weight, formula): Head,
    weight_places: u32,
    gate: Option<&str>,
    inputs: &[(&Year, Input)],
    divisors: [String; 2],
    terms: impl FnOnce(&[i128]) -> [i128; 4],
) -> Result<(QualityVariable, Option<(i128, i128)>), MoneyError> {
    let mut shown = Vec::new();
    let mut values = Vec::new();
    let mut missing = gate.map(str::to_owned);
    for (year, input) in inputs {
        match year.get(*input) {
            Ok(amount) => {
                shown.push(QualityInput {
                    label: year.label(*input),
                    amount: money_text(*amount).text,
                });
                values.push(i128::from(amount.minor));
            }
            Err(text) => {
                if missing.is_none() {
                    missing = Some(text.clone());
                }
            }
        }
    }
    let mut value = None;
    if missing.is_none() {
        let [a, b, c, d] = terms(&values);
        match [c, d]
            .into_iter()
            .zip(divisors)
            .find(|(factor, _)| *factor == 0)
        {
            Some((_, label)) => missing = Some(format!("{label} is nil.")),
            None => value = Some(ratio4(a, b, c, d)?),
        }
    }
    let coefficient = Decimal::try_from_i128_with_scale(weight, 3)
        .map_err(|_| MoneyError::Overflow)?
        .round_dp(weight_places)
        .to_string();
    let variable = QualityVariable {
        id: id.to_owned(),
        name: name.to_owned(),
        coefficient,
        formula: formula.to_owned(),
        value: match value {
            Some(value) => places(value, 4)?,
            None => UNCOMPUTABLE.to_owned(),
        },
        inputs: shown,
        missing,
    };
    Ok((variable, value.map(|value| (weight, value))))
}

/// The score of the variables, when each has a value, and what it says.
fn scored(
    constant: i128,
    basis: &str,
    judge: fn(i128) -> QualityVerdict,
    rows: Vec<(QualityVariable, Option<(i128, i128)>)>,
) -> Result<QualityScore, MoneyError> {
    let terms: Option<Vec<(i128, i128)>> = rows.iter().map(|(_, term)| *term).collect();
    let variables: Vec<QualityVariable> = rows.into_iter().map(|(variable, _)| variable).collect();
    let (value, verdict, reason) = match terms {
        Some(terms) => {
            let shown = score(constant, &terms);
            (places(shown, 2)?, Some(judge(shown)), None)
        }
        None => {
            let mut reasons: Vec<&str> = Vec::new();
            for text in variables.iter().filter_map(|v| v.missing.as_deref()) {
                if !reasons.contains(&text) {
                    reasons.push(text);
                }
            }
            (UNCOMPUTABLE.to_owned(), None, Some(reasons.join(" ")))
        }
    };
    Ok(QualityScore {
        value,
        basis: basis.to_owned(),
        verdict,
        reason,
        variables,
    })
}

/// The Altman Z'' score of a year, with no constant.
fn altman(t: &Year) -> Result<QualityScore, MoneyError> {
    use Input::{Ca, Cl, Fc, Ni, Re, Ta, Tax, Te, Tl};
    let over_assets = || [t.label(Ta), String::new()];
    let rows = vec![
        variable(
            (
                "x1",
                "Working capital",
                6560,
                "Current assets less current liabilities, over total assets.",
            ),
            2,
            None,
            &[(t, Ca), (t, Cl), (t, Ta)],
            over_assets(),
            |v| [v[0] - v[1], 1, v[2], 1],
        )?,
        variable(
            (
                "x2",
                "Retained earnings",
                3260,
                "Retained earnings over total assets.",
            ),
            2,
            None,
            &[(t, Re), (t, Ta)],
            over_assets(),
            |v| [v[0], 1, v[1], 1],
        )?,
        variable(
            (
                "x3",
                "Earnings before interest and tax",
                6720,
                "Net result plus finance costs and tax expense, over total assets.",
            ),
            2,
            None,
            &[(t, Ni), (t, Fc), (t, Tax), (t, Ta)],
            over_assets(),
            |v| [v[0] + v[1] + v[2], 1, v[3], 1],
        )?,
        variable(
            (
                "x4",
                "Book equity over total liabilities",
                1050,
                "Total equity over total liabilities.",
            ),
            2,
            None,
            &[(t, Te), (t, Tl)],
            [t.label(Tl), String::new()],
            |v| [v[0], 1, v[1], 1],
        )?,
    ];
    scored(0, ALTMAN_BASIS, zone, rows)
}

/// The Beneish M-score of a year `t` against the prior year `p`; with no prior year every
/// variable is missing for the reason given.
fn beneish(t: &Year, prior: Result<&Year, String>) -> Result<QualityScore, MoneyError> {
    use Input::{C, Ca, Cfo, Cl, D, G, L, Ni, P, R, S, Ta};
    let blank = Year {
        start: t.start,
        end: t.end,
        inputs: std::array::from_fn(|_| Err(String::new())),
    };
    let (p, gate) = match &prior {
        Ok(p) => (*p, None),
        Err(text) => (&blank, Some(text.as_str())),
    };
    let rows = vec![
        variable(
            (
                "dsri",
                "Days' sales in receivables index",
                920,
                "Trade receivables over revenue this year, over the same last year.",
            ),
            3,
            gate,
            &[(t, R), (p, S), (t, S), (p, R)],
            [t.label(S), p.label(R)],
            |v| [v[0], v[1], v[2], v[3]],
        )?,
        variable(
            (
                "gmi",
                "Gross margin index",
                528,
                "Gross margin last year over gross margin this year.",
            ),
            3,
            gate,
            &[(p, S), (p, C), (t, S), (t, C)],
            [p.label(S), t.over("Revenue less cost of sales")],
            |v| [v[0] - v[1], v[2], v[0], v[2] - v[3]],
        )?,
        variable(
            (
                "aqi",
                "Asset quality index",
                404,
                "Total assets less current assets and property, plant and equipment, as a share \
                 of total assets, this year over last year.",
            ),
            3,
            gate,
            &[(t, Ta), (t, Ca), (t, P), (p, Ta), (p, Ca), (p, P)],
            [
                t.label(Ta),
                p.at("Total assets less current assets and property, plant and equipment"),
            ],
            |v| [v[0] - v[1] - v[2], v[3], v[0], v[3] - v[4] - v[5]],
        )?,
        variable(
            (
                "sgi",
                "Sales growth index",
                892,
                "Revenue this year over revenue last year.",
            ),
            3,
            gate,
            &[(t, S), (p, S)],
            [p.label(S), String::new()],
            |v| [v[0], 1, v[1], 1],
        )?,
        variable(
            (
                "depi",
                "Depreciation index",
                115,
                "Depreciation over depreciation plus property, plant and equipment, last year \
                 over this year.",
            ),
            3,
            gate,
            &[(p, D), (t, D), (t, P), (p, P)],
            [
                format!(
                    "{} plus {}",
                    p.label(D),
                    p.at("property, plant and equipment")
                ),
                t.label(D),
            ],
            |v| [v[0], v[1] + v[2], v[0] + v[3], v[1]],
        )?,
        variable(
            (
                "sgai",
                "Selling and administrative expenses index",
                -172,
                "Selling and administrative expenses over revenue, this year over last year.",
            ),
            3,
            gate,
            &[(t, G), (p, S), (t, S), (p, G)],
            [t.label(S), p.label(G)],
            |v| [v[0], v[1], v[2], v[3]],
        )?,
        variable(
            (
                "lvgi",
                "Leverage index",
                -327,
                "Current and non-current liabilities over total assets, this year over last year.",
            ),
            3,
            gate,
            &[(t, Cl), (t, L), (p, Ta), (t, Ta), (p, Cl), (p, L)],
            [t.label(Ta), p.at("Current and non-current liabilities")],
            |v| [v[0] + v[1], v[2], v[3], v[4] + v[5]],
        )?,
        variable(
            (
                "tata",
                "Total accruals to total assets",
                4679,
                "Net result less operating cash flow, over total assets.",
            ),
            3,
            gate,
            &[(t, Ni), (t, Cfo), (t, Ta)],
            [t.label(Ta), String::new()],
            |v| [v[0] - v[1], 1, v[2], 1],
        )?,
    ];
    scored(-4840, BENEISH_BASIS, flag, rows)
}

/// The presented amount of a row of a statement; nil when it has no line.
pub(crate) fn row(statement: &Statement, code: &str, zero: Money) -> Result<Money, MoneyError> {
    let minor = presented_minor(statement, code).unwrap_or(0);
    Ok(Money {
        minor: i64::try_from(minor).map_err(|_| MoneyError::Overflow)?,
        currency: zero.currency,
    })
}

/// The sum of the rows of the accounts `chosen` keeps.
fn summed(
    statement: &Statement,
    accounts: &[Account],
    chosen: impl Fn(&Account) -> bool,
    zero: Money,
) -> Result<Money, MoneyError> {
    accounts
        .iter()
        .filter(|account| chosen(account))
        .try_fold(zero, |total, account| {
            add(total, row(statement, &account.code, zero)?)
        })
}

/// The sum of the accounts that carry one of `classes`; missing when none does.
fn classes(
    statement: &Statement,
    accounts: &[Account],
    classes: &[AnalysisClass],
    zero: Money,
) -> Result<Result<Money, String>, MoneyError> {
    let carries = |account: &Account| {
        account
            .analysis_class
            .is_some_and(|class| classes.contains(&class))
    };
    if !accounts.iter().any(carries) {
        let names: Vec<&str> = classes.iter().map(|class| name_of(*class)).collect();
        return Ok(Err(format!(
            "No account carries any of the classes {}.",
            names.join(", ")
        )));
    }
    summed(statement, accounts, carries, zero).map(Ok)
}

/// The sum of the accounts mapped to an input; missing when none is mapped or one is not of the
/// type the input wants.
fn mapped(
    statement: &Statement,
    accounts: &[Account],
    ids: &[String],
    wanted: AccountType,
    input: &str,
    zero: Money,
) -> Result<Result<Money, String>, MoneyError> {
    if ids.is_empty() {
        return Ok(Err(format!("No account is mapped to {input}.")));
    }
    let kind = if wanted == AccountType::Asset {
        "Asset"
    } else {
        "Expense"
    };
    for id in ids {
        let fits = accounts
            .iter()
            .any(|account| account.account_id.to_string() == *id && account.account_type == wanted);
        if !fits {
            return Ok(Err(format!(
                "Account {id} mapped to {input} is not an {kind} account."
            )));
        }
    }
    let chosen = |account: &Account| ids.contains(&account.account_id.to_string());
    summed(statement, accounts, chosen, zero).map(Ok)
}

/// The inputs of a fiscal year: the balance sheet at its end, the profit and loss and the cash
/// flow statement over it.
fn read_year(
    ledger: &LedgerConnection,
    book: &Book,
    accounts: &[Account],
    map: Option<&EarningsMapRecord>,
    year: &FiscalYearView,
) -> Result<Year, LedgerError> {
    use AnalysisClass as K;
    let (start, end) = (year.start, year.end);
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let sheet = balance_sheet(ledger, book.book_id, end)?;
    let range = PeriodSelector::Range(DateRange { start, end });
    let result = profit_and_loss(ledger, book.book_id, &range)?;
    let flows = cash_flow(ledger, start, end).map_err(|error| match error {
        CashFlowError::Ledger(error) => error,
        CashFlowError::PeriodInvalid => LedgerError::ShapeInvalid,
    })?;
    let operating = flows
        .sections
        .iter()
        .find(|group| group.section == CashFlowSection::Operating)
        .ok_or(LedgerError::ShapeInvalid)?;
    let cfo = aurion_money::parse(&MoneyText {
        text: operating.total.clone(),
        currency: flows.currency.clone(),
    })?;
    let retained = |account: &Account| account.flags.contains(&AccountFlag::RetainedEarnings);
    let re = if accounts.iter().any(retained) {
        Ok(add(
            summed(&sheet, accounts, retained, zero)?,
            row(&sheet, "current_earnings", zero)?,
        )?)
    } else {
        Err("No account is flagged as retained earnings.".to_owned())
    };
    let none = Vec::new();
    let (depreciation, ppe, selling_admin) = map.map_or((&none, &none, &none), |map| {
        (&map.depreciation, &map.ppe, &map.selling_admin)
    });
    let on_sheet = |group: &[AnalysisClass]| classes(&sheet, accounts, group, zero);
    let over_year = |group: &[AnalysisClass]| classes(&result, accounts, group, zero);
    // In the order of `Input`.
    let inputs = [
        on_sheet(CURRENT_ASSETS)?,
        on_sheet(CURRENT_LIABILITIES)?,
        Ok(row(&sheet, "total.asset", zero)?),
        Ok(row(&sheet, "total.liability", zero)?),
        Ok(row(&sheet, "total.equity", zero)?),
        re,
        on_sheet(&[K::TradeReceivables])?,
        on_sheet(&[K::NonCurrentLiabilities])?,
        mapped(
            &sheet,
            accounts,
            ppe,
            AccountType::Asset,
            "property, plant and equipment",
            zero,
        )?,
        over_year(&[K::Revenue])?,
        over_year(&[K::CostOfSales])?,
        over_year(&[K::FinanceCosts])?,
        over_year(&[K::TaxExpense])?,
        Ok(row(&result, "result", zero)?),
        mapped(
            &result,
            accounts,
            depreciation,
            AccountType::Expense,
            "depreciation",
            zero,
        )?,
        mapped(
            &result,
            accounts,
            selling_admin,
            AccountType::Expense,
            "selling and administrative expenses",
            zero,
        )?,
        Ok(cfo),
    ];
    Ok(Year { start, end, inputs })
}

/// `l6.earnings_quality.earnings_quality` for a fiscal year, against the listed year that ends the
/// day before it starts. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number; `Other("NotFound")` for an unknown year; `Other`
/// with the code of the kernel error that refused a query or a sum.
pub fn earnings_quality(
    ledger: &LedgerConnection,
    input: &EarningsQualityArgs,
) -> Result<EarningsQualityView, CommandError> {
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
        .ok_or_else(|| CommandError::Other("NotFound".to_owned()))?;
    let map = stored_earnings_map(ledger).map_err(|error| CommandError::Other(error.code()))?;
    let accounts = list_accounts(ledger, &ChartFilter::default()).map_err(kernel)?;
    let read = |year: &FiscalYearView| read_year(ledger, &book, &accounts, map.as_ref(), year);
    let this = read(year).map_err(kernel)?;
    let before = year.start.add_days(-1).ok_or(CommandError::ShapeInvalid)?;
    let prior = years.iter().find(|year| year.end == before);
    let last = prior.map(read).transpose().map_err(kernel)?;
    let altman = altman(&this).map_err(kernel)?;
    let beneish = beneish(
        &this,
        last.as_ref()
            .ok_or_else(|| format!("No fiscal year ends on {before}.")),
    )
    .map_err(kernel)?;
    Ok(EarningsQualityView {
        fiscal_year_id: wanted.to_string(),
        from: year.start.to_string(),
        to: year.end.to_string(),
        currency: book.base_currency.alpha3().to_owned(),
        prior: prior.map(|year| format!("{} to {}", year.start, year.end)),
        altman,
        beneish,
        map,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gbp(thousands: i64) -> Result<Money, String> {
        Ok(aurion_money::parse(&MoneyText {
            text: format!("{}.00", thousands * 1000),
            currency: "GBP".to_owned(),
        })
        .expect("an amount"))
    }

    /// A year of amounts in thousands, in the order of `Input`.
    fn year(start: &str, end: &str, thousands: [i64; INPUTS]) -> Year {
        Year {
            start: start.parse().expect("a date"),
            end: end.parse().expect("a date"),
            inputs: thousands.map(gbp),
        }
    }

    fn values(score: &QualityScore) -> Vec<&str> {
        score.variables.iter().map(|v| v.value.as_str()).collect()
    }

    #[test]
    fn earnings_quality_figures() {
        use QualityVerdict::{Distress, Flagged, Grey, NotFlagged, Safe};
        //                      CA  CL  TA   TL  TE  RE R  L  P  S  C  FC T  NI D  G  CFO
        let mut a = year(
            "2030-01-01",
            "2030-12-31",
            [50, 20, 100, 60, 40, 15, 0, 0, 0, 0, 0, 1, 2, 8, 0, 0, 0],
        );
        let z = altman(&a).expect("a score");
        assert_eq!(values(&z), ["0.3000", "0.1500", "0.1100", "0.6667"]);
        assert_eq!((z.value.as_str(), z.verdict), ("3.90", Some(Safe)));
        assert_eq!(z.variables[0].coefficient, "6.56");
        a.inputs[Input::Tl as usize] = gbp(0);
        let z = altman(&a).expect("a score");
        assert_eq!(
            z.variables[3].missing.as_deref(),
            Some("Total liabilities at 2030-12-31 is nil.")
        );
        assert_eq!((z.value.as_str(), z.verdict), (UNCOMPUTABLE, None));

        let mut p = year(
            "2029-01-01",
            "2029-12-31",
            [
                80, 50, 200, 0, 0, 0, 10, 30, 70, 100, 60, 0, 0, 0, 10, 20, 0,
            ],
        );
        let mut t = year(
            "2030-01-01",
            "2030-12-31",
            [
                100, 60, 250, 0, 0, 0, 15, 40, 75, 120, 78, 0, 0, 9, 10, 21, 4,
            ],
        );
        let m = beneish(&t, Ok(&p)).expect("a score");
        assert_eq!(
            values(&m),
            [
                "1.2500", "1.1429", "1.2000", "1.2000", "1.0625", "0.8750", "1.0000", "0.0200"
            ]
        );
        assert_eq!((m.value.as_str(), m.verdict), ("-1.79", Some(NotFlagged)));
        t.inputs[Input::Ni as usize] = gbp(14);
        let m = beneish(&t, Ok(&p)).expect("a score");
        assert_eq!((m.value.as_str(), m.verdict), ("-1.70", Some(Flagged)));

        let unmapped = "No account is mapped to depreciation.";
        t.inputs[Input::D as usize] = Err(unmapped.to_owned());
        p.inputs[Input::D as usize] = Err(unmapped.to_owned());
        let m = beneish(&t, Ok(&p)).expect("a score");
        assert_eq!(m.variables[4].missing.as_deref(), Some(unmapped));
        assert_eq!(
            (m.value.as_str(), m.reason.as_deref()),
            (UNCOMPUTABLE, Some(unmapped))
        );

        let none = "No fiscal year ends on 2029-12-31.";
        let m = beneish(&t, Err(none.to_owned())).expect("a score");
        assert!(
            m.variables
                .iter()
                .all(|v| v.missing.as_deref() == Some(none))
        );
        assert_eq!((m.value.as_str(), m.verdict), (UNCOMPUTABLE, None));

        assert_eq!((zone(260), zone(261), zone(109)), (Grey, Safe, Distress));
        assert_eq!(flag(-178), NotFlagged);
        assert_eq!(ratio4(1, 1, -3, 1), Ok(-3333));
        assert_eq!(ratio4(0, 1, i128::MAX, 1), Err(MoneyError::Overflow));
    }
}
