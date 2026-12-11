//! Fixed assets (v1): a register of assets a person recorded, each depreciated in a straight line
//! by the month. Preparing the depreciation makes ordinary manual-journal drafts for the months
//! that are due; a person posts each one. Nothing here posts. A save adds a version; no version
//! is edited.

use std::collections::BTreeMap;
use std::str::FromStr;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{AccountId, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::journal::{self, LineInput, ManualJournalInput};
use aurion_l1_ledger::posting::{DocumentDates, LayerTag, with_unit};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{CurrencyCode, Decimal, Money, MoneyError, add, allocate, sub};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::recurring::{MAX_DUE_PER_RUN, past_today};
use crate::proposal::{ProposalError, add as add_command, digest_of, refused};

/// The only method of version 1.
const STRAIGHT_LINE: &str = "straight_line";

/// The longest useful life, in months.
pub(super) const MAX_LIFE_MONTHS: u32 = 600;

/// `save_asset`: a new asset, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveAssetArgs {
    /// The asset to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub asset_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The day it was acquired, `YYYY-MM-DD`; the first charge is that month's.
    pub acquired: String,
    /// What it cost.
    pub cost: String,
    /// What it is worth at the end of its life; blank means nothing.
    pub residual: String,
    /// Its useful life, a whole number of months from 1 to 600.
    pub life_months: String,
    /// The Asset account that holds its cost, decimal text.
    pub cost_account_id: String,
    /// The Asset account that holds its accumulated depreciation, decimal text.
    pub accumulated_account_id: String,
    /// The Expense account its depreciation is charged to, decimal text.
    pub expense_account_id: String,
    /// Whether a run makes drafts for it.
    pub enabled: bool,
}

/// The latest version of an asset, with what has been prepared for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AssetView {
    /// The asset, decimal text.
    pub asset_id: String,
    /// Its name.
    pub name: String,
    /// The day it was acquired, `YYYY-MM-DD`.
    pub acquired: String,
    /// What it cost.
    pub cost: String,
    /// What it is worth at the end of its life.
    pub residual: String,
    /// Its useful life in months.
    pub life_months: String,
    /// The Asset account that holds its cost, decimal text.
    pub cost_account_id: String,
    /// The Asset account that holds its accumulated depreciation, decimal text.
    pub accumulated_account_id: String,
    /// The Expense account its depreciation is charged to, decimal text.
    pub expense_account_id: String,
    /// Whether a run makes drafts for it.
    pub enabled: bool,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
    /// The depreciation of the drafts made for it, posted or not.
    pub prepared: String,
    /// The cost less `prepared`.
    pub net_book_value: String,
    /// Whether a draft exists: the date, cost, residual value and life are then fixed.
    pub locked: bool,
}

/// `list_assets`: the register, and the schedule of one asset when asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListAssetsArgs {
    /// The asset whose schedule is wanted, decimal text.
    #[serde(default)]
    pub schedule_of: Option<String>,
}

/// One month of an asset's depreciation schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AssetScheduleRow {
    /// The last day of the month, `YYYY-MM-DD`.
    pub period_end: String,
    /// The charge of the month.
    pub amount: String,
    /// The draft made for the month, decimal text; absent when none is.
    pub draft_id: Option<String>,
}

/// The answer of `list_assets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AssetRegisterView {
    /// The latest version of each asset, in id order.
    pub assets: Vec<AssetView>,
    /// The cost of every asset.
    pub total_cost: String,
    /// The depreciation prepared for every asset.
    pub total_prepared: String,
    /// `total_cost` less `total_prepared`.
    pub total_net_book_value: String,
    /// The schedule of the asset asked for; empty when none was.
    pub schedule: Vec<AssetScheduleRow>,
}

/// `prepare_depreciation`: report what is due, or report it and make the drafts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PrepareDepreciationArgs {
    /// Months ending up to this day are due, `YYYY-MM-DD`.
    pub as_at: String,
    /// `true` reports what is due and writes nothing.
    pub dry_run: bool,
}

