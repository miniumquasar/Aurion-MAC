//! `l6.valuation.valuation_range`: the value of the equity as at a date by each method a valuation
//! saved, each with the assumption it rests on, and the range of them together. The assumptions
//! are the records L5 keeps; the net debt reads the facilities and the cash as the treasury
//! position does. Money is worked out with the money types and exact integers, the midpoint away
//! from zero. Nothing is written, posted, drafted or approved.

use aurion_l1_ledger::chart::{Book, book};
use aurion_l1_ledger::posting::{DateRange, PeriodSelector, profit_and_loss};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::CommandError;
use aurion_l5_review::matcher::{
    CapitalStructureArgs, DcfInput, FlowSource, MultipleInput, NetDebtSource, RateSource,
    ValuationMetric, ValuationRecord, capital_structure, factors, forecast_years, rounded,
    signed_hundredths, stored_treasury, stored_valuation, two_places,
};
use aurion_l5_review::proposal::ProposalError;
use aurion_money::{
    CurrencyCode, Decimal, Money, MoneyError, MoneyText, RoundingMode, RoundingUnit, add, mul,
    round, sub,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::cash_flow::cash_at;
use crate::earnings_quality::row;
use crate::treasury::{FacilityStatus, start_of_year_to, status_of, years_on};

/// One, in hundredths of a percent.
const WHOLE: i128 = 10_000;

/// The name of the discounted cash flow method.
const DCF: &str = "Discounted cash flow";

/// The name of the range of all the methods.
const OVERALL: &str = "Overall";

/// `valuation_range`: the valuation, decimal text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ValuationRangeArgs {
    /// The valuation.
    pub valuation_id: String,
}

/// One figure of a valuation, with what it rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ValuationLine {
    /// What the figure is.
    pub label: String,
    /// The figure, as text.
    pub value: String,
    /// What it rests on, as a sentence.
    pub basis: String,
}

/// The value of the equity by one method, or the range of all of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ValuationMethodView {
    /// The method.
    pub method: String,
    /// The least value; absent when it cannot be computed.
    pub low: Option<String>,
    /// The value at the central assumption; absent when it cannot be computed, and for the range.
    pub central: Option<String>,
    /// The greatest value; absent when it cannot be computed.
    pub high: Option<String>,
    /// The assumption, or why it cannot be computed.
    pub sentence: String,
    /// The figures it is worked out from; none when it cannot be computed.
    pub lines: Vec<ValuationLine>,
}

/// The answer of `valuation_range`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ValuationView {
    /// The valuation as saved.
    pub valuation: ValuationRecord,
    /// The base currency.
    pub currency: String,
    /// The net debt each method takes off, below nil for net cash.
    pub net_debt: ValuationLine,
    /// The methods the valuation uses: the discounted cash flow first, then the multiple.
    pub methods: Vec<ValuationMethodView>,
    /// The least low and the greatest high of the methods that could be computed.
    pub overall: ValuationMethodView,
}

/// A method worked out: its view, and its low, central and high when it could be computed.
struct Method {
    view: ValuationMethodView,
    range: Option<[Money; 3]>,
}

pub(crate) fn text(amount: Money) -> String {
    money_text(amount).text
}

pub(crate) fn line(
    label: impl Into<String>,
    value: String,
    basis: impl Into<String>,
) -> ValuationLine {
    ValuationLine {
        label: label.into(),
        value,
        basis: basis.into(),
    }
}

fn refused(method: &str, why: &str) -> Method {
    Method {
        view: ValuationMethodView {
            method: method.to_owned(),
            low: None,
            central: None,
            high: None,
            sentence: format!("Cannot be computed: {why}."),
            lines: Vec::new(),
        },
        range: None,
    }
}

fn computed(method: &str, range: [Money; 3], sentence: String, lines: Vec<ValuationLine>) -> Method {
    let [low, central, high] = range.map(|amount| Some(text(amount)));
    Method {
        view: ValuationMethodView {
            method: method.to_owned(),
            low,
            central,
            high,
            sentence,
            lines,
        },
        range: Some(range),
    }
}

