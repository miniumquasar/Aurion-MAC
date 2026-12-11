//! Revenue recognition (v1): contracts a person recorded with a customer, each made of
//! performance obligations whose revenue is recognised in a straight line by the month or on one
//! day. Preparing the recognition makes ordinary manual-journal drafts, deferred revenue to
//! revenue, for what is due; a person posts each one. Nothing here posts. A save adds a version;
//! no version is edited.

use std::collections::BTreeMap;
use std::str::FromStr;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{AccountId, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::journal::{self, LineInput, ManualJournalInput};
use aurion_l1_ledger::posting::{DocumentDates, LayerTag, with_unit};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::{ContactState, list_contacts, money_text};
use aurion_l2_subledger::ids::ContactId;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{CurrencyCode, Money, MoneyError, add, sub};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::assets::{MAX_LIFE_MONTHS, due, schedule};
use super::budgets::{amount_of, money, months_of};
use super::recurring::{MAX_DUE_PER_RUN, past_today};
use crate::proposal::{ProposalError, add as add_command, digest_of, refused};

/// The most obligations a contract has; each can get `MAX_DUE_PER_RUN` drafts in one run.
const MAX_OBLIGATIONS: usize = 50;

/// `save_revenue_contract`: a new contract, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveRevenueContractArgs {
    /// The contract to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub contract_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The customer, an active contact, decimal text.
    pub customer_id: String,
    /// The day the contract starts, `YYYY-MM-DD`.
    pub start: String,
    /// What the contract promises, in order; at least one.
    pub obligations: Vec<ObligationArgs>,
}

/// One performance obligation of a contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ObligationArgs {
    /// What is promised.
    pub description: String,
    /// The part of the transaction price it carries.
    pub price: String,
    /// When its revenue is recognised.
    pub method: RecognitionMethod,
    /// The Liability account that holds its revenue until it is recognised, decimal text.
    pub deferred_account_id: String,
    /// The Income account its revenue is recognised in, decimal text.
    pub revenue_account_id: String,
}

/// When an obligation's revenue is recognised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum RecognitionMethod {
    /// Over time: equal parts on the last day of each calendar month from `start` to `end`.
    StraightLine {
        /// The first day, `YYYY-MM-DD`.
        start: String,
        /// The last day, `YYYY-MM-DD`.
        end: String,
    },
    /// At a point in time: the whole price on one day.
    PointInTime {
        /// The day, `YYYY-MM-DD`.
        date: String,
    },
}

/// The latest version of a contract, with what has been recognised for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RevenueContractView {
    /// The contract, decimal text.
    pub contract_id: String,
    /// Its name.
    pub name: String,
    /// The customer, decimal text.
    pub customer_id: String,
    /// The customer's name.
    pub customer_name: String,
    /// The day the contract starts, `YYYY-MM-DD`.
    pub start: String,
    /// Its obligations, in order.
    pub obligations: Vec<ObligationArgs>,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
    /// The transaction price: the prices of the obligations.
    pub price: String,
    /// The revenue of the drafts made for it, posted or not.
    pub recognised: String,
    /// `price` less `recognised`.
    pub remaining: String,
    /// Whether a draft exists: the obligations' prices, methods and dates are then fixed.
    pub locked: bool,
}

/// `list_revenue_contracts`: the contracts, and the schedule of one when asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListRevenueContractsArgs {
    /// The contract whose schedule is wanted, decimal text.
    #[serde(default)]
    pub schedule_of: Option<String>,
}

/// One date of a contract's recognition schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RevenueScheduleRow {
    /// The obligation's place in the contract, from 1.
    pub obligation: u32,
    /// What the obligation promises.
    pub description: String,
    /// The day the revenue is recognised, `YYYY-MM-DD`.
    pub date: String,
    /// The revenue recognised that day.
    pub amount: String,
    /// The draft made for it, decimal text; absent when none is.
    pub draft_id: Option<String>,
}

/// The answer of `list_revenue_contracts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RevenueContractsView {
    /// The latest version of each contract, in id order.
    pub contracts: Vec<RevenueContractView>,
    /// The price of every contract.
    pub total_price: String,
    /// The revenue recognised for every contract.
    pub total_recognised: String,
    /// `total_price` less `total_recognised`.
    pub total_remaining: String,
    /// The schedule of the contract asked for, obligation by obligation; empty when none was.
    pub schedule: Vec<RevenueScheduleRow>,
}

