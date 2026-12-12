//! `l6.pricing.pricing_margins`: revenue, quantity, average price and margin by the values of one
//! tracking category, over a range of dates inside one fiscal year, and the customers of one
//! value. Only tagged lines on Income and Expense accounts of the classes revenue and cost of
//! sales count. A revenue line counts toward the average price only when its posted sales line
//! has a quantity; the rest is No quantity. Money is summed in whole minor units; prices and
//! quantities have four places and percents two, the midpoint away from zero. Nothing is written,
//! posted or drafted.

use std::collections::BTreeMap;

use aurion_l1_ledger::chart::{
    AccountType, Book, ChartFilter, TrackingCategory, TrackingValueId, book, list_accounts,
    list_tracking,
};
use aurion_l1_ledger::period::list_fiscal_years;
use aurion_l1_ledger::posting::{DateRange, DocumentFilter, DocumentType, list_documents};
use aurion_l1_ledger::{Date, LedgerConnection};
use aurion_l2_subledger::documents::{
    document_contact, line_quantities, list_contacts, money_text,
};
use aurion_l2_subledger::ids::ContactId;
use aurion_l4_practice::commands::CommandError;
use aurion_l5_review::matcher::rounded;
use aurion_money::{CurrencyCode, Money, MoneyError, add, sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::earnings_quality::places;
use crate::spend::money;
use crate::unit_economics::{TrackingChoice, UnitEconomicsArgs, bucket, chosen, percent, period};

/// `pricing_margins`: the range of dates, each `YYYY-MM-DD`, the category and the value whose
/// customers are listed, decimal text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PricingArgs {
    /// The first date; absent, with `to`, means the fiscal year to today.
    #[serde(default)]
    pub from: Option<String>,
    /// The last date.
    #[serde(default)]
    pub to: Option<String>,
    /// The tracking category; absent means the first by name.
    #[serde(default)]
    pub category_id: Option<String>,
    /// The value whose customers are listed; absent for none.
    #[serde(default)]
    pub value_id: Option<String>,
}

/// One row: a tracking value, a customer, No customer or Total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PricingRow {
    /// The tracking value or the contact, decimal text; null on Total and No customer.
    pub key: Option<String>,
    /// The value's or contact's name, or "Total" or "No customer".
    pub name: String,
    /// Revenue, as a positive amount when earned.
    pub revenue: String,
    /// The quantity sold, four places; credit notes and reversals take away.
    pub quantity: String,
    /// Revenue of lines with no quantity.
    pub no_quantity: String,
    /// Revenue with a quantity divided by the quantity, four places; null when the quantity is
    /// zero.
    pub average_price: Option<String>,
    /// Cost of sales; null for a customer.
    pub cost_of_sales: Option<String>,
    /// Revenue less cost of sales; null for a customer.
    pub margin: Option<String>,
    /// Margin divided by the quantity, four places; null for a customer or a zero quantity.
    pub margin_per_unit: Option<String>,
}

/// The answer of `pricing_margins`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PricingView {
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
    pub rows: Vec<PricingRow>,
    /// The sum of the rows.
    pub total: PricingRow,
    /// Total revenue with a quantity as a percent of total revenue, two places; null when
    /// revenue is zero.
    pub covered_share: Option<String>,
    /// Total margin as a percent of total revenue, two places; null when revenue is zero.
    pub margin_percent: Option<String>,
    /// The value whose customers are listed; null for none.
    pub value_id: Option<String>,
    /// The customers of that value in name order, then No customer; empty without one.
    pub customers: Vec<PricingRow>,
}

/// The sums of one row; `cost` is absent for a customer.
#[derive(Clone, Copy)]
pub(crate) struct Sums {
    pub(crate) priced: Money,
    pub(crate) no_quantity: Money,
    pub(crate) quantity: i128,
    pub(crate) cost: Option<Money>,
}

