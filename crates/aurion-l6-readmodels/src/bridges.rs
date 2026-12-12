//! `l6.bridges.revenue_bridge`: how revenue moved from a base range of dates to a current one, by
//! the values of one tracking category: volume, mix and price for the values sold in both, new and
//! lost values, revenue without a quantity, and what rounding leaves. Only tagged lines on revenue
//! accounts count, read as `pricing` reads them. Money is exact in minor units and quantities in
//! ten-thousandths; prices have four places and each effect is rounded once to the minor unit, the
//! midpoint away from zero. Nothing is written, posted or drafted.

use aurion_l1_ledger::chart::{book, list_tracking};
use aurion_l1_ledger::period::{FiscalYearView, list_fiscal_years};
use aurion_l1_ledger::{Date, LedgerConnection};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::CommandError;
use aurion_money::{CurrencyCode, Money, MoneyError, add, sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::earnings_quality::places;
use crate::mergers::{minor, product, ratio};
use crate::pricing::{Sums, per_unit, sales, unit_price};
use crate::spend::money;
use crate::unit_economics::{TrackingChoice, UnitEconomicsArgs, chosen, period};

/// A quantity in ten-thousandths times a price in ten-thousandths: 10⁸ to one currency unit.
const SCALE: i128 = 100_000_000;

/// The steps of the bridge, in order: key, name and how it is worked out.
const ROWS: [(&str, &str, &str); 7] = [
    (
        "volume",
        "Volume",
        "(Current − base total quantity) × base average price, products sold in both periods.",
    ),
    (
        "mix",
        "Mix",
        "Per product sold in both periods, (current − base quantity share) × current total \
         quantity × (its base price − base average price), summed.",
    ),
    (
        "price",
        "Price",
        "Per product sold in both periods, (current − base price) × current quantity, summed.",
    ),
    (
        "new",
        "New products",
        "Change in revenue with a quantity of products sold in the current period only.",
    ),
    (
        "lost",
        "Lost products",
        "Change in revenue with a quantity of products sold in the base period only.",
    ),
    (
        "no_quantity",
        "No quantity",
        "Change in revenue without a quantity, and of products sold in neither period.",
    ),
    (
        "rounding",
        "Rounding",
        "What four-place prices and effects rounded to the minor unit leave, so the bridge adds \
         up exactly.",
    ),
];

/// `revenue_bridge`: the base and current ranges of dates, each `YYYY-MM-DD`, and the category,
/// decimal text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BridgeArgs {
    /// The first date of the base range; all four dates absent means the fiscal year to today
    /// against as many days from the start of the year before.
    #[serde(default)]
    pub base_from: Option<String>,
    /// The last date of the base range.
    #[serde(default)]
    pub base_to: Option<String>,
    /// The first date of the current range.
    #[serde(default)]
    pub current_from: Option<String>,
    /// The last date of the current range.
    #[serde(default)]
    pub current_to: Option<String>,
    /// The tracking category; absent means the first by name.
    #[serde(default)]
    pub category_id: Option<String>,
}

/// One step from base revenue to current revenue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BridgeRow {
    /// `volume`, `mix`, `price`, `new`, `lost`, `no_quantity` or `rounding`.
    pub key: String,
    /// The step's name.
    pub name: String,
    /// The step, in the base currency.
    pub amount: String,
    /// How the step is worked out.
    pub formula: String,
}

/// One value of the category in both ranges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BridgeOption {
    /// The tracking value, decimal text.
    pub value_id: String,
    /// Its name.
    pub name: String,
    /// The quantity sold in the base range, four places.
    pub base_quantity: String,
    /// Revenue with a quantity divided by the quantity, four places; null unless the quantity is
    /// above zero.
    pub base_price: Option<String>,
    /// Revenue in the base range, with and without a quantity.
    pub base_revenue: String,
    /// The quantity sold in the current range, four places.
    pub current_quantity: String,
    /// The current price, as the base one.
    pub current_price: Option<String>,
    /// Revenue in the current range.
    pub current_revenue: String,
}

/// The answer of `revenue_bridge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BridgeView {
    /// The first date of the base range.
    pub base_from: String,
    /// The last date of the base range.
    pub base_to: String,
    /// The first date of the current range.
    pub current_from: String,
    /// The last date of the current range.
    pub current_to: String,
    /// The base currency.
    pub currency: String,
    /// Every tracking category, in name order; empty when the vault has none.
    pub categories: Vec<TrackingChoice>,
    /// The category read; null only when none exists.
    pub category_id: Option<String>,
    /// Tagged revenue of the base range.
    pub base_revenue: String,
    /// Tagged revenue of the current range.
    pub current_revenue: String,
    /// Current revenue less base revenue.
    pub movement: String,
    /// The seven steps, which add up to the movement.
    pub rows: Vec<BridgeRow>,
    /// Every value of the category, archived ones too, in name order.
    pub options: Vec<BridgeOption>,
}

/// `left` less `right`; `Overflow` when it does not fit.
fn less(left: i128, right: i128) -> Result<i128, MoneyError> {
    left.checked_sub(right).ok_or(MoneyError::Overflow)
}

