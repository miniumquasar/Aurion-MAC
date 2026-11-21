//! Reconciliations (S07, D-59): a Draft against a typed statement balance, and
//! the human act that finalises it when the equation holds.

use std::collections::BTreeSet;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor, Reason};
use aurion_l1_ledger::chart;
use aurion_l1_ledger::posting::{LayerTag, UnitHandle, with_unit};
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_money::{Money, MoneyText};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    account_from_row, bank_items, ensure_bank_account, live_matches, raw_account, raw_document,
};
use crate::DocumentError;
use crate::documents::{digest_of, money_text};
use crate::ids::ReconciliationId;

/// What a person types: the bank account, the statement date and the balance on
/// the statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciliationInput {
    /// The Draft to change; absent for a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconciliation_id: Option<ReconciliationId>,
    /// The bank account.
    pub bank_account: AccountId,
    /// The date of the statement.
    pub statement_date: Date,
    /// The balance on the statement at that date.
    pub statement_balance: MoneyText,
}

/// The state of a reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconciliationState {
    /// Open to change.
    Draft,
    /// Finalised by a human; never changed again.
    Finalised,
}

/// A reconciliation with the figures of its equation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconciliationStatus {
    /// The reconciliation.
    pub reconciliation_id: ReconciliationId,
    /// Its bank account.
    pub bank_account: AccountId,
    /// The statement date.
    pub statement_date: Date,
    /// Draft or Finalised.
    pub state: ReconciliationState,
    /// The reconciliation this one supersedes (S08).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<ReconciliationId>,
    /// The reconciliation that superseded this one (S08).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<ReconciliationId>,
    /// The ledger balance of the bank account at the statement date.
    pub ledger_balance: MoneyText,
    /// The ledger items up to that date that no live match covers.
    pub unreconciled_total: MoneyText,
    /// The typed statement balance.
    pub statement_balance: MoneyText,
    /// Ledger balance, minus the unreconciled items, minus the statement
    /// balance; zero when the equation holds.
    pub difference: MoneyText,
}

struct Row {
    id: i64,
    bank: i64,
    date: Date,
    statement_minor: i64,
    finalised: bool,
    stored_ledger: Option<i64>,
    stored_unreconciled: Option<i64>,
}

fn read_row(
    ledger: &(impl LedgerRead + ?Sized),
    id: ReconciliationId,
) -> Result<Row, DocumentError> {
    let row = ledger
        .read_sql()
        .query_row(
            "SELECT reconciliation_id, bank_account_id, statement_date, statement_balance_minor, state, \
             finalised_ledger_minor, finalised_unreconciled_minor FROM l2_reconciliation \
             WHERE reconciliation_id = ?1",
            [id.raw()],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                ))
            },
        )
        .optional()?
        .ok_or(LedgerError::NotFound)?;
    Ok(Row {
        id: row.0,
        bank: row.1,
        date: row.2.parse::<Date>().map_err(|_| {
            LedgerError::StorageFailed("an l2_ table holds an unreadable date".to_owned())
        })?,
        statement_minor: row.3,
        finalised: row.4 == "finalised",
        stored_ledger: row.5,
        stored_unreconciled: row.6,
    })
}

/// The ledger balance of a bank account at a date, and the part of it that no
/// live match covers.
fn figures(
    ledger: &(impl LedgerRead + ?Sized),
    bank: AccountId,
    date: Date,
) -> Result<(i64, i64), DocumentError> {
    let taken: BTreeSet<(i64, i64)> = live_matches(ledger.read_sql())?
        .into_iter()
        .flat_map(|entry| entry.postings)
        .collect();
    let (mut balance, mut unreconciled) = (0_i64, 0_i64);
    for item in bank_items(ledger, bank)? {
        if item.date > date {
            continue;
        }
        balance = balance
            .checked_add(item.amount_minor)
            .ok_or(LedgerError::ShapeInvalid)?;
        let key = (
            raw_document(item.reference.document_id)?,
            i64::from(item.reference.posting_index),
        );
        if !taken.contains(&key) {
            unreconciled = unreconciled
                .checked_add(item.amount_minor)
                .ok_or(LedgerError::ShapeInvalid)?;
        }
    }
    Ok((balance, unreconciled))
}

fn status_of(
    ledger: &(impl LedgerRead + ?Sized),
    row: &Row,
) -> Result<ReconciliationStatus, DocumentError> {
    let base = chart::book(ledger)?.base_currency;
    let (balance, unreconciled) = match (row.finalised, row.stored_ledger, row.stored_unreconciled)
    {
        (true, Some(balance), Some(unreconciled)) => (balance, unreconciled),
        _ => figures(ledger, account_from_row(row.bank)?, row.date)?,
    };
    let difference = balance
        .checked_sub(unreconciled)
        .and_then(|value| value.checked_sub(row.statement_minor))
        .ok_or(LedgerError::ShapeInvalid)?;
    let text = |minor: i64| money_text(Money { minor, currency: base });
    Ok(ReconciliationStatus {
        reconciliation_id: ReconciliationId::from_row(row.id),
        bank_account: account_from_row(row.bank)?,
        statement_date: row.date,
        state: if row.finalised {
            ReconciliationState::Finalised
        } else {
            ReconciliationState::Draft
        },
        supersedes: links(ledger, row.id)?.0,
        superseded_by: links(ledger, row.id)?.1,
        ledger_balance: text(balance),
        unreconciled_total: text(unreconciled),
        statement_balance: text(row.statement_minor),
        difference: text(difference),
    })
}

