//! `l1.fx`: stored exchange rates and the exact translation of an amount (the
//! multi-currency gate, INV-X01).
//!
//! A rate is a fact somebody published: the base-currency amount of one unit of a
//! currency on a date, for one purpose. Nothing here fetches a rate; a person records
//! it. Rates are insert-only, each with one `MASTER_DATA_CHANGED` audit row.

use aurion_money::{CurrencyCode, Decimal, Money, RoundingMode, RoundingUnit};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::audit::{self, AuditAction, AuditEventDraft, HumanActor, MasterDataReceipt};
use crate::canonical::ObjectBuilder;
use crate::chart;
use crate::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};

/// The most decimal places a rate may carry.
pub const RATE_SCALE: u32 = 10;

/// What a rate is for: translating the books, or the tax amount a law prescribes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RatePurpose {
    /// The rate the books are translated at.
    Book,
    /// The rate a tax amount is translated at.
    Tax,
}

impl RatePurpose {
    fn as_str(self) -> &'static str {
        match self {
            RatePurpose::Book => "book",
            RatePurpose::Tax => "tax",
        }
    }

    fn from_stored(text: &str) -> Option<RatePurpose> {
        match text {
            "book" => Some(RatePurpose::Book),
            "tax" => Some(RatePurpose::Tax),
            _ => None,
        }
    }
}

/// What a person types to record a rate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxRateInput {
    /// The currency, ISO 4217 alpha-3; not the base currency.
    pub currency: String,
    /// The date the rate is for.
    pub date: Date,
    /// What it is for.
    pub purpose: RatePurpose,
    /// Base-currency units per one unit of `currency`, as decimal text.
    pub rate: String,
    /// Who published it.
    pub publisher: String,
}

/// A stored rate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FxRate {
    /// The row id.
    pub rate_id: i64,
    /// The currency.
    pub currency: String,
    /// The date the rate is for.
    pub date: Date,
    /// What it is for.
    pub purpose: RatePurpose,
    /// Base-currency units per one unit of `currency`, as decimal text.
    pub rate: String,
    /// Who published it.
    pub publisher: String,
}

/// The rate text as a `Decimal`: digits with at most one point, more than zero,
/// at most [`RATE_SCALE`] decimal places.
///
/// Errors: `ShapeInvalid` for text that is not a plain decimal; `RateNotPositive`
/// for zero; `ScaleTooLarge` for more than [`RATE_SCALE`] places.
pub fn parse_rate(text: &str) -> Result<Decimal, LedgerError> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let plain = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || !plain(whole) || !plain(fraction) || (text.contains('.') && fraction.is_empty()) {
        return Err(LedgerError::ShapeInvalid);
    }
    let scale = u32::try_from(fraction.len()).map_err(|_| LedgerError::ScaleTooLarge)?;
    if scale > RATE_SCALE {
        return Err(LedgerError::ScaleTooLarge);
    }
    let mantissa: i128 = format!("{whole}{fraction}")
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)?;
    if mantissa == 0 {
        return Err(LedgerError::RateNotPositive);
    }
    Decimal::try_from_i128_with_scale(mantissa, scale).map_err(|_| LedgerError::ShapeInvalid)
}

/// `l1.fx.translate`: `amount_minor` of `from` in minor units of `to` at `rate`,
/// rounded half up to a whole minor unit. Exact until that one rounding.
///
/// Errors: those of [`parse_rate`]; `Money(Overflow)` for a result outside `i64`.
pub fn translate(
    amount_minor: i64,
    from: CurrencyCode,
    to: CurrencyCode,
    rate: &str,
) -> Result<i64, LedgerError> {
    let rate = parse_rate(rate)?;
    // The factor takes minor units of `from` to minor units of `to`: the rate times ten
    // to the difference of the exponents, kept exact by moving the scale.
    let shift = i64::from(to.exponent()) - i64::from(from.exponent());
    let up = u32::try_from(shift.max(0)).map_err(|_| LedgerError::ShapeInvalid)?;
    let down = u32::try_from((-shift).max(0)).map_err(|_| LedgerError::ShapeInvalid)?;
    let mantissa = rate
        .mantissa()
        .checked_mul(10_i128.pow(up))
        .ok_or(LedgerError::ShapeInvalid)?;
    let factor = Decimal::try_from_i128_with_scale(mantissa, rate.scale() + down)
        .map_err(|_| LedgerError::ShapeInvalid)?;
    let product = aurion_money::mul(
        Money {
            minor: amount_minor,
            currency: to,
        },
        factor,
    )?;
    Ok(aurion_money::round(product, RoundingMode::HalfUp, RoundingUnit::MinorUnit)?.minor)
}

