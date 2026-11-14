//! Check functions of INV-M02 to INV-M06 (07_INVARIANTS.md section 4).
//!
//! `aurion-cli selfcheck` binds each of these invariant ids to one function
//! here and runs it; `cargo test` runs them too, beside the property tests
//! of `tests/properties.rs`. A check returns the first difference it finds
//! as its cause.

use std::fmt::Debug;

use crate::{
    CurrencyCode, Decimal, Money, MoneyError, MoneyText, RoundingMode, RoundingUnit, add, allocate,
    currency, mul, parse, round, sub, table_edition,
};

/// The result of one check: `Ok`, or the cause of the failure.
pub type CheckResult = Result<(), String>;

/// The eleven codes compiled at S00 with their minor-unit exponents.
const COMPILED: [(&str, u8); 11] = [
    ("GBP", 2),
    ("USD", 2),
    ("EUR", 2),
    ("AED", 2),
    ("INR", 2),
    ("BDT", 2),
    ("JPY", 0),
    ("KWD", 3),
    ("BHD", 3),
    ("CLF", 4),
    ("UYW", 4),
];

fn expect<T: PartialEq + Debug>(what: &str, got: T, want: T) -> CheckResult {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: expected {want:?}, got {got:?}"))
    }
}

fn code(alpha3: &str) -> Result<CurrencyCode, String> {
    currency(alpha3).map_err(|error| format!("currency {alpha3}: {error}"))
}

fn money(minor: i64, currency: CurrencyCode) -> Money {
    Money { minor, currency }
}

fn text(text: &str, alpha3: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: alpha3.to_owned(),
    }
}

/// INV-M02 money_add_requires_same_currency.
pub fn inv_m02() -> CheckResult {
    let gbp = code("GBP")?;
    let usd = code("USD")?;
    let thousand = money(1000, gbp);
    let quarter = money(250, gbp);
    let dollars = money(1000, usd);
    expect(
        "1000 GBP + 250 GBP",
        add(thousand, quarter),
        Ok(money(1250, gbp)),
    )?;
    expect(
        "1000 GBP - 250 GBP",
        sub(thousand, quarter),
        Ok(money(750, gbp)),
    )?;
    let mismatch = Err(MoneyError::CurrencyMismatch);
    expect("1000 GBP + 1000 USD", add(thousand, dollars), mismatch)?;
    expect("1000 USD + 1000 GBP", add(dollars, thousand), mismatch)?;
    expect("1000 GBP - 1000 USD", sub(thousand, dollars), mismatch)?;
    expect("1000 USD - 1000 GBP", sub(dollars, thousand), mismatch)?;
    Ok(())
}

/// INV-M03 minor_units_follow_iso4217.
pub fn inv_m03() -> CheckResult {
    for (alpha3, exponent) in [("JPY", 0), ("GBP", 2), ("BHD", 3), ("CLF", 4)] {
        expect(
            &format!("exponent of {alpha3}"),
            code(alpha3)?.exponent(),
            exponent,
        )?;
    }
    expect(
        "currency ZZZ",
        currency("ZZZ"),
        Err(MoneyError::UnknownCurrency),
    )?;

    // The table holds exactly the eleven compiled codes.
    for (alpha3, exponent) in COMPILED {
        let resolved = code(alpha3)?;
        expect(&format!("alpha3 of {alpha3}"), resolved.alpha3(), alpha3)?;
        expect(
            &format!("exponent of {alpha3}"),
            resolved.exponent(),
            exponent,
        )?;
    }
    let mut resolved = 0;
    for first in b'A'..=b'Z' {
        for second in b'A'..=b'Z' {
            for third in b'A'..=b'Z' {
                let letters = [first, second, third];
                let candidate = std::str::from_utf8(&letters)
                    .map_err(|error| format!("building a candidate code: {error}"))?;
                if currency(candidate).is_ok() {
                    resolved += 1;
                }
            }
        }
    }
    expect(
        "number of alpha-3 codes the table resolves",
        resolved,
        COMPILED.len(),
    )?;
    for outside in ["gbp", "GB", "GBPX", " GBP", ""] {
        expect(
            &format!("currency {outside:?}"),
            currency(outside),
            Err(MoneyError::UnknownCurrency),
        )?;
    }

    expect("table edition", table_edition(), "2026-09-17")?;

    let gbp = code("GBP")?;
    let jpy = code("JPY")?;
    expect(
        "parse 12.34 GBP",
        parse(&text("12.34", "GBP")),
        Ok(money(1234, gbp)),
    )?;
    expect(
        "parse 12.345 GBP",
        parse(&text("12.345", "GBP")),
        Err(MoneyError::TooManyDecimals),
    )?;
    expect(
        "parse 12 JPY",
        parse(&text("12", "JPY")),
        Ok(money(12, jpy)),
    )?;
    expect(
        "parse 1.5 JPY",
        parse(&text("1.5", "JPY")),
        Err(MoneyError::TooManyDecimals),
    )?;
    expect(
        "parse 1.00 ZZZ",
        parse(&text("1.00", "ZZZ")),
        Err(MoneyError::UnknownCurrency),
    )?;
    Ok(())
}