pub(crate) fn kernel(error: impl Into<LedgerError>) -> CommandError {
    CommandError::Other(error.into().code().to_owned())
}

pub(crate) fn l5(error: ProposalError) -> CommandError {
    CommandError::Other(error.code())
}

/// A stored percent or multiple in hundredths.
pub(crate) fn hundredths(text: &str) -> Result<i128, CommandError> {
    signed_hundredths(text)
        .map(i128::from)
        .ok_or_else(|| kernel(LedgerError::ShapeInvalid))
}

/// `amount · n / d` to the minor unit, the midpoint away from zero; `d` is above zero.
pub(crate) fn scaled(amount: Money, n: i128, d: i128) -> Result<Money, MoneyError> {
    if d <= 0 {
        return Err(MoneyError::InvalidAmount);
    }
    let product = i128::from(amount.minor)
        .checked_mul(n)
        .ok_or(MoneyError::Overflow)?;
    Ok(Money {
        minor: i64::try_from(rounded(product, d)).map_err(|_| MoneyError::Overflow)?,
        currency: amount.currency,
    })
}

/// The terminal value and the enterprise value of yearly flows, year 1 first, at a rate `r` and a
/// growth `g` in hundredths of a percent, `g` below `r`: each flow at its year's discount factor,
/// and the Gordon-growth value after the last year at the last year's, each rounded to the minor
/// unit.
fn enterprise_value(flows: &[Money], r: i128, g: i128) -> Result<(Money, Money), MoneyError> {
    let last = *flows.last().ok_or(MoneyError::InvalidAmount)?;
    let rate = Decimal::new(i64::try_from(r).map_err(|_| MoneyError::Overflow)?, 4);
    let all = factors(rate, flows.len() + 1).ok_or(MoneyError::Overflow)?;
    let present = |amount: Money, factor: Decimal| {
        round(
            mul(amount, factor)?,
            RoundingMode::HalfUp,
            RoundingUnit::MinorUnit,
        )
    };
    let mut value = Money {
        minor: 0,
        currency: last.currency,
    };
    for (flow, factor) in flows.iter().zip(all.iter().skip(1)) {
        value = add(value, present(*flow, *factor)?)?;
    }
    let terminal = scaled(last, WHOLE + g, r - g)?;
    let at_last = *all.last().ok_or(MoneyError::InvalidAmount)?;
    Ok((terminal, add(value, present(terminal, at_last)?)?))
}

/// The discounted cash flow less net debt at `r + s`, `r` and `r - s`: the least and the greatest
/// are the low and the high, the one at `r` the central. Refused unless `s <= r` and `g < r - s`.
fn dcf_method(
    flows: &[Money],
    [r, s, g]: [i128; 3],
    net_debt: Money,
    [flows_basis, rate_basis]: [&str; 2],
) -> Result<Method, MoneyError> {
    if s > r || g >= r - s {
        let why = format!("growth must be below {}%, at least 0.00%", two_places(r - s));
        return Ok(refused(DCF, &why));
    }
    let (_, above) = enterprise_value(flows, r + s, g)?;
    let (terminal, value) = enterprise_value(flows, r, g)?;
    let (_, below) = enterprise_value(flows, r - s, g)?;
    let equity = [
        sub(above, net_debt)?,
        sub(value, net_debt)?,
        sub(below, net_debt)?,
    ];
    let [_, central, _] = equity;
    let low = equity.into_iter().min_by_key(|amount| amount.minor);
    let high = equity.into_iter().max_by_key(|amount| amount.minor);
    let n = flows.len();
    let (rate, growth) = (two_places(r), two_places(g));
    let (high_rate, low_rate) = (two_places(r + s), two_places(r - s));
    let sentence = format!(
        "{n} yearly cash flows ({flows_basis}) and a Gordon-growth terminal value at {growth}%, \
         discounted at {rate}% ({rate_basis}), less net debt; low and high: least and greatest \
         at {high_rate}%, {rate}%, {low_rate}%."
    );
    let mut lines: Vec<ValuationLine> = flows
        .iter()
        .zip(1_usize..)
        .map(|(flow, year)| {
            line(
                format!("Year {year}"),
                text(*flow),
                format!("Cash flow of year {year}, discounted at {rate}%."),
            )
        })
        .collect();
    lines.extend([
        line(
            "Discount rate",
            format!("{rate}%"),
            format!(
                "Rate source: {rate_basis}. Low and high at {}% either side.",
                two_places(s)
            ),
        ),
        line(
            "Terminal growth",
            format!("{growth}%"),
            format!("Gordon growth after year {n}, below {low_rate}%."),
        ),
        line(
            "Terminal value",
            text(terminal),
            format!(
                "Year {n} cash flow grown by {growth}%, over {rate}% less {growth}%; discounted \
                 as year {n}."
            ),
        ),
        line(
            "Enterprise value",
            text(value),
            format!(
                "At {rate}%: the years and the terminal value discounted; {} at {high_rate}%, {} \
                 at {low_rate}%.",
                text(above),
                text(below)
            ),
        ),
    ]);
    let range = [low.unwrap_or(central), central, high.unwrap_or(central)];
    Ok(computed(DCF, range, sentence, lines))
}