/// Base revenue, current revenue and the steps of `pairs` of (base, current) sums, in the order of
/// `ROWS`. A product is sold in a range when its quantity there is above zero.
fn steps(
    pairs: &[(Sums, Sums)],
    currency: CurrencyCode,
) -> Result<(Money, Money, [Money; 7]), MoneyError> {
    let zero = Money { minor: 0, currency };
    let [mut base, mut current, mut rb, mut rc, mut new, mut lost, mut no_quantity] = [zero; 7];
    let (mut qb, mut qc) = (0_i128, 0_i128);
    let mut continuing = Vec::new();
    for &(b, c) in pairs {
        base = add(base, add(b.priced, b.no_quantity)?)?;
        current = add(current, add(c.priced, c.no_quantity)?)?;
        let change = sub(c.priced, b.priced)?;
        match (b.quantity > 0, c.quantity > 0) {
            (true, true) => {
                qb = qb.checked_add(b.quantity).ok_or(MoneyError::Overflow)?;
                qc = qc.checked_add(c.quantity).ok_or(MoneyError::Overflow)?;
                rb = add(rb, b.priced)?;
                rc = add(rc, c.priced)?;
                continuing.push((b, c));
            }
            (false, true) => new = add(new, change)?,
            (true, false) => lost = add(lost, change)?,
            (false, false) => no_quantity = add(no_quantity, change)?,
        }
        no_quantity = add(no_quantity, sub(c.no_quantity, b.no_quantity)?)?;
    }

    let (mut volume, mut mix, mut price) = (0, 0, 0);
    if !continuing.is_empty() {
        let e = 10_i128
            .checked_pow(u32::from(currency.exponent()))
            .ok_or(MoneyError::Overflow)?;
        // The continuing products only, so New and Lost are counted once; `qb` is above zero.
        let average = unit_price(rb, qb)?.unwrap_or_default();
        volume = ratio(product(&[less(qc, qb)?, average, e])?, SCALE)?;
        let (mut shifts, mut rises) = (0_i128, 0_i128);
        for (b, c) in continuing {
            let pb = unit_price(b.priced, b.quantity)?.unwrap_or_default();
            let pc = unit_price(c.priced, c.quantity)?.unwrap_or_default();
            // (share_c − share_b)·Qc = (c.q·Qb − b.q·Qc) / Qb, so the share is never rounded.
            let shift = less(product(&[c.quantity, qb])?, product(&[b.quantity, qc])?)?;
            let weighed = product(&[shift, less(pb, average)?, e])?;
            shifts = shifts.checked_add(weighed).ok_or(MoneyError::Overflow)?;
            let rise = product(&[less(pc, pb)?, c.quantity, e])?;
            rises = rises.checked_add(rise).ok_or(MoneyError::Overflow)?;
        }
        mix = ratio(shifts, product(&[qb, SCALE])?)?;
        price = ratio(rises, SCALE)?;
    }
    let volume = minor(volume, currency)?;
    let mix = minor(mix, currency)?;
    let price = minor(price, currency)?;
    let rounding = sub(sub(sub(sub(rc, rb)?, volume)?, mix)?, price)?;
    Ok((
        base,
        current,
        [volume, mix, price, new, lost, no_quantity, rounding],
    ))
}

/// Base revenue, current revenue and the seven steps of `pairs`, checked to add up.
///
/// # Errors
/// `Other` with the code of a refused sum; `Other("BridgeUnbalanced")` when base revenue and the
/// steps do not make current revenue.
fn bridge(
    pairs: &[(Sums, Sums)],
    currency: CurrencyCode,
) -> Result<(Money, Money, [Money; 7]), CommandError> {
    let (base, current, rows) = steps(pairs, currency).map_err(money)?;
    let mut end = base;
    for row in rows {
        end = add(end, row).map_err(money)?;
    }
    if end != current {
        return Err(CommandError::Other("BridgeUnbalanced".to_owned()));
    }
    Ok((base, current, rows))
}

/// The base and current ranges: all four dates, each pair inside one listed year; or none, the
/// range `unit_economics` reads by default and as many days from the start of the year listed
/// before it, capped at its end, or the same range when none is.
fn ranges(
    args: &BridgeArgs,
    years: &[FiscalYearView],
    today: Date,
) -> Result<[(Date, Date); 2], CommandError> {
    let pair = |from: &Option<String>, to: &Option<String>| UnitEconomicsArgs {
        from: from.clone(),
        to: to.clone(),
        category_id: None,
    };
    match (&args.base_from, &args.base_to, &args.current_from, &args.current_to) {
        (Some(_), Some(_), Some(_), Some(_)) => Ok([
            period(&pair(&args.base_from, &args.base_to), years, today)?,
            period(&pair(&args.current_from, &args.current_to), years, today)?,
        ]),
        (None, None, None, None) => {
            let current = period(&pair(&None, &None), years, today)?;
            let before = years
                .iter()
                .position(|year| year.start <= current.0 && current.1 <= year.end)
                .and_then(|index| index.checked_sub(1))
                .and_then(|index| years.get(index));
            let base = before.map_or(current, |year| {
                let end = year
                    .start
                    .add_days(current.1.days_since(current.0))
                    .map_or(year.end, |end| end.min(year.end));
                (year.start, end)
            });
            Ok([base, current])
        }
        _ => Err(CommandError::ShapeInvalid),
    }
}

