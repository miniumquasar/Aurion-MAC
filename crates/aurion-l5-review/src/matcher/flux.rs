//! Flux review (v1): each account's movement between two periods, from the profit and loss and
//! the balance sheet, marked when it is over a threshold of amount and of percentage, with a
//! person's explanation held beside the books. Nothing here posts or drafts a document, and no
//! posting is read except through the two statements. A save adds a version; none is edited.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{AccountId, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::period::list_fiscal_years;
use aurion_l1_ledger::posting::{
    DateRange, LayerTag, PeriodSelector, Statement, balance_sheet, profit_and_loss, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{Money, MoneyError};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::{amount_of, money, months_of, percent_text, presented};
use crate::proposal::{ProposalError, add, digest_of, refused};

/// A period: two dates, each `YYYY-MM-DD`, both inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct FluxPeriod {
    /// The first date.
    pub from: String,
    /// The last date.
    pub to: String,
}

/// `flux_review`: the two periods and the thresholds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct FluxReviewArgs {
    /// The period reviewed; absent, with `prior`, means the month of today.
    #[serde(default)]
    pub current: Option<FluxPeriod>,
    /// The period it is compared with; absent, with `current`, means the month before.
    #[serde(default)]
    pub prior: Option<FluxPeriod>,
    /// A movement of at least this amount is looked at; blank means any.
    pub threshold_amount: String,
    /// And of at least this percentage of the prior amount, up to two decimals; blank means any.
    pub threshold_percent: String,
}

/// Where a movement stands against the thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum FluxStatus {
    /// Not over the thresholds.
    Within,
    /// Over the thresholds, with no explanation saved.
    Unexplained,
    /// Over the thresholds, with an explanation saved.
    Explained,
}

/// The current explanation of a movement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FluxExplanation {
    /// Its version, from 1.
    pub version: u32,
    /// The text.
    pub explanation: String,
    /// The user who saved it.
    pub saved_by: String,
    /// When it was saved.
    pub saved_at: String,
}

/// One account of the review. Every section is positive in its own direction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FluxRow {
    /// The account, decimal text.
    pub account_id: String,
    /// Its code.
    pub code: String,
    /// Its name.
    pub name: String,
    /// `Income`, `Expenses`, `Assets`, `Liabilities` or `Equity`.
    pub section: String,
    /// The amount of the current period, or the balance at its end.
    pub current: String,
    /// The amount of the prior period, or the balance at its end.
    pub prior: String,
    /// The current less the prior.
    pub movement: String,
    /// The movement as a percentage of the prior, two decimals; absent for a zero prior.
    pub movement_percent: Option<String>,
    /// Where the movement stands against the thresholds.
    pub status: FluxStatus,
    /// The current explanation, when one is saved.
    pub explanation: Option<FluxExplanation>,
}

/// The answer of `flux_review`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FluxReviewView {
    /// The months of every fiscal year, oldest first.
    pub periods: Vec<FluxPeriod>,
    /// The period reviewed.
    pub current: FluxPeriod,
    /// The period it is compared with.
    pub prior: FluxPeriod,
    /// Income, Expenses, Assets, Liabilities, then Equity, each by code.
    pub rows: Vec<FluxRow>,
    /// The rows over the thresholds.
    pub over_threshold: u32,
    /// Those with an explanation.
    pub explained: u32,
    /// Those without.
    pub unexplained: u32,
}

/// `save_flux_explanation`: why one account moved between two periods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveFluxExplanationArgs {
    /// The account, decimal text.
    pub account_id: String,
    /// The period reviewed.
    pub current: FluxPeriod,
    /// The period it is compared with.
    pub prior: FluxPeriod,
    /// The explanation; it may not be blank.
    pub explanation: String,
}

/// The answer of `save_flux_explanation`: the version that is now current.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FluxExplanationSavedView {
    /// The account, decimal text.
    pub account_id: String,
    /// The current version, from 1.
    pub version: u32,
    /// When that version was saved.
    pub saved_at: String,
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