/// `l2.matching.save_reconciliation` inside the caller's unit: stores a Draft
/// against the typed statement balance, or changes an existing Draft. It writes
/// no audit row.
///
/// Errors: `AccountNotBank`; `CurrencyMismatch`; `NotFound` for an unknown
/// reconciliation; `AlreadyFinalised`; `ShapeInvalid` for a Draft of another
/// bank account.
pub fn save_reconciliation_in(
    unit: &mut UnitHandle<'_, '_>,
    input: &ReconciliationInput,
) -> Result<ReconciliationStatus, DocumentError> {
    ensure_bank_account(unit, input.bank_account)?;
    let base = chart::book(unit)?.base_currency;
    if input.statement_balance.currency != base.alpha3() {
        return Err(DocumentError::CurrencyMismatch);
    }
    let minor = aurion_money::parse(&input.statement_balance)?.minor;
    let id = match input.reconciliation_id {
        Some(id) => {
            let row = read_row(unit, id)?;
            if row.finalised {
                return Err(DocumentError::AlreadyFinalised);
            }
            if row.bank != raw_account(input.bank_account)? {
                return Err(LedgerError::ShapeInvalid.into());
            }
            unit.sql().execute(
                "UPDATE l2_reconciliation SET statement_date = ?1, statement_balance_minor = ?2 \
                 WHERE reconciliation_id = ?3",
                params![input.statement_date.to_string(), minor, id.raw()],
            )?;
            id.raw()
        }
        None => {
            unit.sql().execute(
                "INSERT INTO l2_reconciliation (bank_account_id, statement_date, statement_balance_minor, state) \
                 VALUES (?1, ?2, ?3, 'draft')",
                params![
                    raw_account(input.bank_account)?,
                    input.statement_date.to_string(),
                    minor
                ],
            )?;
            unit.sql().last_insert_rowid()
        }
    };
    let row = read_row(unit, ReconciliationId::from_row(id))?;
    status_of(unit, &row)
}

/// `l2.matching.save_reconciliation`: [`save_reconciliation_in`] in a unit of its
/// own.
pub fn save_reconciliation(
    ledger: &mut LedgerConnection,
    input: &ReconciliationInput,
    actor: &HumanActor,
) -> Result<ReconciliationStatus, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        save_reconciliation_in(unit, input)
    })
}

/// `l2.matching.finalise_reconciliation` inside the caller's unit: checks the
/// equation of D-59, records the live matches of the bank account as the match
/// set, moves the Draft to Finalised and writes `RECONCILIATION_FINALISED`.
///
/// Errors: `NotFound`; `AlreadyFinalised`; `EquationFails` when ledger balance
/// minus the unreconciled items is not the statement balance (nothing is
/// written).
pub fn finalise_reconciliation_in(
    unit: &mut UnitHandle<'_, '_>,
    id: ReconciliationId,
    utc: UtcTimestamp,
) -> Result<ReconciliationStatus, DocumentError> {
    let row = read_row(unit, id)?;
    if row.finalised {
        return Err(DocumentError::AlreadyFinalised);
    }
    let (balance, unreconciled) = figures(unit, account_from_row(row.bank)?, row.date)?;
    let difference = balance
        .checked_sub(unreconciled)
        .and_then(|value| value.checked_sub(row.statement_minor))
        .ok_or(LedgerError::ShapeInvalid)?;
    if difference != 0 {
        return Err(DocumentError::EquationFails);
    }
    let set: Vec<i64> = {
        let mut statement = unit.sql().prepare(
            "SELECT DISTINCT match_line.match_id FROM l2_match_line AS match_line \
             JOIN l2_statement_line AS line USING (line_id) WHERE line.bank_account_id = ?1 \
             ORDER BY match_line.match_id",
        )?;
        let candidates: Vec<i64> = statement
            .query_map([row.bank], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let live: BTreeSet<i64> = live_matches(unit.sql())?
            .into_iter()
            .map(|entry| entry.match_id)
            .collect();
        candidates
            .into_iter()
            .filter(|candidate| live.contains(candidate))
            .collect()
    };
    let payload = json!({
        "reconciliation": id.raw(), "bank_account": row.bank, "statement_date": row.date.to_string(),
        "statement_balance_minor": row.statement_minor, "ledger_minor": balance, "unreconciled_minor": unreconciled,
        "matches": set,
    });
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("RECONCILIATION_FINALISED")?,
        object_ref: format!("reconciliation:{}", id.raw()),
        payload_digest: digest_of(&payload),
        utc,
    })?;
    for match_id in &set {
        unit.sql().execute(
            "INSERT INTO l2_reconciliation_match (reconciliation_id, match_id) VALUES (?1, ?2)",
            params![id.raw(), match_id],
        )?;
    }
    unit.sql().execute(
        "UPDATE l2_reconciliation SET state = 'finalised', finalised_ledger_minor = ?1, \
         finalised_unreconciled_minor = ?2 WHERE reconciliation_id = ?3",
        params![balance, unreconciled, id.raw()],
    )?;
    let row = read_row(unit, id)?;
    status_of(unit, &row)
}