impl Sums {
    /// Nothing summed yet, with a cost of nil.
    pub(crate) fn zero(currency: CurrencyCode) -> Sums {
        let zero = Money { minor: 0, currency };
        Sums {
            priced: zero,
            no_quantity: zero,
            quantity: 0,
            cost: Some(zero),
        }
    }
}

/// The sums of a range of dates: by tracking value, in all, and by customer of one value.
pub(crate) struct Sales {
    pub(crate) values: BTreeMap<TrackingValueId, Sums>,
    pub(crate) total: Sums,
    pub(crate) customers: BTreeMap<Option<ContactId>, Sums>,
}

/// A line's quantity with the sign of a sale: a credit (a sale) adds, a debit (a credit note or a
/// reversal) takes away.
fn signed(quantity: i64, amount_minor: i64) -> i128 {
    let quantity = i128::from(quantity);
    if amount_minor > 0 { -quantity } else { quantity }
}

/// `amount` per unit of `quantity` (ten-thousandths), four places, the midpoint away from zero;
/// `None` when the quantity is zero.
pub(crate) fn per_unit(amount: Money, quantity: i128) -> Result<Option<String>, MoneyError> {
    unit_price(amount, quantity)?
        .map(|price| places(price, 4))
        .transpose()
}

/// `amount` per unit of `quantity` (ten-thousandths) in ten-thousandths of the currency unit, the
/// midpoint away from zero; `None` when the quantity is zero.
pub(crate) fn unit_price(amount: Money, quantity: i128) -> Result<Option<i128>, MoneyError> {
    if quantity == 0 {
        return Ok(None);
    }
    let scale = 10_i128
        .checked_pow(u32::from(amount.currency.exponent()))
        .ok_or(MoneyError::Overflow)?;
    let n = i128::from(amount.minor)
        .checked_mul(100_000_000 * quantity.signum())
        .ok_or(MoneyError::Overflow)?;
    let d = quantity
        .checked_abs()
        .and_then(|size| size.checked_mul(scale))
        .ok_or(MoneyError::Overflow)?;
    Ok(Some(rounded(n, d)))
}

/// `left` and `right` added; the cost stays absent when either has none.
fn plus(left: Sums, right: Sums) -> Result<Sums, MoneyError> {
    Ok(Sums {
        priced: add(left.priced, right.priced)?,
        no_quantity: add(left.no_quantity, right.no_quantity)?,
        quantity: left
            .quantity
            .checked_add(right.quantity)
            .ok_or(MoneyError::Overflow)?,
        cost: match (left.cost, right.cost) {
            (Some(left), Some(right)) => Some(add(left, right)?),
            _ => None,
        },
    })
}

/// A row from its sums.
fn row(key: Option<String>, name: &str, sums: Sums) -> Result<PricingRow, MoneyError> {
    let revenue = add(sums.priced, sums.no_quantity)?;
    let margin = sums.cost.map(|cost| sub(revenue, cost)).transpose()?;
    Ok(PricingRow {
        key,
        name: name.to_owned(),
        revenue: money_text(revenue).text,
        quantity: places(sums.quantity, 4)?,
        no_quantity: money_text(sums.no_quantity).text,
        average_price: per_unit(sums.priced, sums.quantity)?,
        cost_of_sales: sums.cost.map(|cost| money_text(cost).text),
        margin: margin.map(|margin| money_text(margin).text),
        margin_per_unit: margin
            .map(|margin| per_unit(margin, sums.quantity))
            .transpose()?
            .flatten(),
    })
}

