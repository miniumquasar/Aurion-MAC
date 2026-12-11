//! Budgets (v1): one budget per fiscal year, an amount a month for each Income and Expense
//! account, held beside the books. `budget_against_actual` sets it against the profit and loss
//! to the end of a month. Nothing here posts or drafts a document, and no posting is read except
//! through `profit_and_loss`. A save adds a version; no version is edited.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{AccountId, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::period::{FiscalYearView, list_fiscal_years};
use aurion_l1_ledger::posting::{
    BookId, DateRange, LayerTag, PeriodSelector, PresentationSign, StatementLine, profit_and_loss,
    with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{CurrencyCode, Money, MoneyError, MoneyText};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use crate::proposal::{ProposalError, add, digest_of, refused};

/// `save_budget`: the months of one account in the budget of a fiscal year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveBudgetArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// The Income or Expense account, decimal text.
    pub account_id: String,
    /// The amount of each month of the year, in order; blank means nothing budgeted.
    pub months: Vec<String>,
}

/// The answer of `save_budget`: the version that is now current.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BudgetSavedView {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// The current version, from 1; 0 when no budget is saved.
    pub version: u32,
    /// When that version was saved; empty when none is.
    pub saved_at: String,
}

/// `budget_against_actual`: the year, and the month the figures run through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BudgetAgainstActualArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// A label of `months`; absent means the month of today, kept inside the year.
    #[serde(default)]
    pub through: Option<String>,
}

/// Whether a variance is good news.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BudgetVerdict {
    /// More income or result than budgeted, or less expense.
    Favourable,
    /// Less income or result than budgeted, or more expense.
    Adverse,
    /// The actual equals the budget.
    OnBudget,
}

/// A budget set against an actual. Income, expenses and a profit are positive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BudgetFigures {
    /// The budget from the start of the year through the month.
    pub budget: String,
    /// The actual of the same dates.
    pub actual: String,
    /// The actual less the budget.
    pub variance: String,
    /// The variance as a percentage of the budget, two decimals; absent for a zero budget.
    pub variance_percent: Option<String>,
    /// Whether the variance is good news.
    pub verdict: BudgetVerdict,
}

/// One account of the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BudgetRow {
    /// The account, decimal text.
    pub account_id: String,
    /// Its code.
    pub code: String,
    /// Its name.
    pub name: String,
    /// Whether it is an Income account; otherwise an Expense account.
    pub income: bool,
    /// Its budget of each month of the year, in order.
    pub months: Vec<String>,
    /// Its figures through the month.
    pub figures: BudgetFigures,
}

/// The answer of `budget_against_actual`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BudgetReportView {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// The version of the budget; 0 when none is saved.
    pub version: u32,
    /// The months of the year, each `YYYY-MM`.
    pub months: Vec<String>,
    /// The month the figures run through, one of `months`.
    pub through: String,
    /// The Income accounts, then the Expense accounts, each by code.
    pub rows: Vec<BudgetRow>,
    /// The total of the Income rows.
    pub income: BudgetFigures,
    /// The total of the Expense rows.
    pub expenses: BudgetFigures,
    /// Income less expenses.
    pub result: BudgetFigures,
}

/// One account of a stored budget version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredLine {
    account_id: String,
    months: Vec<String>,
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

pub(super) fn money(error: MoneyError) -> ProposalError {
    ProposalError::Ledger(LedgerError::Money(error))
}

pub(super) fn amount_of(text: &str, currency: CurrencyCode) -> Result<Money, ProposalError> {
    aurion_money::parse(&MoneyText {
        text: text.to_owned(),
        currency: currency.alpha3().to_owned(),
    })
    .map_err(money)
}

/// The calendar months of a year, each clipped to it, as its first and last date.
pub(super) fn months_of(start: Date, end: Date) -> Vec<(Date, Date)> {
    let mut months = Vec::new();
    let mut first = start;
    while first <= end {
        let last = first.month_end().min(end);
        months.push((first, last));
        match last.add_days(1) {
            Some(next) => first = next,
            None => break,
        }
    }
    months
}

/// Whether the report can add a budget up: while the sizes of its amounts sum to no more than
/// half the range, every sum the report makes stays in range, with room for actual less budget.
fn addable(lines: &[StoredLine], currency: CurrencyCode) -> Result<bool, ProposalError> {
    let mut size: u128 = 0;
    for text in lines.iter().flat_map(|line| &line.months) {
        size += u128::from(amount_of(text, currency)?.minor.unsigned_abs());
    }
    Ok(size <= u128::from(i64::MAX.unsigned_abs()) / 2)
}

