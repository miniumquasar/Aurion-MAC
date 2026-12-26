//! L2 `open_items`: the open items of the receivable and payable sides, the
//! allocation of payments to them, and the aged lists (S04 to S06).
//!
//! An open item is derived, never stored: a posted document that is not a
//! reversal and has not been reversed, with the amount it moved on the side's
//! control account and the live allocations written against it. Invoices and
//! bills are positive; a receipt or a payment that is not fully allocated is a
//! negative item, so the items of a side always add up to its control account
//! (INV-S02, INV-S03). A stored total would be a second source of truth.

mod aged;
mod allocation;
pub use self::release::{exit_cash_scheme, exit_cash_scheme_in};
mod release;
mod revaluation;
pub use self::revaluation::{MonetaryItem, monetary_fx_items};
#[cfg(test)]
mod release_tests;
#[cfg(test)]
mod settle_tests;

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::chart::{self, AccountFlag, ChartFilter};
use aurion_l1_ledger::posting::{
    DocumentFilter, DocumentId, DocumentType, DocumentView, list_documents,
};
use aurion_l1_ledger::{Date, LedgerError, LedgerRead};
use aurion_money::{CurrencyCode, MoneyText};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::DocumentError;
use crate::ids::ContactId;

pub use self::aged::{AgedBuckets, AgedItem, AgedList, AgedListQuery, AgedRow, aged_list};
pub use self::allocation::{
    AllocationInput, AllocationReceipt, allocate, allocate_in, allocate_with, unallocate,
    unallocate_in, unallocate_with,
};

/// Which side of the ledger a query reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenItemSide {
    /// Amounts customers owe.
    Receivable,
    /// Amounts owed to suppliers (S05).
    Payable,
}

impl OpenItemSide {
    /// The control kind of the side's control account.
    pub(crate) fn flag(self) -> AccountFlag {
        match self {
            OpenItemSide::Receivable => AccountFlag::ControlAr,
            OpenItemSide::Payable => AccountFlag::ControlAp,
        }
    }

    /// The document type of the side's invoices or bills.
    pub(crate) fn document_type(self) -> DocumentType {
        match self {
            OpenItemSide::Receivable => DocumentType::SalesInvoice,
            OpenItemSide::Payable => DocumentType::PurchaseBill,
        }
    }

    /// The document type of the side's receipts or payments.
    pub(crate) fn payment_type(self) -> DocumentType {
        match self {
            OpenItemSide::Receivable => DocumentType::CustomerReceipt,
            OpenItemSide::Payable => DocumentType::SupplierPayment,
        }
    }

    /// The document type of the side's credit notes (S10): they reduce what is
    /// owed like a receipt or a payment does.
    pub(crate) fn credit_note_type(self) -> DocumentType {
        match self {
            OpenItemSide::Receivable => DocumentType::SalesCreditNote,
            OpenItemSide::Payable => DocumentType::PurchaseCreditNote,
        }
    }

    /// The sign that turns a posting to the control account into the amount
    /// open: a receivable is a debit, a payable a credit.
    pub(crate) fn sign(self) -> i64 {
        match self {
            OpenItemSide::Receivable => 1,
            OpenItemSide::Payable => -1,
        }
    }
}

/// The question `list_open_items` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenItemQuery {
    /// The side.
    pub side: OpenItemSide,
    /// Only the items of this contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<ContactId>,
    /// The date the items are as at; today's books when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<Date>,
}

/// One open item: an invoice or bill that is still owed, or a receipt or
/// payment that is not fully allocated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenItem {
    /// The document.
    pub document_id: DocumentId,
    /// Its type.
    pub document_type: DocumentType,
    /// The journal it is numbered in.
    pub journal_code: String,
    /// Its number.
    pub number: i64,
    /// The contact.
    pub contact_id: ContactId,
    /// The accounting date.
    pub date: Date,
    /// The due date, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_date: Option<Date>,
    /// For an opening balance line, its index in the document: the item is the line, not the
    /// whole document (S12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_index: Option<i64>,
    /// The reference an opening balance line carries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// What the document moved on the control account: positive for an invoice
    /// or bill, negative for a receipt or payment.
    pub original: MoneyText,
    /// What is still open, with the same sign.
    pub open: MoneyText,
}

/// A posted document with its contact and its open amount, in minor units.
pub(crate) struct OpenDocument {
    pub(crate) view: DocumentView,
    pub(crate) contact: ContactId,
    /// Signed: invoices and bills positive, receipts and payments negative.
    pub(crate) original: i64,
    /// Signed like `original`. Both are in the document's currency (INV-X01).
    pub(crate) open: i64,
    /// `open` in the base currency: the base share of what is still open. For a
    /// foreign-currency document it is the original base amount pro rata, so a fully
    /// settled document is 0 here even before its exchange difference is posted.
    pub(crate) open_base: i64,
    /// The line of an opening balance that is this item; `None` for the whole document.
    pub(crate) line: Option<i64>,
    /// The reference of an opening balance line.
    pub(crate) reference: Option<String>,
    /// The due date: the document's, or the opening balance line's.
    pub(crate) due_date: Option<Date>,
}

