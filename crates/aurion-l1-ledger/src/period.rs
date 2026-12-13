//! L1 `period`: fiscal years, the ledger policy, the lock date, statutory
//! periods, management slices, and the year-end close and reopen (S08, D-48 to
//! D-51, D-171, D-176, D-187).
//!
//! Periods are date ranges: a document carries dates and a boolean `adjustment`
//! flag, never a period id. Every record here is insert-only: a change is a new
//! row. L1 does no role check (L4 `permissions` does) and names no country.
//!
//! A management slice and a statutory period are different types with no
//! conversion between them, so a statutory query cannot be handed a slice:
//!
//! ```compile_fail
//! use aurion_l1_ledger::period::{ManagementSliceId, StatutoryPeriodId};
//! fn statutory(_: StatutoryPeriodId) {}
//! fn slice_as_statutory(slice: ManagementSliceId) {
//!     statutory(slice);
//! }
//! ```

use std::collections::BTreeMap;

use aurion_l0_platform::crypto::{Credential, KeySlotSet, unwrap_key};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::audit::{self, AuditAction, AuditEventDraft, HumanActor, MasterDataReceipt, Reason};
use crate::canonical::ObjectBuilder;
use crate::chart::{self, AccountId, AccountType};
use crate::connection::Unit;
use crate::ids::opaque_id;
use crate::posting::{
    self, BookId, CommitReceipt, CurrentDate, DateRange, DocumentDates, DocumentIntent, DocumentType,
    IdempotencyKey, IntentHeader, IntentLine, PeriodSelector, PostingLine, ProvenanceFacts,
    ReversalRequest,
};
use crate::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};

opaque_id!(
    /// A fiscal year.
    FiscalYearId
);
opaque_id!(
    /// A statutory period.
    StatutoryPeriodId
);
opaque_id!(
    /// A management slice. It has no conversion to a [`StatutoryPeriodId`].
    ManagementSliceId
);

/// The obligation code of the statutory periods of a vault that uses the manual
/// tax determiner, and of every tax component it writes (S08).
pub const MANUAL_OBLIGATION: &str = "manual";

/// How far back a posting may go (D-99).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackPostingLimit {
    /// No limit.
    None,
    /// A posting into a period is refused once the following period has ended.
    RefusedAfterFollowingPeriodEnds,
}

/// The ledger policy: rules of the book that a cartridge may tighten and nobody
/// may relax (D-99, D-187). Data only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerPolicy {
    /// Whether a closed year may be reopened.
    pub year_reopen_allowed: bool,
    /// Whether a fiscal year may have an adjustment period.
    pub adjustment_period_allowed: bool,
    /// Whether the lock date may move back.
    pub lock_move_back_allowed: bool,
    /// How far back a posting may go.
    pub back_posting_limit: BackPostingLimit,
    /// The longest fiscal year, in months.
    pub max_year_months: u32,
    /// The longest first fiscal year the policy allows, when it lists that
    /// kind of exception (`long_year_exceptions` `FirstYear`, S09).
    #[serde(default)]
    pub first_year_max_months: Option<u32>,
    /// The longest final fiscal year the policy allows, when it lists that
    /// kind of exception (`long_year_exceptions` `Cessation`, S09).
    #[serde(default)]
    pub cessation_max_months: Option<u32>,
}

/// The kinds of fiscal year longer than the policy's plain maximum (S09).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LongYearKind {
    /// The first fiscal year of a business.
    FirstYear,
    /// The final fiscal year of a business that ceases.
    Cessation,
}

impl LongYearKind {
    /// The text recorded in the audit row.
    #[must_use]
    pub fn as_text(self) -> &'static str {
        match self {
            LongYearKind::FirstYear => "first_year",
            LongYearKind::Cessation => "cessation",
        }
    }
}

impl LedgerPolicy {
    /// The longest year of `kind` this policy allows, if it lists the kind.
    #[must_use]
    pub fn long_year_max(&self, kind: LongYearKind) -> Option<u32> {
        match kind {
            LongYearKind::FirstYear => self.first_year_max_months,
            LongYearKind::Cessation => self.cessation_max_months,
        }
    }

    /// The Default policy of every Horizon 1 vault: reopen, the adjustment
    /// period and Owner lock-date move-back allowed, no back-posting limit, a
    /// twelve-month fiscal year at most.
    #[must_use]
    pub fn default_policy() -> LedgerPolicy {
        LedgerPolicy {
            year_reopen_allowed: true,
            adjustment_period_allowed: true,
            lock_move_back_allowed: true,
            back_posting_limit: BackPostingLimit::None,
            max_year_months: 12,
            first_year_max_months: None,
            cessation_max_months: None,
        }
    }

    /// Whether `newer` relaxes any rule of this policy (D-187).
    #[must_use]
    pub fn relaxed_by(&self, newer: &LedgerPolicy) -> bool {
        (!self.year_reopen_allowed && newer.year_reopen_allowed)
            || (!self.adjustment_period_allowed && newer.adjustment_period_allowed)
            || (!self.lock_move_back_allowed && newer.lock_move_back_allowed)
            || (self.back_posting_limit == BackPostingLimit::RefusedAfterFollowingPeriodEnds
                && newer.back_posting_limit == BackPostingLimit::None)
            || newer.max_year_months > self.max_year_months
            // A long-year exception that is added or made longer relaxes the
            // policy; `None` counts as shorter than any `Some`.
            || newer.first_year_max_months > self.first_year_max_months
            || newer.cessation_max_months > self.cessation_max_months
    }
}

/// Where a policy comes from (D-99).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicySource {
    /// The Default policy.
    Default,
    /// The policy of a pinned cartridge pack, built by L3 from the pack's
    /// data (S09). L1 reads no pack.
    Pack(LedgerPolicy),
    /// A fixture policy, compiled only in test builds.
    #[cfg(feature = "test-fixtures")]
    Fixture(LedgerPolicy),
}

impl PolicySource {
    /// The text a policy version row stores.
    #[must_use]
    pub fn as_text(&self) -> &'static str {
        match self {
            PolicySource::Default => "default",
            PolicySource::Pack(_) => "pack",
            #[cfg(feature = "test-fixtures")]
            PolicySource::Fixture(_) => "fixture",
        }
    }

    /// The policy this source names.
    #[must_use]
    pub fn policy(&self) -> LedgerPolicy {
        match self {
            PolicySource::Default => LedgerPolicy::default_policy(),
            PolicySource::Pack(policy) => *policy,
            #[cfg(feature = "test-fixtures")]
            PolicySource::Fixture(policy) => *policy,
        }
    }
}

/// What a person types to define a fiscal year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FiscalYearSpec {
    /// The book.
    pub book_id: BookId,
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
    /// Whether the year has an adjustment period after its last month.
    pub adjustment_period: bool,
    /// The kind of longer fiscal year the Owner applies, where the policy
    /// lists it (S09). `None`: a plain year, at most the policy's maximum.
    #[serde(default)]
    pub long_year: Option<LongYearKind>,
}

/// A fiscal year with whether it is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiscalYearView {
    /// The year.
    pub fiscal_year_id: FiscalYearId,
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
    /// Whether it has an adjustment period.
    pub adjustment_period: bool,
    /// Whether its year-end close is posted and not reversed.
    pub closed: bool,
}

/// The lock date and the fiscal years of a book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiscalYearList {
    /// The lock date; absent when none is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_date: Option<Date>,
    /// The fiscal years, oldest first.
    pub years: Vec<FiscalYearView>,
}

/// A change of the lock date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockChange {
    /// The book.
    pub book_id: BookId,
    /// The new lock date.
    pub date: Date,
    /// Why; required to move the date back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
}

