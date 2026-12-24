//! `l2.open_items.allocate` and `unallocate` (S06, D-58).
//!
//! An allocation settles part of an invoice or bill with part of a receipt or
//! payment. Each call is one unit: one immutable row and its audit row commit
//! together or not at all. An allocation writes no posting. An un-allocation is
//! a new row that cancels the earlier one; no row is ever updated or deleted.

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{self, ChartFilter};
use aurion_l1_ledger::posting::{
    CommitReceipt, DocumentFilter, DocumentId, DocumentType, DocumentView, IdempotencyKey,
    LayerTag, UnitHandle, list_documents, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_money::MoneyText;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::release::{Change, release_for};
use super::{OpenItemSide, open_documents, raw};
use crate::DocumentError;
use crate::documents::{TaxDeterminer, digest_of};
use crate::ids::AllocationId;

/// What a person types to allocate: the payment, the invoice or bill, an amount
/// and a date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationInput {
    /// The receipt or payment.
    pub from: DocumentId,
    /// The invoice or bill.
    pub to: DocumentId,
    /// The amount, positive.
    pub amount: MoneyText,
    /// The date of the allocation.
    pub date: Date,
    /// When `from` is an opening balance, the line that is the open item (S12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_line: Option<i64>,
    /// When `to` is an opening balance, the line that is the open item (S12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_line: Option<i64>,
}

/// What an allocation or un-allocation returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllocationReceipt {
    /// The row that was written (or, on a repeat, the row the key wrote first).
    pub allocation_id: AllocationId,
    /// The sequence number of its audit row.
    pub audit_seq: i64,
    /// The tax release committed with it, when a deferred document was released (S11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax_release: Option<CommitReceipt>,
}