/// A stored allocation row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AllocationRow {
    pub(crate) id: i64,
    pub(crate) from: i64,
    pub(crate) to: i64,
    /// The line of an opening balance on the paying side, when it names one.
    pub(crate) from_line: Option<i64>,
    /// The line of an opening balance on the settled side, when it names one.
    pub(crate) to_line: Option<i64>,
    pub(crate) amount: i64,
    pub(crate) date: Date,
    pub(crate) cancels: Option<i64>,
}

pub(crate) fn raw(id: impl std::fmt::Display) -> Result<i64, LedgerError> {
    id.to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)
}

/// `l2.open_items.settlement`: what the live allocations from `paying` to `settled` add up
/// to, in minor units of their currency, with the date of the latest; `None` when none is
/// live. Writes nothing.
pub fn settlement(
    ledger: &(impl LedgerRead + ?Sized),
    paying: DocumentId,
    settled: DocumentId,
) -> Result<Option<(i64, Date)>, DocumentError> {
    let (paying, settled) = (raw(paying)?, raw(settled)?);
    let rows = allocation_rows(ledger)?;
    let live: Vec<_> = live_allocations(&rows, None)
        .into_iter()
        .filter(|row| row.from == paying && row.to == settled)
        .collect();
    let Some(date) = live.iter().map(|row| row.date).max() else {
        return Ok(None);
    };
    let total = live
        .iter()
        .try_fold(0_i64, |sum, row| sum.checked_add(row.amount))
        .ok_or(LedgerError::ShapeInvalid)?;
    Ok(Some((total, date)))
}

/// An amount in minor units as display text at the currency's exponent.
pub(crate) fn minor_text(minor: i64, currency: CurrencyCode) -> MoneyText {
    let exponent = usize::from(currency.exponent());
    let digits = minor.unsigned_abs().to_string();
    let body = if exponent == 0 {
        digits
    } else {
        let padded = if digits.len() <= exponent {
            format!("{}{digits}", "0".repeat(exponent + 1 - digits.len()))
        } else {
            digits
        };
        let (whole, fraction) = padded.split_at(padded.len() - exponent);
        format!("{whole}.{fraction}")
    };
    MoneyText {
        text: if minor < 0 { format!("-{body}") } else { body },
        currency: currency.alpha3().to_owned(),
    }
}

/// Every allocation row, in id order.
pub(crate) fn allocation_rows(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<AllocationRow>, DocumentError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT allocation_id, from_document_id, to_document_id, amount_minor, date, cancels_allocation_id, \
         from_line, to_line FROM l2_allocation ORDER BY allocation_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, Option<i64>>(5)?,
            row.get::<_, Option<i64>>(6)?,
            row.get::<_, Option<i64>>(7)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, from, to, amount, date, cancels, from_line, to_line) = row?;
        let date = date.parse().map_err(|_| {
            LedgerError::StorageFailed("an l2_ table holds an unreadable date".to_owned())
        })?;
        out.push(AllocationRow {
            id,
            from,
            to,
            from_line,
            to_line,
            amount,
            date,
            cancels,
        });
    }
    Ok(out)
}

/// The live allocations as at `as_of` (all of them when absent): a row counts when
/// it is dated on or before `as_of` and no un-allocation dated on or before
/// `as_of` cancels it. The un-allocation rows themselves never count.
pub(crate) fn live_allocations(rows: &[AllocationRow], as_of: Option<Date>) -> Vec<&AllocationRow> {
    let within = |date: Date| as_of.is_none_or(|limit| date <= limit);
    let cancelled: BTreeSet<i64> = rows
        .iter()
        .filter(|row| within(row.date))
        .filter_map(|row| row.cancels)
        .collect();
    rows.iter()
        .filter(|row| row.cancels.is_none() && within(row.date) && !cancelled.contains(&row.id))
        .collect()
}

