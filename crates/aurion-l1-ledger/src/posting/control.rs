//! The control-account rules of D-47 (INV-S10), moved out of `posting.rs` unchanged.

use rusqlite::{Connection, OptionalExtension};

use super::{DocumentIntent, DocumentType};
use crate::LedgerError;

/// The control-account rules of D-47 (INV-S10): an account of control kind AR
/// accepts only the types that belong to receivables, one of control kind AP
/// only the types that belong to payables, and one of control kind Bank only
/// the receipt, payment and bank types, so a manual journal is refused on any
/// of the three. Tax control accounts accept every type that exists so far,
/// a manual journal included. A reversal is not checked: it may touch what its
/// original touched.
pub(super) fn check_control_accounts(
    connection: &Connection,
    intent: &DocumentIntent,
) -> Result<(), LedgerError> {
    if intent.header.reversal {
        return Ok(());
    }
    let accepts_ar = matches!(
        intent.header.document_type,
        DocumentType::SalesInvoice
            | DocumentType::SalesCreditNote
            | DocumentType::CustomerReceipt
            | DocumentType::OpeningBalance
            | DocumentType::FxRealisation
            | DocumentType::Revaluation
    );
    let accepts_ap = matches!(
        intent.header.document_type,
        DocumentType::PurchaseBill
            | DocumentType::PurchaseCreditNote
            | DocumentType::SupplierPayment
            | DocumentType::OpeningBalance
            | DocumentType::FxRealisation
            | DocumentType::Revaluation
    );
    let accepts_bank = matches!(
        intent.header.document_type,
        DocumentType::CustomerReceipt
            | DocumentType::SupplierPayment
            | DocumentType::BankSpend
            | DocumentType::BankReceive
            | DocumentType::BankTransfer
            | DocumentType::OpeningBalance
    );
    for posting in &intent.postings {
        let kind: Option<String> = connection
            .query_row(
                "SELECT control_kind FROM l1_account_version WHERE account_id = ?1 \
                 ORDER BY version DESC LIMIT 1",
                [posting.account_id.0],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if (kind.as_deref() == Some("ar") && !accepts_ar)
            || (kind.as_deref() == Some("ap") && !accepts_ap)
            || (kind.as_deref() == Some("bank") && !accepts_bank)
        {
            return Err(LedgerError::ControlAccountRule);
        }
    }
    Ok(())
}

/// An Elimination is written only into a group book (INV-X02); nothing of a group
/// reaches an entity's statutory book.
pub(super) fn check_book_target(connection: &Connection, intent: &DocumentIntent) -> Result<(), LedgerError> {
    if intent.header.document_type == DocumentType::Elimination
        && !crate::group::is_group_in(connection, intent.header.book_id)?
    {
        return Err(LedgerError::StatutoryBookTarget);
    }
    Ok(())
}