/// The sum of the months up to and including `through`.
fn to_date(months: &[Money], through: usize) -> Result<Money, MoneyError> {
    let mut taken = months.iter().take(through.saturating_add(1)).copied();
    let first = taken.next().ok_or(MoneyError::InvalidAmount)?;
    taken.try_fold(first, aurion_money::add)
}

/// A statement line in presentation sign: income, expenses and a profit positive.
pub(super) fn presented(line: &StatementLine) -> Result<Money, MoneyError> {
    match line.presentation_sign {
        PresentationSign::Negated => aurion_money::sub(
            Money {
                minor: 0,
                currency: line.amount.currency,
            },
            line.amount,
        ),
        PresentationSign::AsIs => Ok(line.amount),
    }
}

/// The size of a part as a percentage of the size of a whole, in hundredths, the midpoint away
/// from zero; `None` for a zero whole.
pub(super) fn share_hundredths(part_minor: i64, whole_minor: i64) -> Option<u128> {
    if whole_minor == 0 {
        return None;
    }
    let part = u128::from(part_minor.unsigned_abs());
    let whole = u128::from(whole_minor.unsigned_abs());
    Some((part * 20_000 + whole) / (2 * whole))
}

/// The variance as a percentage of the budget, in hundredths, the midpoint away from zero.
pub(super) fn percent_text(variance_minor: i64, budget_minor: i64) -> Option<String> {
    let q = share_hundredths(variance_minor, budget_minor)?;
    let sign = if variance_minor < 0 && q != 0 { "-" } else { "" };
    Some(format!("{sign}{}.{:02}", q / 100, q % 100))
}

fn figures(income_like: bool, budget: Money, actual: Money) -> Result<BudgetFigures, MoneyError> {
    let variance = aurion_money::sub(actual, budget)?;
    let verdict = if variance.minor == 0 {
        BudgetVerdict::OnBudget
    } else if (variance.minor > 0) == income_like {
        BudgetVerdict::Favourable
    } else {
        BudgetVerdict::Adverse
    };
    Ok(BudgetFigures {
        budget: money_text(budget).text,
        actual: money_text(actual).text,
        variance: money_text(variance).text,
        variance_percent: percent_text(variance.minor, budget.minor),
        verdict,
    })
}

pub(super) fn year_of(
    ledger: &(impl LedgerRead + ?Sized),
    book: BookId,
    text: &str,
) -> Result<(i64, FiscalYearView), ProposalError> {
    let wanted = text.parse::<i64>().map_err(shape)?;
    list_fiscal_years(ledger, book)?
        .years
        .into_iter()
        .find(|year| year.fiscal_year_id.to_string() == wanted.to_string())
        .map(|year| (wanted, year))
        .ok_or(ProposalError::NotFound)
}