/// A value's quantity, price and revenue in one range.
fn figures(sums: Sums) -> Result<(String, Option<String>, String), MoneyError> {
    let price = if sums.quantity > 0 {
        per_unit(sums.priced, sums.quantity)?
    } else {
        None
    };
    let revenue = add(sums.priced, sums.no_quantity)?;
    Ok((places(sums.quantity, 4)?, price, money_text(revenue).text))
}

/// `l6.bridges.revenue_bridge` from the base range of `args` to its current range, or from as
/// many days of the year before to the fiscal year to `today`, by the values of the category of
/// `args`, or the first. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for some dates without the others, a date that does not read, a range out of
/// order or outside one fiscal year, or a category id that is not one; `Other("NotFound")` when no
/// fiscal year is listed for ranges left out, or for an unknown category;
/// `Other("BridgeUnbalanced")` when the steps do not add up; `Other` with the code of a refused
/// sum; kernel errors.
pub fn revenue_bridge(
    ledger: &LedgerConnection,
    args: &BridgeArgs,
    today: Date,
) -> Result<BridgeView, CommandError> {
    let book = book(ledger)?;
    let currency = book.base_currency;
    let years = list_fiscal_years(ledger, book.book_id)?.years;
    let [base, current] = ranges(args, &years, today)?;

    let categories = list_tracking(ledger)?;
    let category = chosen(&categories, args.category_id.as_deref())?;
    let before = sales(ledger, &book, category, base, None)?.values;
    let after = sales(ledger, &book, category, current, None)?.values;
    let values = category.map_or(&[][..], |category| category.values.as_slice());
    let zero = Sums::zero(currency);
    let pairs: Vec<(Sums, Sums)> = values
        .iter()
        .map(|value| {
            let id = &value.value_id;
            (
                before.get(id).copied().unwrap_or(zero),
                after.get(id).copied().unwrap_or(zero),
            )
        })
        .collect();

    let (base_revenue, current_revenue, amounts) = bridge(&pairs, currency)?;
    let rows = ROWS
        .iter()
        .zip(amounts)
        .map(|(&(key, name, formula), amount)| BridgeRow {
            key: key.to_owned(),
            name: name.to_owned(),
            amount: money_text(amount).text,
            formula: formula.to_owned(),
        })
        .collect();
    let mut options = Vec::new();
    for (value, &(b, c)) in values.iter().zip(&pairs) {
        let (base_quantity, base_price, base_revenue) = figures(b).map_err(money)?;
        let (current_quantity, current_price, current_revenue) = figures(c).map_err(money)?;
        options.push(BridgeOption {
            value_id: value.value_id.to_string(),
            name: value.name.clone(),
            base_quantity,
            base_price,
            base_revenue,
            current_quantity,
            current_price,
            current_revenue,
        });
    }
    let movement = sub(current_revenue, base_revenue).map_err(money)?;

    Ok(BridgeView {
        base_from: base.0.to_string(),
        base_to: base.1.to_string(),
        current_from: current.0.to_string(),
        current_to: current.1.to_string(),
        currency: currency.alpha3().to_owned(),
        categories: categories
            .iter()
            .map(|category| TrackingChoice {
                category_id: category.category_id.to_string(),
                name: category.name.clone(),
            })
            .collect(),
        category_id: category.map(|category| category.category_id.to_string()),
        base_revenue: money_text(base_revenue).text,
        current_revenue: money_text(current_revenue).text,
        movement: money_text(movement).text,
        rows,
        options,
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

    fn sold(priced: &str, units: i128, no_quantity: &str) -> Sums {
        Sums {
            priced: gbp(priced),
            no_quantity: gbp(no_quantity),
            quantity: units * 10_000,
            cost: None,
        }
    }

    fn minor_units(pairs: &[(Sums, Sums)]) -> (i64, i64, [i64; 7]) {
        let (base, current, rows) = bridge(pairs, gbp("0.00").currency).expect("a bridge");
        (base.minor, current.minor, rows.map(|row| row.minor))
    }

    #[test]
    fn bridge_figures() {
        let none = sold("0.00", 0, "0.00");
        let pairs = [
            (sold("10.00", 3, "0.00"), sold("10000.00", 3000, "0.00")),
            (sold("20.00", 1, "0.00"), sold("30.00", 1, "0.00")),
            (none, sold("7.00", 2, "0.00")),
            (sold("5.00", 1, "0.00"), none),
            (sold("0.00", 0, "4.00"), sold("0.00", 0, "1.50")),
        ];
        assert_eq!(
            minor_units(&pairs),
            (
                3_900,
                1_003_850,
                [2_247_750, -1_248_752, 1_000, 700, -500, -250, 2]
            )
        );
        // Only new and lost products: nothing continues, so no volume, mix or price.
        assert_eq!(
            minor_units(&pairs[2..4]),
            (500, 700, [0, 0, 0, 700, -500, 0, 0])
        );
    }
}
