//! Fair value (v1): measurements a person records of an Asset or Liability account at fair value,
//! each with its level in the hierarchy, its valuation technique and its inputs. The carrying
//! amount is the account's balance in the ledger as at the measurement date. Preparing the
//! remeasurement makes one ordinary manual-journal draft for the difference; a person posts it.
//! Nothing here posts. A save adds a version; no version is edited.

use std::collections::BTreeMap;
use std::str::FromStr;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{Account, AccountId, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::journal::{self, LineInput, ManualJournalInput};
use aurion_l1_ledger::posting::{
    BookId, DateRange, DocumentDates, LayerTag, PeriodSelector, trial_balance, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{CurrencyCode, Money, MoneyError, add, sub};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::recurring::past_today;
use crate::proposal::{ProposalError, add as add_command, digest_of, refused};

/// The most inputs a measurement lists.
const MAX_INPUTS: usize = 20;

/// The level of the fair value hierarchy a measurement falls in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum FairValueLevel {
    /// Quoted prices in active markets for the same item.
    Level1,
    /// Inputs other than those quoted prices that can be observed.
    Level2,
    /// Inputs that cannot be observed.
    Level3,
}

impl FairValueLevel {
    fn number(self) -> u8 {
        match self {
            FairValueLevel::Level1 => 1,
            FairValueLevel::Level2 => 2,
            FairValueLevel::Level3 => 3,
        }
    }
}

/// One input of a valuation technique.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct FairValueInput {
    /// What the input is.
    pub name: String,
    /// Its value, as written.
    pub value: String,
    /// Where it comes from.
    pub source: String,
    /// Whether market participants can observe it.
    pub observable: bool,
    /// Whether it is significant to the measurement.
    pub significant: bool,
}

/// `save_fair_value`: a new measurement, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveFairValueArgs {
    /// The measurement to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub item_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The active Asset or Liability account without a flag that is measured, decimal text.
    pub account_id: String,
    /// The measurement date, `YYYY-MM-DD`.
    pub measured_on: String,
    /// The fair value, not below zero.
    pub fair_value: String,
    /// Its level in the hierarchy.
    pub level: FairValueLevel,
    /// The valuation technique.
    pub technique: String,
    /// The technique's inputs, at most 20.
    pub inputs: Vec<FairValueInput>,
}

/// How a level 3 measurement moved since the last earlier level 3 version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Level3Reconciliation {
    /// The date of the opening measurement; absent when there is no earlier level 3 version.
    pub opening_on: Option<String>,
    /// The opening fair value; zero without one.
    pub opening: String,
    /// `closing` less `opening`.
    pub change: String,
    /// The fair value of this version.
    pub closing: String,
}

/// The latest version of a measurement, with its carrying amount in the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FairValueView {
    /// The measurement, decimal text.
    pub item_id: String,
    /// Its name.
    pub name: String,
    /// The account measured, decimal text.
    pub account_id: String,
    /// The measurement date, `YYYY-MM-DD`.
    pub measured_on: String,
    /// The fair value.
    pub fair_value: String,
    /// Its level in the hierarchy.
    pub level: FairValueLevel,
    /// The valuation technique.
    pub technique: String,
    /// The technique's inputs.
    pub inputs: Vec<FairValueInput>,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
    /// The account's balance in the ledger as at the measurement date; a Liability's credit
    /// balance is positive.
    pub carrying_amount: String,
    /// `fair_value` less `carrying_amount`.
    pub difference: String,
    /// For a level 3 measurement, how it moved since the last earlier level 3 version.
    pub reconciliation: Option<Level3Reconciliation>,
    /// The remeasurement draft made for this version, decimal text; absent when none is.
    pub draft_id: Option<String>,
}

/// `list_fair_values`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListFairValuesArgs {}

/// The answer of `list_fair_values`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FairValuesView {
    /// The latest version of each measurement, in id order.
    pub items: Vec<FairValueView>,
    /// The differences of every measurement.
    pub total_difference: String,
}

