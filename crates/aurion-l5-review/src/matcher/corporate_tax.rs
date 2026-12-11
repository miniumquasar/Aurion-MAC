//! Corporate tax computation (v1): a working paper for a person to file. The rate, the tax
//! accounts and the adjustments are the preparer's; AURION holds no rate and files nothing. The
//! profit, the taxable profit, the tax and what is already provided are worked out here with the
//! money types. A save adds a version; no version is edited. `prepare_tax_journal` makes at most
//! one manual journal draft a version, for a person to post; nothing here posts.

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::{
    Account, AccountFlag, AccountId, AccountType, ChartFilter, book, list_accounts,
};
use aurion_l1_ledger::journal::{self, LineInput, ManualJournalInput};
use aurion_l1_ledger::posting::{
    DateRange, DocumentDates, LayerTag, PeriodSelector, profit_and_loss, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{Money, MoneyError, add, sub};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::{amount_of, money, presented, year_of};
use super::capital::CapitalResult;
use super::flux::{amounts, hundredths};
use super::forecast::{Stored, Table, capped, save_version, scaled, shape, stored};
use super::recurring::past_today;
use super::returns::{figure, rate_text};
use crate::proposal::{ProposalError, add as add_command, refused};

/// The most adjustments a computation may have.
const MAX_ADJUSTMENTS: usize = 50;

/// Whether an adjustment adds to the profit or takes from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TaxDirection {
    /// Added back to the profit, as an expense the tax does not allow.
    AddBack,
    /// Deducted from the profit, as income not taxed or an allowance.
    Deduct,
}

/// One adjustment, as the preparer typed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TaxAdjustment {
    /// What it is.
    pub description: String,
    /// Added back or deducted.
    pub direction: TaxDirection,
    /// The amount, above nil, in the book's base currency.
    pub amount: String,
    /// Why, as the preparer gives it.
    pub reason: String,
}

/// `save_tax_computation`: a year's computation, as a new version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveTaxComputationArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// The tax rate, a percent from 0 to 100 with up to two decimals.
    pub tax_rate: String,
    /// The Expense account the tax charge goes to, decimal text.
    pub tax_expense_account_id: String,
    /// The Liability account the tax owed goes to, decimal text.
    pub tax_liability_account_id: String,
    /// At most 50 adjustments.
    pub adjustments: Vec<TaxAdjustment>,
}

/// `tax_computation`: the year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TaxComputationArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
}

/// `prepare_tax_journal`: the year, and whether to write nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PrepareTaxJournalArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// Report what would be drafted and write nothing.
    pub dry_run: bool,
}

/// The answer of `save_tax_computation` and `tax_computation`: the current version, worked out
/// against the books.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaxComputationView {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// The tax rate, a percent with two decimals.
    pub tax_rate: String,
    /// The tax expense account, decimal text.
    pub tax_expense_account_id: String,
    /// The tax liability account, decimal text.
    pub tax_liability_account_id: String,
    /// The adjustments, as stored.
    pub adjustments: Vec<TaxAdjustment>,
    /// The first day of the year.
    pub start: String,
    /// The last day of the year.
    pub end: String,
    /// When this version was saved.
    pub saved_at: String,
    /// The version, from 1.
    pub version: u32,
    /// The profit and loss result of the year.
    pub result: CapitalResult,
    /// The tax expense in that result.
    pub tax_expense: CapitalResult,
    /// The result with the tax expense added back.
    pub profit_before_tax: CapitalResult,
    /// The add-backs less the deductions.
    pub adjustments_total: CapitalResult,
    /// Profit before tax plus the adjustments.
    pub taxable_profit: CapitalResult,
    /// A taxable loss, shown and not carried.
    pub loss_to_carry: CapitalResult,
    /// The tax on the taxable profit.
    pub tax: CapitalResult,
    /// The tax expense already charged in the year.
    pub provided: CapitalResult,
    /// The tax less what is provided: the amount of a tax journal.
    pub difference: CapitalResult,
    /// The draft made for this version, or an earlier version's draft not yet posted.
    pub draft_id: Option<String>,
}

