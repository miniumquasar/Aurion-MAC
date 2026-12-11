//! Returns and capital structure (v1): the cost of equity, the cost of debt, the tax rate and the
//! Liability accounts that are debt, as a person typed them. The weighted cost of capital, the
//! return on invested capital and the economic profit are worked out here at book values, with
//! the money types and exact integers. It is held beside the books: nothing here posts or drafts.
//! A save adds a version; no version is edited.

use std::collections::BTreeSet;

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::{AccountId, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::posting::{
    DateRange, PeriodSelector, balance_sheet, profit_and_loss, trial_balance,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{Decimal, Money, MoneyError, RoundingMode, RoundingUnit, add, mul, round, sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::{money, presented};
use super::capital::{CapitalResult, two_places};
use super::flux::hundredths;
use super::forecast::{Stored, Table, save_version, shape, stored};
use crate::proposal::{ProposalError, add as add_command, refused};

/// The highest rate: 100.00 percent, in hundredths of a percent.
const MAX_RATE: u64 = 10_000;

/// The most accounts that may be chosen as debt.
const MAX_DEBT_ACCOUNTS: usize = 50;

/// One, in hundredths of a percent.
const WHOLE: i128 = 10_000;

/// The name of the one structure.
const NAME: &str = "Capital structure";

/// What a figure reads when the capital is nil or below.
const UNCOMPUTABLE: &str = "cannot be computed";

/// `save_capital_structure`: the assumptions, as a new version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveCapitalStructureArgs {
    /// The cost of equity, a percent a year from 0 to 100 with up to two decimals.
    pub cost_of_equity: String,
    /// The cost of debt before tax, a percent a year from 0 to 100 with up to two decimals.
    pub cost_of_debt: String,
    /// The tax rate, a percent from 0 to 100 with up to two decimals.
    pub tax_rate: String,
    /// The Liability accounts that are debt, decimal text; at most 50, none twice. Empty means
    /// no debt.
    pub debt_accounts: Vec<String>,
}

/// `capital_structure`: the date the book values are taken at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CapitalStructureArgs {
    /// The date, `YYYY-MM-DD`.
    pub as_at: String,
}

/// `returns_and_eva`: the period, both ends included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReturnsArgs {
    /// The first day, `YYYY-MM-DD`.
    pub from: String,
    /// The last day, `YYYY-MM-DD`, not before `from`. Capital is taken on this day.
    pub to: String,
}

/// The current version of the assumptions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CapitalStructureRecord {
    /// The cost of equity, a percent with two decimals.
    pub cost_of_equity: String,
    /// The cost of debt before tax, a percent with two decimals.
    pub cost_of_debt: String,
    /// The tax rate, a percent with two decimals.
    pub tax_rate: String,
    /// The accounts chosen as debt, in id order.
    pub debt_accounts: Vec<String>,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

/// The answer of `capital_structure`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CapitalStructureView {
    /// The date the book values are taken at.
    pub as_at: String,
    /// The assumptions they are weighed with.
    pub assumptions: CapitalStructureRecord,
    /// The debt.
    pub debt: CapitalResult,
    /// The equity.
    pub equity: CapitalResult,
    /// Debt plus equity.
    pub capital: CapitalResult,
    /// The debt over the capital.
    pub debt_weight: CapitalResult,
    /// 100 percent less the debt weight.
    pub equity_weight: CapitalResult,
    /// The cost of debt less tax.
    pub after_tax_cost_of_debt: CapitalResult,
    /// The weighted average cost of capital.
    pub wacc: CapitalResult,
}

/// The answer of `returns_and_eva`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReturnsView {
    /// The first day.
    pub from: String,
    /// The last day.
    pub to: String,
    /// The days of the period, both ends included.
    pub days: u32,
    /// The capital structure on the last day.
    pub structure: CapitalStructureView,
    /// The profit and loss result of the period.
    pub operating_result: CapitalResult,
    /// The result less tax.
    pub nopat: CapitalResult,
    /// The return on invested capital, for the period.
    pub roic: CapitalResult,
    /// The cost of the capital for the period.
    pub capital_charge: CapitalResult,
    /// NOPAT less the capital charge.
    pub economic_profit: CapitalResult,
}

