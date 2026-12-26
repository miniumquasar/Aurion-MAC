//! The monetary foreign-currency open items a Revaluation reads, and the revaluation a
//! control account carries. An advance (a receipt or payment not fully allocated) is never
//! monetary here: it keeps its own transaction date's rate.

use aurion_l1_ledger::chart::{self, AccountId, ChartFilter};
use aurion_l1_ledger::posting::{DocumentFilter, DocumentType, list_documents};
use aurion_l1_ledger::{Date, LedgerError, LedgerRead};
use serde::{Deserialize, Serialize};

use super::{OpenItemSide, open_documents};
use crate::DocumentError;

/// One monetary open item in another currency, signed as it posts to its control account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonetaryItem {
    /// The control account it is open on.
    pub control_account: AccountId,
    /// Its currency.
    pub currency: String,
    /// What is open, in minor units of `currency`.
    pub open_minor: i64,
    /// What is open in the base currency, at the document's own rate.
    pub open_base_minor: i64,
}

/// `l2.open_items.monetary_fx_items`: the open invoices, bills and credit notes in another
/// currency as at `as_of`, on both sides. Writes nothing.
pub fn monetary_fx_items(ledger: &(impl LedgerRead + ?Sized), as_of: Date) -> Result<Vec<MonetaryItem>, DocumentError> {
    let mut out = Vec::new();
    for side in [OpenItemSide::Receivable, OpenItemSide::Payable] {
        let control = control_accounts(ledger, side)?;
        for document in open_documents(ledger, side, Some(as_of))? {
            let Some(fx) = document.view.intent.fx.as_ref() else { continue };
            if document.view.intent.header.document_type == side.payment_type() {
                continue;
            }
            let control_account = document
                .view
                .intent
                .postings
                .iter()
                .map(|posting| posting.account_id)
                .find(|account| control.contains(account))
                .ok_or(LedgerError::ShapeInvalid)?;
            out.push(MonetaryItem {
                control_account,
                currency: fx.currency.clone(),
                open_minor: document.open * side.sign(),
                open_base_minor: document.open_base * side.sign(),
            });
        }
    }
    Ok(out)
}

fn control_accounts(ledger: &(impl LedgerRead + ?Sized), side: OpenItemSide) -> Result<Vec<AccountId>, DocumentError> {
    Ok(chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .filter(|account| account.flags.contains(&side.flag()))
        .map(|account| account.account_id)
        .collect())
}

/// What Revaluation documents and their reversals dated up to `as_of` (all dates when absent)
/// left on the side's control accounts, as an amount owed. The open items carry it too.
pub(crate) fn revalued_on_control(
    ledger: &(impl LedgerRead + ?Sized),
    side: OpenItemSide,
    as_of: Option<Date>,
) -> Result<i64, DocumentError> {
    let control = control_accounts(ledger, side)?;
    let filter = DocumentFilter {
        book_id: chart::book(ledger)?.book_id,
        document_type: Some(DocumentType::Revaluation),
        journal_code: None,
        range: None,
    };
    Ok(list_documents(ledger, &filter)?
        .iter()
        .filter(|view| as_of.is_none_or(|limit| view.intent.header.dates.date <= limit))
        .flat_map(|view| view.intent.postings.iter())
        .filter(|posting| control.contains(&posting.account_id))
        .map(|posting| posting.amount_minor * side.sign())
        .sum())
}