/// The metric times the low multiple, the midpoint and the high, each less net debt; multiples in
/// hundredths, the low not above the high. Refused for a metric of nil or below.
fn multiple_method(
    metric: ValuationMetric,
    amount: Money,
    [low, high]: [i128; 2],
    period: &str,
    net_debt: Money,
) -> Result<Method, MoneyError> {
    let (method, label, what) = match metric {
        ValuationMetric::Revenue => ("Multiple of revenue", "Revenue", "Revenue"),
        ValuationMetric::OperatingResult => (
            "Multiple of operating result",
            "Operating result",
            "Operating result, finance costs and tax in it",
        ),
    };
    if amount.minor <= 0 {
        return Ok(refused(method, "the metric is nil or below"));
    }
    let at_low = scaled(amount, low, 100)?;
    let at_mid = scaled(amount, low + high, 200)?;
    let at_high = scaled(amount, high, 100)?;
    let (lo, hi) = (two_places(low), two_places(high));
    let range = [
        sub(at_low, net_debt)?,
        sub(at_mid, net_debt)?,
        sub(at_high, net_debt)?,
    ];
    let lines = vec![
        line(label, text(amount), format!("Profit and loss, {period}.")),
        line(
            "Multiples",
            format!("{lo}x to {hi}x"),
            "Low and high; the central value is at the midpoint.",
        ),
        line(
            "Enterprise value",
            text(at_mid),
            format!(
                "At the midpoint; {} at {lo}x, {} at {hi}x.",
                text(at_low),
                text(at_high)
            ),
        ),
    ];
    let sentence =
        format!("{what}, {period}, times {lo}x, the midpoint and {hi}x, less net debt.");
    Ok(computed(method, range, sentence, lines))
}

/// The least low and the greatest high of the methods that could be computed; no central.
fn overall(methods: &[Method]) -> ValuationMethodView {
    let ranges: Vec<[Money; 3]> = methods.iter().filter_map(|method| method.range).collect();
    let low = ranges.iter().map(|[low, ..]| *low).min_by_key(|amount| amount.minor);
    let high = ranges.iter().map(|[.., high]| *high).max_by_key(|amount| amount.minor);
    match (low, high) {
        (Some(low), Some(high)) => ValuationMethodView {
            method: OVERALL.to_owned(),
            low: Some(text(low)),
            central: None,
            high: Some(text(high)),
            sentence: format!(
                "Lowest low to highest high of {} of {} methods.",
                ranges.len(),
                methods.len()
            ),
            lines: Vec::new(),
        },
        _ => refused(OVERALL, "no method could be").view,
    }
}