/// `prepare_remeasurement`: report a measurement's remeasurement, or report it and make its draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PrepareRemeasurementArgs {
    /// The measurement, decimal text.
    pub item_id: String,
    /// The version the person was shown; it must still be the latest.
    pub version: u32,
    /// The active Income or Expense account the gain or loss goes to, decimal text.
    pub gain_loss_account_id: String,
    /// `true` reports the remeasurement and writes nothing.
    pub dry_run: bool,
}

/// What a run found, and what it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RemeasurementRunView {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// The measurement, decimal text.
    pub item_id: String,
    /// The version remeasured.
    pub version: u32,
    /// The measurement date and the date of the draft.
    pub measured_on: String,
    /// The account's balance in the ledger as at the measurement date.
    pub carrying_amount: String,
    /// The fair value.
    pub fair_value: String,
    /// `fair_value` less `carrying_amount`.
    pub difference: String,
    /// The draft of the version, decimal text; absent when none exists.
    pub draft_id: Option<String>,
    /// Whether the draft was made by an earlier run.
    pub already_prepared: bool,
}

/// What one version of a measurement says, normalised: text trimmed, the fair value `money_text`
/// in the book's base currency, the id as it is written back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FairValueDefinition {
    account_id: String,
    measured_on: Date,
    fair_value: String,
    level: FairValueLevel,
    technique: String,
    inputs: Vec<FairValueInput>,
}

/// The latest version of a measurement as stored, with the earlier versions' date, level and fair
/// value in version order, the draft made for the latest one, and the drafts made for every one.
struct StoredItem {
    item_id: i64,
    version: u32,
    name: String,
    saved_at: String,
    definition: FairValueDefinition,
    fair_value: Money,
    earlier: Vec<(Date, FairValueLevel, Money)>,
    draft_id: Option<i64>,
    drafts: Vec<i64>,
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

/// Why a measurement cannot be at its level: a level 1 or 2 measurement resting on a significant
/// input that cannot be observed is level 3. Names the first such input; `None` when there is none.
fn level_refusal(level: FairValueLevel, inputs: &[FairValueInput]) -> Option<String> {
    if level == FairValueLevel::Level3 {
        return None;
    }
    inputs
        .iter()
        .find(|input| !input.observable && input.significant)
        .map(|input| {
            format!(
                "Input \"{}\" is unobservable and significant, so this measurement is level 3, \
                 not level {}.",
                input.name.trim(),
                level.number()
            )
        })
}

/// For a level 3 measurement, its movement from the last earlier version (in version order) that
/// is level 3 and dated before it, or from zero when there is none. `None` for level 1 or 2.
fn reconciliation(
    current: (Date, FairValueLevel, Money),
    earlier: &[(Date, FairValueLevel, Money)],
) -> Result<Option<Level3Reconciliation>, MoneyError> {
    let (on, level, closing) = current;
    if level != FairValueLevel::Level3 {
        return Ok(None);
    }
    let opening = earlier
        .iter()
        .rev()
        .find(|(date, level, _)| *level == FairValueLevel::Level3 && *date < on);
    let amount = opening.map_or(
        Money {
            minor: 0,
            currency: closing.currency,
        },
        |(_, _, amount)| *amount,
    );
    Ok(Some(Level3Reconciliation {
        opening_on: opening.map(|(date, _, _)| date.to_string()),
        opening: money_text(amount).text,
        change: money_text(sub(closing, amount)?).text,
        closing: money_text(closing).text,
    }))
}

/// The active Asset or Liability account without a flag that `id` names.
fn measured_account<'a>(accounts: &'a [Account], id: &str) -> Option<&'a Account> {
    accounts.iter().find(|account| {
        account.account_id.to_string() == id
            && account.active
            && matches!(
                account.account_type,
                AccountType::Asset | AccountType::Liability
            )
            && account.flags.is_empty()
    })
}

