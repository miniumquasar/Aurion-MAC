//! `Money`, `MoneyText`, parsing, addition and subtraction.

use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};

use crate::error::MoneyError;
use crate::table::{CurrencyCode, currency};

/// A signed count of minor units in one currency (D-34).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Money {
    /// Signed count of minor units.
    pub minor: i64,
    /// The currency of the amount.
    pub currency: CurrencyCode,
}

/// An amount as text with its alpha-3 currency code: the form in which an
/// amount enters the kernel. [`parse`] turns it into [`Money`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MoneyText {
    /// The amount, in the grammar of 04_DOMAIN_MODEL.md section 9.
    pub text: String,
    /// ISO 4217 alpha-3 code.
    pub currency: String,
}

/// Amounts serialise as strings, never as JSON numbers (D-38):
/// `{"minor":"1234","currency":"GBP"}`.
impl Serialize for Money {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("Money", 2)?;
        fields.serialize_field("minor", &self.minor.to_string())?;
        fields.serialize_field("currency", self.currency.alpha3())?;
        fields.end()
    }
}

/// One more than `i64::MAX`: the magnitude of `i64::MIN`, the largest a
/// minor-unit count can have.
const MAGNITUDE_LIMIT: u128 = 1 << 63;

fn is_digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}

/// `l1.money.parse`: reads `MoneyText` into `Money`.
///
/// With `e` the exponent of the currency, the grammar is
/// `^-?[0-9]+(\.[0-9]{1,e})?$` (04_DOMAIN_MODEL.md section 9). The currency
/// is resolved first (`UnknownCurrency`); text outside the grammar is
/// `InvalidAmount`; a fractional part longer than `e` is `TooManyDecimals`,
/// checked before the range; a value outside `i64` is `Overflow` (D-167).
pub fn parse(input: &MoneyText) -> Result<Money, MoneyError> {
    let currency = currency(&input.currency)?;
    let places = usize::from(currency.exponent());

    let (negative, body) = match input.text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, input.text.as_str()),
    };
    let (whole, fraction) = match body.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (body, None),
    };
    if !is_digits(whole) {
        return Err(MoneyError::InvalidAmount);
    }
    let fraction = match fraction {
        None => "",
        Some(fraction) if is_digits(fraction) => fraction,
        Some(_) => return Err(MoneyError::InvalidAmount),
    };
    if fraction.len() > places {
        return Err(MoneyError::TooManyDecimals);
    }

    // The digits of the whole part, of the fraction and of the zeros that
    // fill the fraction up to `places`, read as one count of minor units.
    let padding = std::iter::repeat_n(b'0', places - fraction.len());
    let mut magnitude: u128 = 0;
    for digit in whole.bytes().chain(fraction.bytes()).chain(padding) {
        // At most the limit before this step, so this cannot leave `u128`.
        magnitude = magnitude * 10 + u128::from(digit - b'0');
        if magnitude > MAGNITUDE_LIMIT {
            return Err(MoneyError::Overflow);
        }
    }
    let magnitude = i128::try_from(magnitude).map_err(|_| MoneyError::Overflow)?;
    let signed = if negative { -magnitude } else { magnitude };
    let minor = i64::try_from(signed).map_err(|_| MoneyError::Overflow)?;
    Ok(Money { minor, currency })
}

/// `l1.money.add`: adds two amounts of one currency.
pub fn add(left: Money, right: Money) -> Result<Money, MoneyError> {
    if left.currency != right.currency {
        return Err(MoneyError::CurrencyMismatch);
    }
    let minor = left
        .minor
        .checked_add(right.minor)
        .ok_or(MoneyError::Overflow)?;
    Ok(Money {
        minor,
        currency: left.currency,
    })
}

