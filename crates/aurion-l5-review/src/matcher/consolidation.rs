//! Consolidation (v1): each book exports a sealed entity return, its balances at a period end; the
//! parent imports the returns, its own too, and saves a consolidation that names the members, their
//! closing and average rates, their account mappings and the intercompany pairs to eliminate. The
//! worksheet is worked out from those each time: every balance translated once into the group's
//! currency, rate differences and remainders on `Translation difference`, each pair cleared with
//! what is left on `Intercompany difference`. Ownership is 100 percent. Nothing here posts, drafts
//! or approves: a return imported and a version saved are each a row, and none is edited.

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::chart::{Account, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{
    CurrencyCode, Decimal, Money, MoneyError, RoundingMode, RoundingUnit, add, currency, mul,
    round, sub,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::forecast::{Stored, Table, named, save_version, shape, stored};
use super::journal_audit::{name_of, user_names};
use super::sealed_ledger::{
    canonical_of, code, found, kernel, read_file, record, sealed_text, unsealed, write_new,
};
use crate::proposal::{ProposalError, refused};

/// The format an entity return names.
const RETURN_FORMAT: &str = "aurion-entity-return/1";
/// The most decimals a rate has.
const RATE_DECIMALS: usize = 10;
/// The most digits a rate has: what a `Decimal` always holds.
const RATE_DIGITS: usize = 28;
/// The row of the balances whose code is not in the group's chart.
const UNMAPPED: &str = "Unmapped";
/// The row of the rate differences and rounding remainders.
const TRANSLATION: &str = "Translation difference";
/// The row of what the intercompany pairs leave.
const INTERCOMPANY: &str = "Intercompany difference";

/// One account of an entity return.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReturnAccount {
    /// The balance at the period end, debit positive.
    pub balance: String,
    /// The account code.
    pub code: String,
    /// The account name.
    pub name: String,
    /// `asset`, `liability`, `equity`, `income` or `expense`.
    #[serde(rename = "type")]
    pub account_type: String,
}

/// A book's balances at a period end as it is sealed for its parent. Its canonical JSON has the
/// keys in byte order and no whitespace; every figure is text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct EntityReturn {
    /// Every account with a posting up to the period end, in code order.
    pub accounts: Vec<ReturnAccount>,
    /// The book's base currency.
    pub currency: String,
    /// The book's entity.
    pub entity: String,
    /// `aurion-entity-return/1`.
    pub format: String,
    /// The last day the balances cover.
    pub period_end: String,
}

/// An entity return imported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReturnRecord {
    /// Its seal.
    pub sha256: String,
    /// What it holds.
    pub entity_return: EntityReturn,
    /// Who imported it.
    pub imported_by: String,
    /// When.
    pub imported_at: String,
}

/// A member's account placed on another code of the group's chart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AccountMapping {
    /// The code in the member's return.
    pub member_code: String,
    /// The code in this book's chart.
    pub group_code: String,
}

/// A member of a consolidation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ConsolidationMember {
    /// Its return, by seal.
    pub return_sha256: String,
    /// Group-currency units per member-currency unit at the period end, for assets, liabilities
    /// and equity.
    pub closing_rate: String,
    /// Group-currency units per member-currency unit over the period, for income and expenses.
    pub average_rate: String,
    /// Its accounts placed on another code; any other goes to its own code.
    pub mappings: Vec<AccountMapping>,
}

/// An intercompany balance and its counterpart, eliminated against each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct EliminationPair {
    /// The member, by its return's seal.
    pub member: String,
    /// Its account code.
    pub account: String,
    /// The other member, by its return's seal.
    pub counterpart: String,
    /// Its account code.
    pub counterpart_account: String,
}

/// What one version of a consolidation says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ConsolidationDefinition {
    /// The period end every member's return is at.
    pub period_end: String,
    /// The members, in column order.
    pub members: Vec<ConsolidationMember>,
    /// The intercompany pairs.
    pub eliminations: Vec<EliminationPair>,
}

/// `consolidation`: the returns and the consolidations, and the worksheet of one when it is named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ConsolidationArgs {
    /// The consolidation whose worksheet is shown, decimal text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub consolidation_id: Option<String>,
}

/// `export_entity_return`: writes this book's sealed return at a period end to a new file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ExportEntityReturnArgs {
    /// The period end.
    pub period_end: String,
    /// A path that does not exist yet.
    pub save_to: String,
}

/// `import_entity_return`: reads a sealed entity return in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ImportEntityReturnArgs {
    /// The sealed file.
    pub path: String,
}