/// What one version of the assumptions says: each rate a percent with two decimals, the accounts
/// in id order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StructureDefinition {
    cost_of_equity: String,
    cost_of_debt: String,
    tax_rate: String,
    debt_accounts: Vec<String>,
}

const STRUCTURE: Table = Table {
    latest: "SELECT v.structure_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_capital_structure_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_capital_structure_version \
                 WHERE structure_id = v.structure_id) \
             ORDER BY v.structure_id",
    next_id: "SELECT COALESCE(MAX(structure_id), 0) + 1 FROM l5_capital_structure_version",
    insert: "INSERT INTO l5_capital_structure_version \
             (structure_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "capital_structure",
};

/// A rate as typed, written back with two decimals.
pub(super) fn rate_text(text: &str) -> Result<String, ProposalError> {
    match hundredths(text) {
        // A blank rate parses as nil for flux; here it is a missing rate.
        Some(rate) if !text.trim().is_empty() && rate <= MAX_RATE => {
            Ok(two_places(i128::from(rate)))
        }
        _ => Err(LedgerError::ShapeInvalid.into()),
    }
}

/// The cost of equity, the cost of debt and the tax rate, in hundredths of a percent.
fn rates(record: &CapitalStructureRecord) -> Result<[i128; 3], ProposalError> {
    let rate = |text: &str| {
        hundredths(text)
            .map(i128::from)
            .ok_or(LedgerError::ShapeInvalid)
    };
    Ok([
        rate(&record.cost_of_equity)?,
        rate(&record.cost_of_debt)?,
        rate(&record.tax_rate)?,
    ])
}

fn record_of(stored: Stored<StructureDefinition>) -> CapitalStructureRecord {
    let Stored {
        version,
        saved_at,
        definition: d,
        ..
    } = stored;
    CapitalStructureRecord {
        cost_of_equity: d.cost_of_equity,
        cost_of_debt: d.cost_of_debt,
        tax_rate: d.tax_rate,
        debt_accounts: d.debt_accounts,
        version,
        saved_at,
    }
}

/// The current version of the assumptions; `NotFound` when none is saved.
fn current(ledger: &(impl LedgerRead + ?Sized)) -> Result<CapitalStructureRecord, ProposalError> {
    stored(ledger, &STRUCTURE)?
        .into_iter()
        .next()
        .map(record_of)
        .ok_or(ProposalError::NotFound)
}

/// `n` over `d`, the midpoint away from zero. `d` is above zero.
#[must_use]
pub fn rounded(n: i128, d: i128) -> i128 {
    let q = (2 * n.abs() + d) / (2 * d);
    if n < 0 { -q } else { q }
}

/// The yearly cost of the capital in minor units times 10⁸: equity at the cost of equity, and
/// debt at the cost of debt less tax.
fn yearly_cost(debt: Money, equity: Money, [ke, kd, t]: [i128; 3]) -> i128 {
    i128::from(equity.minor) * ke * WHOLE + i128::from(debt.minor) * kd * (WHOLE - t)
}

pub(super) fn figure(value: String, basis: impl Into<String>) -> CapitalResult {
    CapitalResult {
        value,
        basis: basis.into(),
    }
}

fn percent(q: i128) -> String {
    format!("{}%", two_places(q))
}

fn uncomputable() -> CapitalResult {
    figure(UNCOMPUTABLE.to_owned(), "Debt plus equity is nil or below.")
}