fn replayed(
    ledger: &(impl LedgerRead + ?Sized),
    key: &IdempotencyKey,
) -> Result<Option<AllocationReceipt>, DocumentError> {
    let row: Option<(i64, i64)> = ledger
        .read_sql()
        .query_row(
            "SELECT allocation_id, audit_seq FROM l2_allocation WHERE idempotency_key = ?1",
            [key.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(row.map(|(id, audit_seq)| AllocationReceipt {
        allocation_id: AllocationId::from_row(id),
        audit_seq,
        tax_release: None,
    }))
}

fn contact_of(
    ledger: &(impl LedgerRead + ?Sized),
    document: i64,
    line: Option<i64>,
) -> Result<Option<i64>, DocumentError> {
    Ok(match line {
        None => ledger
            .read_sql()
            .query_row(
                "SELECT contact_id FROM l2_document_contact WHERE document_id = ?1",
                [document],
                |row| row.get(0),
            )
            .optional()?,
        Some(line) => ledger
            .read_sql()
            .query_row(
                "SELECT contact_id FROM l2_opening_line WHERE document_id = ?1 AND line_index = ?2",
                [document, line],
                |row| row.get(0),
            )
            .optional()?,
    })
}

/// The side an item belongs to and whether it is invoice-like (to be settled) rather than
/// payment-like (to settle). An opening balance line is invoice-like when it is a debit on
/// AR or a credit on AP (S12, DEC-2). `None` for a document that has no open item.
fn item_role(
    ledger: &(impl LedgerRead + ?Sized),
    view: &DocumentView,
    line: Option<i64>,
) -> Result<Option<(OpenItemSide, bool)>, DocumentError> {
    let role = match view.intent.header.document_type {
        DocumentType::SalesInvoice => Some((OpenItemSide::Receivable, true)),
        DocumentType::CustomerReceipt | DocumentType::SalesCreditNote => {
            Some((OpenItemSide::Receivable, false))
        }
        DocumentType::PurchaseBill => Some((OpenItemSide::Payable, true)),
        DocumentType::SupplierPayment | DocumentType::PurchaseCreditNote => {
            Some((OpenItemSide::Payable, false))
        }
        DocumentType::OpeningBalance => {
            let index = line.ok_or(LedgerError::ShapeInvalid)?;
            let entry = usize::try_from(index)
                .ok()
                .and_then(|index| view.intent.lines.get(index))
                .ok_or(LedgerError::NotFound)?;
            let accounts = chart::list_accounts(ledger, &ChartFilter::default())?;
            let account = accounts
                .iter()
                .find(|account| account.account_id == entry.account_id)
                .ok_or(LedgerError::NotFound)?;
            [OpenItemSide::Receivable, OpenItemSide::Payable]
                .into_iter()
                .find(|side| account.flags.contains(&side.flag()))
                .map(|side| (side, entry.amount_minor * side.sign() > 0))
        }
        _ => None,
    };
    if line.is_some() && view.intent.header.document_type != DocumentType::OpeningBalance {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(role)
}

fn next_id(ledger: &(impl LedgerRead + ?Sized)) -> Result<i64, DocumentError> {
    Ok(ledger.read_sql().query_row(
        "SELECT COALESCE(MAX(allocation_id), 0) + 1 FROM l2_allocation",
        [],
        |row| row.get(0),
    )?)
}

/// `l2.open_items.allocate` inside the caller's unit: checks the amount against both
/// open amounts and writes one allocation row and `ALLOCATION_MADE`. A repeated
/// key returns the first receipt.
///
/// Errors: `NotFound` for an unknown document; `SideMismatch` for a payment and
/// a document that do not belong to the same side; `ShapeInvalid` for an amount
/// that is not positive or documents of different contacts; `CurrencyMismatch`;
/// `ExceedsOpenAmount` when the amount is above the open amount of either
/// document. Nothing is written on an error.
pub fn allocate_in(
    unit: &mut UnitHandle<'_, '_>,
    input: &AllocationInput,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    determiner: &dyn TaxDeterminer,
) -> Result<AllocationReceipt, DocumentError> {
    if let Some(receipt) = replayed(unit, key)? {
        return Ok(receipt);
    }
    let book = chart::book(unit)?;
    // A locked period opens only by moving the lock date back, which takes the person's
    // passphrase (AC30, owner decision of 13 December 2026).
    if aurion_l1_ledger::period::lock_date(unit, book.book_id)?.is_some_and(|lock| input.date <= lock) {
        return Err(LedgerError::DateLocked.into());
    }
    let amount = aurion_money::parse(&input.amount)?.minor;
    if amount <= 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let documents = list_documents(
        unit,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )?;
    let find = |id: DocumentId| {
        documents
            .iter()
            .find(|document| document.document_id == id)
            .ok_or(LedgerError::NotFound)
    };
    let (from, to) = (find(input.from)?, find(input.to)?);
    // The amount is in the documents' own currency: the base currency, or the one
    // currency both foreign-currency documents share (INV-X01).
    let in_currency = |document: &DocumentView| {
        document
            .intent
            .fx
            .as_ref()
            .map_or(book.base_currency.alpha3(), |fx| fx.currency.as_str())
            == input.amount.currency
    };
    if !in_currency(from) || !in_currency(to) {
        return Err(DocumentError::CurrencyMismatch);
    }
    let side = match (
        item_role(unit, from, input.from_line)?,
        item_role(unit, to, input.to_line)?,
    ) {
        (Some((from_side, false)), Some((to_side, true))) if from_side == to_side => from_side,
        _ => return Err(DocumentError::SideMismatch),
    };
    let (from_id, to_id) = (raw(input.from)?, raw(input.to)?);
    match (
        contact_of(unit, from_id, input.from_line)?,
        contact_of(unit, to_id, input.to_line)?,
    ) {
        (Some(a), Some(b)) if a == b => {}
        _ => return Err(LedgerError::ShapeInvalid.into()),
    }
    let open = open_documents(unit, side, None)?;
    let open_to = open
        .iter()
        .find(|d| d.view.document_id == input.to && d.line == input.to_line)
        .map_or(0, |d| d.open);
    let open_from = open
        .iter()
        .find(|d| d.view.document_id == input.from && d.line == input.from_line)
        .map_or(0, |d| -d.open);
    if amount > open_to || amount > open_from {
        return Err(DocumentError::ExceedsOpenAmount);
    }
    let id = next_id(unit)?;
    let object_ref = format!("allocation:{id}");
    let mut payload = json!({
        "from": from_id, "to": to_id, "amount_minor": amount, "date": input.date.to_string(), "key": key.as_str(),
    });
    // The lines enter the digest only when they exist, so an allocation of two whole
    // documents hashes as it did before S12.
    if let Some(map) = payload.as_object_mut() {
        if let Some(line) = input.from_line {
            map.insert("from_line".to_owned(), json!(line));
        }
        if let Some(line) = input.to_line {
            map.insert("to_line".to_owned(), json!(line));
        }
    }
    let appended = unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("ALLOCATION_MADE")?,
        object_ref,
        payload_digest: digest_of(&payload),
        utc,
    })?;
    unit.sql().execute(
        "INSERT INTO l2_allocation (allocation_id, from_document_id, to_document_id, amount_minor, date, \
         cancels_allocation_id, idempotency_key, audit_seq, from_line, to_line) \
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9)",
        params![
            id,
            from_id,
            to_id,
            amount,
            input.date.to_string(),
            key.as_str(),
            appended.seq,
            input.from_line,
            input.to_line
        ],
    )?;
    let tax_release = release_for(
        unit,
        determiner,
        &Change {
            allocation_id: id,
            key,
            from,
            to,
            amount,
            direction: 1,
            allocation_date: input.date,
            side,
        },
        utc,
    )?;
    Ok(AllocationReceipt {
        allocation_id: AllocationId::from_row(id),
        audit_seq: appended.seq,
        tax_release,
    })
}

/// `l2.open_items.allocate`: [`allocate_in`] in a unit of its own, for a vault that
/// defers no tax.
pub fn allocate(
    ledger: &mut LedgerConnection,
    input: &AllocationInput,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<AllocationReceipt, DocumentError> {
    allocate_with(ledger, input, actor, key, utc, &crate::documents::ManualTaxDeterminer)
}

/// `l2.open_items.allocate` with the vault's tax determiner, which a deferred document
/// needs to post its TaxRelease in the same unit (S11).
pub fn allocate_with(
    ledger: &mut LedgerConnection,
    input: &AllocationInput,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    determiner: &dyn TaxDeterminer,
) -> Result<AllocationReceipt, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        allocate_in(unit, input, key, utc, determiner)
    })
}

