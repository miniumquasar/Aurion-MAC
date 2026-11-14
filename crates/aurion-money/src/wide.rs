//! Exact 256-bit intermediates.
//!
//! The product of two 128-bit values does not fit 128 bits. `mul` and
//! `allocate` need such products whole: refusing one that merely passes
//! through a wide intermediate would be a false `Overflow`.

/// The low 64 bits of a 128-bit value.
const LOW_HALF: u128 = (1 << 64) - 1;

/// An unsigned 256-bit value: `high * 2^128 + low`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wide {
    high: u128,
    low: u128,
}

impl Wide {
    /// The exact product of two 128-bit values.
    pub(crate) fn product(left: u128, right: u128) -> Wide {
        // Schoolbook multiplication on 64-bit halves. Each of the four
        // partial products fits 128 bits.
        let (left_high, left_low) = (left >> 64, left & LOW_HALF);
        let (right_high, right_low) = (right >> 64, right & LOW_HALF);
        let low_low = left_low * right_low;
        let low_high = left_low * right_high;
        let high_low = left_high * right_low;
        let high_high = left_high * right_high;

        // The middle column, in units of 2^64. Its sum can pass 128 bits;
        // each carry is then worth 2^64 in the high word.
        let (middle, first_carry) = low_high.overflowing_add(high_low);
        let (middle, second_carry) = middle.overflowing_add(low_low >> 64);
        let carries = (u128::from(first_carry) + u128::from(second_carry)) << 64;

        Wide {
            // The product is below 2^256, so this sum cannot pass 128 bits.
            high: high_high + (middle >> 64) + carries,
            low: (middle << 64) | (low_low & LOW_HALF),
        }
    }

    /// The value, when it fits 128 bits.
    pub(crate) fn narrow(self) -> Option<u128> {
        (self.high == 0).then_some(self.low)
    }

    /// Quotient and remainder by ten.
    pub(crate) fn div_rem_ten(self) -> (Wide, u8) {
        // Long division, one 64-bit digit at a time, from the top. The
        // running remainder stays below ten, so every step fits 128 bits.
        let digits = [
            self.high >> 64,
            self.high & LOW_HALF,
            self.low >> 64,
            self.low & LOW_HALF,
        ];
        let mut quotient = [0_u128; 4];
        let mut remainder = 0_u128;
        for (index, digit) in digits.into_iter().enumerate() {
            let current = (remainder << 64) | digit;
            quotient[index] = current / 10;
            remainder = current % 10;
        }
        let tenth = Wide {
            high: (quotient[0] << 64) | quotient[1],
            low: (quotient[2] << 64) | quotient[3],
        };
        // The remainder is below ten.
        (tenth, u8::try_from(remainder).unwrap_or(0))
    }

