//! Multiplication by a `Decimal` and explicit rounding back to `Money`.

use std::cmp::Ordering;

use rust_decimal::{Decimal, RoundingStrategy};

use crate::amount::Money;
use crate::error::MoneyError;
use crate::table::CurrencyCode;
use crate::wide::Wide;

/// The largest mantissa a `Decimal` holds: 2^96 - 1.
const MAX_MANTISSA: u128 = 79_228_162_514_264_337_593_543_950_335;

/// The exact product of [`mul`], in minor units. It becomes [`Money`] only
/// through [`round`], which takes its mode and unit explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UnroundedAmount {
    amount: Decimal,
    currency: CurrencyCode,
}

impl UnroundedAmount {
    /// The exact amount, in minor units of [`UnroundedAmount::currency`].
    pub fn amount(&self) -> Decimal {
        self.amount
    }

    /// The currency of the amount.
    pub fn currency(&self) -> CurrencyCode {
        self.currency
    }
}

/// The direction of a rounding. It has no default: every call names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoundingMode {
    /// Nearest; a midpoint goes away from zero.
    HalfUp,
    /// Nearest; a midpoint goes to the even neighbour.
    HalfEven,
    /// Toward zero.
    Down,
    /// Away from zero.
    Up,
    /// Toward negative infinity.
    Floor,
    /// Toward positive infinity.
    Ceiling,
}

/// The unit a rounding stops at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoundingUnit {
    /// A whole minor unit.
    MinorUnit,
    /// A whole currency unit; the result is still `Money` in minor units, a
    /// multiple of ten to the currency's exponent.
    WholeUnit,
}

/// `l1.money.mul`: the exact product of an amount and a `Decimal`. Nothing
/// is rounded here; a product that cannot be held exactly is `Overflow`.
///
/// The mantissas are multiplied as integers, so no digit is dropped, and
/// the factor's scale is kept unless the product only fits with trailing
/// zeros removed. `Decimal`'s own multiplication is not used: it rounds a
/// product that needs more than 96 bits instead of refusing it.
///
/// A `Decimal` holds 28 to 29 significant digits. A product with more, such
/// as 24 x 0.3333333333333333333333333333, has no exact form and is
/// `Overflow`.
pub fn mul(amount: Money, factor: Decimal) -> Result<UnroundedAmount, MoneyError> {
    let negative = (amount.minor < 0) != (factor.mantissa() < 0);
    let mut exact = Wide::product(
        u128::from(amount.minor.unsigned_abs()),
        factor.mantissa().unsigned_abs(),
    );
    let mut scale = factor.scale();
    // A product too wide for the factor's scale is still exact at a lower
    // scale when it ends in zeros: dropping a trailing zero loses nothing.
    // Only as many zeros go as are needed, and none is ever rounded away.
    let magnitude = loop {
        if let Some(magnitude) = exact.narrow().filter(|value| *value <= MAX_MANTISSA) {
            break magnitude;
        }
        let (tenth, last_digit) = exact.div_rem_ten();
        if scale == 0 || last_digit != 0 {
            return Err(MoneyError::Overflow);
        }
        exact = tenth;
        scale -= 1;
    };
    let magnitude = i128::try_from(magnitude).map_err(|_| MoneyError::Overflow)?;
    let signed = if negative { -magnitude } else { magnitude };
    let product =
        Decimal::try_from_i128_with_scale(signed, scale).map_err(|_| MoneyError::Overflow)?;
    Ok(UnroundedAmount {
        amount: product,
        currency: amount.currency,
    })
}

/// The `rust_decimal` strategy of each mode (05_ARCHITECTURE.md section 2).
fn strategy_of(mode: RoundingMode) -> RoundingStrategy {
    match mode {
        RoundingMode::HalfUp => RoundingStrategy::MidpointAwayFromZero,
        RoundingMode::HalfEven => RoundingStrategy::MidpointNearestEven,
        RoundingMode::Down => RoundingStrategy::ToZero,
        RoundingMode::Up => RoundingStrategy::AwayFromZero,
        RoundingMode::Floor => RoundingStrategy::ToNegativeInfinity,
        RoundingMode::Ceiling => RoundingStrategy::ToPositiveInfinity,
    }
}