/// The answer of `prepare_tax_journal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaxJournalRunView {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// The version of the computation.
    pub version: u32,
    /// The date of the journal: the last day of the year.
    pub date: String,
    /// The amount charged to the tax expense account; below nil it releases provision.
    pub amount: String,
    /// Whether a draft is due: none is made for this version, none of an earlier version waits
    /// unposted, and the amount is not nil.
    pub due: bool,
    /// The draft of this version, made by this run or before it, or an earlier version's draft
    /// not yet posted.
    pub draft_id: Option<String>,
}

/// What one version says: the save args, trimmed, the rate with two decimals, the ids as the
/// chart writes them and each amount as `money_text`.
type TaxDefinition = SaveTaxComputationArgs;

const COMPUTATIONS: Table = Table {
    latest: "SELECT v.computation_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_tax_computation_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_tax_computation_version \
                 WHERE computation_id = v.computation_id) \
             ORDER BY v.computation_id",
    next_id: "SELECT COALESCE(MAX(computation_id), 0) + 1 FROM l5_tax_computation_version",
    insert: "INSERT INTO l5_tax_computation_version \
             (computation_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "tax_computation",
};

/// The figures of a computation, before they are put as text.
#[derive(Debug, PartialEq, Eq)]
struct TaxFigures {
    profit_before_tax: Money,
    adjustments: Money,
    taxable: Money,
    tax: Money,
    loss: Money,
    difference: Money,
}

/// The tax charge: the result with the tax expense added back, the adjustments, the tax at
/// `rate` (hundredths of a percent) on a taxable profit, rounded half up to the minor unit, a
/// taxable loss, and the tax less what is provided.
fn tax_figures(
    result: Money,
    tax_expense: Money,
    adjustments: &[(TaxDirection, Money)],
    rate: i64,
    provided: Money,
) -> Result<TaxFigures, MoneyError> {
    let zero = Money {
        minor: 0,
        currency: result.currency,
    };
    let profit_before_tax = add(result, tax_expense)?;
    let adjustments = adjustments
        .iter()
        .try_fold(zero, |sum, (direction, amount)| match direction {
            TaxDirection::AddBack => add(sum, *amount),
            TaxDirection::Deduct => sub(sum, *amount),
        })?;
    let taxable = add(profit_before_tax, adjustments)?;
    let tax = if taxable.minor > 0 {
        scaled(taxable, rate)?
    } else {
        zero
    };
    let loss = if taxable.minor < 0 {
        sub(zero, taxable)?
    } else {
        zero
    };
    Ok(TaxFigures {
        profit_before_tax,
        adjustments,
        taxable,
        tax,
        loss,
        difference: sub(tax, provided)?,
    })
}

/// The tax expense account and the tax liability account a definition names. With `usable`,
/// each must be one a manual journal posts to: active, and not a receivables, payables or bank
/// control account; a read is not refused for an account deactivated since the save.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number, an account of another type, or an expense
/// account whose code is the key of a total: its line could not be told from the total.
/// `NotFound` for an unknown account, or with `usable` one a manual journal refuses.
fn accounts(
    ledger: &(impl LedgerRead + ?Sized),
    definition: &TaxDefinition,
    usable: bool,
) -> Result<(Account, Account), ProposalError> {
    let filter = ChartFilter {
        active: usable.then_some(true),
        ..ChartFilter::default()
    };
    let all = list_accounts(ledger, &filter)?;
    let refused = [
        AccountFlag::ControlAr,
        AccountFlag::ControlAp,
        AccountFlag::ControlBank,
    ];
    let find = |text: &str, wanted: AccountType| -> Result<Account, ProposalError> {
        let id = text.trim().parse::<AccountId>().map_err(shape)?;
        let account = all
            .iter()
            .find(|account| account.account_id == id)
            .ok_or(ProposalError::NotFound)?;
        if account.account_type != wanted {
            return Err(LedgerError::ShapeInvalid.into());
        }
        if usable && refused.iter().any(|flag| account.flags.contains(flag)) {
            return Err(ProposalError::NotFound);
        }
        Ok(account.clone())
    };
    let expense = find(&definition.tax_expense_account_id, AccountType::Expense)?;
    if matches!(
        expense.code.as_str(),
        "total.income" | "total.expense" | "result"
    ) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let liability = find(&definition.tax_liability_account_id, AccountType::Liability)?;
    Ok((expense, liability))
}

/// A year's computation read against the books, with what a tax journal needs.
struct Computation {
    view: TaxComputationView,
    year_id: i64,
    end: Date,
    difference: Money,
    expense: AccountId,
    liability: AccountId,
}