/// A percentage as hundredths of a percent: up to nine digits, then up to two decimals.
pub(super) fn hundredths(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) if matches!(fraction.len(), 1 | 2) => (whole, fraction),
        Some(_) => return None,
        None => (text, ""),
    };
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if !matches!(whole.len(), 1..=9) || !digits(whole) || !digits(fraction) {
        return None;
    }
    let fraction = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<u64>().ok()? * 10,
        _ => fraction.parse::<u64>().ok()?,
    };
    Some(whole.parse::<u64>().ok()? * 100 + fraction)
}

/// Whether a movement is over both thresholds. A zero prior passes the percentage test. The
/// percentage test is exact: no amount is rounded.
fn over(movement_minor: i64, prior_minor: i64, amount_minor: i64, percent_hundredths: u64) -> bool {
    let size = u128::from(movement_minor.unsigned_abs());
    size != 0
        && size >= u128::from(amount_minor.unsigned_abs())
        && (prior_minor == 0
            || size * 10_000
                >= u128::from(percent_hundredths) * u128::from(prior_minor.unsigned_abs()))
}

/// The current less the prior, and that as a percentage of the prior.
fn movement(current: Money, prior: Money) -> Result<(Money, Option<String>), MoneyError> {
    let movement = aurion_money::sub(current, prior)?;
    Ok((movement, percent_text(movement.minor, prior.minor)))
}

fn dates_of(period: &FluxPeriod) -> Result<(Date, Date), ProposalError> {
    let from = period.from.parse::<Date>().map_err(shape)?;
    let to = period.to.parse::<Date>().map_err(shape)?;
    if from <= to {
        Ok((from, to))
    } else {
        Err(LedgerError::ShapeInvalid.into())
    }
}

fn period_of((from, to): (Date, Date)) -> FluxPeriod {
    FluxPeriod {
        from: from.to_string(),
        to: to.to_string(),
    }
}

/// The lines of a statement by row key, in presentation sign.
pub(super) fn amounts(statement: &Statement) -> Result<BTreeMap<&str, Money>, ProposalError> {
    statement
        .lines
        .iter()
        .map(|line| Ok((line.cell.row_key.as_str(), presented(line).map_err(money)?)))
        .collect()
}

