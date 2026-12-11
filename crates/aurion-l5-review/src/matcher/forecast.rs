//! Drivers and rolling forecasts (v1): a driver is a percentage or an amount a person recorded
//! with its source; a forecast projects profit and loss accounts over the months ahead from
//! fixed amounts, drivers and the actuals of the month before it starts. Every figure is worked
//! out here with the money types. It is held beside the books: nothing here posts or drafts. A
//! save adds a version; no version is edited. A forecast reads the current version of a driver.

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{Account, AccountId, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::posting::{
    BookId, DateRange, LayerTag, PeriodSelector, profit_and_loss, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{
    CurrencyCode, Decimal, Money, MoneyError, RoundingMode, RoundingUnit, add, mul, round, sub,
};
use rusqlite::params;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::capital::two_places;
use super::flux::{amounts, hundredths};
use crate::close::CloseMonth;
use crate::proposal::{ProposalError, add as add_command, digest_of, refused};

/// The largest percentage of a driver either way: 100.00 percent, in hundredths of a percent.
const MAX_PERCENT: i64 = 10_000;

/// The largest amount of a driver or a fixed line, in minor units. With the caps on the
/// percentage and the months, a grown amount stays in range.
const MAX_MINOR: u64 = 100_000_000_000;

/// The most months a forecast has.
const MAX_MONTHS: usize = 24;

/// The most lines a forecast has.
const MAX_LINES: usize = 60;

/// What a driver's value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DriverKind {
    /// A percentage from -100.00 to 100.00, with up to two decimals.
    Percent,
    /// An amount in the book's base currency.
    Amount,
}

/// `save_driver`: a new driver, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveDriverArgs {
    /// The driver to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub driver_id: Option<String>,
    /// Its name.
    pub name: String,
    /// What its value is. A driver keeps the kind of its first version.
    pub kind: DriverKind,
    /// The percentage or the amount.
    pub value: String,
    /// Where the value comes from.
    pub source: String,
    /// The date the value is as of, `YYYY-MM-DD`.
    pub as_of: String,
}

/// The current version of a driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DriverView {
    /// The driver, decimal text.
    pub driver_id: String,
    /// The version, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// What its value is.
    pub kind: DriverKind,
    /// The percentage with two decimals, or the amount.
    pub value: String,
    /// Where the value comes from.
    pub source: String,
    /// The date the value is as of.
    pub as_of: String,
    /// When this version was saved.
    pub saved_at: String,
}

/// How a line of a forecast is worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ForecastMethod {
    /// The same amount each month: the line's own, or that of an amount driver.
    Fixed,
    /// The month before grown by a percent driver, from the actual of the base month.
    Growth,
    /// A percent driver's share of another line, month by month.
    PercentOf,
}

/// One line of a forecast: an account and how it is worked out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ForecastLine {
    /// The account, decimal text: an income or an expense one, once in a forecast.
    pub account_id: String,
    /// How the line is worked out.
    pub method: ForecastMethod,
    /// The amount of a fixed line that has no driver.
    #[serde(default)]
    pub amount: Option<String>,
    /// The driver: an amount one for a fixed line without an amount, a percent one otherwise.
    #[serde(default)]
    pub driver_id: Option<String>,
    /// The account of the line a percent-of line is a share of.
    #[serde(default)]
    pub base_account_id: Option<String>,
}

/// `save_forecast`: a new forecast, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveForecastArgs {
    /// The forecast to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub forecast_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The first month, `YYYY-MM`.
    pub start_month: String,
    /// How many months, `1` to `24`.
    pub months: String,
    /// The lines, 1 to 60 of them.
    pub lines: Vec<ForecastLine>,
}

/// `list_forecasts`: the current drivers and forecasts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListForecastsArgs {}

/// One line of a projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForecastRow {
    /// The account, decimal text.
    pub account_id: String,
    /// Its code.
    pub code: String,
    /// Its name.
    pub name: String,
    /// Whether it is an income account; an expense one otherwise.
    pub income: bool,
    /// The amount of each month.
    pub months: Vec<String>,
    /// The sum of the months.
    pub total: String,
}

/// A total of a projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForecastTotals {
    /// The amount of each month.
    pub months: Vec<String>,
    /// The sum of the months.
    pub total: String,
}

