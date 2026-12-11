//! Shareholder returns (v1): dividend and buy-back proposals a person records, each checked
//! against the distributable reserves at its date: the Equity accounts a person maps as
//! distributable, plus the current earnings not yet transferred. Preparing a dividend makes one
//! ordinary manual-journal draft; a person posts it. A buy-back is checked only. Nothing here
//! posts. A save adds a version; no version is edited.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::{
    AccountFlag, AccountId, AccountType, Book, ChartFilter, book, list_accounts,
};
use aurion_l1_ledger::journal::{self, LineInput, ManualJournalInput};
use aurion_l1_ledger::period::list_fiscal_years;
use aurion_l1_ledger::posting::{
    DateRange, DocumentDates, LayerTag, PeriodSelector, balance_sheet, trial_balance, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{
    CurrencyCode, Decimal, Money, MoneyError, RoundingMode, RoundingUnit, add, mul, round, sub,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::earnings::chosen;
use super::forecast::{Stored, Table, capped, named, save_version, shape, stored};
use super::recurring::past_today;
use crate::proposal::{ProposalError, add as add_command, refused};

/// The name of the one map.
const NAME: &str = "Distributable reserves map";

/// The most decimal places of an amount per share.
const MAX_PER_SHARE_PLACES: u32 = 6;

/// What a proposal returns to the shareholders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ShareholderReturnKind {
    /// A dividend; preparing it makes a journal draft.
    Dividend,
    /// A buy-back of shares; it is checked only.
    BuyBack,
}

/// `save_distributable_map`: the distributable Equity accounts, as a new version. Decimal text, at
/// most 50 accounts, none twice and none restricted; an empty list maps nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveDistributableMapArgs {
    /// The Equity accounts whose balances are distributable.
    pub accounts: Vec<String>,
}

/// The current version of the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DistributableMapRecord {
    /// The distributable accounts, in id order.
    pub accounts: Vec<String>,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

/// `save_shareholder_return`: a new proposal, or a new version of one. Either `amount` is given,
/// or `per_share` and `shares`; the others are blank.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveShareholderReturnArgs {
    /// The proposal to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub proposal_id: Option<String>,
    /// A dividend or a buy-back.
    pub kind: ShareholderReturnKind,
    /// The date of the return, `YYYY-MM-DD`.
    pub date: String,
    /// The total, above zero; blank when given per share.
    pub amount: String,
    /// The amount per share, above zero with at most 6 decimals; blank with a total.
    pub per_share: String,
    /// The number of shares, whole; blank with a total.
    pub shares: String,
    /// Why; not blank.
    pub reason: String,
}

/// The latest version of a proposal, with its check against the reserves at its date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShareholderReturnView {
    /// The proposal, decimal text.
    pub proposal_id: String,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
    /// A dividend or a buy-back.
    pub kind: ShareholderReturnKind,
    /// The date of the return, `YYYY-MM-DD`.
    pub date: String,
    /// The total.
    pub amount: String,
    /// The amount per share; blank when a total was given.
    pub per_share: String,
    /// The number of shares; blank when a total was given.
    pub shares: String,
    /// Why.
    pub reason: String,
    /// The distributable reserves at its date; once its draft exists, as they were then.
    pub reserves: String,
    /// The earlier dividend drafts not yet posted; once its draft exists, as they were then.
    pub earlier: String,
    /// `reserves` less `earlier`.
    pub available: String,
    /// "within reserves", or by how much it exceeds them.
    pub verdict: String,
    /// Whether `amount` is no more than `available`.
    pub within: bool,
    /// The dividend draft made for this version, decimal text; absent when none is.
    pub draft_id: Option<String>,
}

/// `shareholder_returns`: the date the reserves are read at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ShareholderReturnsArgs {
    /// `YYYY-MM-DD`.
    pub as_at: String,
}

