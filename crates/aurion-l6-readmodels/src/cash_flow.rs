//! `l6.cash_flow.cash_flow`: the cash flow statement of a period, by the indirect method. It starts
//! at the result of the profit-and-loss query and adds the movement of every account that is not
//! cash, taken from the trial balance and placed by the account's type, its `ControlBank` flag and
//! its neutral analysis class. The net change is checked against the cash balances at both ends.
//! Every figure is a sum of whole minor units; nothing is rounded and nothing is written.

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::chart::{
    Account, AccountFlag, AccountId, AccountType, AnalysisClass, ChartFilter, book, list_accounts,
};
use aurion_l1_ledger::posting::{
    DateRange, PeriodSelector, TrialBalanceRow, profit_and_loss, trial_balance,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError};
use aurion_l2_subledger::documents::money_text;
use aurion_money::{Money, MoneyError, add, sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The three sections of the statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CashFlowSection {
    /// The result and the movement of working capital.
    Operating,
    /// The movement of non-current assets.
    Investing,
    /// The movement of non-current liabilities and equity.
    Financing,
}

/// Whether the net change explains the movement of cash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CashFlowCheck {
    /// Opening cash and the net change give closing cash.
    Pass,
    /// They do not.
    Fail,
}

/// One row of a section: the movement of one account, as cash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CashFlowRow {
    /// The account code, or `year_end_transfer`.
    pub row_key: String,
    /// The account name.
    pub label: String,
    /// The cash effect; an outflow has a leading `-`.
    pub amount: String,
}

/// One section with its total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CashFlowGroup {
    /// The section.
    pub section: CashFlowSection,
    /// Its rows, in code order.
    pub rows: Vec<CashFlowRow>,
    /// The net cash of the section; Operating includes the result.
    pub total: String,
}

/// The cash flow statement of a period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CashFlowReport {
    /// The first date.
    pub from: String,
    /// The last date.
    pub to: String,
    /// The base currency.
    pub currency: String,
    /// The result for the period; a profit is positive.
    pub result: String,
    /// Always three, in the order of [`CashFlowSection`].
    pub sections: Vec<CashFlowGroup>,
    /// The sum of the three section totals.
    pub net_change: String,
    /// Cash on the day before `from`.
    pub opening_cash: String,
    /// Cash at `to`.
    pub closing_cash: String,
    /// Opening cash plus the net change, less closing cash.
    pub difference: String,
    /// `pass` when the difference is zero.
    pub check: CashFlowCheck,
}

/// Why a cash flow statement was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CashFlowError {
    /// `to` is before `from`.
    PeriodInvalid,
    /// The kernel refused a query or a sum.
    Ledger(LedgerError),
}

impl CashFlowError {
    /// The error name.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Self::PeriodInvalid => "PeriodInvalid".to_owned(),
            Self::Ledger(error) => error.code().to_owned(),
        }
    }
}