/// The capital structure at book values as at a date.
fn structure_view(
    as_at: Date,
    record: CapitalStructureRecord,
    debt: Money,
    equity: Money,
) -> Result<CapitalStructureView, ProposalError> {
    let [ke, kd, t] = rates(&record)?;
    let capital = add(debt, equity).map_err(money)?;
    let after_tax = rounded(kd * (WHOLE - t), WHOLE);
    let at = as_at.to_string();
    let (debt_weight, equity_weight, wacc) = if capital.minor > 0 {
        let c = i128::from(capital.minor);
        let weight = rounded(WHOLE * i128::from(debt.minor), c);
        let wacc = rounded(yearly_cost(debt, equity, [ke, kd, t]), c * WHOLE);
        (
            figure(percent(weight), "Debt over capital."),
            figure(percent(WHOLE - weight), "100.00% less the debt weight."),
            figure(
                percent(wacc),
                format!(
                    "{}% on equity, {}% on debt, book-value weights.",
                    two_places(ke),
                    two_places(after_tax)
                ),
            ),
        )
    } else {
        (uncomputable(), uncomputable(), uncomputable())
    };
    Ok(CapitalStructureView {
        debt: figure(
            money_text(debt).text,
            format!(
                "Book balances at {at} of the accounts chosen as debt; a credit balance is debt."
            ),
        ),
        equity: figure(
            money_text(equity).text,
            format!("Balance-sheet total equity at {at}, current earnings included."),
        ),
        capital: figure(money_text(capital).text, "Debt plus equity at book values."),
        debt_weight,
        equity_weight,
        after_tax_cost_of_debt: figure(
            percent(after_tax),
            format!("{}% less tax at {}%.", two_places(kd), two_places(t)),
        ),
        wacc,
        as_at: at,
        assumptions: record,
    })
}

/// The returns of a period, with the capital at book values on its last day.
fn returns_view(
    from: Date,
    to: Date,
    record: CapitalStructureRecord,
    debt: Money,
    equity: Money,
    result: Money,
) -> Result<ReturnsView, ProposalError> {
    let costs = rates(&record)?;
    let [_, _, t] = costs;
    let n = to.days_since(from) + 1;
    let days = u32::try_from(n).map_err(shape)?;
    let structure = structure_view(to, record, debt, equity)?;
    let capital = add(debt, equity).map_err(money)?;
    let kept = Decimal::new(i64::try_from(WHOLE - t).map_err(shape)?, 4);
    let nopat = round(
        mul(result, kept).map_err(money)?,
        RoundingMode::HalfUp,
        RoundingUnit::MinorUnit,
    )
    .map_err(money)?;
    let (start, end) = (from.to_string(), to.to_string());
    let (roic, capital_charge, economic_profit) = if capital.minor > 0 {
        let c = i128::from(capital.minor);
        let charge = Money {
            minor: i64::try_from(rounded(
                yearly_cost(debt, equity, costs) * i128::from(n),
                365 * WHOLE * WHOLE,
            ))
            .map_err(|_| money(MoneyError::Overflow))?,
            currency: capital.currency,
        };
        (
            figure(
                percent(rounded(WHOLE * i128::from(nopat.minor), c)),
                format!("NOPAT over capital at {end}; {days} days, not annualised."),
            ),
            figure(
                money_text(charge).text,
                format!("Capital at {end} at the unrounded WACC for {days}/365 of a year."),
            ),
            figure(
                money_text(sub(nopat, charge).map_err(money)?).text,
                "NOPAT less the capital charge.",
            ),
        )
    } else {
        (uncomputable(), uncomputable(), uncomputable())
    };
    Ok(ReturnsView {
        operating_result: figure(
            money_text(result).text,
            format!(
                "Profit and loss Result line, {start} to {end}; posted finance costs and tax are in it."
            ),
        ),
        nopat: figure(
            money_text(nopat).text,
            format!(
                "Result less tax at {}%; a loss is reduced alike.",
                two_places(t)
            ),
        ),
        roic,
        capital_charge,
        economic_profit,
        from: start,
        to: end,
        days,
        structure,
    })
}

/// A date as typed.
fn date_of(text: &str) -> Result<Date, ProposalError> {
    text.trim().parse::<Date>().map_err(shape)
}