/// Every measurement in id order, as its latest version with the earlier ones and its draft.
fn stored_items(
    ledger: &(impl LedgerRead + ?Sized),
    currency: CurrencyCode,
) -> Result<Vec<StoredItem>, ProposalError> {
    let mut statement = ledger
        .read_sql()
        .prepare("SELECT item_id, version, draft_id FROM l5_fair_value_occurrence")?;
    let drafts = statement
        .query_map([], |row| {
            Ok((
                (row.get::<_, i64>(0)?, row.get::<_, u32>(1)?),
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let mut statement = ledger.read_sql().prepare(
        "SELECT item_id, version, name, saved_at, definition FROM l5_fair_value_version \
         ORDER BY item_id, version",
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
    let mut items: Vec<StoredItem> = Vec::new();
    for (item_id, version, name, saved_at, definition) in rows {
        let definition: FairValueDefinition = serde_json::from_str(&definition).map_err(shape)?;
        let mut next = StoredItem {
            item_id,
            version,
            name,
            saved_at,
            fair_value: amount_of(&definition.fair_value, currency)?,
            definition,
            earlier: Vec::new(),
            draft_id: drafts.get(&(item_id, version)).copied(),
            drafts: drafts
                .range((item_id, 0)..=(item_id, u32::MAX))
                .map(|(_, draft_id)| *draft_id)
                .collect(),
        };
        match items.last_mut() {
            Some(last) if last.item_id == item_id => {
                next.earlier = std::mem::take(&mut last.earlier);
                next.earlier.push((
                    last.definition.measured_on,
                    last.definition.level,
                    last.fair_value,
                ));
                *last = next;
            }
            _ => items.push(next),
        }
    }
    Ok(items)
}

/// The latest version of a measurement as a view, with its carrying amount (the account's balance
/// in the ledger as at the measurement date, negated unless it is an Asset) and its difference.
fn view_of(
    ledger: &(impl LedgerRead + ?Sized),
    book_id: BookId,
    accounts: &[Account],
    item: &StoredItem,
) -> Result<(FairValueView, Money, Money), ProposalError> {
    let definition = &item.definition;
    let zero = Money {
        minor: 0,
        currency: item.fair_value.currency,
    };
    let account = definition.account_id.parse::<AccountId>().map_err(shape)?;
    let range = PeriodSelector::Range(DateRange {
        start: Date::from_str("0001-01-01").map_err(shape)?,
        end: definition.measured_on,
    });
    let balance = trial_balance(ledger, book_id, &range)?
        .rows
        .iter()
        .find(|row| row.account_id == account)
        .map_or(zero, |row| row.balance);
    let asset = accounts.iter().any(|candidate| {
        candidate.account_id == account && candidate.account_type == AccountType::Asset
    });
    // A Liability is a credit balance.
    let carrying = if asset {
        balance
    } else {
        sub(zero, balance).map_err(money)?
    };
    let difference = sub(item.fair_value, carrying).map_err(money)?;
    let view = FairValueView {
        item_id: item.item_id.to_string(),
        name: item.name.clone(),
        account_id: definition.account_id.clone(),
        measured_on: definition.measured_on.to_string(),
        fair_value: definition.fair_value.clone(),
        level: definition.level,
        technique: definition.technique.clone(),
        inputs: definition.inputs.clone(),
        version: item.version,
        saved_at: item.saved_at.clone(),
        carrying_amount: money_text(carrying).text,
        difference: money_text(difference).text,
        reconciliation: reconciliation(
            (definition.measured_on, definition.level, item.fair_value),
            &item.earlier,
        )
        .map_err(money)?,
        draft_id: item.draft_id.map(|draft_id| draft_id.to_string()),
    };
    Ok((view, carrying, difference))
}

/// `list_fair_values`: the latest version of each measurement with its carrying amount and
/// difference, and the differences added up. Writes nothing.
fn list_fair_values(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<FairValuesView, ProposalError> {
    let book = book(ledger)?;
    let accounts = list_accounts(ledger, &ChartFilter::default())?;
    let mut total = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let mut items = Vec::new();
    for item in &stored_items(ledger, book.base_currency)? {
        let (view, _, difference) = view_of(ledger, book.book_id, &accounts, item)?;
        total = add(total, difference).map_err(money)?;
        items.push(view);
    }
    Ok(FairValuesView {
        items,
        total_difference: money_text(total).text,
    })
}

/// `save_fair_value`: a new version of a measurement (version 1 of a new one),
/// `MASTER_DATA_CHANGED`. A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name or technique, a date that is not one, a fair value below zero,
/// more than 20 inputs, an input with a blank name or value, an id that is not a number, a date
/// before the latest version's, an account another measurement measures, a new account for a
/// measurement that has a draft, or a level 1 or 2 measurement on a significant unobservable input;
/// `NotFound` for an account that is not an active Asset or Liability account without a flag, or
/// an unknown measurement; `Money` when the register could no longer add up. Nothing is written on
/// a refusal.
fn save_fair_value(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveFairValueArgs,
    utc: UtcTimestamp,
) -> Result<FairValueView, ProposalError> {
    if input.inputs.len() > MAX_INPUTS || level_refusal(input.level, &input.inputs).is_some() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let wanted = input
        .item_id
        .as_deref()
        .map(str::parse::<i64>)
        .transpose()
        .map_err(shape)?;
    let book = book(&*ledger)?;
    let name = input.name.trim();
    let fair_value = amount_of(input.fair_value.trim(), book.base_currency)?;
    let definition = FairValueDefinition {
        account_id: input
            .account_id
            .parse::<AccountId>()
            .map_err(shape)?
            .to_string(),
        measured_on: Date::from_str(&input.measured_on).map_err(shape)?,
        fair_value: money_text(fair_value).text,
        level: input.level,
        technique: input.technique.trim().to_owned(),
        inputs: input
            .inputs
            .iter()
            .map(|typed| FairValueInput {
                name: typed.name.trim().to_owned(),
                value: typed.value.trim().to_owned(),
                source: typed.source.trim().to_owned(),
                observable: typed.observable,
                significant: typed.significant,
            })
            .collect(),
    };
    if name.is_empty()
        || definition.technique.is_empty()
        || fair_value.minor < 0
        || definition
            .inputs
            .iter()
            .any(|typed| typed.name.is_empty() || typed.value.is_empty())
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let accounts = list_accounts(&*ledger, &ChartFilter::default())?;
    if measured_account(&accounts, &definition.account_id).is_none() {
        return Err(ProposalError::NotFound);
    }
    let stored = stored_items(&*ledger, book.base_currency)?;
    let before = match wanted {
        Some(wanted) => Some(
            stored
                .iter()
                .find(|item| item.item_id == wanted)
                .ok_or(ProposalError::NotFound)?,
        ),
        None => None,
    };
    // The carrying amount is the whole account's balance, so one measurement measures an account.
    if stored.iter().any(|item| {
        Some(item.item_id) != wanted && item.definition.account_id == definition.account_id
    }) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if let Some(latest) = before {
        if definition.measured_on < latest.definition.measured_on
            || (!latest.drafts.is_empty()
                && definition.account_id != latest.definition.account_id)
        {
            return Err(LedgerError::ShapeInvalid.into());
        }
        if latest.name == name && latest.definition == definition {
            return Ok(view_of(&*ledger, book.book_id, &accounts, latest)?.0);
        }
    }

    let text = serde_json::to_string(&definition).map_err(shape)?;
    let saved_at = utc.to_string();
    let record = |version: u32, name: &str, definition: &FairValueDefinition| {
        digest_of(&json!({"version": version, "name": name, "definition": definition}))
    };
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let (item_id, version) = match before {
            Some(latest) => (latest.item_id, latest.version.saturating_add(1)),
            None => (
                unit.sql().query_row(
                    "SELECT COALESCE(MAX(item_id), 0) + 1 FROM l5_fair_value_version",
                    [],
                    |row| row.get::<_, i64>(0),
                )?,
                1,
            ),
        };
        unit.sql().execute(
            "INSERT INTO l5_fair_value_version \
             (item_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                item_id,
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
            object_ref: format!("fair_value:{item_id}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        // Versions are insert-only: a register the list cannot add up is rolled back here.
        list_fair_values(&*unit)?
            .items
            .into_iter()
            .find(|view| view.item_id == item_id.to_string())
            .ok_or(ProposalError::NotFound)
    })
}

/// `prepare_remeasurement`: the fair value less the carrying amount of the latest version of a
/// measurement. With `dry_run` nothing is written; otherwise a difference gets one manual-journal
/// draft (the measured account against the gain or loss account) and one occurrence row, in one
/// unit, and a version that has a draft gets no second one. The run writes no audit row, as a
/// draft save writes none: the insert-only occurrence row is the record, and posting the draft is
/// audited when a person posts it.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number, a real run past today, or a real run while a
/// draft of an earlier version is not yet posted; `NotFound` for an unknown measurement, a
/// measured account no longer an active Asset or Liability account without a flag, or a gain or
/// loss account that is not an active Income or Expense account; `SetChanged` when `version` is
/// not the latest. Nothing is written on an error.
fn prepare_remeasurement(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &PrepareRemeasurementArgs,
    utc: UtcTimestamp,
) -> Result<RemeasurementRunView, ProposalError> {
    let wanted = input.item_id.parse::<i64>().map_err(shape)?;
    let gain_loss = input
        .gain_loss_account_id
        .parse::<AccountId>()
        .map_err(shape)?;
    let book = book(&*ledger)?;
    let stored = stored_items(&*ledger, book.base_currency)?;
    let item = stored
        .iter()
        .find(|item| item.item_id == wanted)
        .ok_or(ProposalError::NotFound)?;
    if item.version != input.version {
        return Err(ProposalError::SetChanged);
    }
    let accounts = list_accounts(&*ledger, &ChartFilter::default())?;
    let (view, carrying, difference) = view_of(&*ledger, book.book_id, &accounts, item)?;
    let run = |draft_id: Option<String>, already_prepared: bool| RemeasurementRunView {
        dry_run: input.dry_run,
        item_id: view.item_id.clone(),
        version: item.version,
        measured_on: view.measured_on.clone(),
        carrying_amount: view.carrying_amount.clone(),
        fair_value: view.fair_value.clone(),
        difference: view.difference.clone(),
        draft_id,
        already_prepared,
    };
    if let Some(draft_id) = item.draft_id {
        return Ok(run(Some(draft_id.to_string()), true));
    }
    let gain_loss_known = accounts.iter().any(|account| {
        account.account_id == gain_loss
            && account.active
            && matches!(
                account.account_type,
                AccountType::Income | AccountType::Expense
            )
    });
    let measured = measured_account(&accounts, &item.definition.account_id)
        .filter(|_| gain_loss_known)
        .ok_or(ProposalError::NotFound)?;
    if input.dry_run {
        return Ok(run(None, false));
    }
    let measured_on = item.definition.measured_on;
    if past_today(measured_on, utc) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    // The carrying amount reads posted documents only, so while an earlier version's draft is
    // open a draft now would repeat its difference: that draft is posted first.
    let open = journal::list_manual_journal_drafts(&*ledger, book.book_id)?;
    if open
        .iter()
        .any(|draft| item.drafts.iter().any(|id| id.to_string() == draft.draft_id.to_string()))
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if difference.minor == 0 {
        return Ok(run(None, false));
    }

    let zero = Money {
        minor: 0,
        currency: difference.currency,
    };
    // A rise in fair value is a debit to an Asset and a credit to a Liability.
    let amount = if measured.account_type == AccountType::Asset {
        difference
    } else {
        sub(zero, difference).map_err(money)?
    };
    let draft = ManualJournalInput {
        book_id: book.book_id,
        dates: DocumentDates::on(measured_on),
        adjustment: false,
        lines: vec![
            LineInput {
                account_id: measured.account_id,
                amount: money_text(amount),
                narrative: None,
            },
            LineInput {
                account_id: gain_loss,
                amount: money_text(sub(zero, amount).map_err(money)?),
                narrative: None,
            },
        ],
        narrative: format!(
            "Fair value remeasurement: {}, version {}, {measured_on}",
            item.name, item.version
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
            "INSERT INTO l5_fair_value_occurrence \
             (item_id, version, measured_on, carrying_minor, difference_minor, \
              gain_loss_account_id, draft_id, created_by, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                item.item_id,
                item.version,
                measured_on.to_string(),
                carrying.minor,
                difference.minor,
                gain_loss.to_string().parse::<i64>().map_err(shape)?,
                draft_id.parse::<i64>().map_err(shape)?,
                actor.user_id().to_string(),
                created_at
            ],
        )?;
        Ok::<_, ProposalError>(draft_id)
    })?;
    Ok(run(Some(draft_id), false))
}

fn save_command(
    session: &mut Session,
    arguments: SaveFairValueArgs,
    clock: &dyn Clock,
) -> Result<FairValueView, CommandError> {
    if let Some(detail) = level_refusal(arguments.level, &arguments.inputs) {
        return Err(CommandError::Vault {
            code: "UnobservableInput".to_owned(),
            detail,
        });
    }
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_fair_value(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    _arguments: ListFairValuesArgs,
    _clock: &dyn Clock,
) -> Result<FairValuesView, CommandError> {
    list_fair_values(session.connection()).map_err(refused)
}

fn prepare_command(
    session: &mut Session,
    arguments: PrepareRemeasurementArgs,
    clock: &dyn Clock,
) -> Result<RemeasurementRunView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    prepare_remeasurement(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers the three fair value commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_fair_value(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveFairValue,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::ListFairValues,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )?;
    add_command(
        commands,
        CommandName::PrepareRemeasurement,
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
    fn level_3_reconciliation_and_refusal() {
        use FairValueLevel::{Level2, Level3};
        let earlier = [
            (on("2027-03-31"), Level3, gbp("100.00")),
            (on("2027-06-30"), Level2, gbp("90.00")),
            (on("2027-09-30"), Level3, gbp("80.50")),
            (on("2027-12-31"), Level3, gbp("70.00")),
        ];
        let figures = |opening_on: Option<&str>, opening: &str, change: &str, closing: &str| {
            Some(Level3Reconciliation {
                opening_on: opening_on.map(str::to_owned),
                opening: opening.to_owned(),
                change: change.to_owned(),
                closing: closing.to_owned(),
            })
        };
        let current = (on("2027-12-31"), Level3, gbp("95.25"));
        assert_eq!(
            reconciliation(current, &earlier),
            Ok(figures(Some("2027-09-30"), "80.50", "14.75", "95.25"))
        );
        assert_eq!(
            reconciliation((on("2027-12-31"), Level2, gbp("95.25")), &earlier),
            Ok(None)
        );
        assert_eq!(
            reconciliation(current, &[]),
            Ok(figures(None, "0.00", "95.25", "95.25"))
        );

        let input = |significant: bool| FairValueInput {
            name: "Volatility".to_owned(),
            value: "25%".to_owned(),
            source: "Management estimate".to_owned(),
            observable: false,
            significant,
        };
        assert_eq!(
            level_refusal(Level2, &[input(true)]).as_deref(),
            Some(
                "Input \"Volatility\" is unobservable and significant, so this measurement is \
                 level 3, not level 2."
            )
        );
        assert_eq!(level_refusal(Level2, &[input(false)]), None);
        assert_eq!(level_refusal(Level3, &[input(true)]), None);
    }
}