/// `flux_review`: each account's amount in two periods, the movement, and whether it is over the
/// thresholds and explained. Profit and loss accounts over the period, balance sheet accounts at
/// its end. Writes nothing.
///
/// # Errors
/// `NotFound` when the book has no fiscal year; `ShapeInvalid` for one period without the other,
/// a period that is not two dates in order, a negative amount or a percentage that does not
/// read; the money error of an amount that does not parse; kernel errors.
pub fn flux_review(
    ledger: &LedgerConnection,
    input: &FluxReviewArgs,
    today: Date,
) -> Result<FluxReviewView, ProposalError> {
    let book = book(ledger)?;
    let periods: Vec<(Date, Date)> = list_fiscal_years(ledger, book.book_id)?
        .years
        .iter()
        .flat_map(|year| months_of(year.start, year.end))
        .collect();
    let (current, prior) = match (&input.current, &input.prior) {
        (Some(current), Some(prior)) => (dates_of(current)?, dates_of(prior)?),
        (None, None) => {
            let at = periods
                .iter()
                .position(|(_, last)| today <= *last)
                .unwrap_or(periods.len().saturating_sub(1));
            let current = periods.get(at).ok_or(ProposalError::NotFound)?;
            (*current, *periods.get(at.saturating_sub(1)).unwrap_or(current))
        }
        _ => return Err(LedgerError::ShapeInvalid.into()),
    };
    if periods.is_empty() {
        return Err(ProposalError::NotFound);
    }
    let amount = match input.threshold_amount.trim() {
        "" => 0,
        typed => amount_of(typed, book.base_currency)?.minor,
    };
    if amount < 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let percent = hundredths(&input.threshold_percent).ok_or(LedgerError::ShapeInvalid)?;

    let statements = |(start, end): (Date, Date)| -> Result<(Statement, Statement), ProposalError> {
        let range = PeriodSelector::Range(DateRange { start, end });
        Ok((
            profit_and_loss(ledger, book.book_id, &range)?,
            balance_sheet(ledger, book.book_id, end)?,
        ))
    };
    let (current_pl, current_bs) = statements(current)?;
    let (prior_pl, prior_bs) = statements(prior)?;
    let current_view = period_of(current);
    let prior_view = period_of(prior);

    // One read; a later version of an account overwrites the earlier one.
    let mut explanations: BTreeMap<String, FluxExplanation> = BTreeMap::new();
    {
        let mut statement = ledger.read_sql().prepare(
            "SELECT account_id, version, explanation, saved_by, saved_at FROM l5_flux_explanation \
             WHERE current_from = ?1 AND current_to = ?2 AND prior_from = ?3 AND prior_to = ?4 \
             ORDER BY account_id, version",
        )?;
        let found = statement.query_map(
            params![
                current_view.from,
                current_view.to,
                prior_view.from,
                prior_view.to
            ],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?.to_string(),
                    FluxExplanation {
                        version: row.get(1)?,
                        explanation: row.get(2)?,
                        saved_by: row.get(3)?,
                        saved_at: row.get(4)?,
                    },
                ))
            },
        )?;
        for row in found {
            let (account_id, explanation) = row?;
            explanations.insert(account_id, explanation);
        }
    }

    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let accounts = list_accounts(ledger, &ChartFilter::default())?;
    let (current_pl, prior_pl) = (amounts(&current_pl)?, amounts(&prior_pl)?);
    let (current_bs, prior_bs) = (amounts(&current_bs)?, amounts(&prior_bs)?);
    let sections = [
        (AccountType::Income, "Income", &current_pl, &prior_pl),
        (AccountType::Expense, "Expenses", &current_pl, &prior_pl),
        (AccountType::Asset, "Assets", &current_bs, &prior_bs),
        (AccountType::Liability, "Liabilities", &current_bs, &prior_bs),
        (AccountType::Equity, "Equity", &current_bs, &prior_bs),
    ];
    let mut rows = Vec::new();
    let (mut explained, mut unexplained) = (0_u32, 0_u32);
    for (account_type, section, now, then) in sections {
        for account in accounts.iter().filter(|a| a.account_type == account_type) {
            let code = account.code.as_str();
            // shortcut: an account whose code is a fixed statement key (total.*, result,
            // current_earnings) has no row; read lines by position if one is ever needed.
            if code.starts_with("total.") || matches!(code, "result" | "current_earnings") {
                continue;
            }
            let (now, then) = (now.get(code), then.get(code));
            if now.is_none() && then.is_none() {
                continue;
            }
            let (now, then) = (now.copied().unwrap_or(zero), then.copied().unwrap_or(zero));
            let (moved, movement_percent) = movement(now, then).map_err(money)?;
            let account_id = account.account_id.to_string();
            let explanation = explanations.remove(&account_id);
            let status = if !over(moved.minor, then.minor, amount, percent) {
                FluxStatus::Within
            } else if explanation.is_some() {
                explained += 1;
                FluxStatus::Explained
            } else {
                unexplained += 1;
                FluxStatus::Unexplained
            };
            rows.push(FluxRow {
                account_id,
                code: account.code.clone(),
                name: account.name.clone(),
                section: section.to_owned(),
                current: money_text(now).text,
                prior: money_text(then).text,
                movement: money_text(moved).text,
                movement_percent,
                status,
                explanation,
            });
        }
    }
    Ok(FluxReviewView {
        periods: periods.into_iter().map(period_of).collect(),
        current: current_view,
        prior: prior_view,
        rows,
        over_threshold: explained + unexplained,
        explained,
        unexplained,
    })
}