/// The debt and the equity at book values as at a date. The debt is nil less the balances of the
/// accounts chosen as debt, so a credit balance is debt; the equity is the balance sheet's total
/// equity, current earnings included.
fn book_values(
    ledger: &LedgerConnection,
    record: &CapitalStructureRecord,
    as_at: Date,
) -> Result<(Money, Money), ProposalError> {
    let book = book(ledger)?;
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let range = PeriodSelector::Range(DateRange {
        start: "0001-01-01".parse::<Date>().map_err(shape)?,
        end: as_at,
    });
    let rows = trial_balance(ledger, book.book_id, &range)?.rows;
    let liabilities = list_accounts(
        ledger,
        &ChartFilter {
            account_type: Some(AccountType::Liability),
            ..ChartFilter::default()
        },
    )?;
    let mut debt = zero;
    for text in &record.debt_accounts {
        let account = text.parse::<AccountId>()?;
        // An account retyped since the save is refused, not skipped: skipping would change the
        // figures unseen, and counting it would count an equity balance twice.
        if !liabilities.iter().any(|row| row.account_id == account) {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let balance = rows
            .iter()
            .find(|row| row.account_id == account)
            .map_or(zero, |row| row.balance);
        debt = sub(debt, balance).map_err(money)?;
    }
    let statement = balance_sheet(ledger, book.book_id, as_at)?;
    // An account may have the key of a total as its code, so total equity is read by its place:
    // the statement ends with it and the total of liabilities and equity.
    let [.., equity, _] = statement.lines.as_slice() else {
        return Err(LedgerError::ShapeInvalid.into());
    };
    Ok((debt, presented(equity).map_err(money)?))
}

/// `save_capital_structure`: a new version of the assumptions (version 1 of the first),
/// `MASTER_DATA_CHANGED`. A save equal to the current version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank rate or one that is not a percent from 0 to 100 with up to two
/// decimals, more than 50 accounts, an account id that is not a number or is given twice, or an
/// account that is not a Liability one; `NotFound` for an unknown account. Nothing is written on
/// a refusal.
pub fn save_capital_structure(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveCapitalStructureArgs,
    utc: UtcTimestamp,
) -> Result<CapitalStructureRecord, ProposalError> {
    let cost_of_equity = rate_text(&input.cost_of_equity)?;
    let cost_of_debt = rate_text(&input.cost_of_debt)?;
    let tax_rate = rate_text(&input.tax_rate)?;
    if input.debt_accounts.len() > MAX_DEBT_ACCOUNTS {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let ids = input
        .debt_accounts
        .iter()
        .map(|text| text.parse::<AccountId>())
        .collect::<Result<BTreeSet<_>, _>>()?;
    if ids.len() != input.debt_accounts.len() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let accounts = list_accounts(&*ledger, &ChartFilter::default())?;
    for id in &ids {
        match accounts.iter().find(|account| account.account_id == *id) {
            None => return Err(ProposalError::NotFound),
            Some(account) if account.account_type != AccountType::Liability => {
                return Err(LedgerError::ShapeInvalid.into());
            }
            Some(_) => {}
        }
    }
    let definition = StructureDefinition {
        cost_of_equity,
        cost_of_debt,
        tax_rate,
        debt_accounts: ids.iter().map(ToString::to_string).collect(),
    };
    let all = stored::<StructureDefinition>(&*ledger, &STRUCTURE)?;
    save_version(
        ledger,
        actor,
        utc,
        &STRUCTURE,
        all.first(),
        NAME,
        &definition,
    )?;
    current(&*ledger)
}

/// `capital_structure`: the debt, the equity and the weighted cost of capital as at a date, at
/// book values. Writes nothing.
///
/// # Errors
/// `NotFound` when no assumptions are saved; `ShapeInvalid` for a date that does not parse or a
/// debt account that is no longer a Liability one; kernel errors.
pub fn capital_structure(
    ledger: &LedgerConnection,
    input: &CapitalStructureArgs,
) -> Result<CapitalStructureView, ProposalError> {
    let as_at = date_of(&input.as_at)?;
    let record = current(ledger)?;
    let (debt, equity) = book_values(ledger, &record, as_at)?;
    structure_view(as_at, record, debt, equity)
}

/// `returns_and_eva`: the profit and loss result of a period less tax, set against the capital at
/// book values on its last day and the cost of that capital for the days of the period. Writes
/// nothing.
///
/// # Errors
/// `NotFound` when no assumptions are saved; `ShapeInvalid` for a date that does not parse, a
/// last day before the first or a debt account that is no longer a Liability one; `Overflow` for a charge out of range; kernel errors.
pub fn returns_and_eva(
    ledger: &LedgerConnection,
    input: &ReturnsArgs,
) -> Result<ReturnsView, ProposalError> {
    let from = date_of(&input.from)?;
    let to = date_of(&input.to)?;
    if to < from {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let record = current(ledger)?;
    let (debt, equity) = book_values(ledger, &record, to)?;
    let range = PeriodSelector::Range(DateRange {
        start: from,
        end: to,
    });
    let statement = profit_and_loss(ledger, book(ledger)?.book_id, &range)?;
    // The statement ends with the result.
    let line = statement.lines.last().ok_or(LedgerError::ShapeInvalid)?;
    let result = presented(line).map_err(money)?;
    returns_view(from, to, record, debt, equity, result)
}

fn save_command(
    session: &mut Session,
    arguments: SaveCapitalStructureArgs,
    clock: &dyn Clock,
) -> Result<CapitalStructureRecord, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_capital_structure(ledger, actor, &arguments, utc).map_err(refused)
}

fn structure_command(
    session: &mut Session,
    arguments: CapitalStructureArgs,
    _clock: &dyn Clock,
) -> Result<CapitalStructureView, CommandError> {
    capital_structure(session.connection(), &arguments).map_err(refused)
}

fn returns_command(
    session: &mut Session,
    arguments: ReturnsArgs,
    _clock: &dyn Clock,
) -> Result<ReturnsView, CommandError> {
    returns_and_eva(session.connection(), &arguments).map_err(refused)
}

/// Registers `save_capital_structure`, `capital_structure` and `returns_and_eva` on the L4
/// registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_returns(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveCapitalStructure,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::CapitalStructure,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        structure_command,
    )?;
    add_command(
        commands,
        CommandName::ReturnsAndEva,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        returns_command,
    )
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

    fn day(text: &str) -> Date {
        text.parse().expect("a date")
    }

    #[test]
    fn returns_figures() {
        let record = CapitalStructureRecord {
            cost_of_equity: "12.00".to_owned(),
            cost_of_debt: "6.00".to_owned(),
            tax_rate: "25.00".to_owned(),
            debt_accounts: Vec::new(),
            version: 1,
            saved_at: String::new(),
        };
        let (debt, equity) = (gbp("4000.00"), gbp("6000.00"));
        let year = returns_view(
            day("2030-01-01"),
            day("2030-12-31"),
            record.clone(),
            debt,
            equity,
            gbp("1500.00"),
        )
        .expect("figures");
        let s = &year.structure;
        assert_eq!(
            [
                &s.debt_weight.value,
                &s.equity_weight.value,
                &s.after_tax_cost_of_debt.value,
                &s.wacc.value,
            ],
            ["40.00%", "60.00%", "4.50%", "9.00%"]
        );
        assert_eq!(
            [
                &year.nopat.value,
                &year.roic.value,
                &year.capital_charge.value,
                &year.economic_profit.value,
            ],
            ["1125.00", "11.25%", "900.00", "225.00"]
        );
        let quarter = returns_view(
            day("2030-01-01"),
            day("2030-03-31"),
            record.clone(),
            debt,
            equity,
            gbp("1500.00"),
        )
        .expect("figures");
        assert_eq!(
            [
                &quarter.capital_charge.value,
                &quarter.economic_profit.value
            ],
            ["221.92", "903.08"]
        );
        assert_eq!((rounded(5, 10), rounded(-5, 10)), (1, -1));
        let nil = returns_view(
            day("2030-01-01"),
            day("2030-12-31"),
            record,
            gbp("0.00"),
            gbp("-100.00"),
            gbp("1500.00"),
        )
        .expect("figures");
        for item in [&nil.structure.wacc, &nil.roic, &nil.economic_profit] {
            assert_eq!(item.value, UNCOMPUTABLE);
        }
    }
}