/// What a lock change returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockReceipt {
    /// The book.
    pub book_id: BookId,
    /// The lock date before; absent when there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Date>,
    /// The lock date now.
    pub new: Date,
    /// The sequence number of the audit row.
    pub audit_seq: i64,
}

/// The state of a statutory period: Open, Prepared (a return draft was built for it)
/// or Finalised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatutoryPeriodState {
    /// Open to tax-affecting postings.
    Open,
    /// Prepared: a return draft was built (S11). A tax-affecting posting into it
    /// returns it to Open.
    Prepared,
    /// Finalised: a tax-affecting posting into it is refused.
    Finalised,
}

impl StatutoryPeriodState {
    fn as_text(self) -> &'static str {
        match self {
            StatutoryPeriodState::Open => "open",
            StatutoryPeriodState::Prepared => "prepared",
            StatutoryPeriodState::Finalised => "finalised",
        }
    }

    fn from_text(text: &str) -> Option<Self> {
        match text {
            "open" => Some(StatutoryPeriodState::Open),
            "prepared" => Some(StatutoryPeriodState::Prepared),
            "finalised" => Some(StatutoryPeriodState::Finalised),
            _ => None,
        }
    }
}

/// What a person types to define a statutory period by hand (D-49).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatutoryPeriodSpec {
    /// The book.
    pub book_id: BookId,
    /// The obligation code; `manual` under the manual determiner.
    pub obligation: String,
    /// The period's code.
    pub code: String,
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
}

/// Which statutory periods to list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatutoryPeriodFilter {
    /// The book.
    pub book_id: BookId,
    /// Only this obligation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obligation: Option<String>,
    /// Only periods containing this date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containing: Option<Date>,
    /// Only periods in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StatutoryPeriodState>,
}

/// A statutory period with its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatutoryPeriodView {
    /// The period.
    pub statutory_period_id: StatutoryPeriodId,
    /// Its obligation.
    pub obligation: String,
    /// Its code.
    pub code: String,
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
    /// Its state.
    pub state: StatutoryPeriodState,
}

/// A move of a statutory period between states.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatutoryTransition {
    /// The period.
    pub statutory_period_id: StatutoryPeriodId,
    /// The state to move to.
    pub to: StatutoryPeriodState,
    /// Why; required to return a Finalised period to Open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
}

/// What a person types to define a management slice (D-50).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagementSliceSpec {
    /// The book.
    pub book_id: BookId,
    /// The slice's name.
    pub name: String,
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
}

/// A management slice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagementSliceView {
    /// The slice.
    pub management_slice_id: ManagementSliceId,
    /// Its name.
    pub name: String,
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
}

/// Data only: which account class closes to which account. The default closes
/// Income and Expense accounts to the retained-earnings account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClosePlan {
    /// The account class and the account its balances close to.
    pub entries: Vec<(AccountType, AccountId)>,
}

// ---- reading -----------------------------------------------------------------

fn corrupt(what: &str) -> LedgerError {
    LedgerError::StorageFailed(format!("an l1_ period table holds an unreadable {what}"))
}

fn date_of(text: &str) -> Result<Date, LedgerError> {
    text.parse::<Date>().map_err(|_| corrupt("date"))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct YearRow {
    pub(crate) id: i64,
    pub(crate) start: Date,
    pub(crate) end: Date,
    pub(crate) adjustment: bool,
}

pub(crate) fn years_in(connection: &Connection, book: BookId) -> Result<Vec<YearRow>, LedgerError> {
    let mut statement = connection.prepare(
        "SELECT fiscal_year_id, start_date, end_date, adjustment_period FROM l1_fiscal_year \
         WHERE book_id = ?1 ORDER BY start_date",
    )?;
    let rows = statement.query_map([book.0], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, bool>(3)?,
        ))
    })?;
    let mut years = Vec::new();
    for row in rows {
        let (id, start, end, adjustment) = row?;
        years.push(YearRow {
            id,
            start: date_of(&start)?,
            end: date_of(&end)?,
            adjustment,
        });
    }
    Ok(years)
}

/// The lock date of a book, when one is set.
pub fn lock_date(
    ledger: &(impl crate::LedgerRead + ?Sized),
    book: BookId,
) -> Result<Option<Date>, LedgerError> {
    lock_in(ledger.read_sql(), book)
}

pub(crate) fn lock_in(connection: &Connection, book: BookId) -> Result<Option<Date>, LedgerError> {
    let text: Option<String> = connection
        .query_row(
            "SELECT lock_date FROM l1_lock_date_version WHERE book_id = ?1 \
             ORDER BY lock_version_id DESC LIMIT 1",
            [book.0],
            |row| row.get(0),
        )
        .optional()?;
    text.as_deref().map(date_of).transpose()
}

