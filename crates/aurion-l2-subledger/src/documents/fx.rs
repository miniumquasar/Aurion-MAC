//! Foreign-currency drafts (INV-X01): translation at the stored book rate and the
//! document-currency side of the intents `invoice` builds.

use aurion_l1_ledger::fx::{self, FxRate, RatePurpose};
use aurion_l1_ledger::posting::{DocumentFx, PostingLine, TxnAmount};
use aurion_l1_ledger::{Date, LedgerError, LedgerRead};
use aurion_money::{CurrencyCode, Money, MoneyText};

use crate::DocumentError;

/// A draft amount in the base currency, with its amount in minor units of its own
/// currency and, for another currency, the stored book rate on `date` it was
/// translated at (INV-X01). A currency with no rate is `NoRate`.
pub(super) fn to_base(
    ledger: &(impl LedgerRead + ?Sized),
    amount: &MoneyText,
    base: CurrencyCode,
    date: Date,
) -> Result<(Money, i64, Option<FxRate>), DocumentError> {
    let parsed = aurion_money::parse(amount)?;
    if parsed.currency == base {
        return Ok((parsed, parsed.minor, None));
    }
    let rate = fx::rate_on(ledger, parsed.currency.alpha3(), date, RatePurpose::Book)?;
    let minor = fx::translate(parsed.minor, parsed.currency, base, &rate.rate)?;
    Ok((
        Money {
            minor,
            currency: base,
        },
        parsed.minor,
        Some(rate),
    ))
}

/// The foreign-currency side of an intent: posting `i` carries `foreign[i]` with the
/// sign of its base amount (INV-X01).
pub(super) fn document_fx(rate: FxRate, postings: &[PostingLine], foreign: &[i64]) -> DocumentFx {
    DocumentFx {
        currency: rate.currency,
        rate_id: rate.rate_id,
        txn: postings
            .iter()
            .zip(foreign)
            .map(|(posting, amount)| TxnAmount {
                amount_minor: posting.amount_minor.signum() * amount,
            })
            .collect(),
    }
}

/// The foreign-currency side of a sales or purchase intent with one posting per line (no
/// tax) and the contact side, which carries the rest; `None` in the base currency.
pub(super) fn lines_fx(
    rate: Option<FxRate>,
    postings: &[PostingLine],
    foreign: &[i64],
    purchase: bool,
) -> Result<Option<DocumentFx>, DocumentError> {
    let Some(rate) = rate else {
        return Ok(None);
    };
    if postings.len() != foreign.len() + 1 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let (lines_at, contact_at) = if purchase { (0, foreign.len()) } else { (1, 0) };
    let mut amounts: Vec<i64> = postings[lines_at..lines_at + foreign.len()]
        .iter()
        .zip(foreign)
        .map(|(posting, amount)| posting.amount_minor.signum() * amount)
        .collect();
    amounts.insert(contact_at, -amounts.iter().sum::<i64>());
    Ok(Some(DocumentFx {
        currency: rate.currency,
        rate_id: rate.rate_id,
        txn: amounts.into_iter().map(|amount_minor| TxnAmount { amount_minor }).collect(),
    }))
}