/// A forecast worked out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForecastProjection {
    /// The month whose actuals the growth lines start from, `YYYY-MM`.
    pub base_month: String,
    /// The label of each month, `YYYY-MM`.
    pub labels: Vec<String>,
    /// One row a line, in line order.
    pub rows: Vec<ForecastRow>,
    /// The income rows together.
    pub income: ForecastTotals,
    /// The expense rows together.
    pub expenses: ForecastTotals,
    /// The income less the expenses.
    pub result: ForecastTotals,
}

/// The current version of a forecast.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForecastView {
    /// The forecast, decimal text.
    pub forecast_id: String,
    /// The version, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// The first month, `YYYY-MM`.
    pub start_month: String,
    /// How many months.
    pub months: String,
    /// When this version was saved.
    pub saved_at: String,
    /// The lines.
    pub lines: Vec<ForecastLine>,
    /// The forecast worked out; absent when it cannot be.
    #[serde(default)]
    pub projection: Option<ForecastProjection>,
}

/// An account a forecast line may name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForecastAccount {
    /// The account, decimal text.
    pub account_id: String,
    /// Its code.
    pub code: String,
    /// Its name.
    pub name: String,
    /// Whether it is an income account; an expense one otherwise.
    pub income: bool,
}

/// The answer of `list_forecasts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForecastsView {
    /// The current version of each driver, in id order.
    pub drivers: Vec<DriverView>,
    /// The active income accounts, then the expense ones, each by code.
    pub accounts: Vec<ForecastAccount>,
    /// The current version of each forecast, in id order, each projected.
    pub forecasts: Vec<ForecastView>,
}

/// What one version of a driver says. A percent is text with two decimals; an amount is
/// `money_text` in the book's base currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DriverDefinition {
    pub(super) kind: DriverKind,
    pub(super) value: String,
    pub(super) source: String,
    pub(super) as_of: String,
}

/// What one version of a forecast says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ForecastDefinition {
    pub(super) start_month: String,
    pub(super) months: String,
    pub(super) lines: Vec<ForecastLine>,
}

/// The current version of a driver or a forecast as stored.
#[derive(Clone)]
pub(super) struct Stored<D> {
    pub(super) id: i64,
    pub(super) version: u32,
    pub(super) name: String,
    pub(super) saved_at: String,
    pub(super) definition: D,
}

/// The statements of one of the version tables, and the kind its audit rows name.
pub(super) struct Table {
    pub(super) latest: &'static str,
    pub(super) next_id: &'static str,
    pub(super) insert: &'static str,
    pub(super) object: &'static str,
}

const DRIVERS: Table = Table {
    latest: "SELECT v.driver_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_driver_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_driver_version \
                 WHERE driver_id = v.driver_id) \
             ORDER BY v.driver_id",
    next_id: "SELECT COALESCE(MAX(driver_id), 0) + 1 FROM l5_driver_version",
    insert: "INSERT INTO l5_driver_version \
             (driver_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "driver",
};

const FORECASTS: Table = Table {
    latest: "SELECT v.forecast_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_forecast_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_forecast_version \
                 WHERE forecast_id = v.forecast_id) \
             ORDER BY v.forecast_id",
    next_id: "SELECT COALESCE(MAX(forecast_id), 0) + 1 FROM l5_forecast_version",
    insert: "INSERT INTO l5_forecast_version \
             (forecast_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "forecast",
};

/// How one line is worked out, its driver and its actual already read.
enum Rule {
    Fixed(Money),
    Growth { base: Money, percent: i64 },
    PercentOf { line: usize, percent: i64 },
}

/// What every projection reads besides its own definition and the actuals of its base month.
#[derive(Clone)]
pub(super) struct Inputs {
    pub(super) book_id: BookId,
    pub(super) currency: CurrencyCode,
    pub(super) drivers: Vec<Stored<DriverDefinition>>,
    pub(super) accounts: Vec<Account>,
}

/// A forecast worked out, before it is put as text.
pub(super) struct Projected<'a> {
    /// The first day of each month.
    pub(super) starts: Vec<Date>,
    /// The account of each line.
    pub(super) accounts: Vec<&'a Account>,
    /// Whether each line is an income one.
    pub(super) income: Vec<bool>,
    /// The amount of each month of each line.
    pub(super) rows: Vec<Vec<Money>>,
    /// The income, the expenses and the result of each month.
    pub(super) totals: [Vec<Money>; 3],
    /// Zero in the book's base currency.
    pub(super) zero: Money,
}