/// The answer of `shareholder_returns`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShareholderReturnsView {
    /// The date read at, `YYYY-MM-DD`.
    pub as_at: String,
    /// The current map; absent before one is saved.
    pub map: Option<DistributableMapRecord>,
    /// The mapped accounts' credit balance as at the date.
    pub mapped: String,
    /// The current earnings as at the date, not yet transferred.
    pub current_earnings: String,
    /// `mapped` plus `current_earnings`.
    pub reserves: String,
    /// The proposals dated in the date's fiscal year up to it that are not yet posted, buy-backs
    /// included, and the open dividend drafts dated by it.
    pub proposed: String,
    /// `reserves` less `proposed`.
    pub headroom: String,
    /// The latest version of each proposal, by date and then id.
    pub proposals: Vec<ShareholderReturnView>,
}

/// `prepare_dividend`: check a dividend proposal, or check it and make its draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PrepareDividendArgs {
    /// The proposal, decimal text.
    pub proposal_id: String,
    /// The version the person was shown; it must still be the latest.
    pub version: u32,
    /// The active mapped Equity account the dividend is paid from, decimal text.
    pub debit_account_id: String,
    /// The active Liability account without a flag the dividend is owed on, decimal text.
    pub payable_account_id: String,
    /// `true` checks the proposal and writes nothing.
    pub dry_run: bool,
}

/// What a run found, and what it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DividendRunView {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// Whether the draft was made by an earlier run.
    pub already_prepared: bool,
    /// The proposal with its check and its draft.
    pub proposal: ShareholderReturnView,
}

/// What one version of the map says: the accounts in id order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct MapDefinition {
    accounts: Vec<String>,
}

/// What one version of a proposal says, normalised: the total `money_text` in the book's base
/// currency, the per-share figures blank when a total was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ReturnDefinition {
    kind: ShareholderReturnKind,
    date: Date,
    amount: String,
    per_share: String,
    shares: String,
}

const MAP: Table = Table {
    latest: "SELECT v.map_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_distributable_map_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_distributable_map_version \
                 WHERE map_id = v.map_id) \
             ORDER BY v.map_id",
    next_id: "SELECT COALESCE(MAX(map_id), 0) + 1 FROM l5_distributable_map_version",
    insert: "INSERT INTO l5_distributable_map_version \
             (map_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "distributable_map",
};

const PROPOSALS: Table = Table {
    latest: "SELECT v.proposal_id, v.version, v.reason, v.saved_at, v.definition \
             FROM l5_shareholder_return_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_shareholder_return_version \
                 WHERE proposal_id = v.proposal_id) \
             ORDER BY v.proposal_id",
    next_id: "SELECT COALESCE(MAX(proposal_id), 0) + 1 FROM l5_shareholder_return_version",
    insert: "INSERT INTO l5_shareholder_return_version \
             (proposal_id, version, reason, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "shareholder_return",
};

/// The figures a dividend draft was checked against, and the draft.
struct Occurrence {
    reserves_minor: i64,
    earlier_minor: i64,
    draft_id: i64,
}

/// A proposal as read, with its total, the figures it was checked against and its view.
struct Checked {
    stored: Stored<ReturnDefinition>,
    amount: Money,
    reserves: Money,
    earlier: Money,
    /// Whether its draft exists and is no longer open.
    posted: bool,
    view: ShareholderReturnView,
}

