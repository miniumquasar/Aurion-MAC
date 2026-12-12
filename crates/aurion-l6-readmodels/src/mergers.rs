//! `l6.mergers.mergers`: the effect of each deal a person saved on the acquirer's earnings per
//! share, each figure with the assumption it rests on, and the profit and loss result of these
//! books beside them. The terms are the records L5 keeps. Money is worked out in exact integers
//! of minor units, each figure rounded once, the midpoint away from zero. Nothing is written,
//! posted, drafted or approved.

use std::cmp::Ordering;

use aurion_l1_ledger::chart::{Book, book};
use aurion_l1_ledger::posting::{DateRange, PeriodSelector, profit_and_loss};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError};
use aurion_l4_practice::commands::CommandError;
use aurion_l5_review::matcher::{DealRecord, DealTerms, rounded, stored_deals, two_places};
use aurion_money::{CurrencyCode, Money, MoneyError, MoneyText, add, sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::earnings_quality::{places, row};
use crate::treasury::start_of_year_to;
use crate::valuation::{ValuationLine, hundredths, kernel, l5, line, scaled, text};

/// One, in hundredths of a percent; and one share, in ten-thousandths of a share.
const W: i128 = 10_000;

/// What a figure that cannot be computed shows.
const NA: &str = "n/a";

/// `mergers`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct MergersArgs {}

/// A deal and its effect on the acquirer's earnings per share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DealView {
    /// The deal as saved.
    pub deal: DealRecord,
    /// Accretive, Dilutive or Neutral; or why it cannot be computed.
    pub verdict: String,
    /// The acquirer's earnings per share without the deal, four places; "n/a" when not computed.
    pub standalone_eps: String,
    /// The earnings per share with the deal, four places; "n/a" when not computed.
    pub pro_forma_eps: String,
    /// The pro forma less the standalone, four places; "n/a" when not computed.
    pub change: String,
    /// The change over the standalone, a percent with two places; "n/a" when the standalone is
    /// nil or below or not computed.
    pub percent: String,
    /// The figures it is worked out from; none when it cannot be computed.
    pub lines: Vec<ValuationLine>,
}

/// The answer of `mergers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MergersView {
    /// The base currency.
    pub currency: String,
    /// The profit and loss result of these books for the twelve months to today; absent when it
    /// cannot be read.
    pub net_income: Option<ValuationLine>,
    /// The latest version of each deal, in id order.
    pub deals: Vec<DealView>,
}

/// The terms of a deal as numbers: amounts in minor units, shares whole, rates in hundredths of a
/// percent.
#[derive(Debug, Clone, Copy)]
struct DealInputs {
    /// A: the acquirer's net income.
    acquirer: Money,
    /// S: the acquirer's shares in issue.
    shares: i128,
    /// P: the share price.
    price: Money,
    /// T: the target's net income.
    target: Money,
    /// C: the purchase price.
    purchase: Money,
    /// X: the transaction costs.
    costs: Money,
    /// Y: the pre-tax synergies.
    synergies: Money,
    /// c, d and e: the cash, debt and shares parts of the funding.
    mix: [i128; 3],
    /// rd: the rate on the new debt.
    debt_rate: i128,
    /// rc: the rate the cash would have earned.
    cash_rate: i128,
    /// t: the tax rate.
    tax: i128,
}

/// The figures of a deal: amounts in minor units, shares in ten-thousandths of a share, earnings
/// per share in ten-thousandths of a currency unit, the percent in hundredths.
#[derive(Debug)]
struct DealFigures {
    /// F: the price plus the costs.
    funded: Money,
    /// F paid in cash, by new debt and by new shares.
    split: [Money; 3],
    /// N: the new shares.
    new_shares: i128,
    /// Id: the interest on the new debt, after tax.
    debt_interest: Money,
    /// Ic: the interest lost on the cash, after tax.
    cash_interest: Money,
    /// Ys: the synergies, after tax.
    synergies: Money,
    /// PF: the pro forma net income.
    income: Money,
    /// S′: the pro forma shares.
    shares: i128,
    /// E0: the standalone earnings per share.
    standalone: i128,
    /// E1: the pro forma earnings per share.
    pro_forma: i128,
    /// Δ: E1 less E0.
    change: i128,
    /// Δ over E0; none when E0 is nil or below.
    percent: Option<i128>,
    /// The pre-tax synergies a year that leave the earnings per share unchanged.
    break_even: Money,
}

