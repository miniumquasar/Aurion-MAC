//! The earnings quality map (v1): the accounts a person maps to depreciation, to property, plant
//! and equipment and to selling and administrative expenses, the inputs the analysis classes do
//! not carry. The scores are read in L6. It is held beside the books: nothing here posts or
//! drafts. A save adds a version; no version is edited.

use std::collections::BTreeSet;

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::{Account, AccountId, AccountType, ChartFilter, list_accounts};
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::forecast::{Stored, Table, save_version, stored};
use crate::proposal::{ProposalError, add as add_command, refused};

/// The most accounts that may be mapped to one input.
const MAX_ACCOUNTS: usize = 50;

/// The name of the one map.
const NAME: &str = "Earnings quality map";

/// `save_earnings_map`: the accounts of each input, as a new version. Each list is decimal text,
/// at most 50 accounts, none twice; an empty list maps nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveEarningsMapArgs {
    /// The Expense accounts of depreciation.
    pub depreciation: Vec<String>,
    /// The Asset accounts of property, plant and equipment.
    pub ppe: Vec<String>,
    /// The Expense accounts of selling and administrative expenses.
    pub selling_admin: Vec<String>,
}

/// The current version of the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EarningsMapRecord {
    /// The accounts of depreciation, in id order.
    pub depreciation: Vec<String>,
    /// The accounts of property, plant and equipment, in id order.
    pub ppe: Vec<String>,
    /// The accounts of selling and administrative expenses, in id order.
    pub selling_admin: Vec<String>,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

/// What one version of the map says: each list in id order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct MapDefinition {
    depreciation: Vec<String>,
    ppe: Vec<String>,
    selling_admin: Vec<String>,
}

const EARNINGS_MAP: Table = Table {
    latest: "SELECT v.map_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_earnings_map_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_earnings_map_version \
                 WHERE map_id = v.map_id) \
             ORDER BY v.map_id",
    next_id: "SELECT COALESCE(MAX(map_id), 0) + 1 FROM l5_earnings_map_version",
    insert: "INSERT INTO l5_earnings_map_version \
             (map_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "earnings_map",
};

fn record_of(stored: Stored<MapDefinition>) -> EarningsMapRecord {
    let Stored {
        version,
        saved_at,
        definition: d,
        ..
    } = stored;
    EarningsMapRecord {
        depreciation: d.depreciation,
        ppe: d.ppe,
        selling_admin: d.selling_admin,
        version,
        saved_at,
    }
}

/// The current version of the map, when one is saved. Writes nothing.
///
/// # Errors
/// Kernel errors; `ShapeInvalid` for a stored definition that does not read.
pub fn stored_earnings_map(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Option<EarningsMapRecord>, ProposalError> {
    Ok(stored(ledger, &EARNINGS_MAP)?
        .into_iter()
        .next()
        .map(record_of))
}

/// The accounts of one input, checked and in id order.
pub(super) fn chosen(
    texts: &[String],
    wanted: AccountType,
    accounts: &[Account],
) -> Result<Vec<String>, ProposalError> {
    if texts.len() > MAX_ACCOUNTS {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let ids = texts
        .iter()
        .map(|text| text.parse::<AccountId>())
        .collect::<Result<BTreeSet<_>, _>>()?;
    if ids.len() != texts.len() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    for id in &ids {
        match accounts.iter().find(|account| account.account_id == *id) {
            None => return Err(ProposalError::NotFound),
            Some(account) if account.account_type != wanted => {
                return Err(LedgerError::ShapeInvalid.into());
            }
            Some(_) => {}
        }
    }
    Ok(ids.iter().map(ToString::to_string).collect())
}

/// `save_earnings_map`: a new version of the map (version 1 of the first),
/// `MASTER_DATA_CHANGED`. A save equal to the current version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for more than 50 accounts in a list, an account id that is not a number or is
/// given twice in a list, or an account of the wrong type (depreciation and selling and
/// administrative expenses Expense, property, plant and equipment Asset); `NotFound` for an
/// unknown account. Nothing is written on a refusal.
pub fn save_earnings_map(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveEarningsMapArgs,
    utc: UtcTimestamp,
) -> Result<EarningsMapRecord, ProposalError> {
    let accounts = list_accounts(&*ledger, &ChartFilter::default())?;
    let definition = MapDefinition {
        depreciation: chosen(&input.depreciation, AccountType::Expense, &accounts)?,
        ppe: chosen(&input.ppe, AccountType::Asset, &accounts)?,
        selling_admin: chosen(&input.selling_admin, AccountType::Expense, &accounts)?,
    };
    let all = stored::<MapDefinition>(&*ledger, &EARNINGS_MAP)?;
    save_version(
        ledger,
        actor,
        utc,
        &EARNINGS_MAP,
        all.first(),
        NAME,
        &definition,
    )?;
    stored_earnings_map(&*ledger)?.ok_or(ProposalError::NotFound)
}

fn save_command(
    session: &mut Session,
    arguments: SaveEarningsMapArgs,
    clock: &dyn Clock,
) -> Result<EarningsMapRecord, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_earnings_map(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers `save_earnings_map` on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when it is already registered.
pub fn register_earnings(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveEarningsMap,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )
}