/// `save_consolidation`: a new version of a consolidation, or a new one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveConsolidationArgs {
    /// The consolidation to save a new version of, decimal text; absent makes a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub consolidation_id: Option<String>,
    /// Its name.
    pub name: String,
    /// What it consolidates.
    pub definition: ConsolidationDefinition,
}

/// The current version of a consolidation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConsolidationRecord {
    /// The consolidation, decimal text.
    pub consolidation_id: String,
    /// The version, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// When this version was saved.
    pub saved_at: String,
    /// What it consolidates, normalised.
    pub definition: ConsolidationDefinition,
}

/// One row of a worksheet; every figure is in the group's currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WorksheetRow {
    /// The code in the group's chart; absent on the `Unmapped`, difference and total rows.
    pub code: Option<String>,
    /// The account's name, or what the row is.
    pub label: String,
    /// Each member's translated balances on this row, in member order.
    pub entities: Vec<String>,
    /// The translation differences.
    pub translation: String,
    /// The eliminations.
    pub eliminations: String,
    /// The members, the translation and the eliminations together.
    pub total: String,
}

/// A member's rates and what its translation leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MemberFigures {
    /// Its return's seal.
    pub sha256: String,
    /// The entity.
    pub entity: String,
    /// Its currency.
    pub currency: String,
    /// The closing rate.
    pub closing_rate: String,
    /// The average rate.
    pub average_rate: String,
    /// Zero less the sum of its translated balances, in the group's currency.
    pub translation_difference: String,
}

/// A member's account whose code is not in the group's chart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UnmappedAccount {
    /// The entity.
    pub entity: String,
    /// The code in its return.
    pub code: String,
    /// The name in its return.
    pub name: String,
    /// The translated balance, in the group's currency.
    pub balance: String,
}

/// An intercompany pair worked out, in the group's currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EliminationFigures {
    /// The member's entity.
    pub entity: String,
    /// Its account code.
    pub account: String,
    /// The other member's entity.
    pub counterpart: String,
    /// Its account code.
    pub counterpart_account: String,
    /// What the two balances cancel: the smaller size when their signs differ, else zero.
    pub eliminated: String,
    /// The two balances together: what is left on `Intercompany difference`.
    pub difference: String,
}

/// A consolidation worked out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Worksheet {
    /// The consolidation, decimal text.
    pub consolidation_id: String,
    /// Its version.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// Its period end.
    pub period_end: String,
    /// Each member, in column order.
    pub members: Vec<MemberFigures>,
    /// The rows: by code, then `Unmapped` when any, `Translation difference` and `Intercompany
    /// difference`.
    pub rows: Vec<WorksheetRow>,
    /// The column totals; the total is zero.
    pub totals: WorksheetRow,
    /// The accounts on `Unmapped`.
    pub unmapped: Vec<UnmappedAccount>,
    /// The intercompany pairs.
    pub eliminations: Vec<EliminationFigures>,
}

/// The answer of every consolidation command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConsolidationView {
    /// This book's entity.
    pub entity_name: String,
    /// This book's base currency, the group's.
    pub currency: String,
    /// The returns imported, newest first.
    pub returns: Vec<ReturnRecord>,
    /// The current version of every consolidation, in id order.
    pub consolidations: Vec<ConsolidationRecord>,
    /// The worksheet of the consolidation named.
    pub worksheet: Option<Worksheet>,
}

const CONSOLIDATIONS: Table = Table {
    latest: "SELECT v.consolidation_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_consolidation_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_consolidation_version \
                 WHERE consolidation_id = v.consolidation_id) \
             ORDER BY v.consolidation_id",
    next_id: "SELECT COALESCE(MAX(consolidation_id), 0) + 1 FROM l5_consolidation_version",
    insert: "INSERT INTO l5_consolidation_version \
             (consolidation_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "consolidation",
};

/// A member's account read: code, name, type and balance in the member's currency.
type Balance = (String, String, AccountType, Money);

/// A member as the worksheet takes it.
struct Member {
    sha256: String,
    entity: String,
    currency: CurrencyCode,
    accounts: Vec<Balance>,
    closing: Decimal,
    average: Decimal,
    /// Member code to group code.
    mapping: BTreeMap<String, String>,
}

/// Where a balance lands: a code of the group's chart, in code order, then `Unmapped`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Code(String),
    Unmapped,
}