/// What is drawn on the facilities open or maturing at the date, less cash at the end of it.
fn treasury_net_debt(
    ledger: &LedgerConnection,
    as_at: Date,
    currency: CurrencyCode,
    amount: impl Fn(&str) -> Result<Money, CommandError>,
) -> Result<(Money, String), CommandError> {
    let records = stored_treasury(ledger).map_err(l5)?;
    let horizon = years_on(as_at, 1).ok_or_else(|| kernel(LedgerError::ShapeInvalid))?;
    let mut drawn = Money { minor: 0, currency };
    let mut used = 0_usize;
    for facility in &records.facilities {
        let status = status_of(facility, as_at, horizon).map_err(kernel)?;
        if matches!(status, FacilityStatus::Open | FacilityStatus::Maturing) {
            drawn = add(drawn, amount(&facility.drawn)?).map_err(kernel)?;
            used += 1;
        }
    }
    let cash = cash_at(ledger, as_at).map_err(kernel)?;
    Ok((
        sub(drawn, cash).map_err(kernel)?,
        format!("Drawn on {used} facilities in use, less cash at {as_at}."),
    ))
}

/// The discounted cash flow of a valuation; a rate or flows that cannot be read refuse only it.
fn dcf_of(
    ledger: &LedgerConnection,
    dcf: &DcfInput,
    as_at: Date,
    net_debt: Money,
    amount: impl Fn(&str) -> Result<Money, CommandError>,
) -> Result<Method, CommandError> {
    let rate = match dcf.rate_source {
        RateSource::Typed => Ok((
            hundredths(dcf.rate.as_deref().unwrap_or_default())?,
            "typed".to_owned(),
        )),
        RateSource::Wacc => {
            let structure = CapitalStructureArgs {
                as_at: as_at.to_string(),
            };
            match capital_structure(ledger, &structure) {
                Err(ProposalError::NotFound) => Err("no cost of capital is saved"),
                Err(_) => Err("the WACC is not computable"),
                Ok(view) => view
                    .wacc
                    .value
                    .strip_suffix('%')
                    .and_then(signed_hundredths)
                    .map(|wacc| (i128::from(wacc), format!("WACC at {as_at}")))
                    .ok_or("the WACC is not computable"),
            }
        }
    };
    let flows = match (dcf.flow_source, &dcf.forecast_id, &dcf.forecast_version) {
        (FlowSource::Typed, _, _) => Ok((
            dcf.flows
                .iter()
                .map(|flow| amount(flow))
                .collect::<Result<Vec<_>, _>>()?,
            "typed".to_owned(),
        )),
        (FlowSource::Forecast, Some(id), Some(version)) => forecast_years(ledger, id, version)
            .map(|(name, years)| {
                let basis = format!(
                    "Result of forecast {name} v{version} per twelve months, as free cash flow"
                );
                (years, basis)
            })
            .map_err(|_| "the forecast cannot be projected"),
        (FlowSource::Forecast, _, _) => Err("the forecast cannot be projected"),
    };
    let ((r, rate_basis), (flows, flows_basis)) = match (rate, flows) {
        (Ok(rate), Ok(flows)) => (rate, flows),
        (Err(why), _) | (_, Err(why)) => return Ok(refused(DCF, why)),
    };
    let rates = [r, hundredths(&dcf.rate_spread)?, hundredths(&dcf.terminal_growth)?];
    dcf_method(
        &flows,
        rates,
        net_debt,
        [flows_basis.as_str(), rate_basis.as_str()],
    )
    .map_err(kernel)
}

/// The multiple of a valuation, on the profit and loss of the twelve months to the date.
fn multiple_of(
    ledger: &LedgerConnection,
    book: &Book,
    multiple: &MultipleInput,
    as_at: Date,
    net_debt: Money,
) -> Result<Method, CommandError> {
    let from = start_of_year_to(as_at).ok_or_else(|| kernel(LedgerError::ShapeInvalid))?;
    let range = PeriodSelector::Range(DateRange {
        start: from,
        end: as_at,
    });
    let statement = profit_and_loss(ledger, book.book_id, &range).map_err(kernel)?;
    let code = match multiple.metric {
        ValuationMetric::Revenue => "total.income",
        ValuationMetric::OperatingResult => "result",
    };
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let metric = row(&statement, code, zero).map_err(kernel)?;
    let multiples = [hundredths(&multiple.low)?, hundredths(&multiple.high)?];
    let period = format!("{from} to {as_at}");
    multiple_method(multiple.metric, metric, multiples, &period, net_debt).map_err(kernel)
}