/// The total of a proposal given per share: the shares read as an amount of one currency unit
/// each, times the amount per share, rounded once to the minor unit with halves away from zero.
/// Returns the total and the amount per share as it is stored.
fn per_share_total(
    per_share: &str,
    shares: &str,
    currency: CurrencyCode,
) -> Result<(Money, String), ProposalError> {
    let whole = !shares.is_empty() && shares.bytes().all(|byte| byte.is_ascii_digit());
    let decimal = per_share.bytes().filter(|byte| *byte == b'.').count() <= 1
        && per_share
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.');
    if !whole || !decimal {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let count = capped(amount_of(shares, currency)?)?;
    let factor = Decimal::from_str(per_share).map_err(shape)?;
    if count.minor <= 0 || factor <= Decimal::ZERO || factor.scale() > MAX_PER_SHARE_PLACES {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let product = mul(count, factor).map_err(money)?;
    let total = capped(round(product, RoundingMode::HalfUp, RoundingUnit::MinorUnit).map_err(money)?)?;
    if total.minor <= 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok((total, factor.to_string()))
}

/// The amounts of the open drafts dated, by date and then id, before `at`.
fn earlier(open: &[(Date, i64, Money)], at: (Date, i64), zero: Money) -> Result<Money, MoneyError> {
    open.iter()
        .filter(|(date, id, _)| (*date, *id) < at)
        .try_fold(zero, |sum, (_, _, amount)| add(sum, *amount))
}

/// The available reserves (`reserves` less `earlier`), the verdict, and whether `amount` is
/// within them.
fn check(amount: Money, reserves: Money, earlier: Money) -> Result<(Money, String, bool), MoneyError> {
    let available = sub(reserves, earlier)?;
    let excess = sub(amount, available)?;
    let within = excess.minor <= 0;
    let verdict = if within {
        "within reserves".to_owned()
    } else {
        format!("exceeds reserves by {}", money_text(excess).text)
    };
    Ok((available, verdict, within))
}

fn record_of(stored: Stored<MapDefinition>) -> DistributableMapRecord {
    DistributableMapRecord {
        accounts: stored.definition.accounts,
        version: stored.version,
        saved_at: stored.saved_at,
    }
}

/// The current version of the map, when one is saved.
fn stored_map(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Option<DistributableMapRecord>, ProposalError> {
    Ok(stored(ledger, &MAP)?.into_iter().next().map(record_of))
}

/// The accounts of the map that are not restricted equity now; none without one.
fn mapped_ids(
    ledger: &(impl LedgerRead + ?Sized),
    map: Option<&DistributableMapRecord>,
) -> Result<Vec<AccountId>, ProposalError> {
    let mut ids = map.map_or(Ok(Vec::new()), |map| {
        map.accounts
            .iter()
            .map(|text| text.parse::<AccountId>().map_err(shape))
            .collect()
    })?;
    // An account flagged restricted equity after it was mapped is no longer distributable.
    let accounts = list_accounts(ledger, &ChartFilter::default())?;
    ids.retain(|id| {
        !accounts.iter().any(|account| {
            account.account_id == *id && account.flags.contains(&AccountFlag::RestrictedEquity)
        })
    });
    Ok(ids)
}

/// The mapped accounts' credit balance, the current earnings not yet transferred, and the two
/// added up: the distributable reserves as at `at`.
fn reserves_at(
    ledger: &LedgerConnection,
    book: &Book,
    map: &[AccountId],
    at: Date,
) -> Result<[Money; 3], ProposalError> {
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let range = PeriodSelector::Range(DateRange {
        start: Date::from_str("0001-01-01").map_err(shape)?,
        end: at,
    });
    let mut mapped = zero;
    for row in trial_balance(ledger, book.book_id, &range)?
        .rows
        .iter()
        .filter(|row| map.contains(&row.account_id))
    {
        // Equity is a credit balance.
        mapped = sub(mapped, row.balance).map_err(money)?;
    }
    let earnings = balance_sheet(ledger, book.book_id, at)?
        .current_earnings
        .unwrap_or(zero);
    let current = sub(zero, earnings).map_err(money)?;
    Ok([mapped, current, add(mapped, current).map_err(money)?])
}

/// The draft of each proposal version that has one, with the figures it was checked against.
fn occurrences(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<BTreeMap<(i64, u32), Occurrence>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT proposal_id, version, reserves_minor, earlier_minor, draft_id \
         FROM l5_shareholder_return_occurrence",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                (row.get::<_, i64>(0)?, row.get::<_, u32>(1)?),
                Occurrence {
                    reserves_minor: row.get(2)?,
                    earlier_minor: row.get(3)?,
                    draft_id: row.get(4)?,
                },
            ))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    Ok(rows)
}

/// The latest version of each proposal, by date and then id, each checked. A proposal without a
/// draft is checked against the reserves at its date less the earlier dividend drafts not yet
/// posted; one with a draft keeps the figures it was checked against then, as its own posted draft
/// is in the reserves now.
fn proposals(
    ledger: &LedgerConnection,
    book: &Book,
    map: &[AccountId],
) -> Result<Vec<Checked>, ProposalError> {
    let currency = book.base_currency;
    let zero = Money { minor: 0, currency };
    let occurrences = occurrences(ledger)?;
    let open = journal::list_manual_journal_drafts(ledger, book.book_id)?
        .iter()
        .map(|draft| draft.draft_id.to_string())
        .collect::<BTreeSet<_>>();
    let mut all = stored::<ReturnDefinition>(ledger, &PROPOSALS)?;
    all.sort_by_key(|row| (row.definition.date, row.id));
    let mut read = Vec::new();
    let mut unposted = Vec::new();
    for row in all {
        let amount = amount_of(&row.definition.amount, currency)?;
        let occurrence = occurrences.get(&(row.id, row.version));
        let posted =
            occurrence.is_some_and(|made| !open.contains(&made.draft_id.to_string()));
        if occurrence.is_some() && !posted {
            unposted.push((row.definition.date, row.id, amount));
        }
        read.push((row, amount, occurrence, posted));
    }
    let mut checked = Vec::new();
    for (row, amount, occurrence, posted) in read {
        let (reserves, before) = match occurrence {
            Some(made) => (
                Money {
                    minor: made.reserves_minor,
                    currency,
                },
                Money {
                    minor: made.earlier_minor,
                    currency,
                },
            ),
            None => (
                reserves_at(ledger, book, map, row.definition.date)?[2],
                earlier(&unposted, (row.definition.date, row.id), zero).map_err(money)?,
            ),
        };
        let (available, verdict, within) = check(amount, reserves, before).map_err(money)?;
        let d = &row.definition;
        let view = ShareholderReturnView {
            proposal_id: row.id.to_string(),
            version: row.version,
            saved_at: row.saved_at.clone(),
            kind: d.kind,
            date: d.date.to_string(),
            amount: d.amount.clone(),
            per_share: d.per_share.clone(),
            shares: d.shares.clone(),
            reason: row.name.clone(),
            reserves: money_text(reserves).text,
            earlier: money_text(before).text,
            available: money_text(available).text,
            verdict,
            within,
            draft_id: occurrence.map(|made| made.draft_id.to_string()),
        };
        checked.push(Checked {
            stored: row,
            amount,
            reserves,
            earlier: before,
            posted,
            view,
        });
    }
    Ok(checked)
}

/// `shareholder_returns`: the distributable reserves as at a date, the proposals dated by it that
/// are not yet posted, the headroom, and every proposal with its check. Writes nothing.
fn shareholder_returns(
    ledger: &LedgerConnection,
    input: &ShareholderReturnsArgs,
) -> Result<ShareholderReturnsView, ProposalError> {
    let as_at = Date::from_str(&input.as_at).map_err(shape)?;
    let book = book(ledger)?;
    let map = stored_map(ledger)?;
    let ids = mapped_ids(ledger, map.as_ref())?;
    let [mapped, current, reserves] = reserves_at(ledger, &book, &ids, as_at)?;
    let checked = proposals(ledger, &book, &ids)?;
    let mut proposed = Money {
        minor: 0,
        currency: book.base_currency,
    };
    // A proposal without a draft from before the fiscal year of `as_at` (an executed buy-back, an
    // abandoned dividend) is no longer proposed; an open draft is, whatever its year.
    let year_start = list_fiscal_years(ledger, book.book_id)?
        .years
        .iter()
        .find(|year| year.start <= as_at && as_at <= year.end)
        .map(|year| year.start);
    for row in checked.iter().filter(|row| {
        let date = row.stored.definition.date;
        !row.posted
            && date <= as_at
            && (row.view.draft_id.is_some() || year_start.is_none_or(|start| start <= date))
    }) {
        proposed = add(proposed, row.amount).map_err(money)?;
    }
    Ok(ShareholderReturnsView {
        as_at: as_at.to_string(),
        map,
        mapped: money_text(mapped).text,
        current_earnings: money_text(current).text,
        reserves: money_text(reserves).text,
        proposed: money_text(proposed).text,
        headroom: money_text(sub(reserves, proposed).map_err(money)?).text,
        proposals: checked.into_iter().map(|row| row.view).collect(),
    })
}

/// `save_distributable_map`: a new version of the map (version 1 of the first),
/// `MASTER_DATA_CHANGED`. A save equal to the current version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for more than 50 accounts, an account id that is not a number or is given twice,
/// or an account that is not Equity or is restricted equity; `NotFound` for an unknown account.
/// Nothing is written on a refusal.
fn save_distributable_map(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveDistributableMapArgs,
    utc: UtcTimestamp,
) -> Result<DistributableMapRecord, ProposalError> {
    let accounts = list_accounts(&*ledger, &ChartFilter::default())?;
    let definition = MapDefinition {
        accounts: chosen(&input.accounts, AccountType::Equity, &accounts)?,
    };
    if accounts.iter().any(|account| {
        account.flags.contains(&AccountFlag::RestrictedEquity)
            && definition
                .accounts
                .contains(&account.account_id.to_string())
    }) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let all = stored::<MapDefinition>(&*ledger, &MAP)?;
    save_version(ledger, actor, utc, &MAP, all.first(), NAME, &definition)?;
    stored_map(&*ledger)?.ok_or(ProposalError::NotFound)
}

/// `save_shareholder_return`: a new version of a proposal (version 1 of a new one),
/// `MASTER_DATA_CHANGED`. A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ReasonRequired` for a blank reason; `ShapeInvalid` for a date that is not one, an id that is
/// not a number, neither or both of a total and an amount per share with shares, a total or
/// amount per share not above zero, shares that are not whole, more than 6 decimals per share, or
/// any change to a proposal whose draft exists; `NotFound` for an unknown proposal. Nothing is
/// written on a refusal.
fn save_shareholder_return(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveShareholderReturnArgs,
    utc: UtcTimestamp,
) -> Result<ShareholderReturnView, ProposalError> {
    let reason = input.reason.trim();
    if reason.is_empty() {
        return Err(ProposalError::ReasonRequired);
    }
    let date = Date::from_str(input.date.trim()).map_err(shape)?;
    let book = book(&*ledger)?;
    let all = stored::<ReturnDefinition>(&*ledger, &PROPOSALS)?;
    let before = named(&all, input.proposal_id.as_ref())?;
    let (amount, per_share, shares) = match (
        input.amount.trim(),
        input.per_share.trim(),
        input.shares.trim(),
    ) {
        (total, "", "") if !total.is_empty() => {
            let total = capped(amount_of(total, book.base_currency)?)?;
            if total.minor <= 0 {
                return Err(LedgerError::ShapeInvalid.into());
            }
            (total, String::new(), String::new())
        }
        ("", per_share, shares) if !per_share.is_empty() && !shares.is_empty() => {
            let (total, per_share) = per_share_total(per_share, shares, book.base_currency)?;
            (total, per_share, shares.trim_start_matches('0').to_owned())
        }
        _ => return Err(LedgerError::ShapeInvalid.into()),
    };
    let definition = ReturnDefinition {
        kind: input.kind,
        date,
        amount: money_text(amount).text,
        per_share,
        shares,
    };
    // A second version of a drafted proposal would get a second dividend draft.
    if let Some(latest) = before
        && occurrences(&*ledger)?
            .range((latest.id, 0)..=(latest.id, u32::MAX))
            .next()
            .is_some()
        && (latest.name != reason || latest.definition != definition)
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let id = save_version(ledger, actor, utc, &PROPOSALS, before, reason, &definition)?;
    let ids = mapped_ids(&*ledger, stored_map(&*ledger)?.as_ref())?;
    proposals(&*ledger, &book, &ids)?
        .into_iter()
        .find(|row| row.stored.id == id)
        .map(|row| row.view)
        .ok_or(ProposalError::NotFound)
}

/// `prepare_dividend`: the check of the latest version of a dividend proposal. With `dry_run`
/// nothing is written; otherwise a dividend within the reserves gets one manual-journal draft (the
/// mapped account against the dividends payable account) and one occurrence row with the figures
/// it was checked against, in one unit, and a version that has a draft gets no second one. A
/// dividend over the reserves gets nothing. The run writes no audit row, as a draft save writes
/// none: the insert-only occurrence row is the record, and posting the draft is audited when a
/// person posts it.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number, a buy-back, a proposal after which, by date and
/// then id, another dividend already has a draft, or a real run past today;
/// `NotFound` for an unknown proposal, a debit account that is not an active Equity account of the
/// map, or a payable account that is not an active Liability account without a flag;
/// `SetChanged` when `version` is not the latest. Nothing is written on an error.
fn prepare_dividend(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &PrepareDividendArgs,
    utc: UtcTimestamp,
) -> Result<DividendRunView, ProposalError> {
    let wanted = input.proposal_id.parse::<i64>().map_err(shape)?;
    let debit = input
        .debit_account_id
        .parse::<AccountId>()
        .map_err(shape)?;
    let payable = input
        .payable_account_id
        .parse::<AccountId>()
        .map_err(shape)?;
    let book = book(&*ledger)?;
    let ids = mapped_ids(&*ledger, stored_map(&*ledger)?.as_ref())?;
    let mut checked = proposals(&*ledger, &book, &ids)?;
    let index = checked
        .iter()
        .position(|row| row.stored.id == wanted)
        .ok_or(ProposalError::NotFound)?;
    // `proposals` is in (date, id) order, so these are the proposals after this one.
    let later_drafted = checked
        .iter()
        .skip(index + 1)
        .any(|other| other.view.draft_id.is_some());
    let row = checked.swap_remove(index);
    if row.stored.version != input.version {
        return Err(ProposalError::SetChanged);
    }
    if row.stored.definition.kind == ShareholderReturnKind::BuyBack {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let run = |proposal: ShareholderReturnView, already_prepared: bool| DividendRunView {
        dry_run: input.dry_run,
        already_prepared,
        proposal,
    };
    if row.view.draft_id.is_some() {
        return Ok(run(row.view, true));
    }
    let accounts = list_accounts(&*ledger, &ChartFilter::default())?;
    // A posted dividend lowers a mapped account, so it leaves `earlier` for `mapped`.
    let debit_known = ids.contains(&debit)
        && accounts.iter().any(|account| {
            account.account_id == debit
                && account.active
                && account.account_type == AccountType::Equity
        });
    let payable_known = accounts.iter().any(|account| {
        account.account_id == payable
            && account.active
            && account.account_type == AccountType::Liability
            && account.flags.is_empty()
    });
    if !debit_known || !payable_known {
        return Err(ProposalError::NotFound);
    }
    // Dividends are drafted in (date, id) order, so `earlier` holds every open draft and
    // `reserves_at(date)` every posted one: none dated after this one is missed.
    if later_drafted {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if input.dry_run {
        return Ok(run(row.view, false));
    }
    let date = row.stored.definition.date;
    if past_today(date, utc) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if !row.view.within {
        return Ok(run(row.view, false));
    }

    let zero = Money {
        minor: 0,
        currency: row.amount.currency,
    };
    let draft = ManualJournalInput {
        book_id: book.book_id,
        dates: DocumentDates::on(date),
        adjustment: false,
        lines: vec![
            LineInput {
                account_id: debit,
                amount: money_text(row.amount),
                narrative: None,
            },
            LineInput {
                account_id: payable,
                amount: money_text(sub(zero, row.amount).map_err(money)?),
                narrative: None,
            },
        ],
        narrative: format!(
            "Dividend: {}, proposal {} version {}",
            row.stored.name, row.stored.id, row.stored.version
        ),
    };
    let created_at = utc.to_string();
    let draft_id = with_unit(ledger, actor, LayerTag::L5, |unit| {
        let draft_id = unit
            .with_layer(LayerTag::L1, |unit| {
                journal::insert_manual_journal_draft_in(unit, &draft)
            })?
            .to_string();
        unit.sql().execute(
            "INSERT INTO l5_shareholder_return_occurrence \
             (proposal_id, version, dated_on, amount_minor, reserves_minor, earlier_minor, \
              debit_account_id, payable_account_id, draft_id, created_by, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.stored.id,
                row.stored.version,
                date.to_string(),
                row.amount.minor,
                row.reserves.minor,
                row.earlier.minor,
                debit.to_string().parse::<i64>().map_err(shape)?,
                payable.to_string().parse::<i64>().map_err(shape)?,
                draft_id.parse::<i64>().map_err(shape)?,
                actor.user_id().to_string(),
                created_at
            ],
        )?;
        Ok::<_, ProposalError>(draft_id)
    })?;
    let mut proposal = row.view;
    proposal.draft_id = Some(draft_id);
    Ok(run(proposal, false))
}

fn save_map_command(
    session: &mut Session,
    arguments: SaveDistributableMapArgs,
    clock: &dyn Clock,
) -> Result<DistributableMapRecord, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_distributable_map(ledger, actor, &arguments, utc).map_err(refused)
}

fn save_command(
    session: &mut Session,
    arguments: SaveShareholderReturnArgs,
    clock: &dyn Clock,
) -> Result<ShareholderReturnView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_shareholder_return(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    arguments: ShareholderReturnsArgs,
    _clock: &dyn Clock,
) -> Result<ShareholderReturnsView, CommandError> {
    shareholder_returns(session.connection(), &arguments).map_err(refused)
}

fn prepare_command(
    session: &mut Session,
    arguments: PrepareDividendArgs,
    clock: &dyn Clock,
) -> Result<DividendRunView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let run = prepare_dividend(ledger, actor, &arguments, utc).map_err(refused)?;
    // A real run left without a draft is one over the reserves.
    if !run.dry_run && run.proposal.draft_id.is_none() {
        return Err(CommandError::Vault {
            code: "ExceedsReserves".to_owned(),
            detail: run.proposal.verdict,
        });
    }
    Ok(run)
}