/// A rate typed: digits with at most one `.`, above zero, at most ten decimals; group-currency
/// units per member-currency unit.
///
/// # Errors
/// `ShapeInvalid` otherwise.
fn rate_of(text: &str) -> Result<Decimal, ProposalError> {
    let text = text.trim();
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = format!("{whole}{fraction}");
    if whole.is_empty()
        || fraction.len() > RATE_DECIMALS
        || digits.len() > RATE_DIGITS
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let mantissa: i128 = digits.parse().map_err(shape)?;
    let scale = u32::try_from(fraction.len()).map_err(shape)?;
    let rate = Decimal::try_from_i128_with_scale(mantissa, scale).map_err(shape)?;
    if mantissa == 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(rate)
}

/// The factor that takes a balance in the member's minor units to the group's, exactly: the
/// rate's mantissa over ten to its scale plus the member's exponent less the group's.
///
/// # Errors
/// `ShapeInvalid` for a factor a `Decimal` cannot hold.
fn factor(rate: Decimal, member: CurrencyCode, group: CurrencyCode) -> Result<Decimal, ProposalError> {
    let scale =
        i64::from(rate.scale()) + i64::from(member.exponent()) - i64::from(group.exponent());
    let (mantissa, scale) = match u32::try_from(scale) {
        Ok(scale) => (rate.mantissa(), scale),
        Err(_) => {
            let power = u32::try_from(-scale)
                .ok()
                .and_then(|power| 10_i128.checked_pow(power))
                .ok_or(LedgerError::ShapeInvalid)?;
            let mantissa = rate.mantissa().checked_mul(power);
            (mantissa.ok_or(LedgerError::ShapeInvalid)?, 0)
        }
    };
    Decimal::try_from_i128_with_scale(mantissa, scale).map_err(shape)
}

/// A balance in the group's minor units: its minor units at the factor, the midpoint away from
/// zero.
fn translated(balance: Money, factor: Decimal, group: CurrencyCode) -> Result<Money, MoneyError> {
    let minor = Money {
        minor: balance.minor,
        currency: group,
    };
    round(
        mul(minor, factor)?,
        RoundingMode::HalfUp,
        RoundingUnit::MinorUnit,
    )
}

fn text(amount: Money) -> String {
    money_text(amount).text
}