/// The value of a `Decimal` that holds a whole number.
fn whole_number(value: Decimal) -> i128 {
    value.mantissa() / 10_i128.pow(value.scale())
}

/// `amount` divided by ten to the `exponent`, reduced to one decimal place.
///
/// A `Decimal` cannot always hold the quotient itself: an amount with 28
/// decimal places divided by 10^4 needs 32. The division is therefore done
/// on the integer mantissa, where it is exact, and the result keeps exactly
/// what a rounding to a whole number looks at: the whole part with its
/// sign, and whether the part cut off is nothing (`.0`), below half (`.1`),
/// exactly half (`.5`) or above half (`.9`).
fn in_whole_units(amount: Decimal, exponent: u32) -> Result<Decimal, MoneyError> {
    let divisor = 10_i128.pow(amount.scale() + exponent);
    let mantissa = amount.mantissa();
    let whole = mantissa / divisor;
    let rest = mantissa % divisor;
    let tenth = if rest == 0 {
        0
    } else {
        match (rest.abs() * 2).cmp(&divisor) {
            Ordering::Less => 1,
            Ordering::Equal => 5,
            Ordering::Greater => 9,
        }
    };
    let signed_tenth = if mantissa < 0 { -tenth } else { tenth };
    // A whole part too wide for this is far outside `i64` as well.
    let reduced = whole
        .checked_mul(10)
        .and_then(|tens| tens.checked_add(signed_tenth))
        .ok_or(MoneyError::Overflow)?;
    Decimal::try_from_i128_with_scale(reduced, 1).map_err(|_| MoneyError::Overflow)
}