pub(super) fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

/// A percentage as hundredths of a percent, below zero with a leading `-`.
#[must_use]
pub fn signed_hundredths(text: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, size) = match text.strip_prefix('-') {
        Some(size) => (true, size),
        None => (false, text),
    };
    if size.is_empty() {
        return None;
    }
    let size = i64::try_from(hundredths(size)?).ok()?;
    Some(if negative { -size } else { size })
}

/// The first day of `count` months in a row, from `start`.
fn month_starts(start: Date, count: usize) -> Vec<Date> {
    let mut starts = Vec::with_capacity(count);
    let mut next = Some(start);
    while let Some(first) = next
        && starts.len() < count
    {
        starts.push(first);
        next = first.month_end().add_days(1);
    }
    starts
}

/// How many months a forecast has, from its text: `1` to `24`, written plainly.
fn month_count(text: &str) -> Option<usize> {
    text.parse::<usize>()
        .ok()
        .filter(|count| (1..=MAX_MONTHS).contains(count) && count.to_string() == text)
}

/// An amount at a factor in ten-thousandths, rounded to the minor unit, the midpoint away from
/// zero.
pub(super) fn scaled(amount: Money, ten_thousandths: i64) -> Result<Money, MoneyError> {
    round(
        mul(amount, Decimal::new(ten_thousandths, 4))?,
        RoundingMode::HalfUp,
        RoundingUnit::MinorUnit,
    )
}

/// The amount of each month of each line. A growth line grows from its own rounded month
/// before; a percent-of line is worked out last, from a line that is not one itself.
fn project(rules: &[Rule], count: usize) -> Result<Vec<Vec<Money>>, MoneyError> {
    let mut rows = rules
        .iter()
        .map(|rule| match rule {
            Rule::Fixed(amount) => Ok(vec![*amount; count]),
            Rule::Growth { base, percent } => {
                let mut months = Vec::with_capacity(count);
                let mut state = *base;
                for _ in 0..count {
                    state = scaled(state, 10_000 + percent)?;
                    months.push(state);
                }
                Ok(months)
            }
            Rule::PercentOf { .. } => Ok(Vec::new()),
        })
        .collect::<Result<Vec<_>, MoneyError>>()?;
    for (at, rule) in rules.iter().enumerate() {
        let Rule::PercentOf { line, percent } = rule else {
            continue;
        };
        let months = match (rules.get(*line), rows.get(*line)) {
            (Some(Rule::Fixed(_) | Rule::Growth { .. }), Some(base)) => base
                .iter()
                .map(|amount| scaled(*amount, *percent))
                .collect::<Result<Vec<_>, _>>()?,
            _ => return Err(MoneyError::InvalidAmount),
        };
        if let Some(row) = rows.get_mut(at) {
            *row = months;
        }
    }
    Ok(rows)
}

/// The income, the expenses and the result of each month: the income rows summed, the others
/// summed, and the first less the second.
pub(super) fn totals(income: &[bool], rows: &[Vec<Money>], zero: Money) -> Result<[Vec<Money>; 3], MoneyError> {
    let count = rows.first().map_or(0, Vec::len);
    let (mut incomes, mut expenses, mut results) = (Vec::new(), Vec::new(), Vec::new());
    for month in 0..count {
        let (mut earned, mut spent) = (zero, zero);
        for (is_income, row) in income.iter().zip(rows) {
            let amount = row.get(month).copied().ok_or(MoneyError::InvalidAmount)?;
            if *is_income {
                earned = add(earned, amount)?;
            } else {
                spent = add(spent, amount)?;
            }
        }
        incomes.push(earned);
        expenses.push(spent);
        results.push(sub(earned, spent)?);
    }
    Ok([incomes, expenses, results])
}

/// The months as text, with their sum.
pub(super) fn summed(months: &[Money], zero: Money) -> Result<ForecastTotals, MoneyError> {
    let total = months.iter().try_fold(zero, |sum, month| add(sum, *month))?;
    Ok(ForecastTotals {
        months: months.iter().map(|month| money_text(*month).text).collect(),
        total: money_text(total).text,
    })
}