/// The worksheet of the members and pairs, in the group's currency, before it is named. Assets,
/// liabilities and equity are at the closing rate and income and expenses at the average one,
/// by the member's type; each balance is translated once. A balance goes to its mapped code,
/// else its own, and to `Unmapped` when that code is not in `chart`. What a member's balances
/// miss of zero goes to `Translation difference`; a pair takes each balance off its row and puts
/// the two together on `Intercompany difference`.
///
/// # Errors
/// `ShapeInvalid` for a pair on a balance no member has; `Unbalanced` when the total is not zero;
/// `Overflow`.
fn worksheet(
    group: CurrencyCode,
    chart: &BTreeMap<String, String>,
    members: &[Member],
    pairs: &[EliminationPair],
) -> Result<Worksheet, ProposalError> {
    let zero = Money {
        minor: 0,
        currency: group,
    };
    let plus = |left: Money, right: Money| add(left, right).map_err(money);
    let blank = vec![zero; members.len()];
    // Each row's member columns and eliminations.
    let mut lines: BTreeMap<Key, (Vec<Money>, Money)> = BTreeMap::new();
    let mut landed: BTreeMap<(&str, &str), (Key, Money, &str)> = BTreeMap::new();
    let mut figures = Vec::new();
    let mut unmapped = Vec::new();
    let mut translation = zero;
    for (column, member) in members.iter().enumerate() {
        let closing = factor(member.closing, member.currency, group)?;
        let average = factor(member.average, member.currency, group)?;
        let mut sum = zero;
        for (code, name, kind, balance) in &member.accounts {
            let rate = match kind {
                AccountType::Asset | AccountType::Liability | AccountType::Equity => closing,
                AccountType::Income | AccountType::Expense => average,
            };
            let amount = translated(*balance, rate, group).map_err(money)?;
            sum = plus(sum, amount)?;
            let target = member.mapping.get(code).unwrap_or(code);
            let key = if chart.contains_key(target) {
                Key::Code(target.clone())
            } else {
                unmapped.push(UnmappedAccount {
                    entity: member.entity.clone(),
                    code: code.clone(),
                    name: name.clone(),
                    balance: text(amount),
                });
                Key::Unmapped
            };
            let (entities, _) = lines.entry(key.clone()).or_insert((blank.clone(), zero));
            if let Some(cell) = entities.get_mut(column) {
                *cell = plus(*cell, amount)?;
            }
            landed.insert(
                (member.sha256.as_str(), code.as_str()),
                (key, amount, member.entity.as_str()),
            );
        }
        let difference = sub(zero, sum).map_err(money)?;
        translation = plus(translation, difference)?;
        figures.push(MemberFigures {
            sha256: member.sha256.clone(),
            entity: member.entity.clone(),
            currency: member.currency.alpha3().to_owned(),
            closing_rate: member.closing.to_string(),
            average_rate: member.average.to_string(),
            translation_difference: text(difference),
        });
    }
    let mut intercompany = zero;
    let mut eliminations = Vec::new();
    for pair in pairs {
        let side = |sha256: &str, code: &str| {
            landed
                .get(&(sha256, code))
                .cloned()
                .ok_or(ProposalError::Ledger(LedgerError::ShapeInvalid))
        };
        let (a_key, a, a_entity) = side(&pair.member, &pair.account)?;
        let (b_key, b, b_entity) = side(&pair.counterpart, &pair.counterpart_account)?;
        for (key, amount) in [(a_key, a), (b_key, b)] {
            if let Some((_, eliminated)) = lines.get_mut(&key) {
                *eliminated = sub(*eliminated, amount).map_err(money)?;
            }
        }
        let difference = plus(a, b)?;
        intercompany = plus(intercompany, difference)?;
        let cleared = if a.minor.signum() * b.minor.signum() < 0 {
            a.minor.unsigned_abs().min(b.minor.unsigned_abs())
        } else {
            0
        };
        eliminations.push(EliminationFigures {
            entity: a_entity.to_owned(),
            account: pair.account.clone(),
            counterpart: b_entity.to_owned(),
            counterpart_account: pair.counterpart_account.clone(),
            eliminated: text(Money {
                minor: i64::try_from(cleared).map_err(shape)?,
                currency: group,
            }),
            difference: text(difference),
        });
    }
    // Code, label, member columns, translation and eliminations of each row.
    let mut raw: Vec<_> = lines
        .into_iter()
        .map(|(key, (entities, eliminated))| match key {
            Key::Code(code) => {
                let label = chart.get(&code).cloned().unwrap_or_default();
                (Some(code), label, entities, zero, eliminated)
            }
            Key::Unmapped => (None, UNMAPPED.to_owned(), entities, zero, eliminated),
        })
        .collect();
    raw.push((None, TRANSLATION.to_owned(), blank.clone(), translation, zero));
    raw.push((None, INTERCOMPANY.to_owned(), blank.clone(), zero, intercompany));
    let (mut columns, mut translated_sum, mut eliminated_sum, mut grand) =
        (blank, zero, zero, zero);
    let mut rows = Vec::new();
    for (code, label, entities, translation, eliminated) in raw {
        let mut total = plus(translation, eliminated)?;
        for (sum, amount) in columns.iter_mut().zip(&entities) {
            *sum = plus(*sum, *amount)?;
            total = plus(total, *amount)?;
        }
        translated_sum = plus(translated_sum, translation)?;
        eliminated_sum = plus(eliminated_sum, eliminated)?;
        grand = plus(grand, total)?;
        rows.push(WorksheetRow {
            code,
            label,
            entities: entities.into_iter().map(text).collect(),
            translation: text(translation),
            eliminations: text(eliminated),
            total: text(total),
        });
    }
    if grand != zero {
        return Err(LedgerError::Unbalanced.into());
    }
    Ok(Worksheet {
        consolidation_id: String::new(),
        version: 0,
        name: String::new(),
        period_end: String::new(),
        members: figures,
        rows,
        totals: WorksheetRow {
            code: None,
            label: "Total".to_owned(),
            entities: columns.into_iter().map(text).collect(),
            translation: text(translated_sum),
            eliminations: text(eliminated_sum),
            total: text(grand),
        },
        unmapped,
        eliminations,
    })
}

/// The word an account type is written as.
fn word(kind: AccountType) -> Result<String, ProposalError> {
    match serde_json::to_value(kind).map_err(shape)? {
        Value::String(word) => Ok(word),
        _ => Err(LedgerError::ShapeInvalid.into()),
    }
}