/// `l6.valuation.valuation_range` of a saved valuation. Writes nothing.
///
/// # Errors
/// `Other` with the code of the error that refused the valuation (`ShapeInvalid`, `NotFound`), a
/// query or a sum. A rate or flows that cannot be read, a growth not below the lowest rate or a
/// metric of nil or below refuse only their method.
pub fn valuation_range(
    ledger: &LedgerConnection,
    input: &ValuationRangeArgs,
) -> Result<ValuationView, CommandError> {
    let valuation = stored_valuation(ledger, &input.valuation_id).map_err(l5)?;
    let book = book(ledger).map_err(kernel)?;
    let currency = book.base_currency;
    let as_at: Date = valuation
        .as_at
        .parse()
        .map_err(|_| kernel(LedgerError::ShapeInvalid))?;
    let amount = |typed: &str| {
        aurion_money::parse(&MoneyText {
            text: typed.to_owned(),
            currency: currency.alpha3().to_owned(),
        })
        .map_err(kernel)
    };
    let (net_debt, basis) = match valuation.net_debt_source {
        NetDebtSource::Typed => (
            amount(valuation.net_debt.as_deref().unwrap_or_default())?,
            "Typed.".to_owned(),
        ),
        NetDebtSource::Treasury => treasury_net_debt(ledger, as_at, currency, amount)?,
    };
    let mut methods = Vec::new();
    if let Some(dcf) = &valuation.dcf {
        methods.push(dcf_of(ledger, dcf, as_at, net_debt, amount)?);
    }
    if let Some(multiple) = &valuation.multiple {
        methods.push(multiple_of(ledger, &book, multiple, as_at, net_debt)?);
    }
    let overall = overall(&methods);
    Ok(ValuationView {
        currency: currency.alpha3().to_owned(),
        net_debt: line("Net debt", text(net_debt), basis),
        methods: methods.into_iter().map(|method| method.view).collect(),
        overall,
        valuation,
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

    fn shown(method: &ValuationMethodView) -> [Option<&str>; 3] {
        [
            method.low.as_deref(),
            method.central.as_deref(),
            method.high.as_deref(),
        ]
    }

    #[test]
    fn valuation_figures() {
        let flows = [gbp("100.00"), gbp("110.00")];
        let values: Vec<String> = [1_100, 1_000, 900]
            .into_iter()
            .map(|r| text(enterprise_value(&flows, r, 200).expect("a value").1))
            .collect();
        assert_eq!(values, ["1191.20", "1340.91", "1533.42"]);
        let (terminal, _) = enterprise_value(&flows, 1_000, 200).expect("a value");
        assert_eq!(text(terminal), "1402.50");

        let debt = gbp("300.00");
        let bases = ["typed", "typed"];
        let dcf = dcf_method(&flows, [1_000, 100, 200], debt, bases).expect("a method");
        assert_eq!(
            shown(&dcf.view),
            [Some("891.20"), Some("1040.91"), Some("1233.42")]
        );
        let steep = dcf_method(&flows, [1_000, 100, 900], debt, bases).expect("a method");
        assert!(steep.range.is_none());
        assert_eq!(
            steep.view.sentence,
            "Cannot be computed: growth must be below 9.00%, at least 0.00%."
        );

        let revenue = ValuationMetric::Revenue;
        let period = "2029-07-01 to 2030-06-30";
        let multiple =
            multiple_method(revenue, gbp("1000.01"), [150, 225], period, debt).expect("a method");
        assert_eq!(
            shown(&multiple.view),
            [Some("1200.02"), Some("1575.02"), Some("1950.02")]
        );
        let nil = multiple_method(revenue, gbp("0.00"), [150, 225], period, debt).expect("a method");
        assert!(nil.range.is_none());

        let all = overall(&[dcf, multiple, nil]);
        assert_eq!(shown(&all), [Some("891.20"), None, Some("1950.02")]);
        assert_eq!(all.sentence, "Lowest low to highest high of 2 of 3 methods.");
    }
}