/// The posted documents of a side with their contact and open amount, as at
/// `as_of` (the whole book when absent), in journal and number order. A document
/// whose open amount is zero is left out.
pub(crate) fn open_documents(
    ledger: &(impl LedgerRead + ?Sized),
    side: OpenItemSide,
    as_of: Option<Date>,
) -> Result<Vec<OpenDocument>, DocumentError> {
    let book = chart::book(ledger)?;
    let control: Vec<_> = chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .filter(|account| account.flags.contains(&side.flag()))
        .map(|account| account.account_id)
        .collect();
    let documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )?;
    // The date each reversal is dated, to know whether a document was already
    // reversed at `as_of`.
    let reversal_dates: BTreeMap<DocumentId, Date> = documents
        .iter()
        .filter(|document| document.intent.header.reversal)
        .map(|document| (document.document_id, document.intent.header.dates.date))
        .collect();
    let rows = allocation_rows(ledger)?;
    let live = live_allocations(&rows, as_of);
    let mut to_total: BTreeMap<(i64, Option<i64>), i64> = BTreeMap::new();
    let mut from_total: BTreeMap<(i64, Option<i64>), i64> = BTreeMap::new();
    for row in live {
        *to_total.entry((row.to, row.to_line)).or_default() += row.amount;
        *from_total.entry((row.from, row.from_line)).or_default() += row.amount;
    }
    let mut out = Vec::new();
    for document in documents {
        let kind = document.intent.header.document_type;
        let is_invoice = kind == side.document_type();
        let is_payment = kind == side.payment_type() || kind == side.credit_note_type();
        let opening = kind == DocumentType::OpeningBalance;
        if !(is_invoice || is_payment || opening) || document.intent.header.reversal {
            continue;
        }
        if as_of.is_some_and(|limit| document.intent.header.dates.date > limit) {
            continue;
        }
        let reversed = document.reversed_by.is_some_and(|reversal| {
            as_of.is_none_or(|limit| {
                reversal_dates
                    .get(&reversal)
                    .is_none_or(|date| *date <= limit)
            })
        });
        if reversed {
            continue;
        }
        let id = raw(document.document_id)?;
        if opening {
            for (index, line) in document.intent.lines.iter().enumerate() {
                if !control.contains(&line.account_id) {
                    continue;
                }
                let index = i64::try_from(index).map_err(|_| LedgerError::ShapeInvalid)?;
                let stored: Option<(i64, Option<String>, Option<String>)> = ledger
                    .read_sql()
                    .query_row(
                        "SELECT contact_id, reference, due_date FROM l2_opening_line \
                         WHERE document_id = ?1 AND line_index = ?2",
                        [id, index],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;
                let Some((contact, reference, due)) = stored else {
                    continue;
                };
                let due_date = due
                    .map(|text| text.parse::<Date>())
                    .transpose()
                    .map_err(|_| {
                        LedgerError::StorageFailed(
                            "an l2_ table holds an unreadable date".to_owned(),
                        )
                    })?;
                let original = line.amount_minor * side.sign();
                let key = (id, Some(index));
                let open = if original > 0 {
                    original - to_total.get(&key).copied().unwrap_or(0)
                } else {
                    original + from_total.get(&key).copied().unwrap_or(0)
                };
                if open != 0 {
                    out.push(OpenDocument {
                        view: document.clone(),
                        contact: ContactId::from_row(contact),
                        original,
                        open,
                        open_base: open,
                        line: Some(index),
                        reference,
                        due_date,
                    });
                }
            }
            continue;
        }
        let contact: Option<i64> = ledger
            .read_sql()
            .query_row(
                "SELECT contact_id FROM l2_document_contact WHERE document_id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(contact) = contact.map(ContactId::from_row) else {
            continue;
        };
        let fx = document.intent.fx.as_ref();
        let (mut original, mut original_base) = (0_i64, 0_i64);
        for (at, posting) in document.intent.postings.iter().enumerate() {
            if control.contains(&posting.account_id) {
                let txn = fx.map_or(Some(posting.amount_minor), |fx| {
                    fx.txn.get(at).map(|amount| amount.amount_minor)
                });
                original += txn.ok_or(LedgerError::ShapeInvalid)? * side.sign();
                original_base += posting.amount_minor * side.sign();
            }
        }
        let open = if is_invoice {
            original - to_total.get(&(id, None)).copied().unwrap_or(0)
        } else {
            original + from_total.get(&(id, None)).copied().unwrap_or(0)
        };
        if open != 0 {
            let due_date = document.intent.header.dates.due_date;
            let open_base = if open == original {
                original_base
            } else {
                // Half up, away from zero, like every translation (`l1.fx.translate`).
                let scaled = i128::from(original_base) * i128::from(open);
                let whole = i128::from(original);
                let rounded = (2 * scaled + scaled.signum() * whole.abs()) / (2 * whole);
                i64::try_from(rounded).map_err(|_| LedgerError::ShapeInvalid)?
            };
            out.push(OpenDocument {
                view: document,
                contact,
                original,
                open,
                open_base,
                line: None,
                reference: None,
                due_date,
            });
        }
    }
    Ok(out)
}