/// A return read: its currency, its period end and its balances.
///
/// # Errors
/// `ShapeInvalid` for another format, an unknown currency or type, a date that does not read, no
/// accounts, a blank or repeated code, or a balance that is not an amount in its currency;
/// `Unbalanced` when the balances do not sum to zero.
fn checked(
    entity_return: &EntityReturn,
) -> Result<(CurrencyCode, Date, Vec<Balance>), ProposalError> {
    let currency = currency(&entity_return.currency).map_err(shape)?;
    let period_end = entity_return.period_end.parse::<Date>().map_err(shape)?;
    if entity_return.format != RETURN_FORMAT || entity_return.accounts.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let mut codes = BTreeSet::new();
    let mut sum = Money { minor: 0, currency };
    let mut balances = Vec::new();
    for account in &entity_return.accounts {
        if account.code.trim().is_empty() || !codes.insert(account.code.as_str()) {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let kind: AccountType =
            serde_json::from_value(Value::String(account.account_type.clone())).map_err(shape)?;
        let balance = amount_of(&account.balance, currency).map_err(shape)?;
        sum = add(sum, balance).map_err(money)?;
        balances.push((account.code.clone(), account.name.clone(), kind, balance));
    }
    if sum.minor != 0 {
        return Err(LedgerError::Unbalanced.into());
    }
    Ok((currency, period_end, balances))
}

/// This book's return at a period end: every account with a posting up to it, in code order.
/// The year-end close dated at the period end, and its reopening, are left out, so income and
/// expenses show the year; earlier years' closes stay in.
fn entity_return_of(
    ledger: &LedgerConnection,
    period_end: Date,
) -> Result<EntityReturn, ProposalError> {
    let book = book(ledger)?;
    let chart: BTreeMap<String, Account> = list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .map(|account| (account.account_id.to_string(), account))
        .collect();
    let mut statement = ledger.read_sql().prepare(
        "SELECT posting.account_id, posting.amount_minor \
         FROM l1_posting AS posting JOIN l1_document AS document USING (document_id) \
         WHERE document.date <= ?1 \
           AND NOT (document.document_type = 'year_end_close' AND document.date = ?1)",
    )?;
    let rows = statement.query_map([period_end.to_string()], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
    })?;
    let mut sums: BTreeMap<i64, Money> = BTreeMap::new();
    for row in rows {
        let (account_id, minor) = row?;
        let zero = Money {
            minor: 0,
            currency: book.base_currency,
        };
        let sum = sums.entry(account_id).or_insert(zero);
        *sum = add(*sum, Money { minor, ..zero }).map_err(money)?;
    }
    let mut accounts = sums
        .into_iter()
        .map(|(account_id, balance)| {
            let account = chart
                .get(&account_id.to_string())
                .ok_or(ProposalError::NotFound)?;
            Ok(ReturnAccount {
                balance: text(balance),
                code: account.code.clone(),
                name: account.name.clone(),
                account_type: word(account.account_type)?,
            })
        })
        .collect::<Result<Vec<_>, ProposalError>>()?;
    accounts.sort_by(|left, right| left.code.cmp(&right.code));
    Ok(EntityReturn {
        accounts,
        currency: book.base_currency.alpha3().to_owned(),
        entity: book.entity_name,
        format: RETURN_FORMAT.to_owned(),
        period_end: period_end.to_string(),
    })
}

/// The returns imported, newest first, with the name of who imported each.
fn stored_returns(
    ledger: &LedgerConnection,
    names: &BTreeMap<String, String>,
) -> Result<Vec<ReturnRecord>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT sha256, canonical, imported_by, imported_at FROM l5_consolidation_return \
         ORDER BY imported_at DESC, rowid DESC",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(sha256, canonical, imported_by, imported_at)| {
            Ok(ReturnRecord {
                sha256,
                entity_return: serde_json::from_str(&canonical).map_err(shape)?,
                imported_by: name_of(names, &imported_by),
                imported_at,
            })
        })
        .collect()
}

/// The group's chart: each code with its name.
fn chart_of(ledger: &LedgerConnection) -> Result<BTreeMap<String, String>, ProposalError> {
    Ok(list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .map(|account| (account.code, account.name))
        .collect())
}

/// The members of a definition as the worksheet takes them.
///
/// # Errors
/// `NotFound` for a return not imported; `ShapeInvalid` for a rate or a return that does not read.
fn members_of(
    definition: &ConsolidationDefinition,
    returns: &[ReturnRecord],
) -> Result<Vec<Member>, ProposalError> {
    definition
        .members
        .iter()
        .map(|member| {
            let found = returns
                .iter()
                .find(|record| record.sha256 == member.return_sha256)
                .ok_or(ProposalError::NotFound)?;
            let (currency, _, accounts) = checked(&found.entity_return)?;
            Ok(Member {
                sha256: found.sha256.clone(),
                entity: found.entity_return.entity.clone(),
                currency,
                accounts,
                closing: rate_of(&member.closing_rate)?,
                average: rate_of(&member.average_rate)?,
                mapping: member
                    .mappings
                    .iter()
                    .map(|mapping| (mapping.member_code.clone(), mapping.group_code.clone()))
                    .collect(),
            })
        })
        .collect()
}