/// The current computation of a year, worked out over the year's first to last day; `usable`
/// as in `accounts`.
fn computation(
    ledger: &LedgerConnection,
    fiscal_year_id: &str,
    usable: bool,
) -> Result<Computation, ProposalError> {
    let book = book(ledger)?;
    let (year_id, year) = year_of(ledger, book.book_id, fiscal_year_id)?;
    let Stored {
        version,
        saved_at,
        definition,
        ..
    } = stored::<TaxDefinition>(ledger, &COMPUTATIONS)?
        .into_iter()
        .find(|row| row.definition.fiscal_year_id == year_id.to_string())
        .ok_or(ProposalError::NotFound)?;
    let (expense, liability) = accounts(ledger, &definition, usable)?;
    let rate = hundredths(&definition.tax_rate)
        .and_then(|rate| i64::try_from(rate).ok())
        .ok_or(LedgerError::ShapeInvalid)?;
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let range = PeriodSelector::Range(DateRange {
        start: year.start,
        end: year.end,
    });
    let statement = profit_and_loss(ledger, book.book_id, &range)?;
    // The statement ends with the result; the year-end close is not in it.
    let line = statement
        .lines
        .last()
        .filter(|line| line.cell.row_key == "result")
        .ok_or(LedgerError::ShapeInvalid)?;
    let result = presented(line).map_err(money)?;
    let tax_expense = amounts(&statement)?
        .get(expense.code.as_str())
        .copied()
        .unwrap_or(zero);
    let typed = definition
        .adjustments
        .iter()
        .map(|item| Ok((item.direction, amount_of(&item.amount, book.base_currency)?)))
        .collect::<Result<Vec<_>, ProposalError>>()?;
    // Provided is the expense already charged, so paying a year's tax moves nothing here and a
    // posted draft brings the difference to nil.
    let f = tax_figures(result, tax_expense, &typed, rate, tax_expense).map_err(money)?;
    // This version's draft, else an earlier version's not yet posted: a second draft would
    // charge the tax twice.
    let unposted = journal::list_manual_journal_drafts(ledger, book.book_id)?
        .into_iter()
        .map(|draft| draft.draft_id.to_string())
        .collect::<Vec<_>>();
    let mut statement = ledger.read_sql().prepare(
        "SELECT version, draft_id FROM l5_tax_occurrence WHERE fiscal_year_id = ?1 \
         ORDER BY version DESC",
    )?;
    let draft_id = statement
        .query_map(params![year_id], |row| {
            Ok((row.get::<_, u32>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find(|(at, id)| *at == version || unposted.contains(&id.to_string()))
        .map(|(_, id)| id);
    let (start, end) = (year.start.to_string(), year.end.to_string());
    let named = |account: &Account| format!("{} {}", account.code, account.name);
    let text = |amount: Money| money_text(amount).text;
    let view = TaxComputationView {
        result: figure(
            text(result),
            format!(
                "Profit and loss Result line, {start} to {end}: income less expenses, the \
                 year-end close left out."
            ),
        ),
        tax_expense: figure(
            text(tax_expense),
            format!("The {} line of the same profit and loss.", named(&expense)),
        ),
        profit_before_tax: figure(
            text(f.profit_before_tax),
            "The Result with the tax expense added back.",
        ),
        adjustments_total: figure(
            text(f.adjustments),
            format!(
                "Adjustments typed by the preparer: {}, add-backs less deductions.",
                typed.len()
            ),
        ),
        taxable_profit: figure(text(f.taxable), "Profit before tax plus the adjustments."),
        loss_to_carry: figure(text(f.loss), "A taxable loss, shown only: nothing carries it."),
        tax: figure(
            text(f.tax),
            format!(
                "{}% typed by the preparer, rounded half up; nil on a loss.",
                definition.tax_rate
            ),
        ),
        provided: figure(
            text(tax_expense),
            format!("Already charged to {}, {start} to {end}.", named(&expense)),
        ),
        difference: figure(
            text(f.difference),
            "Tax less what is provided; below nil it releases provision.",
        ),
        draft_id: draft_id.map(|id| id.to_string()),
        fiscal_year_id: definition.fiscal_year_id,
        tax_rate: definition.tax_rate,
        tax_expense_account_id: definition.tax_expense_account_id,
        tax_liability_account_id: definition.tax_liability_account_id,
        adjustments: definition.adjustments,
        start,
        end,
        saved_at,
        version,
    };
    Ok(Computation {
        view,
        year_id,
        end: year.end,
        difference: f.difference,
        expense: expense.account_id,
        liability: liability.account_id,
    })
}

/// `save_tax_computation`: a new version of a year's computation (version 1 of the first),
/// `MASTER_DATA_CHANGED`. A save equal to the current version writes nothing. Returns the
/// computation worked out.
///
/// # Errors
/// `NotFound` for an unknown fiscal year or account, an inactive account, or a receivables,
/// payables or bank control account; `ShapeInvalid` for a rate that is not a percent from 0 to
/// 100 with up to two decimals, more than 50 adjustments, a blank description, an amount not
/// above nil or too large, or an account of the wrong type;
/// `ReasonRequired` for a blank reason; the money error of an amount that does not parse.
/// Nothing is written on a refusal.
pub fn save_tax_computation(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveTaxComputationArgs,
    utc: UtcTimestamp,
) -> Result<TaxComputationView, ProposalError> {
    let book = book(&*ledger)?;
    let (year_id, year) = year_of(&*ledger, book.book_id, &input.fiscal_year_id)?;
    let tax_rate = rate_text(&input.tax_rate)?;
    if input.adjustments.len() > MAX_ADJUSTMENTS {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let mut adjustments = Vec::with_capacity(input.adjustments.len());
    for item in &input.adjustments {
        let description = item.description.trim();
        if description.is_empty() {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let reason = item.reason.trim();
        if reason.is_empty() {
            return Err(ProposalError::ReasonRequired);
        }
        let amount = capped(amount_of(item.amount.trim(), book.base_currency)?)?;
        if amount.minor <= 0 {
            return Err(LedgerError::ShapeInvalid.into());
        }
        adjustments.push(TaxAdjustment {
            description: description.to_owned(),
            direction: item.direction,
            amount: money_text(amount).text,
            reason: reason.to_owned(),
        });
    }
    let mut definition = TaxDefinition {
        fiscal_year_id: year_id.to_string(),
        tax_rate,
        tax_expense_account_id: input.tax_expense_account_id.clone(),
        tax_liability_account_id: input.tax_liability_account_id.clone(),
        adjustments,
    };
    let (expense, liability) = accounts(&*ledger, &definition, true)?;
    definition.tax_expense_account_id = expense.account_id.to_string();
    definition.tax_liability_account_id = liability.account_id.to_string();
    let before = stored::<TaxDefinition>(&*ledger, &COMPUTATIONS)?
        .into_iter()
        .find(|row| row.definition.fiscal_year_id == definition.fiscal_year_id);
    save_version(
        ledger,
        actor,
        utc,
        &COMPUTATIONS,
        before.as_ref(),
        &format!("Corporate tax {} to {}", year.start, year.end),
        &definition,
    )?;
    Ok(computation(&*ledger, &definition.fiscal_year_id, false)?.view)
}

/// `tax_computation`: the current computation of a year, worked out against the books. Writes
/// nothing.
///
/// # Errors
/// `NotFound` for an unknown fiscal year, a year without a computation or an account gone;
/// `ShapeInvalid` for an account retyped since the save; kernel errors.
pub fn tax_computation(
    ledger: &LedgerConnection,
    input: &TaxComputationArgs,
) -> Result<TaxComputationView, ProposalError> {
    Ok(computation(ledger, &input.fiscal_year_id, false)?.view)
}

/// `prepare_tax_journal`: one manual journal draft of the difference, dated the last day of the
/// year: the tax expense account charged, the tax liability account credited. Not due when the
/// version already has a draft, an earlier version's draft is not yet posted, or the difference
/// is nil. With `dry_run` nothing is written; otherwise the draft and its occurrence row are
/// written in one unit. The run writes no audit row, as `prepare_depreciation` writes none: the
/// occurrence row is the record, and posting is audited when a person posts.
///
/// # Errors
/// As `tax_computation`; `NotFound` for an account a manual journal refuses, as on a save;
/// `ShapeInvalid` when a real run's year ends past today. Nothing is written on an error.
pub fn prepare_tax_journal(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &PrepareTaxJournalArgs,
    utc: UtcTimestamp,
) -> Result<TaxJournalRunView, ProposalError> {
    let Computation {
        view,
        year_id,
        end,
        difference,
        expense,
        liability,
    } = computation(&*ledger, &input.fiscal_year_id, true)?;
    let mut run = TaxJournalRunView {
        dry_run: input.dry_run,
        due: view.draft_id.is_none() && difference.minor != 0,
        fiscal_year_id: view.fiscal_year_id,
        version: view.version,
        date: view.end,
        amount: view.difference.value,
        draft_id: view.draft_id,
    };
    if !run.due {
        return Ok(run);
    }
    if !input.dry_run && past_today(end, utc) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if input.dry_run {
        return Ok(run);
    }
    let zero = Money {
        minor: 0,
        currency: difference.currency,
    };
    let draft = ManualJournalInput {
        book_id: book(&*ledger)?.book_id,
        dates: DocumentDates::on(end),
        adjustment: false,
        lines: vec![
            LineInput {
                account_id: expense,
                amount: money_text(difference),
                narrative: None,
            },
            LineInput {
                account_id: liability,
                amount: money_text(sub(zero, difference).map_err(money)?),
                narrative: None,
            },
        ],
        narrative: format!(
            "Corporate tax {} to {end}, version {}",
            view.start, run.version
        ),
    };
    let created_at = utc.to_string();
    let draft_id = with_unit(ledger, actor, LayerTag::L5, |unit| {
        let draft_id = unit.with_layer(LayerTag::L1, |unit| {
            journal::insert_manual_journal_draft_in(unit, &draft)
        })?;
        unit.sql().execute(
            "INSERT INTO l5_tax_occurrence \
             (fiscal_year_id, version, amount_minor, draft_id, created_by, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                year_id,
                run.version,
                difference.minor,
                draft_id.to_string().parse::<i64>().map_err(shape)?,
                actor.user_id().to_string(),
                created_at
            ],
        )?;
        Ok::<_, ProposalError>(draft_id.to_string())
    })?;
    run.draft_id = Some(draft_id);
    Ok(run)
}

fn save_command(
    session: &mut Session,
    arguments: SaveTaxComputationArgs,
    clock: &dyn Clock,
) -> Result<TaxComputationView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_tax_computation(ledger, actor, &arguments, utc).map_err(refused)
}

fn read_command(
    session: &mut Session,
    arguments: TaxComputationArgs,
    _clock: &dyn Clock,
) -> Result<TaxComputationView, CommandError> {
    tax_computation(session.connection(), &arguments).map_err(refused)
}

fn prepare_command(
    session: &mut Session,
    arguments: PrepareTaxJournalArgs,
    clock: &dyn Clock,
) -> Result<TaxJournalRunView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    prepare_tax_journal(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers `save_tax_computation`, `tax_computation` and `prepare_tax_journal` on the L4
/// registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_corporate_tax(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveTaxComputation,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::TaxComputation,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        read_command,
    )?;
    add_command(
        commands,
        CommandName::PrepareTaxJournal,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        prepare_command,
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

    fn texts(f: &TaxFigures) -> [String; 6] {
        [
            f.profit_before_tax,
            f.adjustments,
            f.taxable,
            f.tax,
            f.loss,
            f.difference,
        ]
        .map(|amount| money_text(amount).text)
    }

    #[test]
    fn tax_charge_figures() {
        let nil = gbp("0.00");
        let profit = tax_figures(
            gbp("1000.00"),
            gbp("150.00"),
            &[
                (TaxDirection::AddBack, gbp("200.00")),
                (TaxDirection::Deduct, gbp("50.00")),
            ],
            2500,
            gbp("150.00"),
        )
        .expect("figures");
        assert_eq!(
            texts(&profit),
            ["1150.00", "150.00", "1300.00", "325.00", "0.00", "175.00"]
        );
        let loss = tax_figures(gbp("-500.00"), nil, &[], 2500, gbp("100.00")).expect("figures");
        assert_eq!(
            [&texts(&loss)[3], &texts(&loss)[4], &texts(&loss)[5]],
            ["0.00", "500.00", "-100.00"]
        );
        let tax = |result: &str| {
            money_text(tax_figures(gbp(result), nil, &[], 2500, nil).expect("figures").tax).text
        };
        assert_eq!([tax("0.10"), tax("0.01")], ["0.03", "0.00"]);
    }
}