impl From<LedgerError> for CashFlowError {
    fn from(error: LedgerError) -> Self {
        Self::Ledger(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    Cash,
    Result,
    Flow(CashFlowSection),
}

struct Movement {
    placement: Placement,
    code: String,
    name: String,
    amount: Money,
}

fn placement_of(
    account_type: AccountType,
    flags: &BTreeSet<AccountFlag>,
    class: Option<AnalysisClass>,
) -> Placement {
    if matches!(account_type, AccountType::Income | AccountType::Expense) {
        Placement::Result
    } else if flags.contains(&AccountFlag::ControlBank) || class == Some(AnalysisClass::Cash) {
        Placement::Cash
    } else if class == Some(AnalysisClass::NonCurrentAssets) {
        Placement::Flow(CashFlowSection::Investing)
    } else if matches!(
        class,
        Some(AnalysisClass::NonCurrentLiabilities | AnalysisClass::Equity)
    ) || (class.is_none() && account_type == AccountType::Equity)
    {
        Placement::Flow(CashFlowSection::Financing)
    } else {
        Placement::Flow(CashFlowSection::Operating)
    }
}

fn assemble(
    from: Date,
    to: Date,
    result_amount: Money,
    movements: &[Movement],
    opening_cash: Money,
    closing_cash: Money,
) -> Result<CashFlowReport, MoneyError> {
    let zero = Money {
        minor: 0,
        currency: result_amount.currency,
    };
    let neg = |amount: Money| sub(zero, amount);
    let text = |amount: Money| money_text(amount).text;
    // A credit balance is negative in the ledger, and a credit is cash in.
    let result = neg(result_amount)?;
    let mut posted_result = zero;
    for movement in movements {
        if movement.placement == Placement::Result {
            posted_result = add(posted_result, movement.amount)?;
        }
    }
    // The profit and loss leaves a year-end close out; the trial balance does not.
    let transfer = sub(posted_result, result_amount)?;
    let mut sections = Vec::new();
    let mut net_change = zero;
    for section in [
        CashFlowSection::Operating,
        CashFlowSection::Investing,
        CashFlowSection::Financing,
    ] {
        let mut total = if section == CashFlowSection::Operating {
            result
        } else {
            zero
        };
        let mut rows = Vec::new();
        for movement in movements {
            if movement.placement == Placement::Flow(section) && movement.amount.minor != 0 {
                let amount = neg(movement.amount)?;
                total = add(total, amount)?;
                rows.push(CashFlowRow {
                    row_key: movement.code.clone(),
                    label: movement.name.clone(),
                    amount: text(amount),
                });
            }
        }
        if section == CashFlowSection::Financing && transfer.minor != 0 {
            let amount = neg(transfer)?;
            total = add(total, amount)?;
            rows.push(CashFlowRow {
                row_key: "year_end_transfer".to_owned(),
                label: "Year-end transfer of the result".to_owned(),
                amount: text(amount),
            });
        }
        net_change = add(net_change, total)?;
        sections.push(CashFlowGroup {
            section,
            rows,
            total: text(total),
        });
    }
    let difference = sub(add(opening_cash, net_change)?, closing_cash)?;
    Ok(CashFlowReport {
        from: from.to_string(),
        to: to.to_string(),
        currency: zero.currency.alpha3().to_owned(),
        result: text(result),
        sections,
        net_change: text(net_change),
        opening_cash: text(opening_cash),
        closing_cash: text(closing_cash),
        difference: text(difference),
        check: if difference.minor == 0 {
            CashFlowCheck::Pass
        } else {
            CashFlowCheck::Fail
        },
    })
}

fn accounts_by_id(ledger: &LedgerConnection) -> Result<BTreeMap<AccountId, Account>, LedgerError> {
    Ok(list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .map(|account| (account.account_id, account))
        .collect())
}

fn account_of<'a>(
    accounts: &'a BTreeMap<AccountId, Account>,
    row: &TrialBalanceRow,
) -> Result<(&'a Account, Placement), LedgerError> {
    accounts
        .get(&row.account_id)
        .map(|account| {
            let placement =
                placement_of(account.account_type, &account.flags, account.analysis_class);
            (account, placement)
        })
        .ok_or(LedgerError::NotFound)
}

/// The cash at the end of `date`: the balances from the first day to `date` of the accounts placed
/// as cash (the `ControlBank` flag or the Cash class), in the base currency.
pub(crate) fn cash_at(ledger: &LedgerConnection, date: Date) -> Result<Money, LedgerError> {
    let book = book(ledger)?;
    let first: Date = "0001-01-01"
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)?;
    let range = PeriodSelector::Range(DateRange {
        start: first,
        end: date,
    });
    let rows = trial_balance(ledger, book.book_id, &range)?.rows;
    let accounts = accounts_by_id(ledger)?;
    let mut total = Money {
        minor: 0,
        currency: book.base_currency,
    };
    for row in &rows {
        if account_of(&accounts, row)?.1 == Placement::Cash {
            total = add(total, row.balance)?;
        }
    }
    Ok(total)
}