/// `consolidation`: the returns imported, the current version of every consolidation, and the
/// worksheet of the one named. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number or a stored row that does not read; `NotFound`
/// for an unknown consolidation; kernel errors.
fn consolidation(
    ledger: &LedgerConnection,
    consolidation_id: Option<&String>,
    names: &BTreeMap<String, String>,
) -> Result<ConsolidationView, ProposalError> {
    let book = book(ledger)?;
    let returns = stored_returns(ledger, names)?;
    let all = stored::<ConsolidationDefinition>(ledger, &CONSOLIDATIONS)?;
    let worksheet = match named(&all, consolidation_id)? {
        Some(saved) => {
            let members = members_of(&saved.definition, &returns)?;
            let chart = chart_of(ledger)?;
            let sheet = worksheet(
                book.base_currency,
                &chart,
                &members,
                &saved.definition.eliminations,
            )?;
            Some(Worksheet {
                consolidation_id: saved.id.to_string(),
                version: saved.version,
                name: saved.name.clone(),
                period_end: saved.definition.period_end.clone(),
                ..sheet
            })
        }
        None => None,
    };
    let record = |saved: Stored<ConsolidationDefinition>| ConsolidationRecord {
        consolidation_id: saved.id.to_string(),
        version: saved.version,
        name: saved.name,
        saved_at: saved.saved_at,
        definition: saved.definition,
    };
    Ok(ConsolidationView {
        entity_name: book.entity_name.clone(),
        currency: book.base_currency.alpha3().to_owned(),
        returns,
        consolidations: all.into_iter().map(record).collect(),
        worksheet,
    })
}

/// Reads a sealed entity return in, in one L5 unit with its `MASTER_DATA_CHANGED`. A return
/// imported before writes nothing.
fn import(
    session: &mut Session,
    arguments: &ImportEntityReturnArgs,
    utc: UtcTimestamp,
) -> Result<(), CommandError> {
    let text = read_file(&arguments.path)?;
    let (entity_return, canonical, sha256) = unsealed::<EntityReturn>(&text)?;
    let (currency, period_end, _) = checked(&entity_return).map_err(refused)?;
    let sql = "SELECT 1 FROM l5_consolidation_return WHERE sha256 = ?1";
    if found(session.connection(), sql, &sha256)? {
        return Ok(());
    }
    let (ledger, actor) = session.parts();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        record(
            unit,
            "INSERT INTO l5_consolidation_return \
             (sha256, canonical, entity, currency, period_end, imported_by, imported_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                sha256,
                canonical,
                entity_return.entity,
                currency.alpha3(),
                period_end.to_string(),
                actor.user_id().to_string(),
                utc.to_string()
            ],
            format!("consolidation_return:{sha256}"),
            &sha256,
            utc,
        )
    })
    .map_err(refused)
}

