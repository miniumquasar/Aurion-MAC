//! The foreign-currency side of a document (INV-X01): its shape, its checks, and how
//! it is written, read back and reversed.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{DocumentIntent, DocumentType, PostingLine, check_amount, corrupt, minor_text};
use crate::LedgerError;

/// The foreign-currency side of a document (INV-X01). The postings stay in the base
/// currency and sum to zero there; `txn` holds, posting by posting, the amount in
/// `currency`, which also sums to zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentFx {
    /// The currency, ISO 4217 alpha-3.
    pub currency: String,
    /// The stored book rate (`l1.fx`) the postings were translated at.
    pub rate_id: i64,
    /// One amount per posting, in the same order, in minor units of `currency`.
    pub txn: Vec<TxnAmount>,
}

/// One posting's amount in the document currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TxnAmount {
    /// Signed, in minor units of the document currency.
    #[serde(with = "minor_text")]
    pub amount_minor: i64,
}

/// One document-currency amount per posting, summing to zero.
pub(super) fn check_txn(intent: &DocumentIntent) -> Result<(), LedgerError> {
    let Some(fx) = &intent.fx else {
        return Ok(());
    };
    if fx.txn.len() != intent.postings.len() {
        return Err(LedgerError::ShapeInvalid);
    }
    let mut sum: i128 = 0;
    for amount in &fx.txn {
        check_amount(amount.amount_minor)?;
        sum += i128::from(amount.amount_minor);
    }
    if sum == 0 {
        Ok(())
    } else {
        Err(LedgerError::Unbalanced)
    }
}

/// A foreign-currency document names a stored book rate of its own currency, and the
/// document type is one that may carry one.
pub(super) fn check_fx(connection: &Connection, intent: &DocumentIntent) -> Result<(), LedgerError> {
    let Some(fx) = &intent.fx else {
        return Ok(());
    };
    if !matches!(
        intent.header.document_type,
        DocumentType::SalesInvoice
            | DocumentType::PurchaseBill
            | DocumentType::SalesCreditNote
            | DocumentType::PurchaseCreditNote
            | DocumentType::CustomerReceipt
            | DocumentType::SupplierPayment
    ) {
        return Err(LedgerError::ShapeInvalid);
    }
    let found: Option<(i64, String, String)> = connection
        .query_row(
            "SELECT book_id, currency, purpose FROM l1_fx_rate WHERE rate_id = ?1",
            [fx.rate_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match found {
        Some((book, currency, purpose))
            if book == intent.header.book_id.0 && currency == fx.currency && purpose == "book" =>
        {
            Ok(())
        }
        Some(_) => Err(LedgerError::ShapeInvalid),
        None => Err(LedgerError::NoRate),
    }
}

/// The currency and the amount of posting `index`, as its row stores them.
pub(super) fn txn_of(intent: &DocumentIntent, index: i64) -> (Option<&str>, Option<i64>) {
    let Some(fx) = &intent.fx else {
        return (None, None);
    };
    let amount = usize::try_from(index).ok().and_then(|at| fx.txn.get(at));
    (Some(fx.currency.as_str()), amount.map(|amount| amount.amount_minor))
}

/// Writes the document's currency row, when it has one.
pub(super) fn write_fx(
    connection: &Connection,
    document_id: i64,
    intent: &DocumentIntent,
) -> Result<(), LedgerError> {
    if let Some(fx) = &intent.fx {
        connection.execute(
            "INSERT INTO l1_document_fx (document_id, currency, rate_id) VALUES (?1, ?2, ?3)",
            params![document_id, fx.currency, fx.rate_id],
        )?;
    }
    Ok(())
}

/// The postings of a stored document with their document-currency amounts, and its
/// foreign-currency side when it has a currency row.
pub(super) fn load_postings(
    connection: &Connection,
    document_id: i64,
) -> Result<(Vec<PostingLine>, Option<DocumentFx>), LedgerError> {
    let mut statement = connection.prepare(
        "SELECT account_id, amount_minor, txn_amount_minor FROM l1_posting \
         WHERE document_id = ?1 ORDER BY posting_index",
    )?;
    let mut rows = statement.query([document_id])?;
    let (mut postings, mut txn) = (Vec::new(), Vec::new());
    while let Some(row) = rows.next()? {
        postings.push(PostingLine {
            account_id: crate::chart::AccountId(row.get(0)?),
            amount_minor: row.get(1)?,
        });
        txn.push(row.get::<_, Option<i64>>(2)?);
    }
    let stored = connection
        .query_row(
            "SELECT currency, rate_id FROM l1_document_fx WHERE document_id = ?1",
            [document_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let fx = match stored {
        Some((currency, rate_id)) => Some(DocumentFx {
            currency,
            rate_id,
            txn: txn
                .into_iter()
                .map(|amount| amount.map(|amount_minor| TxnAmount { amount_minor }))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| corrupt("posting without its document-currency amount"))?,
        }),
        None => None,
    };
    Ok((postings, fx))
}

/// The foreign-currency side of a reversal: every amount negated.
pub(super) fn reversed(fx: Option<&DocumentFx>) -> Result<Option<DocumentFx>, LedgerError> {
    let Some(fx) = fx else {
        return Ok(None);
    };
    let txn = fx
        .txn
        .iter()
        .map(|amount| {
            amount
                .amount_minor
                .checked_neg()
                .map(|amount_minor| TxnAmount { amount_minor })
                .ok_or(LedgerError::Money(aurion_money::MoneyError::Overflow))
        })
        .collect::<Result<_, _>>()?;
    Ok(Some(DocumentFx {
        currency: fx.currency.clone(),
        rate_id: fx.rate_id,
        txn,
    }))
}

impl DocumentIntent {
    /// An intent with no tax components and no foreign-currency side.
    #[must_use]
    pub fn new(header: super::IntentHeader, lines: Vec<super::IntentLine>, postings: Vec<PostingLine>) -> Self {
        DocumentIntent {
            header,
            lines,
            postings,
            tax_components: Vec::new(),
            fx: None,
        }
    }
}