/// One month an asset's depreciation is due for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DepreciationDue {
    /// The asset, decimal text.
    pub asset_id: String,
    /// Its name.
    pub name: String,
    /// The version the draft is made from.
    pub version: u32,
    /// The date of the draft: the last day of the month.
    pub date: String,
    /// The charge of the month.
    pub amount: String,
    /// The draft made, decimal text; absent on a dry run.
    pub draft_id: Option<String>,
}

/// What a run found, and what it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DepreciationRunView {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// The day the run looked up to.
    pub as_at: String,
    /// Every month due, by asset and date.
    pub due: Vec<DepreciationDue>,
    /// The names of the assets that have more due than one run makes.
    pub capped: Vec<String>,
}

/// What one version of an asset says. The amounts are `money_text` in the book's base currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AssetDefinition {
    acquired: Date,
    cost: String,
    residual: String,
    method: String,
    cost_account_id: String,
    accumulated_account_id: String,
    expense_account_id: String,
    life_months: u32,
    enabled: bool,
}

/// The latest version of an asset as stored, with the months a draft was made for, oldest first:
/// the month end, the charge and the draft.
struct StoredAsset {
    asset_id: i64,
    version: u32,
    name: String,
    saved_at: String,
    definition: AssetDefinition,
    cost: Money,
    residual: Money,
    occurrences: Vec<(Date, Money, i64)>,
}

impl StoredAsset {
    fn schedule(&self) -> Result<Vec<(Date, Money)>, LedgerError> {
        schedule(
            self.definition.acquired,
            self.cost,
            self.residual,
            self.definition.life_months,
        )
    }

    fn prepared(&self) -> Result<Money, MoneyError> {
        let zero = Money {
            minor: 0,
            currency: self.cost.currency,
        };
        self.occurrences
            .iter()
            .try_fold(zero, |sum, (_, amount, _)| add(sum, *amount))
    }

