//! L2 `open_items`: the receivable open items of posted SalesInvoices (S04).
//!
//! An open item is derived, never stored: a posted invoice that is not a
//! reversal and has not been reversed, with the gross it debited to the AR
//! control account. A stored total would be a second source of truth (INV-S02).
//! Receipts and allocations arrive in S06.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::LedgerRead;
use aurion_l1_ledger::chart::{self, AccountFlag, ChartFilter};
use aurion_l1_ledger::posting::{DocumentFilter, DocumentId, DocumentType, list_documents};
use aurion_money::MoneyText;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::DocumentError;
use crate::ids::ContactId;

/// Which side of the ledger a query reads. Payables arrive in S05.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenItemSide {
    /// Amounts customers owe.
    Receivable,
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
}

/// One open receivable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenItem {
    /// The invoice.
    pub document_id: DocumentId,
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
    /// What the invoice debited to the AR control account.
    pub original: MoneyText,
    /// What is still open: the original until a receipt is allocated (S06).
    pub open: MoneyText,
}

/// `l2.open_items.list_open_items`: the open receivables, in journal and
/// number order. Writes nothing.
pub fn list_open_items(
    ledger: &(impl LedgerRead + ?Sized),
    query: &OpenItemQuery,
) -> Result<Vec<OpenItem>, DocumentError> {
    let book = chart::book(ledger)?;
    let ar: Vec<_> = chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .filter(|account| account.flags.contains(&AccountFlag::ControlAr))
        .map(|account| account.account_id)
        .collect();
    let documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: Some(DocumentType::SalesInvoice),
            journal_code: None,
            range: None,
        },
    )?;
    let exponent = usize::from(book.base_currency.exponent());
    let text = |minor: i64| {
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
            currency: book.base_currency.alpha3().to_owned(),
        }
    };
    let mut items = Vec::new();
    for document in documents {
        if document.intent.header.reversal || document.reversed_by.is_some() {
            continue;
        }
        let id: i64 = document
            .document_id
            .to_string()
            .parse()
            .map_err(|_| aurion_l1_ledger::LedgerError::ShapeInvalid)?;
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
        if query.contact_id.is_some_and(|wanted| wanted != contact) {
            continue;
        }
        let owed: i64 = document
            .intent
            .postings
            .iter()
            .filter(|posting| ar.contains(&posting.account_id))
            .map(|posting| posting.amount_minor)
            .sum();
        items.push(OpenItem {
            document_id: document.document_id,
            journal_code: document.journal_code,
            number: document.number,
            contact_id: contact,
            date: document.intent.header.dates.date,
            due_date: document.intent.header.dates.due_date,
            original: text(owed),
            open: text(owed),
        });
    }
    Ok(items)
}

/// What INV-S02 compares: the balance of the AR control accounts and the sum of
/// the open receivable items, both in minor units of the base currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArControl {
    /// The signed balance of every account that carries the AR control flag.
    pub control_minor: i64,
    /// The sum of the open amounts of the open receivable items.
    pub open_items_minor: i64,
}

impl ArControl {
    /// The AR control account equals the open items (INV-S02).
    #[must_use]
    pub fn matches(self) -> bool {
        self.control_minor == self.open_items_minor
    }
}

/// `l2.open_items.ar_control`: the two figures INV-S02 compares, read through
/// the kernel's trial balance and `list_open_items`. Writes nothing.
pub fn ar_control(ledger: &(impl LedgerRead + ?Sized)) -> Result<ArControl, DocumentError> {
    use aurion_l1_ledger::posting::{PeriodSelector, trial_balance};
    let book = chart::book(ledger)?;
    let ar: Vec<_> = chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .filter(|account| account.flags.contains(&AccountFlag::ControlAr))
        .map(|account| account.account_id)
        .collect();
    let start = Date::from_ymd(1, 1, 1).ok_or(aurion_l1_ledger::LedgerError::ShapeInvalid)?;
    let end = Date::from_ymd(9999, 12, 31).ok_or(aurion_l1_ledger::LedgerError::ShapeInvalid)?;
    let selector = PeriodSelector::Range(aurion_l1_ledger::posting::DateRange { start, end });
    let balance = trial_balance(ledger, book.book_id, &selector)?;
    let control_minor = balance.rows.iter().filter(|row| ar.contains(&row.account_id)).map(|row| row.balance.minor).sum();
    let items = list_open_items(ledger, &OpenItemQuery { side: OpenItemSide::Receivable, contact_id: None })?;
    let mut open_items_minor = 0_i64;
    for item in items {
        open_items_minor += aurion_money::parse(&item.open)?.minor;
    }
    Ok(ArControl { control_minor, open_items_minor })
}