/// An amount no larger than the cap either way.
pub(super) fn capped(amount: Money) -> Result<Money, ProposalError> {
    if amount.minor.unsigned_abs() > MAX_MINOR {
        Err(LedgerError::ShapeInvalid.into())
    } else {
        Ok(amount)
    }
}

/// The current version of each row of a table, in id order.
pub(super) fn stored<D: DeserializeOwned>(
    ledger: &(impl LedgerRead + ?Sized),
    table: &Table,
) -> Result<Vec<Stored<D>>, ProposalError> {
    versions(ledger, table.latest, [])
}

/// The versions a statement selects: id, version, name, `saved_at` and definition, in order.
pub(super) fn versions<D: DeserializeOwned>(
    ledger: &(impl LedgerRead + ?Sized),
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<Stored<D>>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(sql)?;
    let rows = statement
        .query_map(params, |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(id, version, name, saved_at, definition)| {
            Ok(Stored {
                id,
                version,
                name,
                saved_at,
                definition: serde_json::from_str(&definition).map_err(shape)?,
            })
        })
        .collect()
}

/// The stored row an id names, when one is named.
pub(super) fn named<'a, D>(
    all: &'a [Stored<D>],
    id: Option<&String>,
) -> Result<Option<&'a Stored<D>>, ProposalError> {
    id.map(|text| {
        let wanted = text.parse::<i64>().map_err(shape)?;
        all.iter()
            .find(|row| row.id == wanted)
            .ok_or(ProposalError::NotFound)
    })
    .transpose()
}

/// Writes a new version (version 1 of a new row) with its `MASTER_DATA_CHANGED` audit row, and
/// returns the id. A save equal to the latest version writes nothing.
pub(super) fn save_version<D: Serialize + PartialEq>(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    utc: UtcTimestamp,
    table: &Table,
    before: Option<&Stored<D>>,
    name: &str,
    definition: &D,
) -> Result<i64, ProposalError> {
    if let Some(latest) = before
        && latest.name == name
        && latest.definition == *definition
    {
        return Ok(latest.id);
    }
    let text = serde_json::to_string(definition).map_err(shape)?;
    let saved_at = utc.to_string();
    let record = |version: u32, name: &str, definition: &D| {
        digest_of(&json!({"version": version, "name": name, "definition": definition}))
    };
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let (id, version) = match before {
            Some(latest) => (latest.id, latest.version.saturating_add(1)),
            None => (
                unit.sql()
                    .query_row(table.next_id, [], |row| row.get::<_, i64>(0))?,
                1,
            ),
        };
        unit.sql().execute(
            table.insert,
            params![
                id,
                version,
                name,
                text,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let after = record(version, name, definition);
        let payload = match before {
            Some(old) => json!({
                "before": record(old.version, &old.name, &old.definition),
                "after": after,
            }),
            None => json!({"after": after}),
        };
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("{}:{id}", table.object),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(id)
    })
}

pub(super) fn driver_view(driver: &Stored<DriverDefinition>) -> DriverView {
    DriverView {
        driver_id: driver.id.to_string(),
        version: driver.version,
        name: driver.name.clone(),
        kind: driver.definition.kind,
        value: driver.definition.value.clone(),
        source: driver.definition.source.clone(),
        as_of: driver.definition.as_of.clone(),
        saved_at: driver.saved_at.clone(),
    }
}

fn forecast_view(
    forecast: &Stored<ForecastDefinition>,
    projection: Option<ForecastProjection>,
) -> ForecastView {
    ForecastView {
        forecast_id: forecast.id.to_string(),
        version: forecast.version,
        name: forecast.name.clone(),
        start_month: forecast.definition.start_month.clone(),
        months: forecast.definition.months.clone(),
        saved_at: forecast.saved_at.clone(),
        lines: forecast.definition.lines.clone(),
        projection,
    }
}

pub(super) fn inputs(ledger: &(impl LedgerRead + ?Sized)) -> Result<Inputs, ProposalError> {
    let book = book(ledger)?;
    Ok(Inputs {
        book_id: book.book_id,
        currency: book.base_currency,
        drivers: stored(ledger, &DRIVERS)?,
        accounts: list_accounts(ledger, &ChartFilter::default())?,
    })
}