/// INV-M04 rounding_mode_is_explicit. The case "a `round` call with no mode
/// does not compile" is the `compile_fail` doctest of the crate root.
pub fn inv_m04() -> CheckResult {
    let gbp = code("GBP")?;
    let half = Decimal::new(5, 1);

    let product =
        mul(money(1005, gbp), half).map_err(|error| format!("1005 GBP x 0.5: {error}"))?;
    expect("1005 GBP x 0.5", product.amount(), Decimal::new(5025, 1))?;
    expect("currency of the product", product.currency(), gbp)?;
    let unit = RoundingUnit::MinorUnit;
    for (mode, want) in [
        (RoundingMode::HalfUp, 503),
        (RoundingMode::HalfEven, 502),
        (RoundingMode::Down, 502),
        (RoundingMode::Up, 503),
        (RoundingMode::Floor, 502),
        (RoundingMode::Ceiling, 503),
    ] {
        expect(
            &format!("502.5 rounded {mode:?}"),
            round(product, mode, unit),
            Ok(money(want, gbp)),
        )?;
    }

    // The modes are defined by direction and are symmetric below zero
    // (04_DOMAIN_MODEL.md section 9).
    let product =
        mul(money(-1005, gbp), half).map_err(|error| format!("-1005 GBP x 0.5: {error}"))?;
    for (mode, want) in [
        (RoundingMode::HalfUp, -503),
        (RoundingMode::HalfEven, -502),
        (RoundingMode::Down, -502),
        (RoundingMode::Up, -503),
        (RoundingMode::Floor, -503),
        (RoundingMode::Ceiling, -502),
    ] {
        expect(
            &format!("-502.5 rounded {mode:?}"),
            round(product, mode, unit),
            Ok(money(want, gbp)),
        )?;
    }
    let product = mul(money(-5024, gbp), Decimal::new(1, 1))
        .map_err(|error| format!("-5024 GBP x 0.1: {error}"))?;
    for (mode, want) in [
        (RoundingMode::HalfUp, -502),
        (RoundingMode::HalfEven, -502),
        (RoundingMode::Down, -502),
        (RoundingMode::Up, -503),
        (RoundingMode::Floor, -503),
        (RoundingMode::Ceiling, -502),
    ] {
        expect(
            &format!("-502.4 rounded {mode:?}"),
            round(product, mode, unit),
            Ok(money(want, gbp)),
        )?;
    }
    Ok(())
}

/// INV-M05 allocation_parts_sum_to_total.
pub fn inv_m05() -> CheckResult {
    let gbp = code("GBP")?;
    let weights = |values: &[i64]| -> Vec<Decimal> {
        values.iter().map(|value| Decimal::from(*value)).collect()
    };

    let cases: [(i64, &[i64], &[i64]); 4] = [
        (100, &[1, 1, 1], &[34, 33, 33]),
        (1000, &[1, 2, 4], &[143, 286, 571]),
        (101, &[0, 1, 1], &[0, 51, 50]),
        (-100, &[1, 1, 1], &[-34, -33, -33]),
    ];
    for (total, raw_weights, want) in cases {
        let what = format!("allocate({total}, {raw_weights:?})");
        let want: Vec<Money> = want.iter().map(|minor| money(*minor, gbp)).collect();
        let first = allocate(money(total, gbp), &weights(raw_weights));
        let second = allocate(money(total, gbp), &weights(raw_weights));
        expect(&what, first.clone(), Ok(want))?;
        expect(&format!("{what}, second run"), second, first.clone())?;
        let parts = first.map_err(|error| format!("{what}: {error}"))?;
        let sum: i128 = parts.iter().map(|part| i128::from(part.minor)).sum();
        expect(&format!("sum of {what}"), sum, i128::from(total))?;
    }

    let refusals: [(&[i64], MoneyError); 3] = [
        (&[1, -1], MoneyError::InvalidAmount),
        (&[], MoneyError::ZeroWeights),
        (&[0, 0], MoneyError::ZeroWeights),
    ];
    for (raw_weights, want) in refusals {
        let what = format!("allocate(100, {raw_weights:?})");
        for run in ["first run", "second run"] {
            expect(
                &format!("{what}, {run}"),
                allocate(money(100, gbp), &weights(raw_weights)),
                Err(want),
            )?;
        }
    }
    Ok(())
}

/// INV-M06 overflow_is_error_not_wrap.
pub fn inv_m06() -> CheckResult {
    let gbp = code("GBP")?;
    let overflow = Err(MoneyError::Overflow);
    let largest = money(i64::MAX, gbp);
    let smallest = money(i64::MIN, gbp);

    expect(
        "i64::MAX GBP + 1 GBP",
        add(largest, money(1, gbp)),
        overflow,
    )?;
    expect(
        "i64::MIN GBP - 1 GBP",
        sub(smallest, money(1, gbp)),
        overflow,
    )?;
    expect(
        "i64::MAX GBP x 2 rounded HalfUp",
        mul(largest, Decimal::from(2))
            .and_then(|product| round(product, RoundingMode::HalfUp, RoundingUnit::MinorUnit)),
        overflow,
    )?;
    expect(
        "parse 92233720368547758.08 GBP",
        parse(&text("92233720368547758.08", "GBP")),
        overflow,
    )?;
    expect(
        "parse 92233720368547758.07 GBP",
        parse(&text("92233720368547758.07", "GBP")),
        Ok(largest),
    )?;
    expect(
        "parse 9223372036854775808 JPY",
        parse(&text("9223372036854775808", "JPY")),
        overflow,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inv_m02_money_add_requires_same_currency() {
        assert_eq!(inv_m02(), Ok(()));
    }

    #[test]
    fn inv_m03_minor_units_follow_iso4217() {
        assert_eq!(inv_m03(), Ok(()));
    }

    #[test]
    fn inv_m04_rounding_mode_is_explicit() {
        assert_eq!(inv_m04(), Ok(()));
    }

    #[test]
    fn inv_m05_allocation_parts_sum_to_total() {
        assert_eq!(inv_m05(), Ok(()));
    }

    #[test]
    fn inv_m06_overflow_is_error_not_wrap() {
        assert_eq!(inv_m06(), Ok(()));
    }
}