    /// Quotient and remainder by `divisor`. `None` when the divisor is zero
    /// or the quotient does not fit 128 bits.
    pub(crate) fn div_rem(self, divisor: u128) -> Option<(u128, u128)> {
        // The quotient fits 128 bits exactly when the high word is below
        // the divisor. That also rules out a zero divisor.
        if self.high >= divisor {
            return None;
        }
        // Binary long division over the low word. The remainder starts as
        // the high word and stays below the divisor after every step.
        let mut remainder = self.high;
        let mut quotient = 0_u128;
        for bit in (0..128).rev() {
            // Doubling the remainder can pass 128 bits; `carried` is the
            // bit that falls off. The true value is then at least 2^128,
            // above any divisor, and the wrapping subtraction is exact.
            let carried = remainder >> 127 == 1;
            remainder = (remainder << 1) | ((self.low >> bit) & 1);
            if carried || remainder >= divisor {
                remainder = remainder.wrapping_sub(divisor);
                quotient |= 1 << bit;
            }
        }
        Some((quotient, remainder))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: u128 = u128::MAX;

    /// `value` as `high * 2^128 + low`.
    fn wide(high: u128, low: u128) -> Wide {
        Wide { high, low }
    }

    #[test]
    fn a_product_that_fits_128_bits_is_the_plain_product() {
        for (left, right) in [
            (0, 0),
            (0, 7),
            (1, MAX),
            (12_345, 67_890),
            (1 << 64, (1 << 63) - 1),
        ] {
            assert_eq!(
                Wide::product(left, right),
                wide(0, left * right),
                "{left} x {right}"
            );
            assert_eq!(
                Wide::product(right, left),
                wide(0, left * right),
                "{right} x {left}"
            );
        }
    }

    #[test]
    fn a_wide_product_keeps_every_bit() {
        // (2^128 - 1)^2 = 2^256 - 2^129 + 1.
        assert_eq!(Wide::product(MAX, MAX), wide(MAX - 1, 1));
        // 2^127 * 2 = 2^128.
        assert_eq!(Wide::product(1 << 127, 2), wide(1, 0));
        // 2^64 * 2^64 = 2^128; (2^64 + 1)^2 = 2^128 + 2^65 + 1.
        assert_eq!(Wide::product(1 << 64, 1 << 64), wide(1, 0));
        assert_eq!(
            Wide::product((1 << 64) + 1, (1 << 64) + 1),
            wide(1, (1 << 65) + 1)
        );
        // 10^20 * 10^20 = 10^40, and 10^40 / 2^128 is 29 and a fraction, so
        // the high word is 29.
        let ten_to_20: u128 = 100_000_000_000_000_000_000;
        let product = Wide::product(ten_to_20, ten_to_20);
        assert_eq!(product.high, 29);
        // And dividing it back gives the factor again, exactly.
        assert_eq!(product.div_rem(ten_to_20), Some((ten_to_20, 0)));
    }

    #[test]
    fn a_carry_out_of_the_middle_column_reaches_the_high_word() {
        // (2^127 + 2^64 - 1) * ((2^63 + 1) * 2^64 + 2^64 - 1): the second
        // addition of the middle column passes 128 bits, the first does not.
        let left = (1 << 127) + (1 << 64) - 1;
        let right = (((1_u128 << 63) + 1) << 64) + (1 << 64) - 1;
        let expected = wide(
            85_070_591_730_234_615_893_513_767_968_506_380_288,
            340_282_366_920_938_463_408_034_375_210_639_556_609,
        );
        assert_eq!(Wide::product(left, right), expected);
        assert_eq!(Wide::product(right, left), expected);
    }

    #[test]
    fn narrowing_refuses_a_value_above_128_bits() {
        assert_eq!(wide(0, 5).narrow(), Some(5));
        assert_eq!(wide(0, MAX).narrow(), Some(MAX));
        assert_eq!(wide(1, 0).narrow(), None);
    }

    #[test]
    fn division_by_ten_is_exact() {
        assert_eq!(wide(0, 0).div_rem_ten(), (wide(0, 0), 0));
        assert_eq!(wide(0, 1_234_567).div_rem_ten(), (wide(0, 123_456), 7));
        // 2^128 = 34028236692093846346337460743176821145 * 10 + 6.
        assert_eq!(
            wide(1, 0).div_rem_ten(),
            (
                wide(0, 34_028_236_692_093_846_346_337_460_743_176_821_145),
                6
            )
        );
        // 10^40 / 10 = 10^39, and ten times the quotient plus the remainder
        // is the value again for a spread of wide values.
        for (left, right) in [(MAX, MAX), (MAX, 3), ((1 << 100) + 77, (1 << 90) + 13)] {
            let value = Wide::product(left, right);
            let (tenth, rest) = value.div_rem_ten();
            assert!(rest < 10);
            let back = Wide::product(10, tenth.low);
            let carried = tenth.high * 10 + back.high;
            let (low, carry) = back.low.overflowing_add(u128::from(rest));
            assert_eq!(
                wide(carried + u128::from(carry), low),
                value,
                "{left} x {right}"
            );
        }
    }

    #[test]
    fn division_gives_back_a_factor_of_a_product() {
        for (left, right) in [
            (MAX, MAX),
            (MAX, 1),
            (1, MAX),
            ((1 << 100) + 77, (1 << 90) + 13),
            (
                9_223_372_036_854_775_808,
                79_228_162_514_264_337_593_543_950_335,
            ),
        ] {
            assert_eq!(Wide::product(left, right).div_rem(right), Some((left, 0)));
            assert_eq!(Wide::product(left, right).div_rem(left), Some((right, 0)));
        }
    }

    #[test]
    fn division_agrees_with_128_bit_division_when_the_value_fits() {
        for (value, divisor) in [
            (0, 1),
            (7, 7),
            (1_000_003, 97),
            (MAX, 3),
            (MAX, MAX),
            (MAX - 1, MAX),
        ] {
            assert_eq!(
                wide(0, value).div_rem(divisor),
                Some((value / divisor, value % divisor)),
                "{value} / {divisor}"
            );
        }
    }

    #[test]
    fn division_handles_a_remainder_above_127_bits() {
        // (2^128 - 1) * (2^128 - 2) + (2^128 - 3), divided by 2^128 - 1.
        let divisor = MAX;
        let product = Wide::product(MAX, MAX - 1);
        let (low, carry) = product.low.overflowing_add(MAX - 3);
        let value = wide(product.high + u128::from(carry), low);
        assert_eq!(value.div_rem(divisor), Some((MAX - 1, MAX - 3)));
    }

    #[test]
    fn division_refuses_a_zero_divisor_and_a_quotient_above_128_bits() {
        assert_eq!(wide(0, 5).div_rem(0), None);
        assert_eq!(wide(1, 0).div_rem(1), None);
        assert_eq!(wide(5, 0).div_rem(5), None);
        // 5 * 2^128 - 1 is the largest value whose quotient by 5 still fits.
        assert_eq!(wide(4, MAX).div_rem(5), Some((MAX, 4)));
    }
}