/// The account and the rule of each line, in line order.
///
/// `ShapeInvalid` for no lines or over 60, an account twice, or a line whose fields are not
/// those of its method; `NotFound` for an unknown driver or an account that is not an income or
/// an expense one.
fn rules<'a>(
    inputs: &'a Inputs,
    lines: &[ForecastLine],
    actual: impl Fn(&str) -> Money,
) -> Result<Vec<(&'a Account, Rule)>, ProposalError> {
    let mut seen = BTreeSet::new();
    if !(1..=MAX_LINES).contains(&lines.len())
        || !lines.iter().all(|line| seen.insert(line.account_id.as_str()))
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let driver = |line: &ForecastLine, kind: DriverKind| -> Result<&str, ProposalError> {
        let id = line.driver_id.as_deref().ok_or(LedgerError::ShapeInvalid)?;
        let id = id.parse::<i64>().map_err(shape)?;
        let found = inputs
            .drivers
            .iter()
            .find(|driver| driver.id == id)
            .ok_or(ProposalError::NotFound)?;
        if found.definition.kind == kind {
            Ok(found.definition.value.as_str())
        } else {
            Err(LedgerError::ShapeInvalid.into())
        }
    };
    let percent = |line: &ForecastLine| -> Result<i64, ProposalError> {
        Ok(signed_hundredths(driver(line, DriverKind::Percent)?).ok_or(LedgerError::ShapeInvalid)?)
    };
    lines
        .iter()
        .map(|line| {
            let account = inputs
                .accounts
                .iter()
                .find(|account| {
                    account.account_id.to_string() == line.account_id
                        && matches!(
                            account.account_type,
                            AccountType::Income | AccountType::Expense
                        )
                })
                .ok_or(ProposalError::NotFound)?;
            let rule = match (
                line.method,
                &line.amount,
                &line.driver_id,
                &line.base_account_id,
            ) {
                (ForecastMethod::Fixed, Some(amount), None, None) => {
                    Rule::Fixed(capped(amount_of(amount.trim(), inputs.currency)?)?)
                }
                (ForecastMethod::Fixed, None, Some(_), None) => Rule::Fixed(amount_of(
                    driver(line, DriverKind::Amount)?,
                    inputs.currency,
                )?),
                (ForecastMethod::Growth, None, Some(_), None) => Rule::Growth {
                    base: actual(&account.code),
                    percent: percent(line)?,
                },
                (ForecastMethod::PercentOf, None, Some(_), Some(base)) => Rule::PercentOf {
                    // The line itself is a percent-of one, so it is never its own base.
                    line: lines
                        .iter()
                        .position(|other| {
                            other.account_id == *base && other.method != ForecastMethod::PercentOf
                        })
                        .ok_or(LedgerError::ShapeInvalid)?,
                    percent: percent(line)?,
                },
                _ => return Err(LedgerError::ShapeInvalid.into()),
            };
            Ok((account, rule))
        })
        .collect()
}

/// The actuals of `range` as `profit_and_loss` presents them, from the documents approved by
/// `as_at` only: each income and expense account's postings summed, year-end closing left out.
fn posted_by<'a>(
    ledger: &LedgerConnection,
    inputs: &'a Inputs,
    range: DateRange,
    as_at: &str,
) -> Result<BTreeMap<&'a str, Money>, ProposalError> {
    let by_id: BTreeMap<String, &Account> = inputs
        .accounts
        .iter()
        .map(|account| (account.account_id.to_string(), account))
        .collect();
    let zero = Money {
        minor: 0,
        currency: inputs.currency,
    };
    let mut statement = ledger.read_sql().prepare(
        "SELECT posting.account_id, posting.amount_minor \
         FROM l1_posting AS posting JOIN l1_document AS document USING (document_id) \
         WHERE document.date >= ?1 AND document.date <= ?2 AND document.approved_at <= ?3 \
           AND document.document_type <> 'year_end_close'",
    )?;
    let rows = statement.query_map(
        params![range.start.to_string(), range.end.to_string(), as_at],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )?;
    let mut actuals = BTreeMap::new();
    for row in rows {
        let (account_id, minor) = row?;
        let Some(account) = by_id.get(&account_id.to_string()) else {
            continue;
        };
        let posted = Money {
            minor,
            currency: inputs.currency,
        };
        let sum = actuals.entry(account.code.as_str()).or_insert(zero);
        // An income posting is a credit: the statement shows it with its sign turned.
        *sum = match account.account_type {
            AccountType::Income => sub(*sum, posted),
            _ => add(*sum, posted),
        }
        .map_err(money)?;
    }
    Ok(actuals)
}

