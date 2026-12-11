//! Mergers and acquisitions (v1): the terms of a deal a person records to see its effect on the
//! acquirer's earnings per share: both net incomes, the shares and their price, the price and the
//! costs, how they are funded, the rates and the synergies. They are held beside the books:
//! nothing here posts, drafts or approves. A save adds a version; no version is edited. The
//! figures are worked out in L6.

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{CurrencyCode, Money};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::amount_of;
use super::capital::two_places;
use super::forecast::{Stored, Table, capped, named, save_version, shape, stored};
use super::valuation::rate_of;
use crate::proposal::{ProposalError, add as add_command, refused};

/// The most shares in issue.
const MAX_SHARES: u64 = 1_000_000_000_000;

/// One, in hundredths of a percent.
const WHOLE: i64 = 10_000;

/// The terms of a deal; amounts are two-decimal text, rates percents with two decimals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DealTerms {
    /// The acquirer's net income a year, after tax; below nil for a loss.
    pub acquirer_net_income: String,
    /// The acquirer's shares in issue, whole, 1 to 10¹².
    pub acquirer_shares: String,
    /// The acquirer's share price, above nil; new shares are issued at it.
    pub share_price: String,
    /// The target's net income a year, after tax; below nil for a loss.
    pub target_net_income: String,
    /// The price paid for the target, above nil.
    pub purchase_price: String,
    /// The part of the price and costs paid in cash, a percent.
    pub cash_percent: String,
    /// The part funded by new debt, a percent.
    pub debt_percent: String,
    /// The part funded by new shares, a percent; the three add up to 100.00.
    pub shares_percent: String,
    /// The interest rate a year on the new debt, a percent.
    pub debt_rate: String,
    /// The interest rate a year the cash paid would have earned, a percent.
    pub cash_rate: String,
    /// The tax rate, a percent below 100.00.
    pub tax_rate: String,
    /// The pre-tax synergies a year; below nil for dis-synergies.
    pub synergies: String,
    /// The transaction costs, at least nil; funded with the price, not expensed.
    pub transaction_costs: String,
}

/// `save_deal`: a new deal, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveDealArgs {
    /// The deal to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub deal_id: Option<String>,
    /// Its name.
    pub name: String,
    /// Its terms.
    pub terms: DealTerms,
}

/// The latest version of a deal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DealRecord {
    /// The deal, decimal text.
    pub deal_id: String,
    /// Its name.
    pub name: String,
    /// Its terms, normalised.
    pub terms: DealTerms,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

const DEALS: Table = Table {
    latest: "SELECT v.deal_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_deal_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_deal_version \
                 WHERE deal_id = v.deal_id) \
             ORDER BY v.deal_id",
    next_id: "SELECT COALESCE(MAX(deal_id), 0) + 1 FROM l5_deal_version",
    insert: "INSERT INTO l5_deal_version \
             (deal_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "deal",
};

fn record_of(stored: Stored<DealTerms>) -> DealRecord {
    DealRecord {
        deal_id: stored.id.to_string(),
        name: stored.name,
        terms: stored.definition,
        version: stored.version,
        saved_at: stored.saved_at,
    }
}

/// An amount as typed, no larger than the cap either way.
fn amount(text: &str, currency: CurrencyCode) -> Result<Money, ProposalError> {
    capped(amount_of(text.trim(), currency)?)
}

/// An amount as typed, above nil (`floor` 1) or at least nil (`floor` 0), as `money_text`.
fn at_least(text: &str, currency: CurrencyCode, floor: i64) -> Result<String, ProposalError> {
    let amount = amount(text, currency)?;
    if amount.minor < floor {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(money_text(amount).text)
}

/// The shares in issue: ASCII digits, 1 to 10¹².
fn shares_of(text: &str) -> Result<String, ProposalError> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let count = text.parse::<u64>().map_err(shape)?;
    if !(1..=MAX_SHARES).contains(&count) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(count.to_string())
}