/// Saves a consolidation as a new version, refusing in this order: `ShapeInvalid` for a blank
/// name, a date that does not read, no members, a return twice or two of one entity; `NotFound`
/// for a return not imported; `PeriodMismatch` for a return at another period end;
/// `ShapeInvalid` for a rate that does not read or is not 1 in the book's currency, a mapping
/// code missing (from the member's return or this chart) or mapped twice, a pair within one
/// member or on a missing code, or a balance in two pairs; then a worksheet that does not work
/// out. Nothing is written on a refusal. Returns the id.
fn save(
    session: &mut Session,
    arguments: &SaveConsolidationArgs,
    utc: UtcTimestamp,
) -> Result<i64, CommandError> {
    let invalid = || code("ShapeInvalid");
    let name = arguments.name.trim();
    let given = &arguments.definition;
    let period_end = given
        .period_end
        .trim()
        .parse::<Date>()
        .map_err(|_| invalid())?;
    let trimmed = |text: &String| text.trim().to_owned();
    let mut definition = ConsolidationDefinition {
        period_end: period_end.to_string(),
        members: given
            .members
            .iter()
            .map(|member| ConsolidationMember {
                return_sha256: trimmed(&member.return_sha256),
                closing_rate: trimmed(&member.closing_rate),
                average_rate: trimmed(&member.average_rate),
                mappings: member
                    .mappings
                    .iter()
                    .map(|mapping| AccountMapping {
                        member_code: trimmed(&mapping.member_code),
                        group_code: trimmed(&mapping.group_code),
                    })
                    .collect(),
            })
            .collect(),
        eliminations: given
            .eliminations
            .iter()
            .map(|pair| EliminationPair {
                member: trimmed(&pair.member),
                account: trimmed(&pair.account),
                counterpart: trimmed(&pair.counterpart),
                counterpart_account: trimmed(&pair.counterpart_account),
            })
            .collect(),
    };
    let mut seals = BTreeSet::new();
    if name.is_empty()
        || definition.members.is_empty()
        || !definition
            .members
            .iter()
            .all(|member| seals.insert(member.return_sha256.clone()))
    {
        return Err(invalid());
    }
    let ledger = session.connection();
    let book = book(ledger).map_err(kernel)?;
    let names = BTreeMap::new();
    let returns = stored_returns(ledger, &names).map_err(refused)?;
    let mut picked = Vec::new();
    let mut entities = BTreeSet::new();
    for member in &definition.members {
        let found = returns
            .iter()
            .find(|record| record.sha256 == member.return_sha256)
            .ok_or_else(|| code("NotFound"))?;
        picked.push(checked(&found.entity_return).map_err(refused)?);
        entities.insert(found.entity_return.entity.as_str());
    }
    if entities.len() != picked.len() {
        return Err(invalid());
    }
    if picked.iter().any(|(_, end, _)| *end != period_end) {
        return Err(code("PeriodMismatch"));
    }
    let chart = chart_of(ledger).map_err(refused)?;
    for (member, (member_currency, _, accounts)) in definition.members.iter_mut().zip(&picked) {
        let closing = rate_of(&member.closing_rate).map_err(refused)?;
        let average = rate_of(&member.average_rate).map_err(refused)?;
        if *member_currency == book.base_currency
            && (closing != Decimal::ONE || average != Decimal::ONE)
        {
            return Err(invalid());
        }
        member.closing_rate = closing.to_string();
        member.average_rate = average.to_string();
        let own: BTreeSet<&str> = accounts.iter().map(|(code, ..)| code.as_str()).collect();
        let mut mapped = BTreeSet::new();
        for mapping in &member.mappings {
            if !own.contains(mapping.member_code.as_str())
                || !chart.contains_key(&mapping.group_code)
                || !mapped.insert(mapping.member_code.as_str())
            {
                return Err(invalid());
            }
        }
    }
    let codes: BTreeMap<&str, BTreeSet<&str>> = definition
        .members
        .iter()
        .zip(&picked)
        .map(|(member, (_, _, accounts))| {
            let own = accounts.iter().map(|(code, ..)| code.as_str()).collect();
            (member.return_sha256.as_str(), own)
        })
        .collect();
    let has = |sha256: &str, code: &str| codes.get(sha256).is_some_and(|own| own.contains(code));
    let mut paired = BTreeSet::new();
    for pair in &definition.eliminations {
        if pair.member == pair.counterpart
            || !has(&pair.member, &pair.account)
            || !has(&pair.counterpart, &pair.counterpart_account)
        {
            return Err(invalid());
        }
    }
    for pair in &definition.eliminations {
        let sides = [
            (pair.member.as_str(), pair.account.as_str()),
            (pair.counterpart.as_str(), pair.counterpart_account.as_str()),
        ];
        if !sides.iter().all(|side| paired.insert(*side)) {
            return Err(invalid());
        }
    }
    let members = members_of(&definition, &returns).map_err(refused)?;
    worksheet(
        book.base_currency,
        &chart,
        &members,
        &definition.eliminations,
    )
    .map_err(refused)?;
    let (ledger, actor) = session.parts();
    let all = stored::<ConsolidationDefinition>(&*ledger, &CONSOLIDATIONS).map_err(refused)?;
    let before = named(&all, arguments.consolidation_id.as_ref()).map_err(refused)?;
    save_version(ledger, actor, utc, &CONSOLIDATIONS, before, name, &definition).map_err(refused)
}

/// The view, after a write or for a read.
fn answer(
    session: &Session,
    consolidation_id: Option<&String>,
) -> Result<ConsolidationView, CommandError> {
    let names = user_names(session)?;
    consolidation(session.connection(), consolidation_id, &names).map_err(refused)
}

fn view_command(
    session: &mut Session,
    arguments: ConsolidationArgs,
    _clock: &dyn Clock,
) -> Result<ConsolidationView, CommandError> {
    answer(session, arguments.consolidation_id.as_ref())
}

fn export_command(
    session: &mut Session,
    arguments: ExportEntityReturnArgs,
    _clock: &dyn Clock,
) -> Result<ConsolidationView, CommandError> {
    let period_end = arguments
        .period_end
        .trim()
        .parse::<Date>()
        .map_err(|_| code("ShapeInvalid"))?;
    let entity_return = entity_return_of(session.connection(), period_end).map_err(refused)?;
    // Export refuses what import would: a book with no posting up to the period end has none.
    checked(&entity_return).map_err(refused)?;
    let (canonical, sha256) = canonical_of(&entity_return).map_err(refused)?;
    write_new(&arguments.save_to, &sealed_text(&canonical, &sha256))?;
    answer(session, None)
}