/// `l2.matching.finalise_reconciliation`: [`finalise_reconciliation_in`] in a
/// unit of its own.
pub fn finalise_reconciliation(
    ledger: &mut LedgerConnection,
    id: ReconciliationId,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<ReconciliationStatus, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        finalise_reconciliation_in(unit, id, utc)
    })
}

/// The reconciliation this one supersedes and the one that superseded it.
fn links(
    ledger: &(impl LedgerRead + ?Sized),
    id: i64,
) -> Result<(Option<ReconciliationId>, Option<ReconciliationId>), DocumentError> {
    let connection = ledger.read_sql();
    let earlier: Option<i64> = connection
        .query_row(
            "SELECT earlier_id FROM l2_reconciliation_supersession WHERE later_id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let later: Option<i64> = connection
        .query_row(
            "SELECT later_id FROM l2_reconciliation_supersession WHERE earlier_id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    Ok((
        earlier.map(ReconciliationId::from_row),
        later.map(ReconciliationId::from_row),
    ))
}

/// `l2.matching.reopen_reconciliation` inside the caller's unit: creates a superseding
/// reconciliation in Draft that starts from the earlier one's bank account, date and
/// typed balance; its match set is a copy of the earlier one, which stays Finalised and
/// is linked by an insert-only row; writes `RECONCILIATION_REOPENED` holding the reason.
/// Who may reopen is decided by L4 `permissions`.
///
/// Errors: `NotFound`; `NotFinalised`; `AlreadySuperseded`.
pub fn reopen_reconciliation_in(
    unit: &mut UnitHandle<'_, '_>,
    id: ReconciliationId,
    reason: &Reason,
    utc: UtcTimestamp,
) -> Result<ReconciliationStatus, DocumentError> {
    let row = read_row(unit, id)?;
    if !row.finalised {
        return Err(DocumentError::NotFinalised);
    }
    if links(unit, row.id)?.1.is_some() {
        return Err(DocumentError::AlreadySuperseded);
    }
    unit.sql().execute(
        "INSERT INTO l2_reconciliation (bank_account_id, statement_date, statement_balance_minor, state) \
         VALUES (?1, ?2, ?3, 'draft')",
        params![row.bank, row.date.to_string(), row.statement_minor],
    )?;
    let later = unit.sql().last_insert_rowid();
    let payload = json!({
        "earlier": row.id, "later": later, "reason": reason.as_str(),
    });
    let appended = unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("RECONCILIATION_REOPENED")?,
        object_ref: format!("reconciliation:{later}"),
        payload_digest: digest_of(&payload),
        utc,
    })?;
    unit.sql().execute(
        "INSERT INTO l2_reconciliation_supersession (earlier_id, later_id, reason, audit_seq) \
         VALUES (?1, ?2, ?3, ?4)",
        params![row.id, later, reason.as_str(), appended.seq],
    )?;
    let created = read_row(unit, ReconciliationId::from_row(later))?;
    status_of(unit, &created)
}

/// `l2.matching.reopen_reconciliation`: [`reopen_reconciliation_in`] in a unit of its own.
pub fn reopen_reconciliation(
    ledger: &mut LedgerConnection,
    id: ReconciliationId,
    reason: &Reason,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<ReconciliationStatus, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        reopen_reconciliation_in(unit, id, reason, utc)
    })
}

/// `l2.matching.list_reconciliations`: the reconciliations of a bank account,
/// oldest first, with their figures. Writes nothing.
pub fn list_reconciliations(
    ledger: &(impl LedgerRead + ?Sized),
    bank: AccountId,
) -> Result<Vec<ReconciliationStatus>, DocumentError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT reconciliation_id FROM l2_reconciliation WHERE bank_account_id = ?1 \
         ORDER BY reconciliation_id",
    )?;
    let ids: Vec<i64> = statement
        .query_map([raw_account(bank)?], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut statuses = Vec::new();
    for id in ids {
        let row = read_row(ledger, ReconciliationId::from_row(id))?;
        statuses.push(status_of(ledger, &row)?);
    }
    Ok(statuses)
}
