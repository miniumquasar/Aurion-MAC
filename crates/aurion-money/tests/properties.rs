//! Property tests of INV-M02 to INV-M06.
//!
//! The fixed cases of each invariant are the check functions of
//! `aurion_money::invariant_checks`; these properties run the same rules
//! over generated inputs. Every expected value is worked out here, by a
//! routine built differently from the one in the crate under test.
#![forbid(unsafe_code)]
#![deny(clippy::float_arithmetic)]

use std::cmp::Ordering;

use aurion_money::{
    CurrencyCode, Decimal, Money, MoneyError, MoneyText, RoundingMode, RoundingUnit, add, allocate,
    currency, mul, parse, round, sub,
};
use proptest::prelude::*;

const CODES: [&str; 11] = [
    "GBP", "USD", "EUR", "AED", "INR", "BDT", "JPY", "KWD", "BHD", "CLF", "UYW",
];

const MODES: [RoundingMode; 6] = [
    RoundingMode::HalfUp,
    RoundingMode::HalfEven,
    RoundingMode::Down,
    RoundingMode::Up,
    RoundingMode::Floor,
    RoundingMode::Ceiling,
];

const UNITS: [RoundingUnit; 2] = [RoundingUnit::MinorUnit, RoundingUnit::WholeUnit];

/// The largest mantissa a `Decimal` holds: 2^96 - 1.
const MAX_MANTISSA: i128 = 79_228_162_514_264_337_593_543_950_335;

/// Factors that put many products exactly on a midpoint.
const MIDPOINT_FACTORS: [(i64, u32); 9] = [
    (5, 1),
    (15, 1),
    (25, 1),
    (25, 2),
    (5, 2),
    (5, 3),
    (5, 4),
    (50, 0),
    (500, 0),
];