fn import_command(
    session: &mut Session,
    arguments: ImportEntityReturnArgs,
    clock: &dyn Clock,
) -> Result<ConsolidationView, CommandError> {
    import(session, &arguments, clock.now())?;
    answer(session, None)
}

fn save_command(
    session: &mut Session,
    arguments: SaveConsolidationArgs,
    clock: &dyn Clock,
) -> Result<ConsolidationView, CommandError> {
    let id = save(session, &arguments, clock.now())?;
    answer(session, Some(&id.to_string()))
}

/// Registers the four consolidation commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_consolidation(commands: &mut Commands) -> Result<(), CommandError> {
    let posting = &[Role::Owner, Role::Reviewer, Role::Preparer];
    crate::proposal::add(
        commands,
        CommandName::Consolidation,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        view_command,
    )?;
    crate::proposal::add(commands, CommandName::ExportEntityReturn, posting, export_command)?;
    crate::proposal::add(commands, CommandName::ImportEntityReturn, posting, import_command)?;
    crate::proposal::add(commands, CommandName::SaveConsolidation, posting, save_command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_rounds_half_up_and_the_worksheet_balances() {
        use AccountType::{Asset, Equity, Expense, Income, Liability};
        let gbp = currency("GBP").expect("GBP");
        let eur = currency("EUR").expect("EUR");
        let jpy = currency("JPY").expect("JPY");
        let rate = |text: &str| rate_of(text).expect("a rate");
        let yen = factor(rate("0.0053"), jpy, gbp).expect("a factor");
        assert_eq!(yen.to_string(), "0.53");
        for bad in ["0", "-1", "1.2.3", "1e3", "0.12345678901", ""] {
            assert!(rate_of(bad).is_err(), "{bad}");
        }

        let chart: BTreeMap<String, String> = ["1000", "1100", "2100", "3000", "4100", "5000"]
            .iter()
            .map(|code| ((*code).to_owned(), format!("Account {code}")))
            .collect();
        let accounts = |currency: CurrencyCode, rows: &[(&str, AccountType, i64)]| {
            rows.iter()
                .map(|(code, kind, minor)| {
                    let amount = Money {
                        minor: *minor,
                        currency,
                    };
                    ((*code).to_owned(), String::new(), *kind, amount)
                })
                .collect()
        };
        let parent = Member {
            sha256: "p".to_owned(),
            entity: "P".to_owned(),
            currency: gbp,
            accounts: accounts(
                gbp,
                &[("1000", Asset, 5_800), ("1100", Asset, 4_200), ("3000", Equity, -10_000)],
            ),
            closing: Decimal::ONE,
            average: Decimal::ONE,
            mapping: BTreeMap::new(),
        };
        let subsidiary = Member {
            sha256: "s".to_owned(),
            entity: "S".to_owned(),
            currency: eur,
            accounts: accounts(
                eur,
                &[
                    ("1000", Asset, 12_010),
                    ("2100", Liability, -5_010),
                    ("3000", Equity, -5_000),
                    ("4000", Income, -3_000),
                    ("5000", Expense, 1_000),
                ],
            ),
            closing: rate("0.85"),
            average: rate("0.8"),
            mapping: [("4000".to_owned(), "4100".to_owned())].into_iter().collect(),
        };
        let pair = EliminationPair {
            member: "p".to_owned(),
            account: "1100".to_owned(),
            counterpart: "s".to_owned(),
            counterpart_account: "2100".to_owned(),
        };
        let sheet = worksheet(gbp, &chart, &[parent, subsidiary], &[pair]).expect("balances");
        let subsidiary_column: Vec<&str> = sheet
            .rows
            .iter()
            .filter_map(|row| row.entities.get(1).map(String::as_str))
            .collect();
        assert_eq!(
            subsidiary_column,
            ["102.09", "0.00", "-42.59", "-42.50", "-24.00", "8.00", "0.00", "0.00"]
        );
        let totals: Vec<&str> = sheet.rows.iter().map(|row| row.total.as_str()).collect();
        assert_eq!(
            totals,
            ["160.09", "0.00", "0.00", "-142.50", "-24.00", "8.00", "-1.00", "-0.59"]
        );
        assert_eq!(sheet.totals.total, "0.00");
        assert!(sheet.unmapped.is_empty());
        let elimination = sheet.eliminations.first().expect("a pair");
        assert_eq!(
            (elimination.eliminated.as_str(), elimination.difference.as_str()),
            ("42.00", "-0.59")
        );
    }
}