/// A forecast worked out from the drivers of `inputs` and the actuals of the month before it
/// starts: those of the documents approved by `as_at` when given, all of them otherwise.
pub(super) fn projected<'a>(
    ledger: &LedgerConnection,
    inputs: &'a Inputs,
    definition: &ForecastDefinition,
    as_at: Option<&str>,
) -> Result<Projected<'a>, ProposalError> {
    projected_from(
        inputs,
        definition,
        &base_actuals(ledger, inputs, definition, as_at)?,
    )
}

/// The actuals of the month before a forecast starts, by account code: those of the documents
/// approved by `as_at` when given, all of them otherwise.
// shortcut: an account whose code is a statement total key (total.*, result) reads that total as
// its actual; read the statement lines by position if one is ever coded so.
pub(super) fn base_actuals(
    ledger: &LedgerConnection,
    inputs: &Inputs,
    definition: &ForecastDefinition,
    as_at: Option<&str>,
) -> Result<BTreeMap<String, Money>, ProposalError> {
    let start = format!("{}-01", definition.start_month).parse::<Date>()?;
    let base_end = start.add_days(-1).ok_or(LedgerError::ShapeInvalid)?;
    let base = DateRange {
        start: base_end.month_start(),
        end: base_end,
    };
    let statement;
    let actuals = match as_at {
        Some(as_at) => posted_by(ledger, inputs, base, as_at)?,
        None => {
            statement = profit_and_loss(ledger, inputs.book_id, &PeriodSelector::Range(base))?;
            amounts(&statement)?
        }
    };
    Ok(actuals
        .into_iter()
        .map(|(code, amount)| (code.to_owned(), amount))
        .collect())
}

/// A forecast worked out from the drivers of `inputs` and the actuals of its base month. Pure.
pub(super) fn projected_from<'a>(
    inputs: &'a Inputs,
    definition: &ForecastDefinition,
    actuals: &BTreeMap<String, Money>,
) -> Result<Projected<'a>, ProposalError> {
    let start = format!("{}-01", definition.start_month).parse::<Date>()?;
    let count = month_count(&definition.months).ok_or(LedgerError::ShapeInvalid)?;
    let starts = month_starts(start, count);
    if starts.len() != count {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let zero = Money {
        minor: 0,
        currency: inputs.currency,
    };
    let (accounts, rules): (Vec<&Account>, Vec<Rule>) =
        rules(inputs, &definition.lines, |code| {
            actuals.get(code).copied().unwrap_or(zero)
        })?
        .into_iter()
        .unzip();
    let income: Vec<bool> = accounts
        .iter()
        .map(|account| account.account_type == AccountType::Income)
        .collect();
    let rows = project(&rules, count).map_err(money)?;
    let totals = totals(&income, &rows, zero).map_err(money)?;
    Ok(Projected {
        starts,
        accounts,
        income,
        rows,
        totals,
        zero,
    })
}

/// A forecast worked out from the current drivers, as text.
fn projection(
    ledger: &LedgerConnection,
    inputs: &Inputs,
    definition: &ForecastDefinition,
) -> Result<ForecastProjection, ProposalError> {
    let Projected {
        starts,
        accounts,
        income: is_income,
        rows: projected,
        totals: [income, expenses, result],
        zero,
    } = projected(ledger, inputs, definition, None)?;
    let base_end = starts
        .first()
        .and_then(|start| start.add_days(-1))
        .ok_or(LedgerError::ShapeInvalid)?;
    let rows = accounts
        .iter()
        .zip(&is_income)
        .zip(&projected)
        .map(|((account, income), months)| {
            let ForecastTotals { months, total } = summed(months, zero)?;
            Ok(ForecastRow {
                account_id: account.account_id.to_string(),
                code: account.code.clone(),
                name: account.name.clone(),
                income: *income,
                months,
                total,
            })
        })
        .collect::<Result<Vec<_>, MoneyError>>()
        .map_err(money)?;
    Ok(ForecastProjection {
        base_month: CloseMonth::containing(base_end).to_string(),
        labels: starts
            .into_iter()
            .map(|start| CloseMonth::containing(start).to_string())
            .collect(),
        rows,
        income: summed(&income, zero).map_err(money)?,
        expenses: summed(&expenses, zero).map_err(money)?,
        result: summed(&result, zero).map_err(money)?,
    })
}