/// The current budget version of a year: its number, when it was saved and its lines.
fn current(
    ledger: &(impl LedgerRead + ?Sized),
    year: i64,
) -> Result<Option<(u32, String, Vec<StoredLine>)>, ProposalError> {
    let row = ledger
        .read_sql()
        .query_row(
            "SELECT version, saved_at, lines FROM l5_budget_version \
             WHERE fiscal_year_id = ?1 ORDER BY version DESC LIMIT 1",
            [year],
            |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    row.map(|(version, saved_at, lines)| {
        Ok((
            version,
            saved_at,
            serde_json::from_str(&lines).map_err(shape)?,
        ))
    })
    .transpose()
}

/// `save_budget`: replaces the months of one account in the budget of a fiscal year, as a new
/// version; the other accounts carry over. `MASTER_DATA_CHANGED`. A save that changes nothing
/// writes nothing and returns the current version.
///
/// # Errors
/// `NotFound` for an unknown fiscal year, or an account that is unknown or neither Income nor
/// Expense; `ShapeInvalid` for an id that is not a number, or a count of months that is not the
/// year's; the money error of an amount that does not parse in the book's base currency, and
/// `Overflow` for a budget too large for the report to add up. Nothing is written on a refusal.
pub fn save_budget(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveBudgetArgs,
    utc: UtcTimestamp,
) -> Result<BudgetSavedView, ProposalError> {
    let book = book(&*ledger)?;
    let (year_id, year) = year_of(&*ledger, book.book_id, &input.fiscal_year_id)?;
    let account = input.account_id.parse::<AccountId>().map_err(shape)?.to_string();
    let account_key = account.parse::<i64>().map_err(shape)?;
    if input.months.len() != months_of(year.start, year.end).len() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let budgetable = list_accounts(&*ledger, &ChartFilter::default())?
        .iter()
        .any(|candidate| {
            candidate.account_id.to_string() == account
                && matches!(
                    candidate.account_type,
                    AccountType::Income | AccountType::Expense
                )
        });
    if !budgetable {
        return Err(ProposalError::NotFound);
    }
    let mut months = Vec::with_capacity(input.months.len());
    let mut all_zero = true;
    for text in &input.months {
        let amount = match text.trim() {
            "" => Money {
                minor: 0,
                currency: book.base_currency,
            },
            typed => amount_of(typed, book.base_currency)?,
        };
        all_zero &= amount.minor == 0;
        months.push(money_text(amount).text);
    }

    let (version, saved_at, before) = current(&*ledger, year_id)?.unwrap_or_default();
    // Keyed on the number of the id, so the stored lines are in account-id order.
    let mut lines: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for line in &before {
        lines.insert(
            line.account_id.parse::<i64>().map_err(shape)?,
            line.months.clone(),
        );
    }
    if all_zero {
        lines.remove(&account_key);
    } else {
        lines.insert(account_key, months);
    }
    let after: Vec<StoredLine> = lines
        .into_iter()
        .map(|(account_id, months)| StoredLine {
            account_id: account_id.to_string(),
            months,
        })
        .collect();
    if after == before {
        return Ok(BudgetSavedView {
            fiscal_year_id: year_id.to_string(),
            version,
            saved_at,
        });
    }
    // Versions are insert-only: a budget the report cannot read back is refused here.
    if !addable(&after, book.base_currency)? {
        return Err(money(MoneyError::Overflow));
    }
    let text = serde_json::to_string(&after).map_err(shape)?;
    let saved_at = utc.to_string();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let version: u32 = unit.sql().query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM l5_budget_version WHERE fiscal_year_id = ?1",
            [year_id],
            |row| row.get(0),
        )?;
        unit.sql().execute(
            "INSERT INTO l5_budget_version (fiscal_year_id, version, lines, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                year_id,
                version,
                text,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let payload = json!({
            "before": digest_of(&json!(before)),
            "after": digest_of(&json!(after)),
        });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("budget:{year_id}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(BudgetSavedView {
            fiscal_year_id: year_id.to_string(),
            version,
            saved_at: saved_at.clone(),
        })
    })
}

/// `budget_against_actual`: the current budget of a fiscal year against the profit and loss, from
/// the start of the year through a month. A row for each Income, then each Expense account that
/// is active or has a budget or an actual. Writes nothing.
///
/// # Errors
/// `NotFound` for an unknown fiscal year; `ShapeInvalid` for an id that is not a number or a
/// `through` that is not a month of the year; kernel errors.
pub fn budget_against_actual(
    ledger: &LedgerConnection,
    input: &BudgetAgainstActualArgs,
    today: Date,
) -> Result<BudgetReportView, ProposalError> {
    let book = book(ledger)?;
    let (year_id, year) = year_of(ledger, book.book_id, &input.fiscal_year_id)?;
    let months = months_of(year.start, year.end);
    let labels: Vec<String> = months
        .iter()
        .map(|(first, _)| first.to_string().chars().take(7).collect())
        .collect();
    let through = match &input.through {
        Some(wanted) => labels
            .iter()
            .position(|label| label == wanted)
            .ok_or(LedgerError::ShapeInvalid)?,
        None => months
            .iter()
            .position(|(_, last)| today <= *last)
            .unwrap_or(months.len().saturating_sub(1)),
    };
    let (Some((_, end)), Some(through_label)) = (months.get(through), labels.get(through)) else {
        return Err(LedgerError::ShapeInvalid.into());
    };
    let range = DateRange {
        start: year.start,
        end: *end,
    };
    let statement = profit_and_loss(ledger, book.book_id, &PeriodSelector::Range(range))?;
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let (version, _, stored) = current(ledger, year_id)?.unwrap_or_default();
    let accounts = list_accounts(ledger, &ChartFilter::default())?;
    // An account may have the key of a total as its code, so the totals are read by their place:
    // the statement ends with the expense total and the result, and the income total is the last
    // line of its key, or the first when the account of that code is an Expense one, listed
    // after it. Only the account lines go into the map.
    let [sections @ .., expense_total, result_total] = statement.lines.as_slice() else {
        return Err(LedgerError::ShapeInvalid.into());
    };
    let mut keyed = sections
        .iter()
        .filter(|line| line.cell.row_key == "total.income");
    let expense_coded = accounts.iter().any(|account| {
        account.account_type == AccountType::Expense && account.code == "total.income"
    });
    let income_total = if expense_coded {
        keyed.next()
    } else {
        keyed.next_back()
    }
    .ok_or(LedgerError::ShapeInvalid)?;
    let mut actuals: BTreeMap<&str, Money> = BTreeMap::new();
    for line in sections
        .iter()
        .filter(|line| !std::ptr::eq(*line, income_total))
    {
        actuals.insert(line.cell.row_key.as_str(), presented(line).map_err(money)?);
    }
    let actual = |code: &str| actuals.get(code).copied().unwrap_or(zero);

    let mut rows = Vec::new();
    // The rows of one account type, by code; returns the total of their budgets.
    let mut section = |account_type: AccountType| -> Result<Money, ProposalError> {
        let income = account_type == AccountType::Income;
        let mut total = zero;
        for account in accounts.iter().filter(|a| a.account_type == account_type) {
            let account_id = account.account_id.to_string();
            let line = stored.iter().find(|line| line.account_id == account_id);
            if !account.active && line.is_none() && !actuals.contains_key(account.code.as_str()) {
                continue;
            }
            let amounts: Vec<Money> = match line {
                Some(line) => line
                    .months
                    .iter()
                    .map(|text| amount_of(text, book.base_currency))
                    .collect::<Result<_, _>>()?,
                None => vec![zero; months.len()],
            };
            let budget = to_date(&amounts, through).map_err(money)?;
            total = aurion_money::add(total, budget).map_err(money)?;
            rows.push(BudgetRow {
                account_id,
                code: account.code.clone(),
                name: account.name.clone(),
                income,
                months: amounts
                    .iter()
                    .map(|amount| money_text(*amount).text)
                    .collect(),
                figures: figures(income, budget, actual(&account.code)).map_err(money)?,
            });
        }
        Ok(total)
    };
    let income = section(AccountType::Income)?;
    let expenses = section(AccountType::Expense)?;
    let result = aurion_money::sub(income, expenses).map_err(money)?;
    Ok(BudgetReportView {
        fiscal_year_id: year_id.to_string(),
        version,
        through: through_label.clone(),
        months: labels,
        rows,
        income: figures(true, income, presented(income_total).map_err(money)?).map_err(money)?,
        expenses: figures(false, expenses, presented(expense_total).map_err(money)?)
            .map_err(money)?,
        result: figures(true, result, presented(result_total).map_err(money)?).map_err(money)?,
    })
}