/// The revenue and cost of sales lines tagged with a value of `category`, from `from` to `to`,
/// summed by value, in all and, for `value_id`, by customer; nothing without a category.
///
/// # Errors
/// `Other` with the code of a refused sum; kernel errors.
pub(crate) fn sales(
    ledger: &LedgerConnection,
    book: &Book,
    category: Option<&TrackingCategory>,
    (from, to): (Date, Date),
    value_id: Option<TrackingValueId>,
) -> Result<Sales, CommandError> {
    let base = book.base_currency;
    let accounts = list_accounts(ledger, &ChartFilter::default())?;
    // Revenue (0) and cost of sales (1) of the profit and loss only.
    let columns: BTreeMap<_, _> = accounts
        .iter()
        .filter(|account| {
            matches!(account.account_type, AccountType::Income | AccountType::Expense)
        })
        .filter_map(|account| Some((account.account_id, bucket(account.analysis_class)?)))
        .filter(|(_, column)| *column < 2)
        .collect();

    let zero = Money {
        minor: 0,
        currency: base,
    };
    let product = Sums::zero(base);
    let customer = Sums { cost: None, ..product };
    let mut total = product;
    let mut tagged: BTreeMap<TrackingValueId, Sums> = BTreeMap::new();
    let mut customers: BTreeMap<_, Sums> = BTreeMap::new();
    if let Some(category) = category {
        let quantities = line_quantities(ledger)?;
        let filter = DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: Some(DateRange {
                start: from,
                end: to,
            }),
        };
        // shortcut: reads every document of the period; sum in SQL if that gets slow.
        for document in list_documents(ledger, &filter)? {
            let header = &document.intent.header;
            if header.document_type == DocumentType::YearEndClose {
                continue;
            }
            for (index, line) in document.intent.lines.iter().enumerate() {
                let Some(column) = columns.get(&line.account_id) else {
                    continue;
                };
                let value = line.tracking.iter().find(|value| {
                    category
                        .values
                        .iter()
                        .any(|known| known.value_id == **value)
                });
                let Some(value) = value else {
                    continue;
                };
                let amount = Money {
                    minor: line.amount_minor,
                    currency: base,
                };
                let mut delta = product;
                if *column == 1 {
                    delta.cost = Some(amount);
                } else {
                    let revenue = sub(zero, amount).map_err(money)?;
                    let index = i64::try_from(index).map_err(|_| CommandError::ShapeInvalid)?;
                    // A reversal keeps the line order of the document it reverses.
                    let quantity = quantities.get(&(document.document_id, index)).or_else(|| {
                        header
                            .reverses_document_id
                            .and_then(|original| quantities.get(&(original, index)))
                    });
                    match quantity {
                        Some(quantity) => {
                            delta.priced = revenue;
                            delta.quantity = signed(*quantity, line.amount_minor);
                        }
                        None => delta.no_quantity = revenue,
                    }
                    if value_id == Some(*value) {
                        let contact = document_contact(ledger, document.document_id)?;
                        let sums = customers.entry(contact).or_insert(customer);
                        *sums = plus(*sums, delta).map_err(money)?;
                    }
                }
                let sums = tagged.entry(*value).or_insert(product);
                *sums = plus(*sums, delta).map_err(money)?;
                total = plus(total, delta).map_err(money)?;
            }
        }
    }
    Ok(Sales {
        values: tagged,
        total,
        customers,
    })
}