/// A failing case is reported by the test run; nothing is written to disk.
fn config() -> ProptestConfig {
    ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn any_currency() -> impl Strategy<Value = CurrencyCode> {
    prop::sample::select(CODES.to_vec())
        .prop_map(|alpha3| currency(alpha3).expect("a compiled code"))
}

fn any_mode() -> impl Strategy<Value = RoundingMode> {
    prop::sample::select(MODES.to_vec())
}

fn any_unit() -> impl Strategy<Value = RoundingUnit> {
    prop::sample::select(UNITS.to_vec())
}

/// Any count of minor units, with the limits of `i64` and the values
/// around zero drawn often.
fn any_minor() -> impl Strategy<Value = i64> {
    prop_oneof![
        6 => any::<i64>(),
        1 => Just(i64::MIN),
        1 => Just(i64::MAX),
        1 => -2_i64..=2_i64,
        1 => (i64::MAX - 2)..=i64::MAX,
        1 => i64::MIN..=(i64::MIN + 2),
    ]
}

/// An amount and a factor. Half of the factors end in zeros, so that their
/// products are wider than they need to be.
fn any_product() -> impl Strategy<Value = (i64, i64, u32)> {
    let padded = (-1_000_000_i64..=1_000_000_i64, 0_u32..=12)
        .prop_map(|(digits, zeros)| digits * 10_i64.pow(zeros));
    prop_oneof![
        (any_minor(), any::<i64>(), 0_u32..=28),
        (any_minor(), padded, 0_u32..=28),
    ]
}

/// An amount and a factor whose exact product always fits a `Decimal`.
fn fitting_product() -> impl Strategy<Value = (i64, i128, u32)> {
    let narrow = -4_000_000_000_i64..=4_000_000_000_i64;
    let wide = -(1_i128 << 80)..=(1_i128 << 80);
    prop_oneof![
        (
            any::<i64>(),
            narrow.clone().prop_map(i128::from),
            0_u32..=28
        ),
        (
            narrow.clone(),
            any::<i64>().prop_map(i128::from),
            0_u32..=28
        ),
        (-1000_i64..=1000_i64, wide, 0_u32..=28),
        (narrow.clone(), narrow.prop_map(i128::from), 0_u32..=6),
    ]
}

/// Text that is often a valid amount and often just misses the grammar.
fn amount_like_text() -> impl Strategy<Value = String> {
    prop_oneof![
        "-?[0-9]{1,22}(\\.[0-9]{0,6})?",
        "[-+]?[0-9]{0,3}[.,]?[0-9]{0,5}",
        "[-+0-9., eE]{0,12}",
        ".{0,8}",
    ]
}

/// Rounds `numerator / denominator` to an integer by the rule of `mode`.
/// `denominator` is positive.
fn reference_round(numerator: i128, denominator: i128, mode: RoundingMode) -> i128 {
    let floor = numerator.div_euclid(denominator);
    let remainder = numerator.rem_euclid(denominator);
    if remainder == 0 {
        return floor;
    }
    let ceiling = floor + 1;
    let toward_zero = if numerator >= 0 { floor } else { ceiling };
    let away_from_zero = if numerator >= 0 { ceiling } else { floor };
    let nearest = |midpoint: i128| match (2 * remainder).cmp(&denominator) {
        Ordering::Less => floor,
        Ordering::Greater => ceiling,
        Ordering::Equal => midpoint,
    };
    match mode {
        RoundingMode::Floor => floor,
        RoundingMode::Ceiling => ceiling,
        RoundingMode::Down => toward_zero,
        RoundingMode::Up => away_from_zero,
        RoundingMode::HalfUp => nearest(away_from_zero),
        RoundingMode::HalfEven => nearest(if floor % 2 == 0 { floor } else { ceiling }),
    }
}

/// What `l1.money.parse` must return for `text`: the grammar
/// `-?[0-9]+(\.[0-9]+)?` read one character at a time by a state machine,
/// then the decimal places and the range.
fn reference_parse(text: &str, exponent: u8) -> Result<i64, MoneyError> {
    #[derive(Clone, Copy)]
    enum State {
        Start,
        Sign,
        Whole,
        Point,
        Fraction,
    }
    let mut state = State::Start;
    let mut negative = false;
    let mut digits = String::new();
    let mut places = 0_usize;
    for character in text.chars() {
        state = match (state, character) {
            (State::Start, '-') => {
                negative = true;
                State::Sign
            }
            (State::Start | State::Sign | State::Whole, '0'..='9') => {
                digits.push(character);
                State::Whole
            }
            (State::Whole, '.') => State::Point,
            (State::Point | State::Fraction, '0'..='9') => {
                digits.push(character);
                places += 1;
                State::Fraction
            }
            _ => return Err(MoneyError::InvalidAmount),
        };
    }
    if !matches!(state, State::Whole | State::Fraction) {
        return Err(MoneyError::InvalidAmount);
    }
    if places > usize::from(exponent) {
        return Err(MoneyError::TooManyDecimals);
    }
    digits.push_str(&"0".repeat(usize::from(exponent) - places));
    let significant = digits.trim_start_matches('0');
    if significant.len() > 19 {
        return Err(MoneyError::Overflow);
    }
    let magnitude: i128 = if significant.is_empty() {
        0
    } else {
        significant.parse().expect("at most nineteen digits")
    };
    let signed = if negative { -magnitude } else { magnitude };
    i64::try_from(signed).map_err(|_| MoneyError::Overflow)
}

/// The one text form of `minor` that carries every decimal place.
fn canonical_text(minor: i64, exponent: u8) -> String {
    let magnitude = minor.unsigned_abs();
    let unit = 10_u64.pow(u32::from(exponent));
    let mut text = String::new();
    if minor < 0 {
        text.push('-');
    }
    text.push_str(&(magnitude / unit).to_string());
    if exponent > 0 {
        let fraction = (magnitude % unit).to_string();
        text.push('.');
        text.push_str(&"0".repeat(usize::from(exponent) - fraction.len()));
        text.push_str(&fraction);
    }
    text
}

fn expected_round(
    exact: i128,
    scale: u32,
    code: CurrencyCode,
    mode: RoundingMode,
    unit: RoundingUnit,
) -> Result<Money, MoneyError> {
    let shift = match unit {
        RoundingUnit::MinorUnit => 0,
        RoundingUnit::WholeUnit => u32::from(code.exponent()),
    };
    let units = reference_round(exact, 10_i128.pow(scale + shift), mode);
    units
        .checked_mul(10_i128.pow(shift))
        .and_then(|minor| i64::try_from(minor).ok())
        .map(|minor| Money {
            minor,
            currency: code,
        })
        .ok_or(MoneyError::Overflow)
}

/// `left * right` as eight 32-bit digits, most significant first: a
/// second, slower multiplication than the one in the crate, used only to
/// compare products that pass 128 bits.
fn slow_product(left: u128, right: u128) -> [u64; 8] {
    const DIGIT: u128 = (1 << 32) - 1;
    let digits = |value: u128| -> [u64; 4] {
        [0, 32, 64, 96].map(|shift| u64::try_from((value >> shift) & DIGIT).expect("32 bits"))
    };
    let (left, right) = (digits(left), digits(right));
    let mut product = [0_u64; 8];
    for (i, left_digit) in left.iter().enumerate() {
        let mut carry = 0_u64;
        for (j, right_digit) in right.iter().enumerate() {
            let current = product[i + j] + left_digit * right_digit + carry;
            product[i + j] = current & 0xffff_ffff;
            carry = current >> 32;
        }
        product[i + 4] += carry;
    }
    product.reverse();
    product
}

fn greatest_common_divisor(mut left: u128, mut right: u128) -> u128 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

proptest! {
    #![proptest_config(config())]

    // INV-M02 money_add_requires_same_currency; INV-M06 for the range.
    #[test]
    fn add_and_sub_are_checked_integer_arithmetic(
        a in any_minor(),
        b in any_minor(),
        code in any_currency(),
    ) {
        let left = Money { minor: a, currency: code };
        let right = Money { minor: b, currency: code };
        let amount = |minor: i128| {
            i64::try_from(minor)
                .map(|minor| Money { minor, currency: code })
                .map_err(|_| MoneyError::Overflow)
        };
        let sum = amount(i128::from(a) + i128::from(b));
        let difference = amount(i128::from(a) - i128::from(b));
        prop_assert_eq!(add(left, right), sum);
        prop_assert_eq!(add(right, left), sum);
        prop_assert_eq!(sub(left, right), difference);
    }

    #[test]
    fn two_currencies_never_add_or_subtract(
        a in any_minor(),
        b in any_minor(),
        first in any_currency(),
        second in any_currency(),
    ) {
        prop_assume!(first != second);
        let left = Money { minor: a, currency: first };
        let right = Money { minor: b, currency: second };
        prop_assert_eq!(add(left, right), Err(MoneyError::CurrencyMismatch));
        prop_assert_eq!(sub(left, right), Err(MoneyError::CurrencyMismatch));
    }

    // INV-M03 minor_units_follow_iso4217.
    #[test]
    fn parse_reads_back_every_amount(minor in any_minor(), code in any_currency()) {
        let text = MoneyText {
            text: canonical_text(minor, code.exponent()),
            currency: code.alpha3().to_owned(),
        };
        prop_assert_eq!(parse(&text), Ok(Money { minor, currency: code }));
    }

    #[test]
    fn parse_agrees_with_the_reference_on_any_text(
        text in amount_like_text(),
        code in any_currency(),
    ) {
        let expected = reference_parse(&text, code.exponent())
            .map(|minor| Money { minor, currency: code });
        let input = MoneyText { text, currency: code.alpha3().to_owned() };
        prop_assert_eq!(parse(&input), expected);
    }

    // INV-M04 rounding_mode_is_explicit: no rounding inside `mul`. The
    // product is exact; it is `Overflow` only when it has no exact form,
    // and it loses trailing zeros only when it does not fit with them.
    #[test]
    fn mul_is_exact_or_overflow(
        (minor, mantissa, scale) in any_product(),
        code in any_currency(),
    ) {
        let mut exact = i128::from(minor) * i128::from(mantissa);
        let mut exact_scale = scale;
        while exact.abs() > MAX_MANTISSA && exact_scale > 0 && exact % 10 == 0 {
            exact /= 10;
            exact_scale -= 1;
        }
        let product = mul(Money { minor, currency: code }, Decimal::new(mantissa, scale));
        if exact.abs() > MAX_MANTISSA {
            prop_assert_eq!(product.map(|product| product.amount()), Err(MoneyError::Overflow));
        } else {
            prop_assert!(product.is_ok(), "{} x {}e-{} fits", minor, mantissa, scale);
            let product = product.expect("checked above");
            prop_assert_eq!(product.amount().mantissa(), exact);
            prop_assert_eq!(product.amount().scale(), exact_scale);
            prop_assert_eq!(product.currency(), code);
        }
    }

    #[test]
    fn round_agrees_with_integer_rounding(
        (minor, mantissa, scale) in fitting_product(),
        code in any_currency(),
        mode in any_mode(),
        unit in any_unit(),
    ) {
        let factor = Decimal::from_i128_with_scale(mantissa, scale);
        let product = mul(Money { minor, currency: code }, factor);
        prop_assert!(product.is_ok(), "{} x {} must fit", minor, factor);
        let exact = i128::from(minor) * mantissa;
        prop_assert_eq!(
            product.and_then(|product| round(product, mode, unit)),
            expected_round(exact, scale, code, mode, unit)
        );
    }

    #[test]
    fn round_agrees_with_integer_rounding_on_midpoints(
        minor in -100_000_i64..=100_000,
        (mantissa, scale) in prop::sample::select(MIDPOINT_FACTORS.to_vec()),
        code in any_currency(),
        mode in any_mode(),
        unit in any_unit(),
    ) {
        let product = mul(Money { minor, currency: code }, Decimal::new(mantissa, scale));
        let exact = i128::from(minor) * i128::from(mantissa);
        prop_assert_eq!(
            product.and_then(|product| round(product, mode, unit)),
            expected_round(exact, scale, code, mode, unit)
        );
    }

    // INV-M05 allocation_parts_sum_to_total.
    #[test]
    fn allocation_is_exact_largest_remainder(
        total in any_minor(),
        raw in prop::collection::vec((0_u32..=1000, 0_u32..=3), 1..8),
        code in any_currency(),
    ) {
        let weights: Vec<Decimal> = raw
            .iter()
            .map(|(mantissa, scale)| Decimal::new(i64::from(*mantissa), *scale))
            .collect();
        let amount = Money { minor: total, currency: code };
        let first = allocate(amount, &weights);
        prop_assert_eq!(&first, &allocate(amount, &weights));

        // The same weights as whole numbers of thousandths.
        let units: Vec<i128> = raw
            .iter()
            .map(|(mantissa, scale)| i128::from(*mantissa) * 10_i128.pow(3 - scale))
            .collect();
        let unit_sum: i128 = units.iter().sum();
        if unit_sum == 0 {
            prop_assert_eq!(first, Err(MoneyError::ZeroWeights));
            return Ok(());
        }
        prop_assert!(first.is_ok(), "{:?}", first);
        let parts = first.unwrap_or_default();
        prop_assert_eq!(parts.len(), weights.len());

        let magnitude = i128::from(total).abs();
        let mut sum = 0_i128;
        let mut shares = Vec::new();
        for (index, (part, unit)) in parts.iter().zip(&units).enumerate() {
            prop_assert_eq!(part.currency, code);
            prop_assert!(part.minor == 0 || (part.minor < 0) == (total < 0));
            let floor = magnitude * unit / unit_sum;
            let remainder = magnitude * unit % unit_sum;
            let size = i128::from(part.minor).abs();
            let got_extra = size == floor + 1;
            prop_assert!(
                size == floor || (got_extra && remainder > 0),
                "part {} of {:?}",
                index,
                parts
            );
            shares.push((got_extra, remainder, index));
            sum += i128::from(part.minor);
        }
        prop_assert_eq!(sum, i128::from(total));

        // An extra unit goes to the larger remainder, and on a tie to the
        // lower index.
        for (got, remainder, index) in &shares {
            for (other_got, other_remainder, other_index) in &shares {
                if *got && !*other_got {
                    prop_assert!(
                        remainder > other_remainder
                            || (remainder == other_remainder && index < other_index),
                        "part {} got a unit that part {} was owed: {:?}",
                        index,
                        other_index,
                        parts
                    );
                }
            }
        }
    }

    // Two odd weights and half their sum as the total: the shares are
    // `first / 2` and `second / 2`, each ending in one half. The remainders
    // are equal, so the one unit left over goes to the first part, whatever
    // the two weights are.
    #[test]
    fn a_tie_between_unequal_weights_goes_to_the_lower_index(
        first in (0_u32..=499).prop_map(|half| 2 * half + 1),
        second in (0_u32..=499).prop_map(|half| 2 * half + 1),
        negative in any::<bool>(),
        code in any_currency(),
    ) {
        let sign = if negative { -1 } else { 1 };
        let total = sign * i64::from((first + second) / 2);
        let weights = [Decimal::from(first), Decimal::from(second)];
        let expected = vec![
            Money { minor: sign * i64::from(first / 2 + 1), currency: code },
            Money { minor: sign * i64::from(second / 2), currency: code },
        ];
        prop_assert_eq!(allocate(Money { minor: total, currency: code }, &weights), Ok(expected));
    }

    #[test]
    fn a_negative_weight_is_always_refused(
        total in any_minor(),
        mut raw in prop::collection::vec((-1000_i64..=1000, 0_u32..=3), 1..8),
        position in any::<prop::sample::Index>(),
        code in any_currency(),
    ) {
        let index = position.index(raw.len());
        if raw[index].0 >= 0 {
            raw[index].0 = -raw[index].0 - 1;
        }
        let weights: Vec<Decimal> = raw
            .iter()
            .map(|(mantissa, scale)| Decimal::new(*mantissa, *scale))
            .collect();
        prop_assert_eq!(
            allocate(Money { minor: total, currency: code }, &weights),
            Err(MoneyError::InvalidAmount)
        );
    }

    // INV-M06 overflow_is_error_not_wrap, and INV-M05 for weights of any
    // width: `Overflow` only when the weights, as whole numbers of their
    // finest decimal place, or their sum, pass 128 bits; otherwise every
    // part is the floor of its exact share, or one more.
    #[test]
    fn wide_weights_allocate_exactly(
        total in any_minor(),
        raw in prop::collection::vec((0_i128..=MAX_MANTISSA, 0_u32..=28), 1..6),
        code in any_currency(),
    ) {
        let weights: Vec<Decimal> = raw
            .iter()
            .map(|(mantissa, scale)| Decimal::from_i128_with_scale(*mantissa, *scale))
            .collect();
        let result = allocate(Money { minor: total, currency: code }, &weights);

        if raw.iter().all(|(mantissa, _)| *mantissa == 0) {
            prop_assert_eq!(result, Err(MoneyError::ZeroWeights));
            return Ok(());
        }
        // The weights as whole numbers of the finest decimal place, with
        // their common divisor taken out.
        let finest = raw.iter().map(|(_, scale)| *scale).max().unwrap_or(0);
        let units: Option<Vec<u128>> = raw
            .iter()
            .map(|(mantissa, scale)| {
                mantissa.unsigned_abs().checked_mul(10_u128.pow(finest - scale))
            })
            .collect();
        let Some(units) = units else {
            prop_assert_eq!(result, Err(MoneyError::Overflow));
            return Ok(());
        };
        let divisor = units.iter().fold(0, |divisor, unit| greatest_common_divisor(divisor, *unit));
        let units: Vec<u128> = units.iter().map(|unit| unit / divisor).collect();
        let unit_sum = units.iter().try_fold(0_u128, |sum, unit| sum.checked_add(*unit));
        let Some(unit_sum) = unit_sum else {
            prop_assert_eq!(result, Err(MoneyError::Overflow));
            return Ok(());
        };

        prop_assert!(result.is_ok(), "{:?} for weights that fit", result);
        let parts = result.unwrap_or_default();
        prop_assert_eq!(parts.len(), weights.len());
        let magnitude = u128::from(total.unsigned_abs());
        let mut sum = 0_i128;
        for (part, unit) in parts.iter().zip(&units) {
            prop_assert!(part.minor == 0 || (part.minor < 0) == (total < 0));
            // The part is the floor of its exact share, or one more when
            // the share is not whole. Cross-multiplied by the weight sum:
            //   floor:      size * sum <= share < (size + 1) * sum
            //   floor + 1:  (size - 1) * sum < share < size * sum
            let size = u128::from(part.minor.unsigned_abs());
            let share = slow_product(magnitude, *unit);
            let at = slow_product(size, unit_sum);
            let is_floor = at <= share && share < slow_product(size + 1, unit_sum);
            let is_floor_plus_one =
                size > 0 && slow_product(size - 1, unit_sum) < share && share < at;
            prop_assert!(
                is_floor || is_floor_plus_one,
                "part {:?} is not the floor of its share or one more",
                part
            );
            sum += i128::from(part.minor);
        }
        prop_assert_eq!(sum, i128::from(total));
    }
}