/// The newest year-end row of a year: its kind and document.
fn year_state(connection: &Connection, year: i64) -> Result<Option<(String, i64)>, LedgerError> {
    Ok(connection
        .query_row(
            "SELECT kind, document_id FROM l1_year_close WHERE fiscal_year_id = ?1 \
             ORDER BY year_close_id DESC LIMIT 1",
            [year],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn is_closed(connection: &Connection, year: i64) -> Result<bool, LedgerError> {
    Ok(year_state(connection, year)?.is_some_and(|(kind, _)| kind == "close"))
}

pub(crate) fn policy_in(
    connection: &Connection,
    book: BookId,
    date: Date,
) -> Result<LedgerPolicy, LedgerError> {
    type PolicyRow = (bool, bool, bool, String, i64, Option<i64>, Option<i64>);
    let row: Option<PolicyRow> = connection
        .query_row(
            "SELECT year_reopen_allowed, adjustment_period_allowed, lock_move_back_allowed, \
             back_posting_limit, max_year_months, first_year_max_months, cessation_max_months \
             FROM l1_ledger_policy_version \
             WHERE book_id = ?1 AND valid_from <= ?2 \
             ORDER BY valid_from DESC, policy_version_id DESC LIMIT 1",
            params![book.0, date.to_string()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .optional()?;
    let (reopen, adjustment, move_back, limit, months, first_year, cessation) =
        row.ok_or_else(|| corrupt("policy"))?;
    let optional_months = |value: Option<i64>| -> Result<Option<u32>, LedgerError> {
        value
            .map(|months| u32::try_from(months).map_err(|_| corrupt("long-year length")))
            .transpose()
    };
    Ok(LedgerPolicy {
        year_reopen_allowed: reopen,
        adjustment_period_allowed: adjustment,
        lock_move_back_allowed: move_back,
        back_posting_limit: match limit.as_str() {
            "none" => BackPostingLimit::None,
            "refused_after_following_period_ends" => {
                BackPostingLimit::RefusedAfterFollowingPeriodEnds
            }
            _ => return Err(corrupt("back-posting limit")),
        },
        max_year_months: u32::try_from(months).map_err(|_| corrupt("year length"))?,
        first_year_max_months: optional_months(first_year)?,
        cessation_max_months: optional_months(cessation)?,
    })
}

fn limit_text(limit: BackPostingLimit) -> &'static str {
    match limit {
        BackPostingLimit::None => "none",
        BackPostingLimit::RefusedAfterFollowingPeriodEnds => "refused_after_following_period_ends",
    }
}

/// `l1.period.ledger_policy`: the policy in force on `date`. Writes nothing.
pub fn ledger_policy(
    ledger: &(impl LedgerRead + ?Sized),
    book: BookId,
    date: Date,
) -> Result<LedgerPolicy, LedgerError> {
    policy_in(ledger.read_sql(), book, date)
}

/// `l1.period.list_fiscal_years`: the lock date and the fiscal years, oldest
/// first. Writes nothing.
pub fn list_fiscal_years(
    ledger: &(impl LedgerRead + ?Sized),
    book: BookId,
) -> Result<FiscalYearList, LedgerError> {
    let connection = ledger.read_sql();
    let mut years = Vec::new();
    for year in years_in(connection, book)? {
        years.push(FiscalYearView {
            fiscal_year_id: FiscalYearId(year.id),
            start: year.start,
            end: year.end,
            adjustment_period: year.adjustment,
            closed: is_closed(connection, year.id)?,
        });
    }
    Ok(FiscalYearList {
        lock_date: lock_in(connection, book)?,
        years,
    })
}

/// `l1.period.list_management_slices`.
pub fn list_management_slices(
    ledger: &(impl LedgerRead + ?Sized),
    book: BookId,
) -> Result<Vec<ManagementSliceView>, LedgerError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT management_slice_id, name, start_date, end_date FROM l1_management_slice \
         WHERE book_id = ?1 ORDER BY management_slice_id",
    )?;
    let rows = statement.query_map([book.0], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    let mut slices = Vec::new();
    for row in rows {
        let (id, name, start, end) = row?;
        slices.push(ManagementSliceView {
            management_slice_id: ManagementSliceId(id),
            name,
            start: date_of(&start)?,
            end: date_of(&end)?,
        });
    }
    Ok(slices)
}

/// `l1.period.list_statutory_periods`.
pub fn list_statutory_periods(
    ledger: &(impl LedgerRead + ?Sized),
    filter: &StatutoryPeriodFilter,
) -> Result<Vec<StatutoryPeriodView>, LedgerError> {
    let connection = ledger.read_sql();
    let mut statement = connection.prepare(
        "SELECT period.statutory_period_id, period.obligation, period.code, period.start_date, \
         period.end_date, (SELECT state FROM l1_statutory_period_state AS state \
         WHERE state.statutory_period_id = period.statutory_period_id \
         ORDER BY state.state_id DESC LIMIT 1) FROM l1_statutory_period AS period \
         WHERE period.book_id = ?1 ORDER BY period.start_date, period.statutory_period_id",
    )?;
    let rows = statement.query_map([filter.book_id.0], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
        ))
    })?;
    let mut views = Vec::new();
    for row in rows {
        let (id, obligation, code, start, end, state) = row?;
        let view = StatutoryPeriodView {
            statutory_period_id: StatutoryPeriodId(id),
            obligation,
            code,
            start: date_of(&start)?,
            end: date_of(&end)?,
            state: StatutoryPeriodState::from_text(&state).ok_or_else(|| corrupt("state"))?,
        };
        let keep = filter
            .obligation
            .as_ref()
            .is_none_or(|obligation| *obligation == view.obligation)
            && filter
                .containing
                .is_none_or(|date| view.start <= date && date <= view.end)
            && filter.state.is_none_or(|state| state == view.state);
        if keep {
            views.push(view);
        }
    }
    Ok(views)
}

/// The date range a selector names. A management slice, a fiscal year and a month
/// of one are resolved here; a range is itself (D-177, D-50).
pub(crate) fn resolve_selector(
    connection: &Connection,
    selector: &PeriodSelector,
) -> Result<DateRange, LedgerError> {
    match *selector {
        PeriodSelector::Range(range) => Ok(range),
        PeriodSelector::Year(year) => {
            let row = year_row(connection, year)?;
            Ok(DateRange {
                start: row.start,
                end: row.end,
            })
        }
        PeriodSelector::Month(year, number) => {
            let row = year_row(connection, year)?;
            if number == 0 {
                return Err(LedgerError::InvalidRange);
            }
            let from_start = i64::from(row.start.year()) * 12
                + i64::from(row.start.month() - 1)
                + i64::from(number - 1);
            let (y, m) = (from_start / 12, from_start % 12 + 1);
            let first = Date::from_ymd(
                i32::try_from(y).map_err(|_| LedgerError::InvalidRange)?,
                u8::try_from(m).map_err(|_| LedgerError::InvalidRange)?,
                1,
            )
            .ok_or(LedgerError::InvalidRange)?;
            let start = first.max(row.start);
            let end = first.month_end().min(row.end);
            if start > row.end || start > end {
                return Err(LedgerError::InvalidRange);
            }
            Ok(DateRange { start, end })
        }
        PeriodSelector::Slice(slice) => {
            let found: Option<(String, String)> = connection
                .query_row(
                    "SELECT start_date, end_date FROM l1_management_slice \
                     WHERE management_slice_id = ?1",
                    [slice.0],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let (start, end) = found.ok_or(LedgerError::NotFound)?;
            Ok(DateRange {
                start: date_of(&start)?,
                end: date_of(&end)?,
            })
        }
    }
}

fn year_row(connection: &Connection, year: FiscalYearId) -> Result<YearRow, LedgerError> {
    let found: Option<(String, String, bool)> = connection
        .query_row(
            "SELECT start_date, end_date, adjustment_period FROM l1_fiscal_year \
             WHERE fiscal_year_id = ?1",
            [year.0],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (start, end, adjustment) = found.ok_or(LedgerError::NotFound)?;
    Ok(YearRow {
        id: year.0,
        start: date_of(&start)?,
        end: date_of(&end)?,
        adjustment,
    })
}

// ---- the checks `validate` and `commit_reversal` run -------------------------

/// The end of the period that follows the one `date` is in, when there is one.
fn following_period_end(years: &[YearRow], year: &YearRow, date: Date, adjustment: bool) -> Option<Date> {
    let next_year = || {
        year.end
            .add_days(1)
            .and_then(|day| years.iter().find(|candidate| candidate.start == day))
            .map(|candidate| candidate.start.month_end().min(candidate.end))
    };
    if adjustment {
        return next_year();
    }
    let month_end = date.month_end().min(year.end);
    if month_end < year.end {
        return month_end
            .add_days(1)
            .map(|first| first.month_end().min(year.end));
    }
    if year.adjustment {
        return Some(year.end);
    }
    next_year()
}

fn statutory_finalised(
    connection: &Connection,
    book: BookId,
    obligation: &str,
    date: Date,
) -> Result<bool, LedgerError> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM l1_statutory_period AS period \
         WHERE period.book_id = ?1 AND period.obligation = ?2 AND period.start_date <= ?3 \
         AND period.end_date >= ?3 AND (SELECT state FROM l1_statutory_period_state AS state \
         WHERE state.statutory_period_id = period.statutory_period_id \
         ORDER BY state.state_id DESC LIMIT 1) = 'finalised')",
        params![book.0, obligation, date.to_string()],
        |row| row.get(0),
    )?)
}

/// A tax-affecting posting (one carrying a tax component) into a Finalised
/// statutory period is refused, per obligation. A component that names no
/// obligation belongs to `manual`.
pub(crate) fn check_statutory(
    connection: &Connection,
    intent: &DocumentIntent,
) -> Result<(), LedgerError> {
    let mut obligations: Vec<String> = Vec::new();
    for entry in &intent.tax_components {
        let named: Vec<&str> = entry
            .component
            .obligation_periods
            .iter()
            .map(|period| period.obligation.as_str())
            .collect();
        let names = if named.is_empty() {
            vec![MANUAL_OBLIGATION]
        } else {
            named
        };
        for name in names {
            if !obligations.iter().any(|known| known == name) {
                obligations.push(name.to_owned());
            }
        }
    }
    for obligation in &obligations {
        if statutory_finalised(
            connection,
            intent.header.book_id,
            obligation,
            intent.header.dates.date,
        )? {
            return Err(LedgerError::StatutoryPeriodFinalised);
        }
    }
    Ok(())
}