/// `save_flux_explanation`: the explanation of one account's movement between two periods, as a
/// new version. `MASTER_DATA_CHANGED`. Text equal to the current version writes nothing and
/// returns that version.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number or a period that is not two dates in order;
/// `NotFound` for an unknown account; `ReasonRequired` for a blank explanation. Nothing is
/// written on a refusal.
pub fn save_flux_explanation(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveFluxExplanationArgs,
    utc: UtcTimestamp,
) -> Result<FluxExplanationSavedView, ProposalError> {
    let account = input.account_id.parse::<AccountId>().map_err(shape)?.to_string();
    let account_key = account.parse::<i64>().map_err(shape)?;
    let current = period_of(dates_of(&input.current)?);
    let prior = period_of(dates_of(&input.prior)?);
    let known = list_accounts(&*ledger, &ChartFilter::default())?
        .iter()
        .any(|candidate| candidate.account_id.to_string() == account);
    if !known {
        return Err(ProposalError::NotFound);
    }
    let text = input.explanation.trim();
    if text.is_empty() {
        return Err(ProposalError::ReasonRequired);
    }
    let before = ledger
        .read_sql()
        .query_row(
            "SELECT version, explanation, saved_at FROM l5_flux_explanation \
             WHERE account_id = ?1 AND current_from = ?2 AND current_to = ?3 \
             AND prior_from = ?4 AND prior_to = ?5 ORDER BY version DESC LIMIT 1",
            params![account_key, current.from, current.to, prior.from, prior.to],
            |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    if let Some((version, saved, saved_at)) = &before
        && saved == text
    {
        return Ok(FluxExplanationSavedView {
            account_id: account,
            version: *version,
            saved_at: saved_at.clone(),
        });
    }
    let before = before.map(|(_, saved, _)| saved);
    let saved_at = utc.to_string();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let version: u32 = unit.sql().query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM l5_flux_explanation \
             WHERE account_id = ?1 AND current_from = ?2 AND current_to = ?3 \
             AND prior_from = ?4 AND prior_to = ?5",
            params![account_key, current.from, current.to, prior.from, prior.to],
            |row| row.get(0),
        )?;
        unit.sql().execute(
            "INSERT INTO l5_flux_explanation (account_id, current_from, current_to, prior_from, \
             prior_to, version, explanation, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                account_key,
                current.from,
                current.to,
                prior.from,
                prior.to,
                version,
                text,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let payload = json!({
            "before": digest_of(&json!(before)),
            "after": digest_of(&json!(text)),
        });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!(
                "flux:{account}:{}:{}:{}:{}",
                current.from, current.to, prior.from, prior.to
            ),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(FluxExplanationSavedView {
            account_id: account.clone(),
            version,
            saved_at: saved_at.clone(),
        })
    })
}

fn review_command(
    session: &mut Session,
    arguments: FluxReviewArgs,
    clock: &dyn Clock,
) -> Result<FluxReviewView, CommandError> {
    flux_review(session.connection(), &arguments, clock.now().date()).map_err(refused)
}

fn save_command(
    session: &mut Session,
    arguments: SaveFluxExplanationArgs,
    clock: &dyn Clock,
) -> Result<FluxExplanationSavedView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_flux_explanation(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers the two flux review commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_flux(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::FluxReview,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        review_command,
    )?;
    add(
        commands,
        CommandName::SaveFluxExplanation,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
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

    #[test]
    fn flux_threshold_and_movement() {
        assert_eq!(hundredths(""), Some(0));
        assert_eq!(hundredths("10"), Some(1000));
        assert_eq!(hundredths("2.5"), Some(250));
        assert_eq!(hundredths("1.234"), None);
        assert_eq!(hundredths("-1"), None);

        assert!(over(15000, 100_000, 10000, 1500));
        assert!(over(-15000, 100_000, 10000, 1500));
        assert!(!over(15000, 100_000, 10000, 1501));
        assert!(over(5, 0, 0, 99999));
        assert!(!over(0, 100, 0, 0));

        let (moved, percent) = movement(gbp("1150.00"), gbp("1000.00")).expect("a movement");
        assert_eq!(money_text(moved).text, "150.00");
        assert_eq!(percent.as_deref(), Some("15.00"));
        let (_, percent) = movement(gbp("5.00"), gbp("0.00")).expect("a movement");
        assert_eq!(percent, None);
    }
}
