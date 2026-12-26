//! `l3.unified_overlay.revaluation`: the unrealised exchange difference on monetary open items
//! at a period end. Provisional policy until the accounting lead cites the cartridge's: each
//! open invoice, bill or credit note in another currency is restated at the closing book rate;
//! advances never are. It has its own switch, off by default, on top of multi-currency.

use std::collections::BTreeMap;

use aurion_l1_ledger::chart::{self, AccountId};
use aurion_l1_ledger::fx::{self, RatePurpose};
use aurion_l1_ledger::posting::{DocumentDates, DocumentIntent, DocumentType, IntentHeader, IntentLine, PostingLine};
use aurion_l1_ledger::{Date, LedgerError, LedgerRead};
use aurion_l2_subledger::open_items::{self, MonetaryItem};

use super::{OverlayError, OverlaySwitches};

/// The Revaluation intent of the connection's book on `date`: per control account, the closing
/// value of its monetary open items less their carrying value; `difference_account` takes the
/// other side (a debit is a loss, a credit a gain). Builds nothing; posts nothing.
///
/// Errors: `OverlayOff` unless multi-currency and revaluation are both on; `NoRate` when a
/// currency has no book rate on or before `date`; `NothingToPost` when nothing moves.
pub fn revaluation(
    ledger: &(impl LedgerRead + ?Sized),
    switches: OverlaySwitches,
    date: Date,
    difference_account: AccountId,
) -> Result<DocumentIntent, OverlayError> {
    if !(switches.multi_currency && switches.revaluation) {
        return Err(OverlayError::OverlayOff);
    }
    let book = chart::book(ledger)?;
    let items = open_items::monetary_fx_items(ledger, date).map_err(|_| LedgerError::ShapeInvalid)?;
    let mut by_control: BTreeMap<AccountId, i64> = BTreeMap::new();
    for item in &items {
        *by_control.entry(item.control_account).or_default() += restated(ledger, item, book.base_currency, date)?;
    }
    by_control.retain(|_, difference| *difference != 0);
    if by_control.is_empty() {
        return Err(OverlayError::NothingToPost);
    }
    let total: i64 = by_control.values().sum();
    let mut postings: Vec<PostingLine> = by_control
        .into_iter()
        .map(|(account_id, amount_minor)| PostingLine { account_id, amount_minor })
        .collect();
    if total != 0 {
        postings.push(PostingLine {
            account_id: difference_account,
            amount_minor: -total,
        });
    }
    Ok(DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::Revaluation,
            book_id: book.book_id,
            dates: DocumentDates::on(date),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: format!("Unrealised exchange difference on open items at {date}"),
        },
        lines: postings
            .iter()
            .map(|posting| IntentLine {
                account_id: posting.account_id,
                amount_minor: posting.amount_minor,
                narrative: None,
                tracking: Vec::new(),
            })
            .collect(),
        postings,
        tax_components: Vec::new(),
        fx: None,
    })
}

/// The closing value of `item` in the base currency less its carrying value.
fn restated(
    ledger: &(impl LedgerRead + ?Sized),
    item: &MonetaryItem,
    base: aurion_money::CurrencyCode,
    date: Date,
) -> Result<i64, OverlayError> {
    let rate = fx::rate_on(ledger, &item.currency, date, RatePurpose::Book).map_err(|error| match error {
        LedgerError::NoRate => OverlayError::NoRate,
        other => OverlayError::Ledger(other),
    })?;
    let currency = aurion_money::currency(&item.currency).map_err(|_| LedgerError::ShapeInvalid)?;
    let closing = fx::translate(item.open_minor, currency, base, &rate.rate)?;
    Ok(closing - item.open_base_minor)
}