/// `l2.open_items.list_open_items`: the open items of a side, in journal and
/// number order. Writes nothing.
pub fn list_open_items(
    ledger: &(impl LedgerRead + ?Sized),
    query: &OpenItemQuery,
) -> Result<Vec<OpenItem>, DocumentError> {
    let base = chart::book(ledger)?.base_currency;
    let mut items = Vec::new();
    for document in open_documents(ledger, query.side, query.as_of)? {
        let currency = match &document.view.intent.fx {
            Some(fx) => aurion_money::currency(&fx.currency)?,
            None => base,
        };
        if query
            .contact_id
            .is_some_and(|wanted| wanted != document.contact)
        {
            continue;
        }
        items.push(OpenItem {
            document_id: document.view.document_id,
            document_type: document.view.intent.header.document_type,
            journal_code: document.view.journal_code.clone(),
            number: document.view.number,
            contact_id: document.contact,
            date: document.view.intent.header.dates.date,
            due_date: document.due_date,
            line_index: document.line,
            reference: document.reference.clone(),
            original: minor_text(document.original, currency),
            open: minor_text(document.open, currency),
        });
    }
    Ok(items)
}

/// What INV-S02 compares: the balance of the AR control accounts and the sum of
/// the open receivable items, both in minor units of the base currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArControl {
    /// The balance of the side's control accounts, as an amount owed.
    pub control_minor: i64,
    /// The sum of the open amounts of the side's open items.
    pub open_items_minor: i64,
}

impl ArControl {
    /// The control account equals the open items (INV-S02, INV-S03).
    #[must_use]
    pub fn matches(self) -> bool {
        self.control_minor == self.open_items_minor
    }
}

/// The control figures of the payables side (INV-S03): the amount the AP control
/// accounts say is owed (their credit balance, as a positive figure) and the sum
/// of the open payable items. The type is the receivable one: both sides compare
/// an amount owed with the open items.
pub type ApControl = ArControl;

/// `l2.open_items.ar_control`: the two figures INV-S02 compares, read through
/// the kernel's trial balance and `list_open_items`. Writes nothing.
pub fn ar_control(ledger: &(impl LedgerRead + ?Sized)) -> Result<ArControl, DocumentError> {
    control_figures(ledger, OpenItemSide::Receivable)
}

/// `l2.open_items.ap_control`: the two figures INV-S03 compares. `control_minor`
/// is the credit balance of the AP control accounts as a positive amount owed.
pub fn ap_control(ledger: &(impl LedgerRead + ?Sized)) -> Result<ApControl, DocumentError> {
    control_figures(ledger, OpenItemSide::Payable)
}

/// `l2.open_items.control_as_of` (S14): the control figures of a side as they stood on `as_of`,
/// both read through postings and allocations dated up to and including that day. The month-end
/// checklist compares them for the last day of the month. Writes nothing.
pub fn control_as_of(
    ledger: &(impl LedgerRead + ?Sized),
    side: OpenItemSide,
    as_of: Date,
) -> Result<ArControl, DocumentError> {
    control_figures_at(ledger, side, Some(as_of))
}

fn control_figures(
    ledger: &(impl LedgerRead + ?Sized),
    side: OpenItemSide,
) -> Result<ArControl, DocumentError> {
    control_figures_at(ledger, side, None)
}

fn control_figures_at(
    ledger: &(impl LedgerRead + ?Sized),
    side: OpenItemSide,
    as_of: Option<Date>,
) -> Result<ArControl, DocumentError> {
    let control_minor = control_balance(ledger, side, as_of)?;
    let open_items_minor = open_documents(ledger, side, as_of)?
        .iter()
        .map(|document| document.open_base)
        .sum::<i64>()
        + revaluation::revalued_on_control(ledger, side, as_of)?;
    Ok(ArControl {
        control_minor,
        open_items_minor,
    })
}

/// The balance of the side's control accounts as at `as_of` (all dates when
/// absent), as an amount owed: positive for receivables and for payables.
pub(crate) fn control_balance(
    ledger: &(impl LedgerRead + ?Sized),
    side: OpenItemSide,
    as_of: Option<Date>,
) -> Result<i64, DocumentError> {
    use aurion_l1_ledger::posting::{DateRange, PeriodSelector, trial_balance};
    let book = chart::book(ledger)?;
    let control: Vec<_> = chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .filter(|account| account.flags.contains(&side.flag()))
        .map(|account| account.account_id)
        .collect();
    let start = Date::from_ymd(1, 1, 1).ok_or(LedgerError::ShapeInvalid)?;
    let end = match as_of {
        Some(date) => date,
        None => Date::from_ymd(9999, 12, 31).ok_or(LedgerError::ShapeInvalid)?,
    };
    let balance = trial_balance(
        ledger,
        book.book_id,
        &PeriodSelector::Range(DateRange { start, end }),
    )?;
    Ok(balance
        .rows
        .iter()
        .filter(|row| control.contains(&row.account_id))
        .map(|row| row.balance.minor * side.sign())
        .sum())
}