/// The cash, debt and shares percents added up, in hundredths, when all three read.
fn mix(terms: &DealTerms) -> Result<i64, ProposalError> {
    Ok(rate_of(&terms.cash_percent)?.0
        + rate_of(&terms.debt_percent)?.0
        + rate_of(&terms.shares_percent)?.0)
}

/// The terms, checked and normalised.
fn terms_of(terms: &DealTerms, currency: CurrencyCode) -> Result<DealTerms, ProposalError> {
    let signed = |text: &str| Ok::<_, ProposalError>(money_text(amount(text, currency)?).text);
    let (tax, tax_rate) = rate_of(&terms.tax_rate)?;
    if tax >= WHOLE || mix(terms)? != WHOLE {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(DealTerms {
        acquirer_net_income: signed(&terms.acquirer_net_income)?,
        acquirer_shares: shares_of(&terms.acquirer_shares)?,
        share_price: at_least(&terms.share_price, currency, 1)?,
        target_net_income: signed(&terms.target_net_income)?,
        purchase_price: at_least(&terms.purchase_price, currency, 1)?,
        cash_percent: rate_of(&terms.cash_percent)?.1,
        debt_percent: rate_of(&terms.debt_percent)?.1,
        shares_percent: rate_of(&terms.shares_percent)?.1,
        debt_rate: rate_of(&terms.debt_rate)?.1,
        cash_rate: rate_of(&terms.cash_rate)?.1,
        tax_rate,
        synergies: signed(&terms.synergies)?,
        transaction_costs: at_least(&terms.transaction_costs, currency, 0)?,
    })
}

/// The latest version of every deal, in id order. Writes nothing.
///
/// # Errors
/// Kernel errors; `ShapeInvalid` for a stored definition that does not read.
pub fn stored_deals(ledger: &(impl LedgerRead + ?Sized)) -> Result<Vec<DealRecord>, ProposalError> {
    Ok(stored(ledger, &DEALS)?.into_iter().map(record_of).collect())
}

/// `save_deal`: a new version of a deal (version 1 of a new one), `MASTER_DATA_CHANGED`. A save
/// equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name; an amount larger than the cap; a share price or purchase
/// price not above nil or transaction costs below nil; shares that are not ASCII digits from 1 to
/// 10¹²; a percent that is not from 0 to 100 with up to two decimals, a tax rate not below 100.00
/// or a financing mix that does not add up to 100.00; or an id that is not a number; the money
/// error of an amount that does not parse in the book's base currency; `NotFound` for an unknown
/// deal. Nothing is written on a refusal.
pub fn save_deal(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveDealArgs,
    utc: UtcTimestamp,
) -> Result<DealRecord, ProposalError> {
    let currency = book(&*ledger)?.base_currency;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let terms = terms_of(&input.terms, currency)?;
    let all = stored::<DealTerms>(&*ledger, &DEALS)?;
    let before = named(&all, input.deal_id.as_ref())?;
    let id = save_version(ledger, actor, utc, &DEALS, before, name, &terms)?;
    stored(&*ledger, &DEALS)?
        .into_iter()
        .find(|deal| deal.id == id)
        .map(record_of)
        .ok_or(ProposalError::NotFound)
}

fn save_command(
    session: &mut Session,
    arguments: SaveDealArgs,
    clock: &dyn Clock,
) -> Result<DealRecord, CommandError> {
    // A mix that reads but misses 100.00 is named with what it adds up to.
    if let Ok(sum) = mix(&arguments.terms)
        && sum != WHOLE
    {
        return Err(CommandError::Vault {
            code: "FinancingMix".to_owned(),
            detail: format!("{}%", two_places(i128::from(sum))),
        });
    }
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_deal(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers `save_deal` on the L4 registry. `mergers` is L6's.
///
/// # Errors
/// `DuplicateCommand` when it is already registered.
pub fn register_mergers(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveDeal,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )
}