/// `l6.cash_flow.cash_flow`: the cash flow statement from `from` to `to`, both included.
///
/// # Errors
/// `PeriodInvalid` when `to` is before `from`; kernel errors.
pub fn cash_flow(
    ledger: &LedgerConnection,
    from: Date,
    to: Date,
) -> Result<CashFlowReport, CashFlowError> {
    if to < from {
        return Err(CashFlowError::PeriodInvalid);
    }
    let book = book(ledger)?;
    let range = |start: Date, end: Date| PeriodSelector::Range(DateRange { start, end });
    let statement = profit_and_loss(ledger, book.book_id, &range(from, to))?;
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let result_amount = statement
        .lines
        .iter()
        .find(|line| line.cell.row_key == "result")
        .map_or(zero, |line| line.amount);
    let period = trial_balance(ledger, book.book_id, &range(from, to))?;
    let accounts = accounts_by_id(ledger)?;
    let mut movements = Vec::new();
    for row in &period.rows {
        let (account, placement) = account_of(&accounts, row)?;
        movements.push(Movement {
            placement,
            code: account.code.clone(),
            name: account.name.clone(),
            amount: row.balance,
        });
    }
    let opening_cash = match from.add_days(-1) {
        Some(day) => cash_at(ledger, day)?,
        None => zero,
    };
    let closing_cash = cash_at(ledger, to)?;
    Ok(assemble(
        from,
        to,
        result_amount,
        &movements,
        opening_cash,
        closing_cash,
    )
    .map_err(LedgerError::from)?)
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

    fn movement(placement: Placement, code: &str, amount: &str) -> Movement {
        Movement {
            placement,
            code: code.to_owned(),
            name: code.to_owned(),
            amount: gbp(amount),
        }
    }

    fn report(movements: &[Movement], closing: &str) -> CashFlowReport {
        let day = |text: &str| text.parse::<Date>().expect("a date");
        assemble(
            day("2026-01-01"),
            day("2026-12-31"),
            gbp("-1000.00"),
            movements,
            gbp("100.00"),
            gbp(closing),
        )
        .expect("a report")
    }

    #[test]
    fn cash_flow_reconciles() {
        use CashFlowSection::{Financing, Investing, Operating};
        let open = |sales: &str| {
            vec![
                movement(Placement::Flow(Operating), "receivables", "300.00"),
                movement(Placement::Flow(Operating), "payables", "-200.00"),
                movement(Placement::Flow(Investing), "van", "5000.00"),
                movement(Placement::Flow(Financing), "loan", "-4500.00"),
                movement(Placement::Result, "sales", sales),
            ]
        };
        let totals = |report: &CashFlowReport| {
            report
                .sections
                .iter()
                .map(|group| group.total.clone())
                .collect::<Vec<_>>()
        };

        let plain = report(&open("-1000.00"), "500.00");
        assert_eq!(plain.result, "1000.00");
        assert_eq!(totals(&plain), ["900.00", "-5000.00", "4500.00"]);
        assert_eq!(plain.net_change, "400.00");
        assert_eq!(plain.difference, "0.00");
        assert_eq!(plain.check, CashFlowCheck::Pass);

        let mut closed = open("0.00");
        closed.push(movement(
            Placement::Flow(Financing),
            "retained",
            "-1000.00",
        ));
        let closed = report(&closed, "500.00");
        let transfer = closed.sections[2].rows.last().expect("a row");
        assert_eq!(transfer.row_key, "year_end_transfer");
        assert_eq!(transfer.amount, "-1000.00");
        assert_eq!(totals(&closed), ["900.00", "-5000.00", "4500.00"]);
        assert_eq!(closed.check, CashFlowCheck::Pass);

        let off = report(&open("-1000.00"), "500.01");
        assert_eq!(off.difference, "-0.01");
        assert_eq!(off.check, CashFlowCheck::Fail);

        let bank = BTreeSet::from([AccountFlag::ControlBank]);
        let none = BTreeSet::new();
        assert_eq!(
            placement_of(AccountType::Liability, &bank, None),
            Placement::Cash
        );
        assert_eq!(
            placement_of(AccountType::Equity, &none, None),
            Placement::Flow(Financing)
        );
        assert_eq!(
            placement_of(AccountType::Asset, &none, None),
            Placement::Flow(Operating)
        );
    }
}