/// `l1.money.sub`: subtracts `right` from `left`, both of one currency.
pub fn sub(left: Money, right: Money) -> Result<Money, MoneyError> {
    if left.currency != right.currency {
        return Err(MoneyError::CurrencyMismatch);
    }
    let minor = left
        .minor
        .checked_sub(right.minor)
        .ok_or(MoneyError::Overflow)?;
    Ok(Money {
        minor,
        currency: left.currency,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str, code: &str) -> MoneyText {
        MoneyText {
            text: text.to_owned(),
            currency: code.to_owned(),
        }
    }

    fn minor_of(amount: &str, code: &str) -> Result<i64, MoneyError> {
        parse(&text(amount, code)).map(|money| money.minor)
    }

    #[test]
    fn parse_accepts_the_grammar() {
        assert_eq!(minor_of("12.34", "GBP"), Ok(1234));
        assert_eq!(minor_of("12.3", "GBP"), Ok(1230));
        assert_eq!(minor_of("12", "GBP"), Ok(1200));
        assert_eq!(minor_of("-12.34", "GBP"), Ok(-1234));
        assert_eq!(minor_of("007", "GBP"), Ok(700));
        assert_eq!(minor_of("0.05", "GBP"), Ok(5));
        assert_eq!(minor_of("12", "JPY"), Ok(12));
        assert_eq!(minor_of("1.234", "BHD"), Ok(1234));
        assert_eq!(minor_of("1.2345", "CLF"), Ok(12345));
    }

    #[test]
    fn parse_reads_minus_zero_as_zero() {
        assert_eq!(minor_of("-0", "GBP"), Ok(0));
        assert_eq!(minor_of("-0.00", "GBP"), Ok(0));
    }

    #[test]
    fn parse_refuses_text_outside_the_grammar() {
        for bad in [
            "", "-", "+5", " 5", "5 ", ".5", "5.", "1,000", "1e3", "1.2.3", "--1", "1-", "abc",
            "٥", "1.٥",
        ] {
            assert_eq!(
                minor_of(bad, "GBP"),
                Err(MoneyError::InvalidAmount),
                "text {bad:?}"
            );
        }
        assert_eq!(minor_of("5.", "JPY"), Err(MoneyError::InvalidAmount));
    }

    #[test]
    fn parse_refuses_a_fraction_longer_than_the_exponent() {
        assert_eq!(minor_of("12.345", "GBP"), Err(MoneyError::TooManyDecimals));
        assert_eq!(minor_of("12.340", "GBP"), Err(MoneyError::TooManyDecimals));
        assert_eq!(minor_of("1.5", "JPY"), Err(MoneyError::TooManyDecimals));
        assert_eq!(minor_of("1.0", "JPY"), Err(MoneyError::TooManyDecimals));
    }

    #[test]
    fn parse_checks_the_decimals_before_the_range() {
        assert_eq!(
            minor_of("99999999999999999999999999.999", "GBP"),
            Err(MoneyError::TooManyDecimals)
        );
    }

    #[test]
    fn parse_returns_overflow_outside_i64() {
        assert_eq!(minor_of("92233720368547758.07", "GBP"), Ok(i64::MAX));
        assert_eq!(
            minor_of("92233720368547758.08", "GBP"),
            Err(MoneyError::Overflow)
        );
        assert_eq!(minor_of("-92233720368547758.08", "GBP"), Ok(i64::MIN));
        assert_eq!(
            minor_of("-92233720368547758.09", "GBP"),
            Err(MoneyError::Overflow)
        );
        assert_eq!(
            minor_of("9223372036854775808", "JPY"),
            Err(MoneyError::Overflow)
        );
        let long = "9".repeat(200);
        assert_eq!(minor_of(&long, "GBP"), Err(MoneyError::Overflow));
    }

    #[test]
    fn parse_resolves_the_currency_first() {
        assert_eq!(minor_of("1.00", "ZZZ"), Err(MoneyError::UnknownCurrency));
        assert_eq!(
            minor_of("not an amount", "ZZZ"),
            Err(MoneyError::UnknownCurrency)
        );
    }

    #[test]
    fn add_and_sub_are_exact_at_the_limits_of_i64() {
        let gbp = currency("GBP").expect("GBP is compiled");
        let money = |minor: i64| Money {
            minor,
            currency: gbp,
        };
        let minor = |result: Result<Money, MoneyError>| result.map(|money| money.minor);
        assert_eq!(minor(sub(money(-1), money(i64::MIN))), Ok(i64::MAX));
        assert_eq!(
            minor(sub(money(0), money(i64::MIN))),
            Err(MoneyError::Overflow)
        );
        assert_eq!(minor(sub(money(i64::MIN), money(i64::MIN))), Ok(0));
        assert_eq!(
            minor(sub(money(i64::MAX), money(-1))),
            Err(MoneyError::Overflow)
        );
        assert_eq!(
            minor(sub(money(i64::MIN), money(1))),
            Err(MoneyError::Overflow)
        );
        assert_eq!(
            minor(add(money(i64::MIN), money(-1))),
            Err(MoneyError::Overflow)
        );
        assert_eq!(minor(add(money(i64::MAX), money(i64::MIN))), Ok(-1));
        assert_eq!(minor(add(money(i64::MIN), money(i64::MAX))), Ok(-1));
        assert_eq!(
            minor(add(money(i64::MAX), money(1))),
            Err(MoneyError::Overflow)
        );
    }

    #[test]
    fn money_serialises_its_minor_units_as_a_string() {
        let gbp = currency("GBP").expect("GBP is compiled");
        let json = serde_json::to_string(&Money {
            minor: 1234,
            currency: gbp,
        })
        .expect("serialises");
        assert_eq!(json, r#"{"minor":"1234","currency":"GBP"}"#);
        let json = serde_json::to_string(&Money {
            minor: i64::MIN,
            currency: gbp,
        })
        .expect("serialises");
        assert_eq!(json, r#"{"minor":"-9223372036854775808","currency":"GBP"}"#);
    }

    #[test]
    fn money_text_crosses_the_channel_as_two_strings() {
        let parsed: MoneyText =
            serde_json::from_str(r#"{"text":"12.34","currency":"GBP"}"#).expect("deserialises");
        assert_eq!(parsed, text("12.34", "GBP"));
        assert_eq!(
            serde_json::to_string(&parsed).expect("serialises"),
            r#"{"text":"12.34","currency":"GBP"}"#
        );
    }
}