/// `l1.money.round`: rounds an exact product to `Money` in the direction of
/// `mode`, at `unit`. A result outside `i64` is `Overflow`.
pub fn round(
    amount: UnroundedAmount,
    mode: RoundingMode,
    unit: RoundingUnit,
) -> Result<Money, MoneyError> {
    let strategy = strategy_of(mode);
    let exponent = u32::from(amount.currency.exponent());
    let minor = match unit {
        RoundingUnit::WholeUnit if exponent > 0 => {
            let units = in_whole_units(amount.amount, exponent)?;
            whole_number(units.round_dp_with_strategy(0, strategy))
                .checked_mul(10_i128.pow(exponent))
                .ok_or(MoneyError::Overflow)?
        }
        // For exponent 0 a whole unit is a minor unit.
        RoundingUnit::WholeUnit | RoundingUnit::MinorUnit => {
            whole_number(amount.amount.round_dp_with_strategy(0, strategy))
        }
    };
    let minor = i64::try_from(minor).map_err(|_| MoneyError::Overflow)?;
    Ok(Money {
        minor,
        currency: amount.currency,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::currency;

    const MODES: [RoundingMode; 6] = [
        RoundingMode::HalfUp,
        RoundingMode::HalfEven,
        RoundingMode::Down,
        RoundingMode::Up,
        RoundingMode::Floor,
        RoundingMode::Ceiling,
    ];

    fn rounded(
        minor: i64,
        code: &str,
        factor: Decimal,
        mode: RoundingMode,
        unit: RoundingUnit,
    ) -> i64 {
        let currency = currency(code).expect("compiled code");
        let product = mul(Money { minor, currency }, factor).expect("product fits");
        round(product, mode, unit)
            .expect("rounded amount fits")
            .minor
    }

    #[test]
    fn mul_keeps_every_digit_of_the_product() {
        let gbp = currency("GBP").expect("GBP is compiled");
        let product = mul(
            Money {
                minor: 1005,
                currency: gbp,
            },
            Decimal::new(5, 1),
        )
        .expect("fits");
        assert_eq!(product.amount(), Decimal::new(5025, 1));
        assert_eq!(product.amount().scale(), 1);
        assert_eq!(product.currency(), gbp);
        let third = Decimal::new(3_333_333_333_333_333, 16);
        let product = mul(
            Money {
                minor: 7,
                currency: gbp,
            },
            third,
        )
        .expect("fits");
        assert_eq!(product.amount().mantissa(), 23_333_333_333_333_331);
        assert_eq!(product.amount().scale(), 16);
    }

    #[test]
    fn mul_keeps_a_product_that_fits_once_trailing_zeros_are_dropped() {
        let gbp = currency("GBP").expect("GBP is compiled");
        // 100 x 1.0000000000000000000000000000 is 100: its 31 digits do not
        // fit at 28 decimal places, and at 26 it is exact.
        let one = Decimal::from_i128_with_scale(10_000_000_000_000_000_000_000_000_000, 28);
        let product = mul(
            Money {
                minor: 100,
                currency: gbp,
            },
            one,
        )
        .expect("100 fits");
        assert_eq!(product.amount(), Decimal::from(100));
        assert_eq!(product.amount().scale(), 26);
        // Only as many zeros go as are needed.
        let product = mul(
            Money {
                minor: -7,
                currency: gbp,
            },
            one,
        )
        .expect("-7 fits");
        assert_eq!(product.amount(), Decimal::from(-7));
        assert_eq!(product.amount().scale(), 28);
        // The mantissas multiply to 10^46, far outside 128 bits; the value
        // is 10^18 and fits at 10 decimal places.
        let product = mul(
            Money {
                minor: 1_000_000_000_000_000_000,
                currency: gbp,
            },
            one,
        )
        .expect("10^18 fits");
        assert_eq!(
            product.amount(),
            Decimal::from(1_000_000_000_000_000_000_i64)
        );
        assert_eq!(product.amount().scale(), 10);
        // A product that fits keeps the scale of its factor: 4 x 2.50.
        let product = mul(
            Money {
                minor: 4,
                currency: gbp,
            },
            Decimal::new(250, 2),
        )
        .expect("fits");
        assert_eq!(product.amount().mantissa(), 1000);
        assert_eq!(product.amount().scale(), 2);
    }

    #[test]
    fn mul_accepts_the_largest_mantissa_a_decimal_holds() {
        // 2^96 - 1 is the largest mantissa; it is a product like any other.
        const LARGEST: i128 = 79_228_162_514_264_337_593_543_950_335;
        let gbp = currency("GBP").expect("GBP is compiled");
        let money = |minor: i64| Money {
            minor,
            currency: gbp,
        };
        let product =
            mul(money(1), Decimal::from_i128_with_scale(LARGEST, 3)).expect("the limit fits");
        assert_eq!(product.amount().mantissa(), LARGEST);
        assert_eq!(product.amount().scale(), 3);
        // Ten times it at one decimal place: one zero goes, and it fits.
        let product =
            mul(money(-10), Decimal::from_i128_with_scale(LARGEST, 1)).expect("the limit fits");
        assert_eq!(product.amount().mantissa(), -LARGEST);
        assert_eq!(product.amount().scale(), 0);
        // One more than the limit does not fit.
        assert_eq!(
            mul(money(2), Decimal::from_i128_with_scale(LARGEST, 0)),
            Err(MoneyError::Overflow)
        );
    }

    #[test]
    fn mul_refuses_a_product_with_more_digits_than_a_decimal_holds() {
        // 24 x 0.3333333333333333333333333333 is 7.9999999999999999999999999992:
        // 29 significant digits with no trailing zero. Nothing is rounded
        // inside mul, so this is Overflow.
        let gbp = currency("GBP").expect("GBP is compiled");
        let third = Decimal::from_i128_with_scale(3_333_333_333_333_333_333_333_333_333, 28);
        assert_eq!(
            mul(
                Money {
                    minor: 24,
                    currency: gbp
                },
                third
            ),
            Err(MoneyError::Overflow)
        );
        assert!(
            mul(
                Money {
                    minor: 23,
                    currency: gbp
                },
                third
            )
            .is_ok()
        );
    }

    #[test]
    fn mul_returns_overflow_when_the_exact_product_does_not_fit() {
        let gbp = currency("GBP").expect("GBP is compiled");
        let wide = Decimal::from_i128_with_scale(3_333_333_333_333_333_333_333_333_333, 28);
        assert_eq!(
            mul(
                Money {
                    minor: i64::MAX,
                    currency: gbp
                },
                wide
            ),
            Err(MoneyError::Overflow)
        );
    }

    #[test]
    fn whole_unit_rounds_to_a_multiple_of_the_currency_unit() {
        let one = Decimal::ONE;
        let unit = RoundingUnit::WholeUnit;
        // 125.50 GBP and 124.50 GBP: midpoints between whole pounds.
        assert_eq!(
            rounded(12550, "GBP", one, RoundingMode::HalfUp, unit),
            12600
        );
        assert_eq!(
            rounded(12550, "GBP", one, RoundingMode::HalfEven, unit),
            12600
        );
        assert_eq!(
            rounded(12450, "GBP", one, RoundingMode::HalfUp, unit),
            12500
        );
        assert_eq!(
            rounded(12450, "GBP", one, RoundingMode::HalfEven, unit),
            12400
        );
        assert_eq!(
            rounded(-12450, "GBP", one, RoundingMode::HalfUp, unit),
            -12500
        );
        assert_eq!(
            rounded(-12450, "GBP", one, RoundingMode::HalfEven, unit),
            -12400
        );
        // 5.025 GBP: every directed mode.
        let half = Decimal::new(5, 1);
        assert_eq!(rounded(1005, "GBP", half, RoundingMode::Down, unit), 500);
        assert_eq!(rounded(1005, "GBP", half, RoundingMode::Up, unit), 600);
        assert_eq!(rounded(1005, "GBP", half, RoundingMode::Floor, unit), 500);
        assert_eq!(rounded(1005, "GBP", half, RoundingMode::Ceiling, unit), 600);
        assert_eq!(rounded(-1005, "GBP", half, RoundingMode::Down, unit), -500);
        assert_eq!(rounded(-1005, "GBP", half, RoundingMode::Up, unit), -600);
        assert_eq!(rounded(-1005, "GBP", half, RoundingMode::Floor, unit), -600);
        assert_eq!(
            rounded(-1005, "GBP", half, RoundingMode::Ceiling, unit),
            -500
        );
        // Exponents 3 and 4.
        assert_eq!(
            rounded(1500, "BHD", one, RoundingMode::HalfEven, unit),
            2000
        );
        assert_eq!(
            rounded(2500, "BHD", one, RoundingMode::HalfEven, unit),
            2000
        );
        assert_eq!(
            rounded(15000, "CLF", one, RoundingMode::HalfUp, unit),
            20000
        );
    }

    #[test]
    fn whole_unit_sees_a_remainder_far_below_the_unit() {
        let gbp = currency("GBP").expect("GBP is compiled");
        let unit = RoundingUnit::WholeUnit;
        let minor_of = |product: UnroundedAmount, mode: RoundingMode| {
            round(product, mode, unit).map(|money| money.minor)
        };
        // 1.0000000000000000000000000001 minor units of GBP: a hair above
        // nothing, far below half a pound. All 28 decimal places count.
        let just_above_one =
            Decimal::from_i128_with_scale(10_000_000_000_000_000_000_000_000_001, 28);
        let product = mul(
            Money {
                minor: 1,
                currency: gbp,
            },
            just_above_one,
        )
        .expect("fits");
        assert_eq!(minor_of(product, RoundingMode::Ceiling), Ok(100));
        assert_eq!(minor_of(product, RoundingMode::Up), Ok(100));
        assert_eq!(minor_of(product, RoundingMode::Floor), Ok(0));
        assert_eq!(minor_of(product, RoundingMode::Down), Ok(0));
        assert_eq!(minor_of(product, RoundingMode::HalfUp), Ok(0));
        assert_eq!(minor_of(product, RoundingMode::HalfEven), Ok(0));
        // 50.000000000000000000000000001 minor units: a hair above the
        // midpoint between no pound and one pound.
        let above_half = Decimal::from_i128_with_scale(50_000_000_000_000_000_000_000_000_001, 27);
        let product = mul(
            Money {
                minor: 1,
                currency: gbp,
            },
            above_half,
        )
        .expect("fits");
        assert_eq!(minor_of(product, RoundingMode::HalfEven), Ok(100));
        assert_eq!(minor_of(product, RoundingMode::HalfUp), Ok(100));
        assert_eq!(minor_of(product, RoundingMode::Down), Ok(0));
        assert_eq!(minor_of(product, RoundingMode::Floor), Ok(0));
        assert_eq!(minor_of(product, RoundingMode::Ceiling), Ok(100));
        // The same amounts below zero.
        let product = mul(
            Money {
                minor: -1,
                currency: gbp,
            },
            above_half,
        )
        .expect("fits");
        assert_eq!(minor_of(product, RoundingMode::HalfEven), Ok(-100));
        assert_eq!(minor_of(product, RoundingMode::HalfUp), Ok(-100));
        assert_eq!(minor_of(product, RoundingMode::Down), Ok(0));
        assert_eq!(minor_of(product, RoundingMode::Floor), Ok(-100));
        assert_eq!(minor_of(product, RoundingMode::Ceiling), Ok(0));
        // Exactly 50 minor units is the midpoint itself.
        let product = mul(
            Money {
                minor: 50,
                currency: gbp,
            },
            Decimal::ONE,
        )
        .expect("fits");
        assert_eq!(minor_of(product, RoundingMode::HalfEven), Ok(0));
        assert_eq!(minor_of(product, RoundingMode::HalfUp), Ok(100));
    }

    #[test]
    fn the_two_units_are_the_same_for_exponent_zero() {
        let factor = Decimal::new(15, 1);
        for mode in MODES {
            for minor in [-3, -1, 1, 3, 5] {
                assert_eq!(
                    rounded(minor, "JPY", factor, mode, RoundingUnit::WholeUnit),
                    rounded(minor, "JPY", factor, mode, RoundingUnit::MinorUnit),
                    "{minor} JPY x 1.5, {mode:?}"
                );
            }
        }
    }

    #[test]
    fn round_returns_overflow_outside_i64() {
        let gbp = currency("GBP").expect("GBP is compiled");
        let product = mul(
            Money {
                minor: i64::MAX,
                currency: gbp,
            },
            Decimal::from(2),
        )
        .expect("fits");
        for mode in MODES {
            assert_eq!(
                round(product, mode, RoundingUnit::MinorUnit),
                Err(MoneyError::Overflow)
            );
            assert_eq!(
                round(product, mode, RoundingUnit::WholeUnit),
                Err(MoneyError::Overflow)
            );
        }
        // 92233720368547758.07 GBP rounds up to a whole pound outside i64.
        let product = mul(
            Money {
                minor: i64::MAX,
                currency: gbp,
            },
            Decimal::ONE,
        )
        .expect("fits");
        assert_eq!(
            round(product, RoundingMode::Up, RoundingUnit::WholeUnit),
            Err(MoneyError::Overflow)
        );
        assert_eq!(
            round(product, RoundingMode::Down, RoundingUnit::WholeUnit).map(|m| m.minor),
            Ok(9_223_372_036_854_775_800)
        );
    }
}