fn save_command(
    session: &mut Session,
    arguments: SaveBudgetArgs,
    clock: &dyn Clock,
) -> Result<BudgetSavedView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_budget(ledger, actor, &arguments, utc).map_err(refused)
}

fn report_command(
    session: &mut Session,
    arguments: BudgetAgainstActualArgs,
    clock: &dyn Clock,
) -> Result<BudgetReportView, CommandError> {
    budget_against_actual(session.connection(), &arguments, clock.now().date()).map_err(refused)
}

/// Registers the two budget commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_budgets(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::SaveBudget,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add(
        commands,
        CommandName::BudgetAgainstActual,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        report_command,
    )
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

    #[test]
    fn budget_figures_give_variance_percent_and_verdict() {
        let income = figures(true, gbp("1000.00"), gbp("1125.00")).expect("figures");
        assert_eq!(income.variance, "125.00");
        assert_eq!(income.variance_percent.as_deref(), Some("12.50"));
        assert_eq!(income.verdict, BudgetVerdict::Favourable);
        let expenses = figures(false, gbp("1000.00"), gbp("1125.00")).expect("figures");
        assert_eq!(expenses.verdict, BudgetVerdict::Adverse);
        let unbudgeted = figures(true, gbp("0.00"), gbp("5.00")).expect("figures");
        assert_eq!(unbudgeted.variance_percent, None);
        let under = figures(false, gbp("3.00"), gbp("2.00")).expect("figures");
        assert_eq!(under.variance_percent.as_deref(), Some("-33.33"));
        let equal = figures(true, gbp("7.00"), gbp("7.00")).expect("figures");
        assert_eq!(equal.verdict, BudgetVerdict::OnBudget);

        let months = months_of(
            "2027-04-06".parse().expect("a date"),
            "2028-04-05".parse().expect("a date"),
        );
        assert_eq!(months.len(), 13);

        // Half the range is the most the report can add up; a penny more is refused at save.
        let line = |month: &str| StoredLine {
            account_id: "1".to_owned(),
            months: vec![month.to_owned()],
        };
        let half = line("46116860184273879.03");
        let currency = gbp("0.00").currency;
        assert!(addable(std::slice::from_ref(&half), currency).expect("amounts"));
        assert!(!addable(&[half, line("-0.01")], currency).expect("amounts"));
        assert_eq!(
            months.first().map(|(_, last)| last.to_string()).as_deref(),
            Some("2027-04-30")
        );
    }
}