/// `l6.pricing.pricing_margins` over the range of `args`, or the fiscal year to `today`, by the
/// values of the category of `args`, or the first, with the customers of the value of `args`.
/// Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for one date without the other, a date that does not read, dates out of order
/// or outside one fiscal year, or a category or value id that is not one; `Other("NotFound")`
/// when no fiscal year is listed for a range left out, for an unknown category, or for a value
/// not in the category; `Other` with the code of a refused sum; kernel errors.
pub fn pricing_margins(
    ledger: &LedgerConnection,
    args: &PricingArgs,
    today: Date,
) -> Result<PricingView, CommandError> {
    let book = book(ledger)?;
    let base = book.base_currency;
    let years = list_fiscal_years(ledger, book.book_id)?.years;
    let dates = UnitEconomicsArgs {
        from: args.from.clone(),
        to: args.to.clone(),
        category_id: None,
    };
    let (from, to) = period(&dates, &years, today)?;

    let categories = list_tracking(ledger)?;
    let category = chosen(&categories, args.category_id.as_deref())?;
    let value_id = args
        .value_id
        .as_deref()
        .map(|text| {
            text.parse::<TrackingValueId>()
                .map_err(|_| CommandError::ShapeInvalid)
        })
        .transpose()?;
    if let Some(wanted) = value_id {
        let known = category
            .is_some_and(|category| category.values.iter().any(|value| value.value_id == wanted));
        if !known {
            return Err(CommandError::Other("NotFound".to_owned()));
        }
    }

    let Sales {
        values: tagged,
        total,
        customers,
    } = sales(ledger, &book, category, (from, to), value_id)?;
    let zero = Money {
        minor: 0,
        currency: base,
    };
    let product = Sums::zero(base);

    let mut rows = Vec::new();
    for value in category.iter().flat_map(|category| &category.values) {
        let sums = tagged.get(&value.value_id).copied().unwrap_or(product);
        rows.push(row(Some(value.value_id.to_string()), &value.name, sums).map_err(money)?);
    }
    let revenue = add(total.priced, total.no_quantity).map_err(money)?;
    let margin = sub(revenue, total.cost.unwrap_or(zero)).map_err(money)?;

    let mut contacts = list_contacts(ledger)?;
    contacts.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then(left.contact_id.cmp(&right.contact_id))
    });
    let mut customer_rows = Vec::new();
    for contact in &contacts {
        if let Some(sums) = customers.get(&Some(contact.contact_id)) {
            let key = Some(contact.contact_id.to_string());
            customer_rows.push(row(key, &contact.name, *sums).map_err(money)?);
        }
    }
    if let Some(sums) = customers.get(&None) {
        customer_rows.push(row(None, "No customer", *sums).map_err(money)?);
    }

    Ok(PricingView {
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
        total: row(None, "Total", total).map_err(money)?,
        covered_share: percent(total.priced, revenue),
        margin_percent: percent(margin, revenue),
        value_id: value_id.map(|value| value.to_string()),
        customers: customer_rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_l2_subledger::documents::quantity_of;
    use aurion_money::MoneyText;

    fn gbp(text: &str) -> Money {
        aurion_money::parse(&MoneyText {
            text: text.to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("an amount")
    }

    fn price(amount: &str, quantity: i128) -> Option<String> {
        per_unit(gbp(amount), quantity).expect("a price")
    }

    #[test]
    fn pricing_figures() {
        assert_eq!(quantity_of("3"), Some(30_000));
        assert_eq!(quantity_of("0.0001"), Some(1));
        assert_eq!(quantity_of(".5"), Some(5_000));
        for refused in ["1.23456", "0", "-1", "1e3", "1_0", ""] {
            assert_eq!(quantity_of(refused), None, "{refused}");
        }

        assert_eq!(price("100.00", 30_000).as_deref(), Some("33.3333"));
        // 0.01 over 8 units is 0.00125: the midpoint goes away from zero.
        assert_eq!(price("0.01", 80_000).as_deref(), Some("0.0013"));
        assert_eq!(price("-0.01", 80_000).as_deref(), Some("-0.0013"));
        assert_eq!(price("100.00", 0), None);

        assert_eq!(signed(30_000, -10_000), 30_000);
        assert_eq!(signed(30_000, 10_000), -30_000);

        let sums = Sums {
            priced: gbp("100.00"),
            no_quantity: gbp("20.00"),
            quantity: 30_000,
            cost: Some(gbp("60.00")),
        };
        let figures = row(None, "A", sums).expect("a row");
        assert_eq!(
            [
                figures.revenue.as_str(),
                figures.quantity.as_str(),
                figures.no_quantity.as_str(),
                figures.average_price.as_deref().unwrap_or("none"),
                figures.cost_of_sales.as_deref().unwrap_or("none"),
                figures.margin.as_deref().unwrap_or("none"),
                figures.margin_per_unit.as_deref().unwrap_or("none"),
            ],
            ["120.00", "3.0000", "20.00", "33.3333", "60.00", "60.00", "20.0000"]
        );
    }
}