/// `prepare_recognition`: report what is due, or report it and make the drafts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PrepareRecognitionArgs {
    /// Revenue recognised up to this day is due, `YYYY-MM-DD`.
    pub as_at: String,
    /// `true` reports what is due and writes nothing.
    pub dry_run: bool,
}

/// One date an obligation's revenue is due to be recognised on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RecognitionDue {
    /// The contract, decimal text.
    pub contract_id: String,
    /// Its name.
    pub name: String,
    /// The obligation's place in the contract, from 1.
    pub obligation: u32,
    /// What the obligation promises.
    pub description: String,
    /// The version the draft is made from.
    pub version: u32,
    /// The date of the draft.
    pub date: String,
    /// The revenue recognised.
    pub amount: String,
    /// The draft made, decimal text; absent on a dry run.
    pub draft_id: Option<String>,
}

/// What a run found, and what it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RecognitionRunView {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// The day the run looked up to.
    pub as_at: String,
    /// Every date due, by contract, obligation and date.
    pub due: Vec<RecognitionDue>,
    /// `{name}: {description}` of each obligation that has more due than one run makes.
    pub capped: Vec<String>,
}

/// What one version of a contract says, normalised: descriptions trimmed, prices `money_text` in
/// the book's base currency, dates and ids as they are written back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ContractDefinition {
    customer_id: String,
    start: Date,
    obligations: Vec<ObligationArgs>,
}

/// The latest version of a contract as stored, with the price of each obligation and the dates a
/// draft was made for: the obligation, the date, the revenue and the draft.
struct StoredContract {
    contract_id: i64,
    version: u32,
    name: String,
    saved_at: String,
    definition: ContractDefinition,
    prices: Vec<Money>,
    occurrences: Vec<(u32, Date, Money, i64)>,
}

impl StoredContract {
    /// The obligations in order, with their place from 1 and their price.
    fn obligations(&self) -> impl Iterator<Item = (u32, &ObligationArgs, Money)> {
        (1u32..)
            .zip(&self.definition.obligations)
            .zip(&self.prices)
            .map(|((place, obligation), price)| (place, obligation, *price))
    }

    fn price(&self, zero: Money) -> Result<Money, MoneyError> {
        self.prices.iter().try_fold(zero, |sum, price| add(sum, *price))
    }

    fn recognised(&self, zero: Money) -> Result<Money, MoneyError> {
        self.occurrences
            .iter()
            .try_fold(zero, |sum, (_, _, amount, _)| add(sum, *amount))
    }