/// `n` over `d`, the midpoint away from zero; refused for `d` not above nil or `n` too large.
pub(crate) fn ratio(n: i128, d: i128) -> Result<i128, MoneyError> {
    if d <= 0 {
        return Err(MoneyError::InvalidAmount);
    }
    // `rounded` works on twice `n` plus `d`, over twice `d`.
    n.checked_abs()
        .and_then(|size| size.checked_mul(2))
        .and_then(|size| size.checked_add(d))
        .and(d.checked_mul(2))
        .ok_or(MoneyError::Overflow)?;
    Ok(rounded(n, d))
}

pub(crate) fn product(factors: &[i128]) -> Result<i128, MoneyError> {
    factors
        .iter()
        .try_fold(1_i128, |all, factor| all.checked_mul(*factor))
        .ok_or(MoneyError::Overflow)
}

pub(crate) fn minor(amount: i128, currency: CurrencyCode) -> Result<Money, MoneyError> {
    Ok(Money {
        minor: i64::try_from(amount).map_err(|_| MoneyError::Overflow)?,
        currency,
    })
}

/// `funded` paid in cash, by debt and by shares, `cash` and `debt` in hundredths of a percent:
/// the cash and the cash with the debt rounded, so the three add up to `funded`.
fn split(funded: Money, cash: i128, debt: i128) -> Result<[Money; 3], MoneyError> {
    let in_cash = scaled(funded, cash, W)?;
    let in_debt = sub(scaled(funded, cash + debt, W)?, in_cash)?;
    let in_shares = sub(sub(funded, in_cash)?, in_debt)?;
    Ok([in_cash, in_debt, in_shares])
}

/// The figures of a deal. Refused for shares, a share price or one less the tax rate not above
/// nil, and for a figure out of range.
fn deal_figures(input: &DealInputs) -> Result<DealFigures, MoneyError> {
    let currency = input.acquirer.currency;
    let unit = 10_i128.pow(u32::from(currency.exponent()));
    let kept = W - input.tax;
    let [c, d, _] = input.mix;
    let funded = add(input.purchase, input.costs)?;
    let split = split(funded, c, d)?;
    let [cash, debt, in_shares] = split;
    let new_shares = ratio(
        product(&[i128::from(in_shares.minor), W])?,
        i128::from(input.price.minor),
    )?;
    let debt_interest = scaled(debt, input.debt_rate * kept, W * W)?;
    let cash_interest = scaled(cash, input.cash_rate * kept, W * W)?;
    let synergies = scaled(input.synergies, kept, W)?;
    let before_synergies = sub(
        sub(add(input.acquirer, input.target)?, debt_interest)?,
        cash_interest,
    )?;
    let income = add(before_synergies, synergies)?;
    let shares = product(&[input.shares, W])?
        .checked_add(new_shares)
        .ok_or(MoneyError::Overflow)?;
    let acquirer = i128::from(input.acquirer.minor);
    let standalone = ratio(product(&[acquirer, W])?, product(&[input.shares, unit])?)?;
    let pro_forma = ratio(
        product(&[i128::from(income.minor), W, W])?,
        product(&[shares, unit])?,
    )?;
    let change = pro_forma
        .checked_sub(standalone)
        .ok_or(MoneyError::Overflow)?;
    let percent = if standalone > 0 {
        Some(ratio(product(&[change, W])?, standalone)?)
    } else {
        None
    };
    let unchanged = product(&[acquirer, shares])?
        .checked_sub(product(&[
            i128::from(before_synergies.minor),
            input.shares,
            W,
        ])?)
        .ok_or(MoneyError::Overflow)?;
    let break_even = minor(
        ratio(unchanged, product(&[input.shares, kept])?)?,
        currency,
    )?;
    Ok(DealFigures {
        funded,
        split,
        new_shares,
        debt_interest,
        cash_interest,
        synergies,
        income,
        shares,
        standalone,
        pro_forma,
        change,
        percent,
        break_even,
    })
}