/// Registers the four shareholder returns commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_shareholder_returns(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveDistributableMap,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_map_command,
    )?;
    add_command(
        commands,
        CommandName::SaveShareholderReturn,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::ShareholderReturns,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )?;
    add_command(
        commands,
        CommandName::PrepareDividend,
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

    fn on(text: &str) -> Date {
        Date::from_str(text).expect("a date")
    }

    #[test]
    fn per_share_totals_and_reserve_checks() {
        let currency = gbp("0").currency;
        let total = |per_share: &str, shares: &str| {
            per_share_total(per_share, shares, currency).map(|(total, _)| money_text(total).text)
        };
        assert_eq!(total("0.0525", "333"), Ok("17.48".to_owned()));
        assert_eq!(total("0.125", "3"), Ok("0.38".to_owned()));
        assert_eq!(
            total("0.000001", "1"),
            Err(ProposalError::Ledger(LedgerError::ShapeInvalid))
        );

        let verdict = |amount: &str, reserves: &str, before: &str| {
            check(gbp(amount), gbp(reserves), gbp(before))
                .map(|(available, verdict, within)| (money_text(available).text, verdict, within))
        };
        assert_eq!(
            verdict("600.00", "1000.00", "400.00"),
            Ok(("600.00".to_owned(), "within reserves".to_owned(), true))
        );
        assert_eq!(
            verdict("600.01", "1000.00", "400.00"),
            Ok((
                "600.00".to_owned(),
                "exceeds reserves by 0.01".to_owned(),
                false
            ))
        );
        assert_eq!(
            verdict("10.00", "-50.00", "0.00"),
            Ok((
                "-50.00".to_owned(),
                "exceeds reserves by 60.00".to_owned(),
                false
            ))
        );

        let open = [
            (on("2027-03-31"), 1, gbp("400.00")),
            (on("2027-03-31"), 2, gbp("100.00")),
            (on("2027-06-30"), 4, gbp("70.00")),
        ];
        let zero = gbp("0.00");
        assert_eq!(earlier(&open, (on("2027-03-31"), 2), zero), Ok(gbp("400.00")));
        assert_eq!(earlier(&open, (on("2027-12-31"), 5), zero), Ok(gbp("570.00")));
    }
}