/// The period, lock-date and policy checks of `l1.posting.validate` (D-171): a
/// date no fiscal year contains is `NoFiscalYear` once the book has a fiscal year;
/// the adjustment flag needs a year with an adjustment period that the policy
/// allows; the lock date refuses a date on or before it; the policy's back-posting
/// limit is evaluated against `current`; a tax-affecting posting into a Finalised
/// statutory period is refused. A book with no fiscal year gets no period or
/// back-posting check, keeps its lock-date and statutory checks, and refuses an
/// adjustment intent.
pub(crate) fn check_posting(
    connection: &Connection,
    intent: &DocumentIntent,
    current: CurrentDate,
) -> Result<(), LedgerError> {
    let book = intent.header.book_id;
    let date = intent.header.dates.date;
    let years = years_in(connection, book)?;
    let year = years
        .iter()
        .find(|candidate| candidate.start <= date && date <= candidate.end);
    if !years.is_empty() && year.is_none() {
        return Err(LedgerError::NoFiscalYear);
    }
    let policy = policy_in(connection, book, current.0)?;
    if intent.header.adjustment {
        if !year.is_some_and(|found| found.adjustment) {
            return Err(LedgerError::NoAdjustmentPeriod);
        }
        if !policy.adjustment_period_allowed {
            return Err(LedgerError::AdjustmentPeriodNotAllowed);
        }
    }
    if lock_in(connection, book)?.is_some_and(|lock| date <= lock) {
        return Err(LedgerError::DateLocked);
    }
    if policy.back_posting_limit == BackPostingLimit::RefusedAfterFollowingPeriodEnds
        && year
            .and_then(|found| following_period_end(&years, found, date, intent.header.adjustment))
            .is_some_and(|following_end| following_end < current.0)
    {
        return Err(LedgerError::BackPostingRefused);
    }
    check_statutory(connection, intent)
}

/// The checks of a reversal: the lock date and, once the book has a fiscal year,
/// the year; a tax-affecting reversal into a Finalised statutory period is refused.
pub(crate) fn check_reversal(
    connection: &Connection,
    intent: &DocumentIntent,
    skip_lock: bool,
) -> Result<(), LedgerError> {
    let book = intent.header.book_id;
    let date = intent.header.dates.date;
    let years = years_in(connection, book)?;
    if !years.is_empty()
        && !years
            .iter()
            .any(|candidate| candidate.start <= date && date <= candidate.end)
    {
        return Err(LedgerError::NoFiscalYear);
    }
    if !skip_lock && lock_in(connection, book)?.is_some_and(|lock| date <= lock) {
        return Err(LedgerError::DateLocked);
    }
    check_statutory(connection, intent)
}

// ---- writing -----------------------------------------------------------------

fn append(
    unit: &Unit<'_>,
    action: &str,
    object_ref: String,
    payload: ObjectBuilder,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<i64, LedgerError> {
    let appended = audit::append_in(
        unit.connection,
        unit.registry,
        &AuditEventDraft {
            action: AuditAction::new(action)?,
            object_ref,
            payload_digest: payload.build().digest(),
            utc,
        },
        &actor.actor_ref(),
    )?;
    Ok(appended.seq)
}

fn tidy(text: &str) -> bool {
    !text.is_empty() && text.trim() == text
}

/// `l1.period.create_fiscal_year`: defines a fiscal year with monthly periods and
/// an optional adjustment period, and writes `POLICY_CHANGED`.
///
/// Errors: `InvalidRange`; `AdjustmentPeriodNotAllowed`; `YearTooLong`;
/// `OverlapsYear`; `NotFound` for an unknown book. Nothing is written on an error.
pub fn create_fiscal_year(
    ledger: &mut LedgerConnection,
    spec: &FiscalYearSpec,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<FiscalYearId, LedgerError> {
    ledger.unit(|unit| {
        let connection = unit.connection;
        chart::book_in(connection)?
            .filter(|book| book.book_id == spec.book_id)
            .ok_or(LedgerError::NotFound)?;
        if spec.end < spec.start {
            return Err(LedgerError::InvalidRange);
        }
        let policy = policy_in(connection, spec.book_id, utc.date())?;
        if spec.adjustment_period && !policy.adjustment_period_allowed {
            return Err(LedgerError::AdjustmentPeriodNotAllowed);
        }
        let months = spec.start.months_through(spec.end);
        // A longer year needs an exception the policy lists (S09): an
        // unlisted kind is refused, a listed kind has its own maximum.
        let allowed_months = match spec.long_year {
            None => i64::from(policy.max_year_months),
            Some(kind) => i64::from(
                policy
                    .long_year_max(kind)
                    .ok_or(LedgerError::LongYearExceptionNotAllowed)?,
            )
            .max(i64::from(policy.max_year_months)),
        };
        if months > allowed_months {
            return Err(LedgerError::YearTooLong);
        }
        for year in years_in(connection, spec.book_id)? {
            if spec.start <= year.end && year.start <= spec.end {
                return Err(LedgerError::OverlapsYear);
            }
        }
        let next: i64 = connection.query_row(
            "SELECT COALESCE(MAX(fiscal_year_id), 0) + 1 FROM l1_fiscal_year",
            [],
            |row| row.get(0),
        )?;
        let seq = append(
            unit,
            "POLICY_CHANGED",
            format!("fiscal_year:{next}"),
            {
                let object = ObjectBuilder::new()
                    .text("start", spec.start.to_string())
                    .text("end", spec.end.to_string())
                    .flag("adjustment_period", spec.adjustment_period);
                match spec.long_year {
                    Some(kind) => object.text("long_year_exception", kind.as_text().to_owned()),
                    None => object,
                }
            },
            actor,
            utc,
        )?;
        connection.execute(
            "INSERT INTO l1_fiscal_year (fiscal_year_id, book_id, start_date, end_date, \
             adjustment_period, audit_seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                next,
                spec.book_id.0,
                spec.start.to_string(),
                spec.end.to_string(),
                spec.adjustment_period,
                seq
            ],
        )?;
        Ok(FiscalYearId(next))
    })
}

fn policy_digest(policy: &LedgerPolicy) -> String {
    ObjectBuilder::new()
        .flag("year_reopen_allowed", policy.year_reopen_allowed)
        .flag("adjustment_period_allowed", policy.adjustment_period_allowed)
        .flag("lock_move_back_allowed", policy.lock_move_back_allowed)
        .text("back_posting_limit", limit_text(policy.back_posting_limit))
        .integer("max_year_months", i64::from(policy.max_year_months))
        // The long-year fields join the digest only when set, so the digest
        // of a policy without exceptions is the one S08 recorded.
        .optional_integer("first_year_max_months", policy.first_year_max_months.map(i64::from))
        .optional_integer("cessation_max_months", policy.cessation_max_months.map(i64::from))
        .build()
        .digest()
}

/// The first policy version of a book, written inside the act that creates it
/// (D-151); it has no audit row of its own.
pub(crate) fn seed_policy(
    connection: &Connection,
    book: BookId,
    policy: &LedgerPolicy,
    source: &str,
) -> Result<(), LedgerError> {
    connection.execute(
        "INSERT INTO l1_ledger_policy_version (book_id, valid_from, year_reopen_allowed, \
         adjustment_period_allowed, lock_move_back_allowed, back_posting_limit, \
         max_year_months, source, first_year_max_months, cessation_max_months) \
         VALUES (?1, '0001-01-01', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            book.0,
            policy.year_reopen_allowed,
            policy.adjustment_period_allowed,
            policy.lock_move_back_allowed,
            limit_text(policy.back_posting_limit),
            policy.max_year_months,
            source,
            policy.first_year_max_months,
            policy.cessation_max_months
        ],
    )?;
    Ok(())
}