/// `l2.open_items.unallocate` inside the caller's unit: a new row that cancels the
/// allocation, and `ALLOCATION_REMOVED`; the open amounts return to what they
/// were. A repeated key returns the first receipt.
///
/// Errors: `NotFound` for an unknown allocation or one that is itself an
/// un-allocation; `AlreadyUnallocated` for an allocation that was cancelled.
pub fn unallocate_in(
    unit: &mut UnitHandle<'_, '_>,
    allocation: AllocationId,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    determiner: &dyn TaxDeterminer,
) -> Result<AllocationReceipt, DocumentError> {
    if let Some(receipt) = replayed(unit, key)? {
        return Ok(receipt);
    }
    type Stored = (i64, i64, i64, Option<i64>, Option<i64>, Option<i64>);
    let row: Option<Stored> = unit
        .sql()
        .query_row(
            "SELECT from_document_id, to_document_id, amount_minor, cancels_allocation_id, from_line, to_line \
             FROM l2_allocation WHERE allocation_id = ?1",
            [allocation.raw()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .optional()?;
    let (from, to, amount, cancels, from_line, to_line) = row.ok_or(LedgerError::NotFound)?;
    if cancels.is_some() {
        return Err(LedgerError::NotFound.into());
    }
    let cancelled: bool = unit.sql().query_row(
        "SELECT EXISTS (SELECT 1 FROM l2_allocation WHERE cancels_allocation_id = ?1)",
        [allocation.raw()],
        |row| row.get(0),
    )?;
    if cancelled {
        return Err(DocumentError::AlreadyUnallocated);
    }
    let id = next_id(unit)?;
    let date = utc.date();
    let mut payload = json!({
        "cancels": allocation.raw(), "from": from, "to": to, "amount_minor": amount, "date": date.to_string(), "key": key.as_str(),
    });
    if let Some(map) = payload.as_object_mut() {
        if let Some(line) = from_line {
            map.insert("from_line".to_owned(), json!(line));
        }
        if let Some(line) = to_line {
            map.insert("to_line".to_owned(), json!(line));
        }
    }
    let appended = unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("ALLOCATION_REMOVED")?,
        object_ref: format!("allocation:{id}"),
        payload_digest: digest_of(&payload),
        utc,
    })?;
    unit.sql().execute(
        "INSERT INTO l2_allocation (allocation_id, from_document_id, to_document_id, amount_minor, date, \
         cancels_allocation_id, idempotency_key, audit_seq, from_line, to_line) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            from,
            to,
            amount,
            date.to_string(),
            allocation.raw(),
            key.as_str(),
            appended.seq,
            from_line,
            to_line
        ],
    )?;
    let book = chart::book(unit)?;
    let documents = list_documents(
        unit,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )?;
    let find = |raw_id: i64| {
        documents
            .iter()
            .find(|document| raw(document.document_id).is_ok_and(|value| value == raw_id))
            .ok_or(LedgerError::NotFound)
    };
    let (from_view, to_view) = (find(from)?, find(to)?);
    let side = match item_role(unit, to_view, to_line)? {
        Some((side, _)) => side,
        None => return Err(DocumentError::SideMismatch),
    };
    let tax_release = release_for(
        unit,
        determiner,
        &Change {
            allocation_id: id,
            key,
            from: from_view,
            to: to_view,
            amount,
            direction: -1,
            allocation_date: date,
            side,
        },
        utc,
    )?;
    Ok(AllocationReceipt {
        allocation_id: AllocationId::from_row(id),
        audit_seq: appended.seq,
        tax_release,
    })
}

/// `l2.open_items.unallocate`: [`unallocate_in`] in a unit of its own, for a vault that
/// defers no tax.
pub fn unallocate(
    ledger: &mut LedgerConnection,
    allocation: AllocationId,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<AllocationReceipt, DocumentError> {
    unallocate_with(ledger, allocation, actor, key, utc, &crate::documents::ManualTaxDeterminer)
}

/// `l2.open_items.unallocate` with the vault's tax determiner (S11).
pub fn unallocate_with(
    ledger: &mut LedgerConnection,
    allocation: AllocationId,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    determiner: &dyn TaxDeterminer,
) -> Result<AllocationReceipt, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        unallocate_in(unit, allocation, key, utc, determiner)
    })
}