/// `list_forecasts`: the current drivers, the accounts a line may name, and the current
/// forecasts, each projected; a forecast that cannot be projected has no projection. Writes
/// nothing.
///
/// # Errors
/// Kernel errors.
pub fn list_forecasts(
    ledger: &LedgerConnection,
    _input: &ListForecastsArgs,
) -> Result<ForecastsView, ProposalError> {
    let inputs = inputs(ledger)?;
    let forecasts = stored::<ForecastDefinition>(ledger, &FORECASTS)?
        .iter()
        .map(|forecast| {
            forecast_view(
                forecast,
                projection(ledger, &inputs, &forecast.definition).ok(),
            )
        })
        .collect();
    let accounts = [AccountType::Income, AccountType::Expense]
        .into_iter()
        .flat_map(|account_type| {
            inputs
                .accounts
                .iter()
                .filter(move |account| account.active && account.account_type == account_type)
        })
        .map(|account| ForecastAccount {
            account_id: account.account_id.to_string(),
            code: account.code.clone(),
            name: account.name.clone(),
            income: account.account_type == AccountType::Income,
        })
        .collect();
    Ok(ForecastsView {
        drivers: inputs.drivers.iter().map(driver_view).collect(),
        accounts,
        forecasts,
    })
}

/// The stored text of a driver's value: a percent with two decimals, or `money_text` of an
/// amount in the book's base currency.
///
/// # Errors
/// `ShapeInvalid` for a percent that does not read or is outside -100.00 to 100.00, or an amount
/// larger than the cap; the money error of an amount that does not parse.
pub(super) fn driver_value(
    kind: DriverKind,
    text: &str,
    currency: CurrencyCode,
) -> Result<String, ProposalError> {
    Ok(match kind {
        DriverKind::Percent => two_places(i128::from(
            signed_hundredths(text)
                .filter(|q| (-MAX_PERCENT..=MAX_PERCENT).contains(q))
                .ok_or(LedgerError::ShapeInvalid)?,
        )),
        DriverKind::Amount => money_text(capped(amount_of(text.trim(), currency)?)?).text,
    })
}

/// `save_driver`: a new version of a driver (version 1 of a new one), `MASTER_DATA_CHANGED`. A
/// save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name or source, an `as_of` that is not a date, a kind other than
/// the driver's own, a percent that does not read or is outside -100.00 to 100.00, an amount
/// larger than the cap, or an id that is not a number; the money error of an amount that does
/// not parse in the book's base currency; `NotFound` for an unknown driver. Nothing is written
/// on a refusal.
pub fn save_driver(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveDriverArgs,
    utc: UtcTimestamp,
) -> Result<DriverView, ProposalError> {
    let currency = book(&*ledger)?.base_currency;
    let (name, source) = (input.name.trim(), input.source.trim());
    let as_of = input.as_of.parse::<Date>()?;
    if name.is_empty() || source.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let definition = DriverDefinition {
        kind: input.kind,
        value: driver_value(input.kind, &input.value, currency)?,
        source: source.to_owned(),
        as_of: as_of.to_string(),
    };
    let drivers = stored::<DriverDefinition>(&*ledger, &DRIVERS)?;
    let before = named(&drivers, input.driver_id.as_ref())?;
    if before.is_some_and(|latest| latest.definition.kind != input.kind) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let id = save_version(ledger, actor, utc, &DRIVERS, before, name, &definition)?;
    stored::<DriverDefinition>(&*ledger, &DRIVERS)?
        .iter()
        .find(|driver| driver.id == id)
        .map(driver_view)
        .ok_or(ProposalError::NotFound)
}