/// The stored terms read back. `ShapeInvalid` or the money error of one that does not read.
fn inputs_of(terms: &DealTerms, currency: CurrencyCode) -> Result<DealInputs, CommandError> {
    let amount = |typed: &str| {
        aurion_money::parse(&MoneyText {
            text: typed.to_owned(),
            currency: currency.alpha3().to_owned(),
        })
        .map_err(kernel)
    };
    Ok(DealInputs {
        acquirer: amount(&terms.acquirer_net_income)?,
        shares: terms
            .acquirer_shares
            .parse::<i128>()
            .map_err(|_| kernel(LedgerError::ShapeInvalid))?,
        price: amount(&terms.share_price)?,
        target: amount(&terms.target_net_income)?,
        purchase: amount(&terms.purchase_price)?,
        costs: amount(&terms.transaction_costs)?,
        synergies: amount(&terms.synergies)?,
        mix: [
            hundredths(&terms.cash_percent)?,
            hundredths(&terms.debt_percent)?,
            hundredths(&terms.shares_percent)?,
        ],
        debt_rate: hundredths(&terms.debt_rate)?,
        cash_rate: hundredths(&terms.cash_rate)?,
        tax: hundredths(&terms.tax_rate)?,
    })
}

/// A deal worked out, each figure with what it rests on.
fn computed(deal: &DealRecord, input: &DealInputs) -> Result<DealView, MoneyError> {
    let f = deal_figures(input)?;
    let eps = |value: i128| places(value, 4);
    let verdict = match f.change.cmp(&0) {
        Ordering::Greater => "Accretive",
        Ordering::Less => "Dilutive",
        Ordering::Equal => "Neutral",
    };
    let [cash, debt, in_shares] = f.split.map(text);
    let [c, d, e] = input.mix.map(two_places);
    let [rd, rc, t] = [input.debt_rate, input.cash_rate, input.tax].map(two_places);
    let (acquirer, target) = (text(input.acquirer), text(input.target));
    let percent = f.percent.map(|q| format!("{}%", two_places(q)));
    let last = match &percent {
        Some(q) => line("Accretion or dilution", q.clone(), "Over standalone earnings per share."),
        None => line(
            "Accretion or dilution",
            NA.to_owned(),
            "Standalone earnings per share is nil or below.",
        ),
    };
    let lines = vec![
        line(
            "Funding",
            text(f.funded),
            format!(
                "Price {} plus costs {}: cash {cash} ({c}%), debt {debt} ({d}%), shares \
                 {in_shares} ({e}%); costs funded, not expensed.",
                text(input.purchase),
                text(input.costs)
            ),
        ),
        line(
            "New shares issued",
            eps(f.new_shares)?,
            format!("{in_shares} at {} a share.", text(input.price)),
        ),
        line(
            "Interest on new debt, after tax",
            text(f.debt_interest),
            format!("{debt} at {rd}% a year, less tax at {t}%."),
        ),
        line(
            "Interest lost on cash, after tax",
            text(f.cash_interest),
            format!("{cash} at {rc}% a year, less tax at {t}%."),
        ),
        line(
            "Synergies, after tax",
            text(f.synergies),
            format!("{} a year from day one, less tax.", text(input.synergies)),
        ),
        line(
            "Pro forma net income",
            text(f.income),
            format!("{acquirer} plus {target} plus synergies, less interest."),
        ),
        line(
            "Pro forma shares",
            eps(f.shares)?,
            format!("{} plus new shares.", input.shares),
        ),
        line(
            "Standalone earnings per share",
            eps(f.standalone)?,
            "Net income over shares.",
        ),
        line(
            "Pro forma earnings per share",
            eps(f.pro_forma)?,
            "Pro forma income over pro forma shares.",
        ),
        line(
            "Break-even synergies",
            text(f.break_even),
            "Pre-tax synergies a year leaving earnings per share unchanged, unrounded.",
        ),
        line(
            "Accretion or dilution a share",
            eps(f.change)?,
            format!("{verdict}: pro forma less standalone, as rounded."),
        ),
        last,
    ];
    Ok(DealView {
        deal: deal.clone(),
        verdict: verdict.to_owned(),
        standalone_eps: eps(f.standalone)?,
        pro_forma_eps: eps(f.pro_forma)?,
        change: eps(f.change)?,
        percent: percent.unwrap_or_else(|| NA.to_owned()),
        lines,
    })
}