/// `l1.period.apply_ledger_policy`: inserts a new policy version row, valid from
/// the date of `utc`, and writes `POLICY_CHANGED`. A change that relaxes any rule
/// of the policy in force is refused whatever its source; a tightening is accepted.
///
/// Errors: `RelaxationRefused`; `NotFound`. Nothing is written on an error.
pub fn apply_ledger_policy(
    ledger: &mut LedgerConnection,
    book: BookId,
    policy: &LedgerPolicy,
    source: &PolicySource,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, LedgerError> {
    ledger.unit(|unit| apply_ledger_policy_in(unit, book, policy, source, actor, utc))
}

/// `apply_ledger_policy` inside a unit that is already open, so that
/// `l3.rate_tables.pin_pack_set` can apply a pack's policy in the same
/// transaction as the pin (D-194).
pub(crate) fn apply_ledger_policy_in(
    unit: &Unit<'_>,
    book: BookId,
    policy: &LedgerPolicy,
    source: &PolicySource,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, LedgerError> {
    let connection = unit.connection;
    chart::book_in(connection)?
        .filter(|found| found.book_id == book)
        .ok_or(LedgerError::NotFound)?;
    let current = policy_in(connection, book, utc.date())?;
    if current.relaxed_by(policy) {
        return Err(LedgerError::RelaxationRefused);
    }
    let before = policy_digest(&current);
    let after = policy_digest(policy);
    let seq = append(
        unit,
        "POLICY_CHANGED",
        "ledger_policy".to_owned(),
        ObjectBuilder::new()
            .text("before_digest", before.clone())
            .text("after_digest", after.clone()),
        actor,
        utc,
    )?;
    connection.execute(
        "INSERT INTO l1_ledger_policy_version (book_id, valid_from, year_reopen_allowed, \
         adjustment_period_allowed, lock_move_back_allowed, back_posting_limit, \
         max_year_months, source, audit_seq, first_year_max_months, cessation_max_months) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            book.0,
            utc.date().to_string(),
            policy.year_reopen_allowed,
            policy.adjustment_period_allowed,
            policy.lock_move_back_allowed,
            limit_text(policy.back_posting_limit),
            policy.max_year_months,
            source.as_text(),
            seq,
            policy.first_year_max_months,
            policy.cessation_max_months
        ],
    )?;
    let version: i64 = connection.query_row(
        "SELECT COUNT(*) FROM l1_ledger_policy_version WHERE book_id = ?1",
        [book.0],
        |row| row.get(0),
    )?;
    Ok(MasterDataReceipt {
        object_ref: "ledger_policy".to_owned(),
        version,
        before_digest: Some(before),
        after_digest: after,
        audit_seq: seq,
    })
}

fn insert_lock(
    unit: &Unit<'_>,
    book: BookId,
    previous: Option<Date>,
    new: Date,
    reason: Option<&Reason>,
    seq: i64,
) -> Result<(), LedgerError> {
    unit.connection.execute(
        "INSERT INTO l1_lock_date_version (book_id, lock_date, previous_lock_date, reason, \
         audit_seq) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            book.0,
            new.to_string(),
            previous.map(|date| date.to_string()),
            reason.map(Reason::as_str),
            seq
        ],
    )?;
    Ok(())
}

fn lock_payload(previous: Option<Date>, new: Date, reason: Option<&Reason>) -> ObjectBuilder {
    ObjectBuilder::new()
        .optional_text("previous", previous.map(|date| date.to_string()))
        .text("new", new.to_string())
        .optional_text("reason", reason.map(|reason| reason.as_str().to_owned()))
}

/// Proof that the person re-entered a passphrase that opens their own key slot. Moving the
/// lock date back is the one way into a locked period, and it takes this proof (owner decision
/// of 13 December 2026): no engine, automation or other non-human path holds a passphrase.
#[derive(Debug)]
pub struct PassphraseChecked(());

impl PassphraseChecked {
    /// Checks `passphrase` against `own_slots`, the person's own user key slot only.
    ///
    /// Errors: `PassphraseRequired` for an empty one; `PassphraseWrong`.
    pub fn verify(own_slots: &KeySlotSet, passphrase: &str) -> Result<PassphraseChecked, LedgerError> {
        if passphrase.is_empty() {
            return Err(LedgerError::PassphraseRequired);
        }
        unwrap_key(own_slots, &Credential::Passphrase(passphrase.to_owned()))
            .map(|_| PassphraseChecked(()))
            .map_err(|_| LedgerError::PassphraseWrong)
    }
}

/// `l1.period.set_lock_date`: a move forward needs nothing more; a move back is refused
/// with `PassphraseRequired` here and goes through `move_lock_date_back`.
///
/// Errors: as `move_lock_date_back`, and `PassphraseRequired` for a move back.
pub fn set_lock_date(
    ledger: &mut LedgerConnection,
    change: &LockChange,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<LockReceipt, LedgerError> {
    set_lock_in(ledger, change, actor, utc, None)
}

/// `l1.period.move_lock_date_back`: a move back needs the person's re-entered passphrase,
/// the policy's permission, a reason and a `LOCK_DATE_MOVED` row holding it, and is refused
/// to a date before an unreversed YearEndClose. A move forward works here too.
///
/// Errors: `BeforeUnreversedClose`; `MoveBackNotAllowed`; `ReasonRequired`;
/// `ShapeInvalid` for the date it is already; `NotFound`. Nothing is written on
/// an error.
pub fn move_lock_date_back(
    ledger: &mut LedgerConnection,
    change: &LockChange,
    actor: &HumanActor,
    utc: UtcTimestamp,
    checked: &PassphraseChecked,
) -> Result<LockReceipt, LedgerError> {
    set_lock_in(ledger, change, actor, utc, Some(checked))
}

fn set_lock_in(
    ledger: &mut LedgerConnection,
    change: &LockChange,
    actor: &HumanActor,
    utc: UtcTimestamp,
    checked: Option<&PassphraseChecked>,
) -> Result<LockReceipt, LedgerError> {
    ledger.unit(|unit| {
        let connection = unit.connection;
        chart::book_in(connection)?
            .filter(|book| book.book_id == change.book_id)
            .ok_or(LedgerError::NotFound)?;
        let previous = lock_in(connection, change.book_id)?;
        if previous == Some(change.date) {
            return Err(LedgerError::ShapeInvalid);
        }
        if previous.is_some_and(|lock| change.date < lock) {
            for year in years_in(connection, change.book_id)? {
                if change.date < year.end && is_closed(connection, year.id)? {
                    return Err(LedgerError::BeforeUnreversedClose);
                }
            }
            let policy = policy_in(connection, change.book_id, utc.date())?;
            if !policy.lock_move_back_allowed {
                return Err(LedgerError::MoveBackNotAllowed);
            }
            if change.reason.is_none() {
                return Err(LedgerError::ReasonRequired);
            }
            if checked.is_none() {
                return Err(LedgerError::PassphraseRequired);
            }
        }
        let seq = append(
            unit,
            "LOCK_DATE_MOVED",
            format!("book:{}", change.book_id),
            lock_payload(previous, change.date, change.reason.as_ref()),
            actor,
            utc,
        )?;
        insert_lock(unit, change.book_id, previous, change.date, change.reason.as_ref(), seq)?;
        Ok(LockReceipt {
            book_id: change.book_id,
            previous,
            new: change.date,
            audit_seq: seq,
        })
    })
}

/// `l1.period.define_statutory_period`: a period with dates typed by hand (D-49),
/// Open; writes `POLICY_CHANGED`.
///
/// Errors: `ShapeInvalid` for an obligation or a code with nothing in it;
/// `InvalidRange`; `OverlapsPeriod`; `NotFound`.
pub fn define_statutory_period(
    ledger: &mut LedgerConnection,
    spec: &StatutoryPeriodSpec,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<StatutoryPeriodId, LedgerError> {
    if !tidy(&spec.obligation) || !tidy(&spec.code) {
        return Err(LedgerError::ShapeInvalid);
    }
    ledger.unit(|unit| {
        let connection = unit.connection;
        chart::book_in(connection)?
            .filter(|book| book.book_id == spec.book_id)
            .ok_or(LedgerError::NotFound)?;
        if spec.end < spec.start {
            return Err(LedgerError::InvalidRange);
        }
        let overlaps: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM l1_statutory_period WHERE book_id = ?1 \
             AND obligation = ?2 AND start_date <= ?4 AND end_date >= ?3)",
            params![
                spec.book_id.0,
                spec.obligation,
                spec.start.to_string(),
                spec.end.to_string()
            ],
            |row| row.get(0),
        )?;
        if overlaps {
            return Err(LedgerError::OverlapsPeriod);
        }
        let next: i64 = connection.query_row(
            "SELECT COALESCE(MAX(statutory_period_id), 0) + 1 FROM l1_statutory_period",
            [],
            |row| row.get(0),
        )?;
        let seq = append(
            unit,
            "POLICY_CHANGED",
            format!("statutory_period:{next}"),
            ObjectBuilder::new()
                .text("obligation", spec.obligation.clone())
                .text("code", spec.code.clone())
                .text("start", spec.start.to_string())
                .text("end", spec.end.to_string()),
            actor,
            utc,
        )?;
        connection.execute(
            "INSERT INTO l1_statutory_period (statutory_period_id, book_id, obligation, code, \
             start_date, end_date, audit_seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                next,
                spec.book_id.0,
                spec.obligation,
                spec.code,
                spec.start.to_string(),
                spec.end.to_string(),
                seq
            ],
        )?;
        connection.execute(
            "INSERT INTO l1_statutory_period_state (statutory_period_id, state, reason, audit_seq) \
             VALUES (?1, 'open', NULL, ?2)",
            params![next, seq],
        )?;
        Ok(StatutoryPeriodId(next))
    })
}

