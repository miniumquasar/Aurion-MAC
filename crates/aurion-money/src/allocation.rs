//! Largest-remainder allocation.

use rust_decimal::Decimal;

use crate::amount::Money;
use crate::error::MoneyError;
use crate::wide::Wide;

fn greatest_common_divisor(mut left: u128, mut right: u128) -> u128 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

/// `l1.money.allocate`: splits `total` in proportion to `weights` so that
/// the parts sum to the total (INV-M05).
///
/// Each part is first truncated toward zero; the units that remain go one
/// each in descending remainder order, ties to the lowest index. A negative
/// total is allocated as its absolute value and the parts are negated.
///
/// A negative weight is `InvalidAmount`; an empty list, or weights that are
/// all zero, is `ZeroWeights`. All arithmetic is on whole numbers and is
/// exact. `Overflow` is returned only when the weights, written as whole
/// numbers of their finest decimal place, or their sum, pass 128 bits: a
/// 29-digit weight beside one with 28 decimal places, for example.
pub fn allocate(total: Money, weights: &[Decimal]) -> Result<Vec<Money>, MoneyError> {
    if weights
        .iter()
        .any(|weight| weight.is_sign_negative() && !weight.is_zero())
    {
        return Err(MoneyError::InvalidAmount);
    }
    if weights.iter().all(Decimal::is_zero) {
        return Err(MoneyError::ZeroWeights);
    }

    // The weights as whole numbers of one common unit: ten to the minus
    // `scale`, the finest scale among them.
    let scale = weights.iter().map(Decimal::scale).max().unwrap_or(0);
    let mut units = Vec::with_capacity(weights.len());
    for weight in weights {
        let step = 10_u128.pow(scale - weight.scale());
        let unit = weight
            .mantissa()
            .unsigned_abs()
            .checked_mul(step)
            .ok_or(MoneyError::Overflow)?;
        units.push(unit);
    }
    // Dividing every weight by their common divisor changes no share and
    // keeps the products below small. At least one weight is not zero, so
    // the divisor is not zero.
    let divisor = units
        .iter()
        .fold(0, |divisor, unit| greatest_common_divisor(divisor, *unit));
    for unit in &mut units {
        *unit /= divisor;
    }
    let unit_sum = units
        .iter()
        .try_fold(0_u128, |sum, unit| sum.checked_add(*unit))
        .ok_or(MoneyError::Overflow)?;

    // Each part truncated toward zero, and what its truncation cut off.
    let magnitude = u128::from(total.minor.unsigned_abs());
    let mut parts = Vec::with_capacity(units.len());
    let mut remainders = Vec::with_capacity(units.len());
    let mut assigned = 0_u128;
    for unit in &units {
        // The product can pass 128 bits; its quotient cannot pass the
        // total, because no weight is larger than the sum of the weights.
        let (part, remainder) = Wide::product(magnitude, *unit)
            .div_rem(unit_sum)
            .ok_or(MoneyError::Overflow)?;
        parts.push(part);
        remainders.push(remainder);
        assigned += part;
    }

    // The remaining units, fewer than there are parts with a remainder, go
    // one each in descending remainder order, ties to the lowest index.
    let remaining = usize::try_from(magnitude - assigned).map_err(|_| MoneyError::Overflow)?;
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|left, right| {
        remainders[*right]
            .cmp(&remainders[*left])
            .then(left.cmp(right))
    });
    for index in order.into_iter().take(remaining) {
        parts[index] += 1;
    }

    parts
        .into_iter()
        .map(|part| {
            let part = i128::try_from(part).map_err(|_| MoneyError::Overflow)?;
            let signed = if total.minor < 0 { -part } else { part };
            let minor = i64::try_from(signed).map_err(|_| MoneyError::Overflow)?;
            Ok(Money {
                minor,
                currency: total.currency,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::currency;

    fn parts(total: i64, weights: &[Decimal]) -> Result<Vec<i64>, MoneyError> {
        let gbp = currency("GBP").expect("GBP is compiled");
        allocate(
            Money {
                minor: total,
                currency: gbp,
            },
            weights,
        )
        .map(|parts| parts.iter().map(|part| part.minor).collect())
    }

    #[test]
    fn weights_with_decimal_places_are_exact() {
        // 0.5, 0.25, 0.25 of 101: exact shares 50.5, 25.25, 25.25.
        let weights = [Decimal::new(5, 1), Decimal::new(25, 2), Decimal::new(25, 2)];
        assert_eq!(parts(101, &weights), Ok(vec![51, 25, 25]));
    }

    #[test]
    fn a_tie_goes_to_the_lowest_index_whatever_the_weights() {
        // 2 over weights 1 and 3: shares 0.5 and 1.5, equal remainders.
        let weights = [Decimal::from(1), Decimal::from(3)];
        assert_eq!(parts(2, &weights), Ok(vec![1, 1]));
        assert_eq!(parts(-2, &weights), Ok(vec![-1, -1]));
        // The heavier part first changes nothing: the lower index wins.
        let weights = [Decimal::from(3), Decimal::from(1)];
        assert_eq!(parts(2, &weights), Ok(vec![2, 0]));
        // 3 over weights 1, 1, 2, 2: shares 0.5, 0.5, 1, 1.
        let weights = [
            Decimal::from(1),
            Decimal::from(1),
            Decimal::from(2),
            Decimal::from(2),
        ];
        assert_eq!(parts(3, &weights), Ok(vec![1, 0, 1, 1]));
    }

    #[test]
    fn a_negative_zero_weight_is_a_zero_weight() {
        let mut negative_zero = Decimal::new(0, 2);
        negative_zero.set_sign_negative(true);
        assert!(negative_zero.is_sign_negative() && negative_zero.is_zero());
        assert_eq!(
            parts(100, &[negative_zero, Decimal::from(1)]),
            Ok(vec![0, 100])
        );
        assert_eq!(parts(100, &[negative_zero]), Err(MoneyError::ZeroWeights));
    }

    #[test]
    fn full_precision_weights_allocate_large_totals() {
        // One third and two thirds as 28-place decimals, of one thousand
        // million pounds in pence: shares 33333333333.33... and
        // 66666666666.66...67; the unit left over goes to the larger
        // remainder.
        let third = Decimal::from_i128_with_scale(3_333_333_333_333_333_333_333_333_333, 28);
        let two_thirds = Decimal::from_i128_with_scale(6_666_666_666_666_666_666_666_666_667, 28);
        assert_eq!(
            parts(100_000_000_000, &[third, two_thirds]),
            Ok(vec![33_333_333_333, 66_666_666_667])
        );
        // The whole range of i64 with the same weights.
        assert_eq!(
            parts(i64::MAX, &[third, two_thirds]),
            Ok(vec![3_074_457_345_618_258_602, 6_148_914_691_236_517_205])
        );
        // Weights of very different scales.
        let weights = [
            Decimal::new(83_944, 5),
            Decimal::new(70_772, 2),
            Decimal::new(79_247, 26),
        ];
        let split = parts(-334_394_510_250_967_883, &weights).expect("the parts fit");
        assert_eq!(
            split.iter().map(|part| i128::from(*part)).sum::<i128>(),
            -334_394_510_250_967_883
        );
        assert_eq!(split[2], 0);
    }

    #[test]
    fn a_zero_total_gives_zero_parts() {
        let weights = [Decimal::from(1), Decimal::from(3)];
        assert_eq!(parts(0, &weights), Ok(vec![0, 0]));
    }

    #[test]
    fn a_zero_weight_gets_nothing_even_on_ties() {
        let weights = [
            Decimal::ZERO,
            Decimal::from(1),
            Decimal::ZERO,
            Decimal::from(1),
        ];
        assert_eq!(parts(3, &weights), Ok(vec![0, 2, 0, 1]));
    }

    #[test]
    fn the_extremes_of_i64_allocate_without_wrapping() {
        let weights = [Decimal::from(1), Decimal::from(1)];
        assert_eq!(
            parts(i64::MAX, &weights),
            Ok(vec![4_611_686_018_427_387_904, 4_611_686_018_427_387_903])
        );
        assert_eq!(
            parts(i64::MIN, &weights),
            Ok(vec![-4_611_686_018_427_387_904, -4_611_686_018_427_387_904])
        );
        assert_eq!(parts(i64::MIN, &[Decimal::from(7)]), Ok(vec![i64::MIN]));
    }

    #[test]
    fn a_negative_weight_is_refused_before_the_zero_check() {
        assert_eq!(
            parts(100, &[Decimal::from(-1)]),
            Err(MoneyError::InvalidAmount)
        );
        assert_eq!(
            parts(100, &[Decimal::ZERO, Decimal::new(-1, 3)]),
            Err(MoneyError::InvalidAmount)
        );
    }

    #[test]
    fn weights_too_wide_for_exact_arithmetic_return_overflow() {
        let widest = Decimal::MAX;
        let finest = Decimal::from_i128_with_scale(1, 28);
        assert_eq!(parts(100, &[widest, finest]), Err(MoneyError::Overflow));
    }
}