/// `save_forecast`: a new version of a forecast (version 1 of a new one), `MASTER_DATA_CHANGED`.
/// A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, a start that is not a month, months that are not a number
/// from 1 to 24, no lines or over 60, an account twice, a line whose fields are not those of
/// its method, a fixed amount larger than the cap, or an id that is not a number; `NotFound`
/// for an unknown forecast or driver, or an account that is not an income or an expense one;
/// the money error of an amount that does not parse or of a projection that does not compute.
/// Nothing is written on a refusal.
pub fn save_forecast(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveForecastArgs,
    utc: UtcTimestamp,
) -> Result<ForecastView, ProposalError> {
    let inputs = inputs(&*ledger)?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let account = |text: &str| -> Result<String, ProposalError> {
        Ok(text.parse::<AccountId>().map_err(shape)?.to_string())
    };
    let lines = input
        .lines
        .iter()
        .map(|line| {
            Ok(ForecastLine {
                account_id: account(&line.account_id)?,
                method: line.method,
                // Only a fixed line's own amount is read here; any other keeps its text, and
                // `rules` refuses its shape.
                amount: match (line.method, &line.amount, &line.driver_id, &line.base_account_id) {
                    (ForecastMethod::Fixed, Some(text), None, None) => {
                        Some(money_text(amount_of(text.trim(), inputs.currency)?).text)
                    }
                    _ => line.amount.clone(),
                },
                driver_id: line
                    .driver_id
                    .as_deref()
                    .map(|text| Ok::<_, ProposalError>(text.parse::<i64>().map_err(shape)?.to_string()))
                    .transpose()?,
                base_account_id: line.base_account_id.as_deref().map(account).transpose()?,
            })
        })
        .collect::<Result<Vec<_>, ProposalError>>()?;
    let definition = ForecastDefinition {
        start_month: input.start_month.clone(),
        months: input.months.clone(),
        lines,
    };
    let projected = projection(&*ledger, &inputs, &definition)?;
    let forecasts = stored::<ForecastDefinition>(&*ledger, &FORECASTS)?;
    let before = named(&forecasts, input.forecast_id.as_ref())?;
    let id = save_version(ledger, actor, utc, &FORECASTS, before, name, &definition)?;
    stored::<ForecastDefinition>(&*ledger, &FORECASTS)?
        .iter()
        .find(|forecast| forecast.id == id)
        .map(|forecast| forecast_view(forecast, Some(projected)))
        .ok_or(ProposalError::NotFound)
}

fn save_driver_command(
    session: &mut Session,
    arguments: SaveDriverArgs,
    clock: &dyn Clock,
) -> Result<DriverView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_driver(ledger, actor, &arguments, utc).map_err(refused)
}

fn save_forecast_command(
    session: &mut Session,
    arguments: SaveForecastArgs,
    clock: &dyn Clock,
) -> Result<ForecastView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_forecast(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    arguments: ListForecastsArgs,
    _clock: &dyn Clock,
) -> Result<ForecastsView, CommandError> {
    list_forecasts(session.connection(), &arguments).map_err(refused)
}

/// Registers the three driver and forecast commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_forecast(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveDriver,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_driver_command,
    )?;
    add_command(
        commands,
        CommandName::SaveForecast,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_forecast_command,
    )?;
    add_command(
        commands,
        CommandName::ListForecasts,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::MoneyText;

    #[test]
    fn forecast_grows_with_state_rounding() {
        let amount = |text: &str| {
            aurion_money::parse(&MoneyText {
                text: text.to_owned(),
                currency: "GBP".to_owned(),
            })
            .expect("an amount")
        };
        let texts = |months: &Vec<Money>| -> Vec<String> {
            months.iter().map(|month| money_text(*month).text).collect()
        };
        let rules = [
            Rule::Growth {
                base: amount("0.20"),
                percent: 250,
            },
            Rule::PercentOf {
                line: 0,
                percent: 4_000,
            },
            Rule::Fixed(amount("0.05")),
        ];
        let rows = project(&rules, 2).expect("a projection");
        assert_eq!(
            rows.iter().map(texts).collect::<Vec<_>>(),
            [["0.21", "0.22"], ["0.08", "0.09"], ["0.05", "0.05"]]
        );
        let all = totals(&[true, false, false], &rows, amount("0.00")).expect("totals");
        assert_eq!(
            all.iter().map(texts).collect::<Vec<_>>(),
            [["0.21", "0.22"], ["0.13", "0.14"], ["0.08", "0.08"]]
        );

        let fall = Rule::Growth {
            base: amount("-0.20"),
            percent: 250,
        };
        let fallen = project(&[fall], 1).expect("a projection");
        assert_eq!(fallen.iter().map(texts).collect::<Vec<_>>(), [["-0.21"]]);

        assert_eq!(signed_hundredths("-2.5"), Some(-250));
        assert_eq!(signed_hundredths("-"), None);
    }
}