    fn view(
        &self,
        zero: Money,
        customers: &BTreeMap<String, String>,
    ) -> Result<RevenueContractView, MoneyError> {
        let price = self.price(zero)?;
        let recognised = self.recognised(zero)?;
        let definition = &self.definition;
        Ok(RevenueContractView {
            contract_id: self.contract_id.to_string(),
            name: self.name.clone(),
            customer_id: definition.customer_id.clone(),
            customer_name: customers
                .get(&definition.customer_id)
                .cloned()
                .unwrap_or_default(),
            start: definition.start.to_string(),
            obligations: definition.obligations.clone(),
            version: self.version,
            saved_at: self.saved_at.clone(),
            price: money_text(price).text,
            recognised: money_text(recognised).text,
            remaining: money_text(sub(price, recognised)?).text,
            locked: !self.occurrences.is_empty(),
        })
    }
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

/// The dates and amounts an obligation of `price` is recognised on. At a point in time: the
/// whole price on its date. In a straight line: one row for each calendar month the period
/// touches, both ends counted, dated the month's last day; every row but the last is the price
/// divided by the months, cut down to a whole minor unit, and the last is what is left, so the
/// rows total the price.
///
/// # Errors
/// `ShapeInvalid` for a date that is not one, or a period of no month or more than 600.
fn recognition_schedule(
    method: &RecognitionMethod,
    price: Money,
) -> Result<Vec<(Date, Money)>, LedgerError> {
    let day = |text: &str| Date::from_str(text).map_err(|_| LedgerError::ShapeInvalid);
    match method {
        RecognitionMethod::PointInTime { date } => Ok(vec![(day(date)?, price)]),
        RecognitionMethod::StraightLine { start, end } => {
            let start = day(start)?;
            let months = u32::try_from(months_of(start, day(end)?).len())
                .map_err(|_| LedgerError::ShapeInvalid)?;
            if !(1..=MAX_LIFE_MONTHS).contains(&months) {
                return Err(LedgerError::ShapeInvalid);
            }
            let zero = Money {
                minor: 0,
                currency: price.currency,
            };
            schedule(start, price, zero, months)
        }
    }
}

/// The name of each contact, by id.
fn customer_names(ledger: &LedgerConnection) -> Result<BTreeMap<String, String>, ProposalError> {
    Ok(list_contacts(ledger)?
        .into_iter()
        .map(|contact| (contact.contact_id.to_string(), contact.name))
        .collect())
}

/// The latest version of each contract, in id order, with its occurrences.
fn stored_contracts(
    ledger: &(impl LedgerRead + ?Sized),
    currency: CurrencyCode,
) -> Result<Vec<StoredContract>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT contract_id, obligation, recognised_on, amount_minor, draft_id \
         FROM l5_revenue_occurrence ORDER BY contract_id, obligation, recognised_on",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut occurrences: BTreeMap<i64, Vec<(u32, Date, Money, i64)>> = BTreeMap::new();
    for (contract_id, obligation, recognised_on, minor, draft_id) in rows {
        occurrences.entry(contract_id).or_default().push((
            obligation,
            Date::from_str(&recognised_on).map_err(shape)?,
            Money { minor, currency },
            draft_id,
        ));
    }
    let mut statement = ledger.read_sql().prepare(
        "SELECT v.contract_id, v.version, v.name, v.saved_at, v.definition \
         FROM l5_revenue_contract_version AS v \
         WHERE v.version = (SELECT MAX(version) FROM l5_revenue_contract_version \
             WHERE contract_id = v.contract_id) \
         ORDER BY v.contract_id",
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
        .map(|(contract_id, version, name, saved_at, definition)| {
            let definition: ContractDefinition =
                serde_json::from_str(&definition).map_err(shape)?;
            Ok(StoredContract {
                contract_id,
                version,
                name,
                saved_at,
                prices: definition
                    .obligations
                    .iter()
                    .map(|obligation| amount_of(&obligation.price, currency))
                    .collect::<Result<_, _>>()?,
                definition,
                occurrences: occurrences.remove(&contract_id).unwrap_or_default(),
            })
        })
        .collect()
}

/// `list_revenue_contracts`: the latest version of each contract with what has been recognised
/// for it, the totals, and the schedule of the contract `schedule_of` names. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for a `schedule_of` that is not a number, `NotFound` for one that names no
/// contract; kernel errors.
pub fn list_revenue_contracts(
    ledger: &LedgerConnection,
    input: &ListRevenueContractsArgs,
) -> Result<RevenueContractsView, ProposalError> {
    let currency = book(ledger)?.base_currency;
    let stored = stored_contracts(ledger, currency)?;
    let customers = customer_names(ledger)?;
    let zero = Money { minor: 0, currency };
    let mut total_price = zero;
    let mut total_recognised = zero;
    let mut contracts = Vec::with_capacity(stored.len());
    for contract in &stored {
        total_price = add(total_price, contract.price(zero).map_err(money)?).map_err(money)?;
        total_recognised =
            add(total_recognised, contract.recognised(zero).map_err(money)?).map_err(money)?;
        contracts.push(contract.view(zero, &customers).map_err(money)?);
    }
    let mut schedule = Vec::new();
    if let Some(text) = &input.schedule_of {
        let wanted = text.parse::<i64>().map_err(shape)?;
        let contract = stored
            .iter()
            .find(|contract| contract.contract_id == wanted)
            .ok_or(ProposalError::NotFound)?;
        for (place, obligation, price) in contract.obligations() {
            for (date, amount) in recognition_schedule(&obligation.method, price)? {
                schedule.push(RevenueScheduleRow {
                    obligation: place,
                    description: obligation.description.clone(),
                    date: date.to_string(),
                    amount: money_text(amount).text,
                    draft_id: contract
                        .occurrences
                        .iter()
                        .find(|(made, on, _, _)| *made == place && *on == date)
                        .map(|(_, _, _, draft_id)| draft_id.to_string()),
                });
            }
        }
    }
    Ok(RevenueContractsView {
        contracts,
        total_price: money_text(total_price).text,
        total_recognised: money_text(total_recognised).text,
        total_remaining: money_text(sub(total_price, total_recognised).map_err(money)?).text,
        schedule,
    })
}

/// `save_revenue_contract`: a new version of a contract (version 1 of a new one),
/// `MASTER_DATA_CHANGED`. A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, a start that is not a date, no obligation or more than 50,
/// an obligation with a blank description, a price not above zero, a schedule that cannot be
/// made or whose first amount is zero, or one account as both deferred revenue and revenue, an
/// id that is not a number, or, once a draft exists, a change of the number of obligations or of
/// any price or method; the money error of a price that does not parse in the book's base currency, and
/// `Overflow` for prices that would not add up; `NotFound` for a customer that is not an active
/// contact, an account that is unknown, inactive or of the wrong type, or an unknown contract.
/// Nothing is written on a refusal.
pub fn save_revenue_contract(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveRevenueContractArgs,
    utc: UtcTimestamp,
) -> Result<RevenueContractView, ProposalError> {
    if !(1..=MAX_OBLIGATIONS).contains(&input.obligations.len()) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let currency = book(&*ledger)?.base_currency;
    let zero = Money { minor: 0, currency };
    let name = input.name.trim();
    let start = Date::from_str(&input.start).map_err(shape)?;
    let customer = input
        .customer_id
        .parse::<ContactId>()
        .map_err(shape)?
        .to_string();
    let id_of = |text: &str| -> Result<String, ProposalError> {
        Ok(text.parse::<AccountId>().map_err(shape)?.to_string())
    };
    let date_of = |text: &str| -> Result<String, ProposalError> {
        Ok(Date::from_str(text).map_err(shape)?.to_string())
    };
    let mut obligations = Vec::with_capacity(input.obligations.len());
    let mut price = zero;
    for typed in &input.obligations {
        let amount = amount_of(typed.price.trim(), currency)?;
        let obligation = ObligationArgs {
            description: typed.description.trim().to_owned(),
            price: money_text(amount).text,
            method: match &typed.method {
                RecognitionMethod::StraightLine { start, end } => RecognitionMethod::StraightLine {
                    start: date_of(start)?,
                    end: date_of(end)?,
                },
                RecognitionMethod::PointInTime { date } => RecognitionMethod::PointInTime {
                    date: date_of(date)?,
                },
            },
            deferred_account_id: id_of(&typed.deferred_account_id)?,
            revenue_account_id: id_of(&typed.revenue_account_id)?,
        };
        if obligation.description.is_empty()
            || amount.minor <= 0
            || obligation.deferred_account_id == obligation.revenue_account_id
            || recognition_schedule(&obligation.method, amount)?
                .first()
                .is_none_or(|(_, first)| first.minor == 0)
        {
            return Err(LedgerError::ShapeInvalid.into());
        }
        price = add(price, amount).map_err(money)?;
        obligations.push(obligation);
    }
    if name.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let contacts = list_contacts(&*ledger)?;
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
    if !contacts.iter().any(|contact| {
        contact.contact_id.to_string() == customer && contact.state == ContactState::Active
    }) || obligations.iter().any(|obligation| {
        !known(&obligation.deferred_account_id, AccountType::Liability)
            || !known(&obligation.revenue_account_id, AccountType::Income)
    }) {
        return Err(ProposalError::NotFound);
    }
    let customers: BTreeMap<String, String> = contacts
        .into_iter()
        .map(|contact| (contact.contact_id.to_string(), contact.name))
        .collect();
    let definition = ContractDefinition {
        customer_id: customer,
        start,
        obligations,
    };

    let stored = stored_contracts(&*ledger, currency)?;
    let before = match &input.contract_id {
        Some(text) => {
            let wanted = text.parse::<i64>().map_err(shape)?;
            Some(
                stored
                    .iter()
                    .find(|contract| contract.contract_id == wanted)
                    .ok_or(ProposalError::NotFound)?,
            )
        }
        None => None,
    };
    if let Some(latest) = before {
        let fixed = |definition: &ContractDefinition| {
            definition
                .obligations
                .iter()
                .map(|obligation| (obligation.price.clone(), obligation.method.clone()))
                .collect::<Vec<_>>()
        };
        if !latest.occurrences.is_empty() && fixed(&latest.definition) != fixed(&definition) {
            return Err(LedgerError::ShapeInvalid.into());
        }
        if latest.name == name && latest.definition == definition {
            return latest.view(zero, &customers).map_err(money);
        }
    }
    // Versions are insert-only: a book whose prices the list cannot add up is refused here.
    stored
        .iter()
        .filter(|contract| before.is_none_or(|latest| latest.contract_id != contract.contract_id))
        .try_fold(price, |sum, contract| add(sum, contract.price(zero)?))
        .map_err(money)?;

    let text = serde_json::to_string(&definition).map_err(shape)?;
    let saved_at = utc.to_string();
    let record = |version: u32, name: &str, definition: &ContractDefinition| {
        digest_of(&json!({"version": version, "name": name, "definition": definition}))
    };
    let contract_id = with_unit(ledger, actor, LayerTag::L5, |unit| {
        let (contract_id, version) = match before {
            Some(latest) => (latest.contract_id, latest.version.saturating_add(1)),
            None => (
                unit.sql().query_row(
                    "SELECT COALESCE(MAX(contract_id), 0) + 1 FROM l5_revenue_contract_version",
                    [],
                    |row| row.get::<_, i64>(0),
                )?,
                1,
            ),
        };
        unit.sql().execute(
            "INSERT INTO l5_revenue_contract_version \
             (contract_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                contract_id,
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
            object_ref: format!("revenue_contract:{contract_id}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(contract_id)
    })?;
    stored_contracts(&*ledger, currency)?
        .iter()
        .find(|contract| contract.contract_id == contract_id)
        .ok_or(ProposalError::NotFound)?
        .view(zero, &customers)
        .map_err(money)
}

/// `prepare_recognition`: the dates each obligation's revenue is due on up to `as_at`, after the
/// latest date a draft was already made for. With `dry_run` nothing is written; otherwise each
/// date gets one manual-journal draft (deferred revenue debited, revenue credited) and one
/// occurrence row, all in one unit. The run writes no audit row, as a draft save writes none:
/// the insert-only occurrence row (who, when, version, amount, draft) is the record, and posting
/// a draft is audited when a person posts it.
///
/// # Errors
/// `ShapeInvalid` when `as_at` is not a date, or a real run reaches past today; kernel errors.
/// Nothing is written on an error.
// shortcut: a contract cannot be switched off and no draft can be discarded; once a draft exists
// its prices, methods and dates are fixed, so a wrong one gets up to 24 drafts per obligation
// every run until its schedule ends; add an enabled switch, as assets have, when someone needs to
// stop one.
pub fn prepare_recognition(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &PrepareRecognitionArgs,
    utc: UtcTimestamp,
) -> Result<RecognitionRunView, ProposalError> {
    let as_at = Date::from_str(&input.as_at).map_err(shape)?;
    if !input.dry_run && past_today(as_at, utc) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let book = book(&*ledger)?;
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let account = |text: &str| text.parse::<AccountId>().map_err(shape);
    let mut due_rows: Vec<RecognitionDue> = Vec::new();
    let mut drafts: Vec<(i64, i64, ManualJournalInput)> = Vec::new();
    let mut capped = Vec::new();
    for contract in stored_contracts(&*ledger, book.base_currency)? {
        for (place, obligation, price) in contract.obligations() {
            let after = contract
                .occurrences
                .iter()
                .filter(|(made, _, _, _)| *made == place)
                .map(|(_, on, _, _)| *on)
                .max();
            let rows = recognition_schedule(&obligation.method, price)?;
            let (rows, more) = due(&rows, after, as_at, MAX_DUE_PER_RUN);
            if more {
                capped.push(format!("{}: {}", contract.name, obligation.description));
            }
            for (date, amount) in rows {
                due_rows.push(RecognitionDue {
                    contract_id: contract.contract_id.to_string(),
                    name: contract.name.clone(),
                    obligation: place,
                    description: obligation.description.clone(),
                    version: contract.version,
                    date: date.to_string(),
                    amount: money_text(amount).text,
                    draft_id: None,
                });
                drafts.push((
                    contract.contract_id,
                    amount.minor,
                    ManualJournalInput {
                        book_id: book.book_id,
                        dates: DocumentDates::on(date),
                        adjustment: false,
                        lines: vec![
                            LineInput {
                                account_id: account(&obligation.deferred_account_id)?,
                                amount: money_text(amount),
                                narrative: None,
                            },
                            LineInput {
                                account_id: account(&obligation.revenue_account_id)?,
                                amount: money_text(sub(zero, amount).map_err(money)?),
                                narrative: None,
                            },
                        ],
                        narrative: format!(
                            "Revenue recognised: {}, {}, {date}",
                            contract.name, obligation.description
                        ),
                    },
                ));
            }
        }
    }
    if !input.dry_run && !due_rows.is_empty() {
        let created_at = utc.to_string();
        with_unit(ledger, actor, LayerTag::L5, |unit| {
            for (entry, (contract_id, amount_minor, draft)) in due_rows.iter_mut().zip(&drafts) {
                let draft_id = unit.with_layer(LayerTag::L1, |unit| {
                    journal::insert_manual_journal_draft_in(unit, draft)
                })?;
                unit.sql().execute(
                    "INSERT INTO l5_revenue_occurrence \
                     (contract_id, obligation, recognised_on, version, amount_minor, draft_id, \
                      created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        contract_id,
                        entry.obligation,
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
    Ok(RecognitionRunView {
        dry_run: input.dry_run,
        as_at: as_at.to_string(),
        due: due_rows,
        capped,
    })
}

fn save_command(
    session: &mut Session,
    arguments: SaveRevenueContractArgs,
    clock: &dyn Clock,
) -> Result<RevenueContractView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_revenue_contract(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    arguments: ListRevenueContractsArgs,
    _clock: &dyn Clock,
) -> Result<RevenueContractsView, CommandError> {
    list_revenue_contracts(session.connection(), &arguments).map_err(refused)
}

fn prepare_command(
    session: &mut Session,
    arguments: PrepareRecognitionArgs,
    clock: &dyn Clock,
) -> Result<RecognitionRunView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    prepare_recognition(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers the three revenue-recognition commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_revenue(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveRevenueContract,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::ListRevenueContracts,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )?;
    add_command(
        commands,
        CommandName::PrepareRecognition,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        prepare_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::MoneyText;

    fn texts(
        method: &RecognitionMethod,
        price: &str,
    ) -> Result<Vec<(String, String)>, LedgerError> {
        let price = aurion_money::parse(&MoneyText {
            text: price.to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("an amount");
        Ok(recognition_schedule(method, price)?
            .iter()
            .map(|(date, amount)| (date.to_string(), money_text(*amount).text))
            .collect())
    }

    #[test]
    fn recognition_spreads_by_whole_months_or_falls_on_its_date() {
        let pair = |date: &str, amount: &str| (date.to_owned(), amount.to_owned());
        let line = |start: &str, end: &str| RecognitionMethod::StraightLine {
            start: start.to_owned(),
            end: end.to_owned(),
        };
        assert_eq!(
            texts(&line("2027-11-20", "2028-01-05"), "100.00"),
            Ok(vec![
                pair("2027-11-30", "33.33"),
                pair("2027-12-31", "33.33"),
                pair("2028-01-31", "33.34"),
            ])
        );
        let once = RecognitionMethod::PointInTime {
            date: "2027-06-15".to_owned(),
        };
        assert_eq!(
            texts(&once, "500.00"),
            Ok(vec![pair("2027-06-15", "500.00")])
        );
        assert_eq!(
            texts(&line("2027-03-01", "2027-02-28"), "100.00"),
            Err(LedgerError::ShapeInvalid)
        );
    }
}