/// `l1.fx.record_rate`: stores a rate and its `MASTER_DATA_CHANGED` audit row in one
/// transaction.
///
/// Errors: those of [`parse_rate`]; `ShapeInvalid` for an unknown currency, the base
/// currency, or an empty publisher; `CodeTaken` for a second rate of the same
/// currency, date and purpose; `NotFound` for a connection without a book.
pub fn record_rate(
    ledger: &mut LedgerConnection,
    input: &FxRateInput,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, LedgerError> {
    let book = chart::book(ledger)?;
    let currency = aurion_money::currency(&input.currency).map_err(|_| LedgerError::ShapeInvalid)?;
    if currency == book.base_currency || input.publisher.trim().is_empty() {
        return Err(LedgerError::ShapeInvalid);
    }
    parse_rate(&input.rate)?;
    let transaction = ledger.connection.transaction()?;
    let taken: Option<i64> = transaction
        .query_row(
            "SELECT rate_id FROM l1_fx_rate WHERE book_id = ?1 AND currency = ?2 AND date = ?3 AND purpose = ?4",
            params![book.book_id.0, input.currency, input.date.to_string(), input.purpose.as_str()],
            |row| row.get(0),
        )
        .optional()?;
    if taken.is_some() {
        return Err(LedgerError::CodeTaken);
    }
    transaction.execute(
        "INSERT INTO l1_fx_rate (book_id, currency, date, purpose, rate, publisher) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            book.book_id.0,
            input.currency,
            input.date.to_string(),
            input.purpose.as_str(),
            input.rate,
            input.publisher
        ],
    )?;
    let rate_id = transaction.last_insert_rowid();
    let after_digest = ObjectBuilder::new()
        .text("currency", input.currency.clone())
        .text("date", input.date.to_string())
        .text("purpose", input.purpose.as_str().to_owned())
        .text("rate", input.rate.clone())
        .text("publisher", input.publisher.clone())
        .build()
        .digest();
    let object_ref = format!("fx_rate:{rate_id}");
    let appended = audit::append_in(
        &transaction,
        &ledger.registry,
        &AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: object_ref.clone(),
            payload_digest: ObjectBuilder::new()
                .text("after_digest", after_digest.clone())
                .build()
                .digest(),
            utc,
        },
        &actor.actor_ref(),
    )?;
    transaction.commit()?;
    Ok(MasterDataReceipt {
        object_ref,
        version: 1,
        before_digest: None,
        after_digest,
        audit_seq: appended.seq,
    })
}

const RATE_SELECT: &str = "SELECT rate_id, currency, date, purpose, rate, publisher FROM l1_fx_rate";

fn read_rate(row: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, String, String, String, String, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
}

fn into_rate(raw: (i64, String, String, String, String, String)) -> Result<FxRate, LedgerError> {
    let corrupt = || LedgerError::StorageFailed("l1_fx_rate holds an unreadable row".to_owned());
    Ok(FxRate {
        rate_id: raw.0,
        currency: raw.1,
        date: raw.2.parse().map_err(|_| corrupt())?,
        purpose: RatePurpose::from_stored(&raw.3).ok_or_else(corrupt)?,
        rate: raw.4,
        publisher: raw.5,
    })
}

/// `l1.fx.rate_on`: the newest rate of `currency` for `purpose` dated on or before
/// `date`.
///
/// Errors: `NoRate` when there is none.
pub fn rate_on(
    ledger: &(impl LedgerRead + ?Sized),
    currency: &str,
    date: Date,
    purpose: RatePurpose,
) -> Result<FxRate, LedgerError> {
    let raw = ledger
        .read_sql()
        .query_row(
            &format!("{RATE_SELECT} WHERE currency = ?1 AND purpose = ?2 AND date <= ?3 ORDER BY date DESC LIMIT 1"),
            params![currency, purpose.as_str(), date.to_string()],
            read_rate,
        )
        .optional()?
        .ok_or(LedgerError::NoRate)?;
    into_rate(raw)
}

/// `l1.fx.rate`: the stored rate with this id.
///
/// Errors: `NotFound` for an unknown id.
pub fn rate(ledger: &(impl LedgerRead + ?Sized), rate_id: i64) -> Result<FxRate, LedgerError> {
    let raw = ledger
        .read_sql()
        .query_row(&format!("{RATE_SELECT} WHERE rate_id = ?1"), [rate_id], read_rate)
        .optional()?
        .ok_or(LedgerError::NotFound)?;
    into_rate(raw)
}

/// `l1.fx.list_rates`: every rate of the book, newest date first.
pub fn list_rates(ledger: &(impl LedgerRead + ?Sized)) -> Result<Vec<FxRate>, LedgerError> {
    let mut statement = ledger
        .read_sql()
        .prepare(&format!("{RATE_SELECT} ORDER BY date DESC, currency, purpose, rate_id"))?;
    let raws = statement.query_map([], read_rate)?.collect::<Result<Vec<_>, _>>()?;
    raws.into_iter().map(into_rate).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_is_exact_until_one_half_up_rounding_and_bad_rates_are_refused() {
        let usd = aurion_money::currency("USD").expect("usd");
        let gbp = aurion_money::currency("GBP").expect("gbp");
        let jpy = aurion_money::currency("JPY").expect("jpy");
        assert_eq!(translate(100_000, usd, gbp, "0.80"), Ok(80_000));
        assert_eq!(translate(-100_000, usd, gbp, "0.75"), Ok(-75_000));
        // 0.005 of a penny rounds up, away from zero.
        assert_eq!(translate(1, usd, gbp, "0.5"), Ok(1));
        // JPY has no minor unit: 1000 yen at 0.0052 is 5.20 pounds.
        assert_eq!(translate(1_000, jpy, gbp, "0.0052"), Ok(520));
        assert_eq!(translate(520, gbp, jpy, "192.3"), Ok(1_000));
        assert_eq!(parse_rate("0"), Err(LedgerError::RateNotPositive));
        assert_eq!(parse_rate("0.12345678901"), Err(LedgerError::ScaleTooLarge));
        for bad in ["", ".5", "1.", "-1", "1e3", "1,5"] {
            assert_eq!(parse_rate(bad), Err(LedgerError::ShapeInvalid), "{bad}");
        }
    }
}