/// A deal and its figures; a figure out of range refuses only the deal.
fn deal_view(deal: DealRecord, currency: CurrencyCode) -> Result<DealView, CommandError> {
    let input = inputs_of(&deal.terms, currency)?;
    Ok(computed(&deal, &input).unwrap_or_else(|_| DealView {
        deal,
        verdict: "Cannot be computed: a figure is out of range.".to_owned(),
        standalone_eps: NA.to_owned(),
        pro_forma_eps: NA.to_owned(),
        change: NA.to_owned(),
        percent: NA.to_owned(),
        lines: Vec::new(),
    }))
}

/// The profit and loss result of these books for the twelve months to today; none when it
/// cannot be read.
fn net_income(ledger: &LedgerConnection, book: &Book, today: Date) -> Option<ValuationLine> {
    let from = start_of_year_to(today)?;
    let range = PeriodSelector::Range(DateRange {
        start: from,
        end: today,
    });
    let statement = profit_and_loss(ledger, book.book_id, &range).ok()?;
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let result = row(&statement, "result", zero).ok()?;
    Some(line(
        "Acquirer net income, twelve months to today",
        text(result),
        format!("Profit and loss result of these books, {from} to {today}, tax as posted."),
    ))
}

/// `l6.mergers.mergers`: every saved deal with its effect on earnings per share. Writes nothing.
///
/// # Errors
/// `Other` with the code of the error that refused the deals (`ShapeInvalid` for stored terms
/// that do not read) or the book. A figure out of range refuses only its deal; a profit and loss
/// that cannot be read leaves out only the net income of the books.
pub fn mergers(
    ledger: &LedgerConnection,
    _input: &MergersArgs,
    today: Date,
) -> Result<MergersView, CommandError> {
    let book = book(ledger).map_err(kernel)?;
    let currency = book.base_currency;
    let deals = stored_deals(ledger)
        .map_err(l5)?
        .into_iter()
        .map(|deal| deal_view(deal, currency))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(MergersView {
        currency: currency.alpha3().to_owned(),
        net_income: net_income(ledger, &book, today),
        deals,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gbp(text: &str) -> Money {
        aurion_money::parse(&MoneyText {
            text: text.to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("an amount")
    }

    fn four(value: i128) -> String {
        places(value, 4).expect("a figure")
    }

    #[test]
    fn deal_figures_accretion_and_break_even() {
        let base = DealInputs {
            acquirer: gbp("1000000.00"),
            shares: 1_000_000,
            price: gbp("10.00"),
            target: gbp("150000.00"),
            purchase: gbp("2000000.00"),
            costs: gbp("50000.00"),
            synergies: gbp("100000.00"),
            mix: [3_000, 3_000, 4_000],
            debt_rate: 600,
            cash_rate: 200,
            tax: 2_500,
        };
        let f = deal_figures(&base).expect("figures");
        assert_eq!(f.split.map(text), ["615000.00", "615000.00", "820000.00"]);
        assert_eq!(four(f.new_shares), "82000.0000");
        assert_eq!(
            [f.debt_interest, f.cash_interest, f.synergies, f.income].map(text),
            ["27675.00", "9225.00", "75000.00", "1188100.00"]
        );
        assert_eq!(
            [f.shares, f.standalone, f.pro_forma, f.change].map(four),
            ["1082000.0000", "1.0000", "1.0981", "0.0981"]
        );
        assert_eq!(f.percent.map(two_places).as_deref(), Some("9.81"));
        assert_eq!(text(f.break_even), "-41466.67");

        let all_shares = DealInputs {
            target: gbp("50000.00"),
            costs: gbp("0.00"),
            synergies: gbp("0.00"),
            mix: [0, 0, 10_000],
            ..base
        };
        let f = deal_figures(&all_shares).expect("figures");
        assert_eq!([f.pro_forma, f.change].map(four), ["0.8750", "-0.1250"]);
        assert_eq!(f.percent.map(two_places).as_deref(), Some("-12.50"));
        assert_eq!(text(f.break_even), "200000.00");

        let nil = DealInputs {
            acquirer: gbp("0.00"),
            ..base
        };
        assert_eq!(deal_figures(&nil).expect("figures").percent, None);

        let split = split(gbp("0.01"), 5_000, 5_000).expect("a split");
        assert_eq!(split.map(text), ["0.01", "0.00", "0.00"]);
    }
}