/// `l1.period.transition_statutory_period`: Open or Prepared to Finalised, Prepared or
/// Finalised to Open with a reason; writes `STATUTORY_PERIOD_CHANGED`. Moving to Prepared
/// is not allowed here: only `prepare_statutory_period_in` does it (S11). Who may do
/// which is decided by L4 `permissions`.
///
/// Errors: `NotFound`; `TransitionNotAllowed` for the state it is in or for Prepared;
/// `ReasonRequired` for a move to Open with no reason.
pub fn transition_statutory_period(
    ledger: &mut LedgerConnection,
    transition: &StatutoryTransition,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<StatutoryPeriodState, LedgerError> {
    if transition.to == StatutoryPeriodState::Prepared {
        return Err(LedgerError::TransitionNotAllowed);
    }
    ledger.unit(|unit| transition_in(unit, transition, actor, utc))
}

/// `l3.report_maps.prepare_return` moves the period Open to Prepared inside its own unit;
/// this is the one L1 step it uses (`UnitHandle::prepare_statutory_period`).
///
/// Errors: `NotFound`; `TransitionNotAllowed` unless the period is Open.
pub(crate) fn prepare_statutory_period_in(
    unit: &mut Unit<'_>,
    statutory_period_id: StatutoryPeriodId,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<(), LedgerError> {
    let current = current_state(unit.connection, statutory_period_id)?;
    if current != StatutoryPeriodState::Open {
        return Err(LedgerError::TransitionNotAllowed);
    }
    write_state(
        unit,
        statutory_period_id,
        current,
        StatutoryPeriodState::Prepared,
        None,
        actor,
        utc,
    )
}

/// A tax-affecting posting into a Prepared period returns it to Open (S11), with the
/// reason that a posting landed in it. Called by the commit pipeline.
pub(crate) fn reopen_prepared_in(
    unit: &mut Unit<'_>,
    intent: &DocumentIntent,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<(), LedgerError> {
    if intent.tax_components.is_empty() {
        return Ok(());
    }
    let mut hit: Vec<StatutoryPeriodId> = Vec::new();
    let mut obligations: Vec<String> = Vec::new();
    for entry in &intent.tax_components {
        let named: Vec<String> = entry
            .component
            .obligation_periods
            .iter()
            .map(|period| period.obligation.clone())
            .collect();
        let names = if named.is_empty() { vec![MANUAL_OBLIGATION.to_owned()] } else { named };
        for name in names {
            if !obligations.contains(&name) {
                obligations.push(name);
            }
        }
    }
    for obligation in &obligations {
        let mut statement = unit.connection.prepare(
            "SELECT period.statutory_period_id FROM l1_statutory_period AS period \
             WHERE period.book_id = ?1 AND period.obligation = ?2 AND period.start_date <= ?3 \
             AND period.end_date >= ?3 AND (SELECT state FROM l1_statutory_period_state AS state \
             WHERE state.statutory_period_id = period.statutory_period_id \
             ORDER BY state.state_id DESC LIMIT 1) = 'prepared'",
        )?;
        let ids: Vec<i64> = statement
            .query_map(
                params![intent.header.book_id.0, obligation, intent.header.dates.date.to_string()],
                |row| row.get(0),
            )?
            .collect::<Result<_, _>>()?;
        for id in ids {
            let id = StatutoryPeriodId(id);
            if !hit.contains(&id) {
                hit.push(id);
            }
        }
    }
    let reason = Reason::new("a tax-affecting posting landed in the period").map_err(|_| LedgerError::ShapeInvalid)?;
    for id in hit {
        write_state(
            unit,
            id,
            StatutoryPeriodState::Prepared,
            StatutoryPeriodState::Open,
            Some(&reason),
            actor,
            utc,
        )?;
    }
    Ok(())
}

fn current_state(
    connection: &Connection,
    statutory_period_id: StatutoryPeriodId,
) -> Result<StatutoryPeriodState, LedgerError> {
    let current: Option<String> = connection
        .query_row(
            "SELECT state FROM l1_statutory_period_state WHERE statutory_period_id = ?1 \
             ORDER BY state_id DESC LIMIT 1",
            [statutory_period_id.0],
            |row| row.get(0),
        )
        .optional()?;
    current
        .as_deref()
        .and_then(StatutoryPeriodState::from_text)
        .ok_or(LedgerError::NotFound)
}

fn write_state(
    unit: &Unit<'_>,
    statutory_period_id: StatutoryPeriodId,
    from: StatutoryPeriodState,
    to: StatutoryPeriodState,
    reason: Option<&Reason>,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<(), LedgerError> {
    let seq = append(
        unit,
        "STATUTORY_PERIOD_CHANGED",
        format!("statutory_period:{statutory_period_id}"),
        ObjectBuilder::new()
            .text("from", from.as_text())
            .text("to", to.as_text())
            .optional_text("reason", reason.map(|reason| reason.as_str().to_owned())),
        actor,
        utc,
    )?;
    unit.connection.execute(
        "INSERT INTO l1_statutory_period_state (statutory_period_id, state, reason, audit_seq) \
         VALUES (?1, ?2, ?3, ?4)",
        params![statutory_period_id.0, to.as_text(), reason.map(Reason::as_str), seq],
    )?;
    Ok(())
}

fn transition_in(
    unit: &mut Unit<'_>,
    transition: &StatutoryTransition,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<StatutoryPeriodState, LedgerError> {
    let current = current_state(unit.connection, transition.statutory_period_id)?;
    if current == transition.to {
        return Err(LedgerError::TransitionNotAllowed);
    }
    if transition.to == StatutoryPeriodState::Open && transition.reason.is_none() {
        return Err(LedgerError::ReasonRequired);
    }
    write_state(
        unit,
        transition.statutory_period_id,
        current,
        transition.to,
        transition.reason.as_ref(),
        actor,
        utc,
    )?;
    Ok(transition.to)
}

/// `l1.period.define_management_slice` (D-50): a named date range for management
/// reports only; writes `POLICY_CHANGED`.
///
/// Errors: `ShapeInvalid` for a name with nothing in it; `InvalidRange`; `NotFound`.
pub fn define_management_slice(
    ledger: &mut LedgerConnection,
    spec: &ManagementSliceSpec,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<ManagementSliceId, LedgerError> {
    if !tidy(&spec.name) {
        return Err(LedgerError::ShapeInvalid);
    }
    ledger.unit(|unit| {
        let connection = unit.connection;
        chart::book_in(connection)?
            .filter(|book| book.book_id == spec.book_id)
            .ok_or(LedgerError::NotFound)?;
        if spec.end < spec.start {
            return Err(LedgerError::InvalidRange);
        }
        let next: i64 = connection.query_row(
            "SELECT COALESCE(MAX(management_slice_id), 0) + 1 FROM l1_management_slice",
            [],
            |row| row.get(0),
        )?;
        let seq = append(
            unit,
            "POLICY_CHANGED",
            format!("management_slice:{next}"),
            ObjectBuilder::new()
                .text("name", spec.name.clone())
                .text("start", spec.start.to_string())
                .text("end", spec.end.to_string()),
            actor,
            utc,
        )?;
        connection.execute(
            "INSERT INTO l1_management_slice (management_slice_id, book_id, name, start_date, \
             end_date, audit_seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                next,
                spec.book_id.0,
                spec.name,
                spec.start.to_string(),
                spec.end.to_string(),
                seq
            ],
        )?;
        Ok(ManagementSliceId(next))
    })
}

// ---- the year-end close ------------------------------------------------------

/// The active retained-earnings account, by code.
fn retained_earnings(connection: &Connection) -> Result<Option<AccountId>, LedgerError> {
    let id: Option<i64> = connection
        .query_row(
            "SELECT version.account_id FROM l1_account_version AS version \
             WHERE version.version = (SELECT MAX(newest.version) FROM l1_account_version AS newest \
             WHERE newest.account_id = version.account_id) \
             AND version.retained_earnings = 1 AND version.active = 1 \
             ORDER BY version.code LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(id.map(AccountId))
}

fn account_type_of(connection: &Connection, account: i64) -> Result<(AccountType, String), LedgerError> {
    let found: (String, String) = connection.query_row(
        "SELECT account_type, code FROM l1_account_version WHERE account_id = ?1 \
         ORDER BY version DESC LIMIT 1",
        [account],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let account_type = match found.0.as_str() {
        "asset" => AccountType::Asset,
        "liability" => AccountType::Liability,
        "equity" => AccountType::Equity,
        "income" => AccountType::Income,
        "expense" => AccountType::Expense,
        _ => return Err(corrupt("account type")),
    };
    Ok((account_type, found.1))
}

/// Builds the YearEndClose intent of a fiscal year, deterministically: every
/// Income and Expense account with a balance over the year (the close documents
/// themselves left out) is zeroed, and the sum goes to the account its class
/// closes to, by default the retained-earnings account (D-51).
pub(crate) fn build_close_in(
    connection: &Connection,
    book: BookId,
    year: FiscalYearId,
    plan: Option<&ClosePlan>,
) -> Result<DocumentIntent, LedgerError> {
    let row = year_row(connection, year)?;
    if is_closed(connection, row.id)? {
        return Err(LedgerError::YearAlreadyClosed);
    }
    let default_target = retained_earnings(connection)?;
    let target_of = |class: AccountType| -> Result<AccountId, LedgerError> {
        if let Some(entry) = plan.and_then(|plan| plan.entries.iter().find(|entry| entry.0 == class)) {
            return Ok(entry.1);
        }
        default_target.ok_or(LedgerError::NoRetainedEarningsAccount)
    };
    // Per-account sums in 128 bits.
    let mut statement = connection.prepare(
        "SELECT posting.account_id, posting.amount_minor FROM l1_posting AS posting \
         JOIN l1_document AS document USING (document_id) \
         WHERE document.book_id = ?1 AND document.date >= ?2 AND document.date <= ?3 \
         AND document.document_type <> 'year_end_close'",
    )?;
    let mut rows = statement.query(params![book.0, row.start.to_string(), row.end.to_string()])?;
    let mut sums: BTreeMap<i64, i128> = BTreeMap::new();
    while let Some(found) = rows.next()? {
        let account: i64 = found.get(0)?;
        let amount: i64 = found.get(1)?;
        *sums.entry(account).or_insert(0) += i128::from(amount);
    }
    let mut closing: Vec<(String, i64, i64)> = Vec::new();
    let mut targets: BTreeMap<i64, i128> = BTreeMap::new();
    for (account, sum) in sums {
        let (account_type, code) = account_type_of(connection, account)?;
        if !matches!(account_type, AccountType::Income | AccountType::Expense) || sum == 0 {
            continue;
        }
        let negated = i64::try_from(-sum).map_err(|_| LedgerError::Money(aurion_money::MoneyError::Overflow))?;
        closing.push((code, account, negated));
        *targets.entry(target_of(account_type)?.0).or_insert(0) += sum;
    }
    if closing.is_empty() {
        return Err(LedgerError::ShapeInvalid);
    }
    closing.sort();
    let mut postings: Vec<PostingLine> = closing
        .into_iter()
        .map(|(_, account, amount_minor)| PostingLine {
            account_id: AccountId(account),
            amount_minor,
        })
        .collect();
    let mut ordered: Vec<(String, i64, i128)> = Vec::new();
    for (account, sum) in targets {
        ordered.push((account_type_of(connection, account)?.1, account, sum));
    }
    ordered.sort();
    for (_, account, sum) in ordered {
        postings.push(PostingLine {
            account_id: AccountId(account),
            amount_minor: i64::try_from(sum)
                .map_err(|_| LedgerError::Money(aurion_money::MoneyError::Overflow))?,
        });
    }
    let lines = postings
        .iter()
        .map(|posting| IntentLine {
            account_id: posting.account_id,
            amount_minor: posting.amount_minor,
            narrative: None,
            tracking: Vec::new(),
        })
        .collect();
    Ok(DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::YearEndClose,
            book_id: book,
            dates: DocumentDates::on(row.end),
            adjustment: row.adjustment,
            reversal: false,
            reverses_document_id: None,
            narrative: format!("Year-end close {} to {}", row.start, row.end),
        },
        lines,
        postings,
        tax_components: Vec::new(),
    })
}

/// `l1.period.build_year_end_close`: the YearEndClose intent of a fiscal year,
/// built the same way every time. Writes nothing.
///
/// Errors: `NotFound`; `YearAlreadyClosed`; `NoRetainedEarningsAccount`;
/// `ShapeInvalid` for a year with nothing to close.
pub fn build_year_end_close(
    ledger: &(impl LedgerRead + ?Sized),
    year: FiscalYearId,
    plan: Option<&ClosePlan>,
) -> Result<DocumentIntent, LedgerError> {
    let connection = ledger.read_sql();
    let book = chart::book_in(connection)?.ok_or(LedgerError::NotFound)?;
    build_close_in(connection, book.book_id, year, plan)
}

/// One line of the year-end close preview: an account and the signed amount the close
/// posts to it, as text written by the kernel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseLineView {
    /// The account.
    pub account_id: AccountId,
    /// The signed amount: debit positive, credit negative.
    pub amount: aurion_money::MoneyText,
}

/// The year-end close as a person reads it before posting it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YearEndClosePreview {
    /// The fiscal year.
    pub fiscal_year_id: FiscalYearId,
    /// The date the close is posted on: the fiscal year end.
    pub date: Date,
    /// Whether it sits in the adjustment period.
    pub adjustment: bool,
    /// Its narrative.
    pub narrative: String,
    /// What it posts.
    pub lines: Vec<CloseLineView>,
}

/// `l1.period.preview_year_end_close`: `build_year_end_close` with every amount as
/// text, for a screen. Writes nothing.
///
/// Errors: those of `build_year_end_close`.
pub fn preview_year_end_close(
    ledger: &(impl LedgerRead + ?Sized),
    year: FiscalYearId,
    plan: Option<&ClosePlan>,
) -> Result<YearEndClosePreview, LedgerError> {
    let connection = ledger.read_sql();
    let book = chart::book_in(connection)?.ok_or(LedgerError::NotFound)?;
    let intent = build_close_in(connection, book.book_id, year, plan)?;
    let currency = book.base_currency;
    Ok(YearEndClosePreview {
        fiscal_year_id: year,
        date: intent.header.dates.date,
        adjustment: intent.header.adjustment,
        narrative: intent.header.narrative.clone(),
        lines: intent
            .postings
            .iter()
            .map(|posting| CloseLineView {
                account_id: posting.account_id,
                amount: crate::posting::statements::display_text(
                    posting.amount_minor,
                    currency.exponent(),
                    false,
                    currency.alpha3(),
                ),
            })
            .collect(),
    })
}

/// `l1.period.close_year`: in one unit posts the YearEndClose to journal CL,
/// dated the fiscal year end, in the adjustment period when the year has one,
/// flagged closing, and sets the lock date to the year end; writes
/// `DOCUMENT_POSTED`, `LOCK_DATE_MOVED` and `YEAR_CLOSED`. A repeated key returns
/// the first receipt.
///
/// Errors: those of `build_year_end_close` and of `validate`.
#[allow(clippy::too_many_arguments)]
pub fn close_year(
    ledger: &mut LedgerConnection,
    year: FiscalYearId,
    plan: Option<&ClosePlan>,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    current: CurrentDate,
) -> Result<CommitReceipt, LedgerError> {
    ledger.unit(|unit| {
        if let Some(receipt) = posting::replayed(unit.connection, key)? {
            return Ok(receipt);
        }
        let book = chart::book_in(unit.connection)?.ok_or(LedgerError::NotFound)?;
        let intent = build_close_in(unit.connection, book.book_id, year, plan)?;
        let validated = posting::validate_in(unit.connection, intent, current)?;
        let provenance = ProvenanceFacts::authored(actor, utc);
        let receipt = posting::commit_in(unit, &validated, &provenance, actor, key, utc)?;
        let row = year_row(unit.connection, year)?;
        let document: i64 = receipt
            .document_id
            .to_string()
            .parse()
            .map_err(|_| LedgerError::ShapeInvalid)?;
        let previous = lock_in(unit.connection, book.book_id)?;
        let new_lock = previous.map_or(row.end, |lock| lock.max(row.end));
        let lock_seq = append(
            unit,
            "LOCK_DATE_MOVED",
            format!("book:{}", book.book_id),
            lock_payload(previous, new_lock, None),
            actor,
            utc,
        )?;
        insert_lock(unit, book.book_id, previous, new_lock, None, lock_seq)?;
        let closed_seq = append(
            unit,
            "YEAR_CLOSED",
            format!("fiscal_year:{year}"),
            ObjectBuilder::new()
                .text("start", row.start.to_string())
                .text("end", row.end.to_string())
                .integer("document", document),
            actor,
            utc,
        )?;
        unit.connection.execute(
            "INSERT INTO l1_year_close (fiscal_year_id, kind, document_id, audit_seq) \
             VALUES (?1, 'close', ?2, ?3)",
            params![year.0, document, closed_seq],
        )?;
        Ok(receipt)
    })
}

/// `l1.period.reopen_year`: the one path that reopens a year. In one unit it posts
/// the reversal of the YearEndClose dated the year end and moves the lock date to
/// the day before the year end, with the reason; writes `DOCUMENT_REVERSED`,
/// `LOCK_DATE_MOVED` and `YEAR_REOPENED`. A repeated key returns the first receipt.
///
/// Errors: `ReopenNotAllowed`; `YearNotClosed`; `NotFound`; `ShapeInvalid`.
pub fn reopen_year(
    ledger: &mut LedgerConnection,
    year: FiscalYearId,
    reason: &Reason,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<CommitReceipt, LedgerError> {
    ledger.unit(|unit| {
        if let Some(receipt) = posting::replayed(unit.connection, key)? {
            return Ok(receipt);
        }
        let book = chart::book_in(unit.connection)?.ok_or(LedgerError::NotFound)?;
        let row = year_row(unit.connection, year)?;
        if !policy_in(unit.connection, book.book_id, utc.date())?.year_reopen_allowed {
            return Err(LedgerError::ReopenNotAllowed);
        }
        let Some((kind, close_document)) = year_state(unit.connection, row.id)? else {
            return Err(LedgerError::YearNotClosed);
        };
        if kind != "close" {
            return Err(LedgerError::YearNotClosed);
        }
        let request = ReversalRequest {
            document_id: posting::DocumentId(close_document),
            date: Some(row.end),
            provenance: ProvenanceFacts::authored(actor, utc),
        };
        let receipt = posting::commit_reversal_core(
            unit,
            &request,
            actor,
            key,
            utc,
            posting::ReversalMode::Reopen,
        )?;
        let reversal: i64 = receipt
            .document_id
            .to_string()
            .parse()
            .map_err(|_| LedgerError::ShapeInvalid)?;
        let previous = lock_in(unit.connection, book.book_id)?;
        let before_year_end = row.end.add_days(-1).ok_or(LedgerError::InvalidRange)?;
        let lock_seq = append(
            unit,
            "LOCK_DATE_MOVED",
            format!("book:{}", book.book_id),
            lock_payload(previous, before_year_end, Some(reason)),
            actor,
            utc,
        )?;
        insert_lock(unit, book.book_id, previous, before_year_end, Some(reason), lock_seq)?;
        let reopened_seq = append(
            unit,
            "YEAR_REOPENED",
            format!("fiscal_year:{year}"),
            ObjectBuilder::new()
                .text("reason", reason.as_str().to_owned())
                .integer("document", reversal),
            actor,
            utc,
        )?;
        unit.connection.execute(
            "INSERT INTO l1_year_close (fiscal_year_id, kind, document_id, audit_seq) \
             VALUES (?1, 'reopen', ?2, ?3)",
            params![year.0, reversal, reopened_seq],
        )?;
        Ok(receipt)
    })
}

#[cfg(test)]
mod tests;