    fn view(&self) -> Result<AssetView, MoneyError> {
        let prepared = self.prepared()?;
        let definition = &self.definition;
        Ok(AssetView {
            asset_id: self.asset_id.to_string(),
            name: self.name.clone(),
            acquired: definition.acquired.to_string(),
            cost: definition.cost.clone(),
            residual: definition.residual.clone(),
            life_months: definition.life_months.to_string(),
            cost_account_id: definition.cost_account_id.clone(),
            accumulated_account_id: definition.accumulated_account_id.clone(),
            expense_account_id: definition.expense_account_id.clone(),
            enabled: definition.enabled,
            version: self.version,
            saved_at: self.saved_at.clone(),
            prepared: money_text(prepared).text,
            net_book_value: money_text(sub(self.cost, prepared)?).text,
            locked: !self.occurrences.is_empty(),
        })
    }
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

/// The straight-line schedule: one row a month for `life` months, from the month of `acquired`,
/// each dated the last day of its month. Every row but the last charges the depreciable amount
/// divided by the life, cut down to a whole minor unit; the last charges what is left, so the
/// rows total the cost less the residual value.
pub(super) fn schedule(
    acquired: Date,
    cost: Money,
    residual: Money,
    life: u32,
) -> Result<Vec<(Date, Money)>, LedgerError> {
    let base = sub(cost, residual)?;
    let months = usize::try_from(life).map_err(|_| LedgerError::ShapeInvalid)?;
    // With equal weights the left-over minor units go to the first parts, so the last part is
    // the amount divided by the life, truncated toward zero.
    let monthly = allocate(base, &vec![Decimal::ONE; months])?
        .last()
        .copied()
        .ok_or(LedgerError::ShapeInvalid)?;
    let mut rows = Vec::with_capacity(months);
    let mut date = acquired.month_end();
    let mut charged = Money {
        minor: 0,
        currency: base.currency,
    };
    for month in 1..=life {
        if month > 1 {
            date = date
                .add_days(1)
                .ok_or(LedgerError::ShapeInvalid)?
                .month_end();
        }
        let amount = if month == life {
            sub(base, charged)?
        } else {
            monthly
        };
        charged = add(charged, amount)?;
        rows.push((date, amount));
    }
    Ok(rows)
}

/// The rows dated after `after` and up to `as_at`, oldest first, at most `cap` of them; the flag
/// says one more is due. `after` is the latest month a draft was already made for.
pub(super) fn due(
    rows: &[(Date, Money)],
    after: Option<Date>,
    as_at: Date,
    cap: usize,
) -> (Vec<(Date, Money)>, bool) {
    let mut qualifying = rows
        .iter()
        .copied()
        .filter(|(date, _)| after.is_none_or(|done| done < *date) && *date <= as_at);
    let taken: Vec<_> = qualifying.by_ref().take(cap).collect();
    let more = qualifying.next().is_some();
    (taken, more)
}

/// The latest version of each asset, in id order, with its occurrences.
fn stored_assets(
    ledger: &(impl LedgerRead + ?Sized),
    currency: CurrencyCode,
) -> Result<Vec<StoredAsset>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT asset_id, period_end, amount_minor, draft_id FROM l5_asset_occurrence \
         ORDER BY asset_id, period_end",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut occurrences: BTreeMap<i64, Vec<(Date, Money, i64)>> = BTreeMap::new();
    for (asset_id, period_end, minor, draft_id) in rows {
        occurrences.entry(asset_id).or_default().push((
            Date::from_str(&period_end).map_err(shape)?,
            Money { minor, currency },
            draft_id,
        ));
    }
    let mut statement = ledger.read_sql().prepare(
        "SELECT v.asset_id, v.version, v.name, v.saved_at, v.definition \
         FROM l5_asset_version AS v \
         WHERE v.version = (SELECT MAX(version) FROM l5_asset_version \
             WHERE asset_id = v.asset_id) \
         ORDER BY v.asset_id",
    )?;
    let rows = statement
        .query_map([], |row| {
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
        .map(|(asset_id, version, name, saved_at, definition)| {
            let definition: AssetDefinition = serde_json::from_str(&definition).map_err(shape)?;
            Ok(StoredAsset {
                asset_id,
                version,
                name,
                saved_at,
                cost: amount_of(&definition.cost, currency)?,
                residual: amount_of(&definition.residual, currency)?,
                definition,
                occurrences: occurrences.remove(&asset_id).unwrap_or_default(),
            })
        })
        .collect()
}

/// `list_assets`: the latest version of each asset with what has been prepared for it, the
/// totals, and the schedule of the asset `schedule_of` names. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for a `schedule_of` that is not a number, `NotFound` for one that names no
/// asset; kernel errors.
pub fn list_assets(
    ledger: &(impl LedgerRead + ?Sized),
    input: &ListAssetsArgs,
) -> Result<AssetRegisterView, ProposalError> {
    let currency = book(ledger)?.base_currency;
    let stored = stored_assets(ledger, currency)?;
    let zero = Money { minor: 0, currency };
    let mut total_cost = zero;
    let mut total_prepared = zero;
    let mut assets = Vec::with_capacity(stored.len());
    for asset in &stored {
        total_cost = add(total_cost, asset.cost).map_err(money)?;
        total_prepared = add(total_prepared, asset.prepared().map_err(money)?).map_err(money)?;
        assets.push(asset.view().map_err(money)?);
    }
    let schedule = match &input.schedule_of {
        Some(text) => {
            let wanted = text.parse::<i64>().map_err(shape)?;
            let asset = stored
                .iter()
                .find(|asset| asset.asset_id == wanted)
                .ok_or(ProposalError::NotFound)?;
            asset
                .schedule()?
                .into_iter()
                .map(|(period_end, amount)| AssetScheduleRow {
                    period_end: period_end.to_string(),
                    amount: money_text(amount).text,
                    draft_id: asset
                        .occurrences
                        .iter()
                        .find(|(date, _, _)| *date == period_end)
                        .map(|(_, _, draft_id)| draft_id.to_string()),
                })
                .collect()
        }
        None => Vec::new(),
    };
    Ok(AssetRegisterView {
        assets,
        total_cost: money_text(total_cost).text,
        total_prepared: money_text(total_prepared).text,
        total_net_book_value: money_text(sub(total_cost, total_prepared).map_err(money)?).text,
        schedule,
    })
}

/// `save_asset`: a new version of an asset (version 1 of a new one), `MASTER_DATA_CHANGED`. A
/// save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, a date that is not one, a life that is not a whole number
/// from 1 to 600, a cost not above zero, a residual value below zero or not below the cost, a
/// monthly charge of zero, one account as both cost and accumulated depreciation, an id that is
/// not a number, or a change of the date, cost, residual value or life once a draft exists; the
/// money error of an amount that does not parse in the book's base currency, and `Overflow` for
/// a register whose cost would not add up; `NotFound` for an unknown asset, or an account that
/// is unknown, inactive or of the wrong type. Nothing is written on a refusal.
pub fn save_asset(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveAssetArgs,
    utc: UtcTimestamp,
) -> Result<AssetView, ProposalError> {
    let currency = book(&*ledger)?.base_currency;
    let name = input.name.trim();
    let acquired = Date::from_str(&input.acquired).map_err(shape)?;
    let life_text = input.life_months.trim();
    let life = if life_text.bytes().all(|byte| byte.is_ascii_digit()) {
        life_text.parse::<u32>().map_err(shape)?
    } else {
        return Err(LedgerError::ShapeInvalid.into());
    };
    let cost = amount_of(input.cost.trim(), currency)?;
    let residual = match input.residual.trim() {
        "" => Money { minor: 0, currency },
        typed => amount_of(typed, currency)?,
    };
    let id_of = |text: &str| -> Result<String, ProposalError> {
        Ok(text.parse::<AccountId>().map_err(shape)?.to_string())
    };
    let cost_account = id_of(&input.cost_account_id)?;
    let accumulated_account = id_of(&input.accumulated_account_id)?;
    let expense_account = id_of(&input.expense_account_id)?;
    if name.is_empty()
        || !(1..=MAX_LIFE_MONTHS).contains(&life)
        || cost.minor <= 0
        || residual.minor < 0
        || residual.minor >= cost.minor
        || cost_account == accumulated_account
        // Also refuses a schedule that runs past the last date there is.
        || schedule(acquired, cost, residual, life)?
            .first()
            .is_none_or(|(_, monthly)| monthly.minor == 0)
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let active = ChartFilter {
        active: Some(true),
        ..ChartFilter::default()
    };
    let accounts = list_accounts(&*ledger, &active)?;
    let known = |id: &str, wanted: AccountType| {
        accounts
            .iter()
            .any(|account| account.account_id.to_string() == id && account.account_type == wanted)
    };
    if !known(&cost_account, AccountType::Asset)
        || !known(&accumulated_account, AccountType::Asset)
        || !known(&expense_account, AccountType::Expense)
    {
        return Err(ProposalError::NotFound);
    }
    let definition = AssetDefinition {
        acquired,
        cost: money_text(cost).text,
        residual: money_text(residual).text,
        method: STRAIGHT_LINE.to_owned(),
        cost_account_id: cost_account,
        accumulated_account_id: accumulated_account,
        expense_account_id: expense_account,
        life_months: life,
        enabled: input.enabled,
    };

    let stored = stored_assets(&*ledger, currency)?;
    let before = match &input.asset_id {
        Some(text) => {
            let wanted = text.parse::<i64>().map_err(shape)?;
            Some(
                stored
                    .iter()
                    .find(|asset| asset.asset_id == wanted)
                    .ok_or(ProposalError::NotFound)?,
            )
        }
        None => None,
    };
    if let Some(latest) = before {
        let fixed = |definition: &AssetDefinition| {
            (
                definition.acquired,
                definition.cost.clone(),
                definition.residual.clone(),
                definition.life_months,
            )
        };
        if !latest.occurrences.is_empty() && fixed(&latest.definition) != fixed(&definition) {
            return Err(LedgerError::ShapeInvalid.into());
        }
        if latest.name == name && latest.definition == definition {
            return latest.view().map_err(money);
        }
    }
    // Versions are insert-only: a register the list cannot add up is refused here.
    stored
        .iter()
        .filter(|asset| before.is_none_or(|latest| latest.asset_id != asset.asset_id))
        .try_fold(cost, |sum, asset| add(sum, asset.cost))
        .map_err(money)?;

    let text = serde_json::to_string(&definition).map_err(shape)?;
    let saved_at = utc.to_string();
    let record = |version: u32, name: &str, definition: &AssetDefinition| {
        digest_of(&json!({"version": version, "name": name, "definition": definition}))
    };
    let asset_id = with_unit(ledger, actor, LayerTag::L5, |unit| {
        let (asset_id, version) = match before {
            Some(latest) => (latest.asset_id, latest.version.saturating_add(1)),
            None => (
                unit.sql().query_row(
                    "SELECT COALESCE(MAX(asset_id), 0) + 1 FROM l5_asset_version",
                    [],
                    |row| row.get::<_, i64>(0),
                )?,
                1,
            ),
        };
        unit.sql().execute(
            "INSERT INTO l5_asset_version \
             (asset_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                asset_id,
                version,
                name,
                text,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let after = record(version, name, &definition);
        let payload = match before {
            Some(old) => json!({
                "before": record(old.version, &old.name, &old.definition),
                "after": after,
            }),
            None => json!({"after": after}),
        };
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("asset:{asset_id}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(asset_id)
    })?;
    stored_assets(&*ledger, currency)?
        .iter()
        .find(|asset| asset.asset_id == asset_id)
        .ok_or(ProposalError::NotFound)?
        .view()
        .map_err(money)
}

/// `prepare_depreciation`: the months each switched-on asset's depreciation is due for up to
/// `as_at`, after the latest month a draft was already made for. With `dry_run` nothing is
/// written; otherwise each month gets one manual-journal draft and one occurrence row, all in
/// one unit. The run writes no audit row, as a draft save writes none: the insert-only
/// occurrence row (who, when, version, amount, draft) is the record, and posting a draft is
/// audited when a person posts it.
///
/// # Errors
/// `ShapeInvalid` when `as_at` is not a date, or a real run reaches past today; kernel errors.
/// Nothing is written on an error.
// shortcut: an asset acquired before the books began gets a draft for every past month, 24 a
// run, and no draft can be discarded; add a 'depreciate from' date when someone brings assets
// forward.
pub fn prepare_depreciation(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &PrepareDepreciationArgs,
    utc: UtcTimestamp,
) -> Result<DepreciationRunView, ProposalError> {
    let as_at = Date::from_str(&input.as_at).map_err(shape)?;
    if !input.dry_run && past_today(as_at, utc) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let book = book(&*ledger)?;
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let mut due_rows: Vec<DepreciationDue> = Vec::new();
    let mut drafts: Vec<(i64, i64, ManualJournalInput)> = Vec::new();
    let mut capped = Vec::new();
    for asset in stored_assets(&*ledger, book.base_currency)? {
        let definition = &asset.definition;
        if !definition.enabled {
            continue;
        }
        let after = asset.occurrences.last().map(|(date, _, _)| *date);
        let (rows, more) = due(&asset.schedule()?, after, as_at, MAX_DUE_PER_RUN);
        if more {
            capped.push(asset.name.clone());
        }
        let account = |text: &str| text.parse::<AccountId>().map_err(shape);
        for (period_end, amount) in rows {
            due_rows.push(DepreciationDue {
                asset_id: asset.asset_id.to_string(),
                name: asset.name.clone(),
                version: asset.version,
                date: period_end.to_string(),
                amount: money_text(amount).text,
                draft_id: None,
            });
            drafts.push((
                asset.asset_id,
                amount.minor,
                ManualJournalInput {
                    book_id: book.book_id,
                    dates: DocumentDates::on(period_end),
                    adjustment: false,
                    lines: vec![
                        LineInput {
                            account_id: account(&definition.expense_account_id)?,
                            amount: money_text(amount),
                            narrative: None,
                        },
                        LineInput {
                            account_id: account(&definition.accumulated_account_id)?,
                            amount: money_text(sub(zero, amount).map_err(money)?),
                            narrative: None,
                        },
                    ],
                    narrative: format!(
                        "Depreciation: {}, month ending {period_end}",
                        asset.name
                    ),
                },
            ));
        }
    }
    if !input.dry_run && !due_rows.is_empty() {
        let created_at = utc.to_string();
        with_unit(ledger, actor, LayerTag::L5, |unit| {
            for (entry, (asset_id, amount_minor, draft)) in due_rows.iter_mut().zip(&drafts) {
                let draft_id = unit.with_layer(LayerTag::L1, |unit| {
                    journal::insert_manual_journal_draft_in(unit, draft)
                })?;
                unit.sql().execute(
                    "INSERT INTO l5_asset_occurrence \
                     (asset_id, period_end, version, amount_minor, draft_id, created_by, \
                      created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        asset_id,
                        entry.date,
                        entry.version,
                        amount_minor,
                        draft_id.to_string().parse::<i64>().map_err(shape)?,
                        actor.user_id().to_string(),
                        created_at
                    ],
                )?;
                entry.draft_id = Some(draft_id.to_string());
            }
            Ok::<_, ProposalError>(())
        })?;
    }
    Ok(DepreciationRunView {
        dry_run: input.dry_run,
        as_at: as_at.to_string(),
        due: due_rows,
        capped,
    })
}

fn save_command(
    session: &mut Session,
    arguments: SaveAssetArgs,
    clock: &dyn Clock,
) -> Result<AssetView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_asset(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    arguments: ListAssetsArgs,
    _clock: &dyn Clock,
) -> Result<AssetRegisterView, CommandError> {
    list_assets(session.connection(), &arguments).map_err(refused)
}

fn prepare_command(
    session: &mut Session,
    arguments: PrepareDepreciationArgs,
    clock: &dyn Clock,
) -> Result<DepreciationRunView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    prepare_depreciation(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers the three fixed-asset commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_assets(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveAsset,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::ListAssets,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )?;
    add_command(
        commands,
        CommandName::PrepareDepreciation,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        prepare_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::MoneyText;

    fn day(text: &str) -> Date {
        Date::from_str(text).expect("a date")
    }

    fn gbp(text: &str) -> Money {
        aurion_money::parse(&MoneyText {
            text: text.to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("an amount")
    }

    fn texts(rows: &[(Date, Money)]) -> Vec<(String, String)> {
        rows.iter()
            .map(|(date, amount)| (date.to_string(), money_text(*amount).text))
            .collect()
    }

    #[test]
    fn schedule_spreads_the_cost_and_the_last_month_takes_the_remainder() {
        let pair = |date: &str, amount: &str| (date.to_owned(), amount.to_owned());
        let three =
            schedule(day("2027-01-15"), gbp("1000.00"), gbp("0.00"), 3).expect("a schedule");
        assert_eq!(
            texts(&three),
            [
                pair("2027-01-31", "333.33"),
                pair("2027-02-28", "333.33"),
                pair("2027-03-31", "333.34"),
            ]
        );

        let year = texts(
            &schedule(day("2027-11-30"), gbp("1200.00"), gbp("200.00"), 12).expect("a schedule"),
        );
        assert_eq!(year.len(), 12);
        assert_eq!(year.get(3).map(|row| row.0.as_str()), Some("2028-02-29"));
        assert!(year.iter().take(11).all(|row| row.1 == "83.33"));
        assert_eq!(year.last(), Some(&pair("2028-10-31", "83.37")));

        let (rows, more) = due(&three, Some(day("2027-01-31")), day("2027-03-30"), 24);
        assert_eq!(texts(&rows), [pair("2027-02-28", "333.33")]);
        assert!(!more);
        let (rows, more) = due(&three, None, day("2027-03-31"), 1);
        assert_eq!((rows.len(), more), (1, true));
    }
}
