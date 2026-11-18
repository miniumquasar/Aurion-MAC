//! The manual tax determination of S04 (D-20, D-56): one flat-rate output
//! component per line, rounded in minor units with the tax code's own
//! `RoundingMode` at the code's rounding level.
//!
//! There is no float anywhere. The exclusive tax of a line is the exact
//! product `N x r` rounded; the inclusive extraction is `G x r / (1 + r)`,
//! which is a ratio of whole numbers that a `Decimal` cannot always hold, so
//! it is rounded from its numerator and denominator directly. `r / (1 + r)`
//! is never rounded first (INV-S01).
//!
//! Line level: each line's tax is rounded on its own. Document level, per
//! tax code: the tax is rounded once over the sum of the line bases (the sum
//! of the line gross amounts for an inclusive document) and split back to one
//! component per line by `l1.money.allocate`, weighted by line base (by line
//! gross for an inclusive document), so the components sum to the document
//! tax.

use aurion_money::{Decimal, Money, MoneyError, RoundingMode, allocate};

/// The level a tax code rounds at. It has no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundingLevel {
    /// Each line's tax is rounded on its own.
    Line,
    /// The tax of all the lines of one code is rounded once.
    Document,
}

/// Whether the line amounts are net of tax or include it (D-56).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceMode {
    /// The amount of a line is its net; tax is added.
    Exclusive,
    /// The amount of a line is its gross; tax is extracted.
    Inclusive,
}

/// A user-defined flat-rate tax code, as far as the arithmetic is concerned.
/// The rounding mode and level are required: there is no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatRate {
    /// The rate as a fraction: 0.20 is twenty percent. Never negative.
    pub rate: Decimal,
    /// The direction of the rounding.
    pub mode: RoundingMode,
    /// Where the rounding happens.
    pub level: RoundingLevel,
}

/// One line as the arithmetic sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineAmount {
    /// The line's amount: its net for an exclusive document, its gross for
    /// an inclusive one.
    pub amount: Money,
    /// The index of the line's code in the slice of codes.
    pub code: usize,
}

/// What the kernel computed for one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineTax {
    /// Net of tax.
    pub net: Money,
    /// The line's tax component.
    pub tax: Money,
    /// Net plus tax.
    pub gross: Money,
}

/// Why a tax could not be computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxError {
    /// A rate below zero.
    InvalidRate,
    /// A line names a code that is not in the list.
    UnknownCode,
    /// An amount or a product is too large.
    Overflow,
    /// An error of the money type.
    Money(MoneyError),
}

impl From<MoneyError> for TaxError {
    fn from(error: MoneyError) -> Self {
        match error {
            MoneyError::Overflow => TaxError::Overflow,
            other => TaxError::Money(other),
        }
    }
}

/// `numerator / denominator` rounded to a whole number in the direction of
/// `mode`. The denominator is positive; the arithmetic is exact.
fn round_ratio(numerator: i128, denominator: i128, mode: RoundingMode) -> Result<i64, TaxError> {
    // Division truncates toward zero; `remainder` has the sign of the numerator.
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let away = if numerator < 0 {
        quotient - 1
    } else {
        quotient + 1
    };
    let rounded = if remainder == 0 {
        quotient
    } else {
        match mode {
            RoundingMode::Down => quotient,
            RoundingMode::Up => away,
            RoundingMode::Floor => {
                if numerator < 0 {
                    away
                } else {
                    quotient
                }
            }
            RoundingMode::Ceiling => {
                if numerator > 0 {
                    away
                } else {
                    quotient
                }
            }
            RoundingMode::HalfUp | RoundingMode::HalfEven => {
                let twice = remainder.checked_mul(2).ok_or(TaxError::Overflow)?.abs();
                match twice.cmp(&denominator) {
                    std::cmp::Ordering::Less => quotient,
                    std::cmp::Ordering::Greater => away,
                    std::cmp::Ordering::Equal => {
                        if mode == RoundingMode::HalfUp || quotient % 2 != 0 {
                            away
                        } else {
                            quotient
                        }
                    }
                }
            }
        }
    };
    i64::try_from(rounded).map_err(|_| TaxError::Overflow)
}

/// The tax of `base` minor units at `rate`: `base x r` for an exclusive
/// amount, `base x r / (1 + r)` for an inclusive one, rounded once.
fn tax_of(base: i64, rate: Decimal, mode: RoundingMode, price: PriceMode) -> Result<i64, TaxError> {
    if rate.is_sign_negative() && !rate.is_zero() {
        return Err(TaxError::InvalidRate);
    }
    // r = mantissa / 10^scale, exactly.
    let mantissa = rate.mantissa();
    let one = 10_i128
        .checked_pow(rate.scale())
        .ok_or(TaxError::Overflow)?;
    let numerator = i128::from(base)
        .checked_mul(mantissa)
        .ok_or(TaxError::Overflow)?;
    let denominator = match price {
        PriceMode::Exclusive => one,
        PriceMode::Inclusive => one.checked_add(mantissa).ok_or(TaxError::Overflow)?,
    };
    round_ratio(numerator, denominator, mode)
}

fn money(minor: i64, like: Money) -> Money {
    Money {
        minor,
        currency: like.currency,
    }
}

fn line_tax(amount: Money, tax: Money, price: PriceMode) -> Result<LineTax, TaxError> {
    let sum = |left: i64, right: i64| left.checked_add(right).ok_or(TaxError::Overflow);
    let difference = |left: i64, right: i64| left.checked_sub(right).ok_or(TaxError::Overflow);
    Ok(match price {
        PriceMode::Exclusive => LineTax {
            net: amount,
            tax,
            gross: money(sum(amount.minor, tax.minor)?, amount),
        },
        PriceMode::Inclusive => LineTax {
            net: money(difference(amount.minor, tax.minor)?, amount),
            tax,
            gross: amount,
        },
    })
}

/// The tax of every line, in the order of `lines`.
///
/// Errors: `UnknownCode` for a line whose code is not in `codes`;
/// `InvalidRate` for a negative rate; `Overflow`; the errors of the money
/// type, a mixed currency among them.
pub fn tax_for_lines(
    codes: &[FlatRate],
    lines: &[LineAmount],
    price: PriceMode,
) -> Result<Vec<LineTax>, TaxError> {
    let mut taxes: Vec<Option<Money>> = vec![None; lines.len()];

    for (index, code) in codes.iter().enumerate() {
        let members: Vec<usize> = (0..lines.len())
            .filter(|line| lines[*line].code == index)
            .collect();
        if members.is_empty() {
            continue;
        }
        match code.level {
            RoundingLevel::Line => {
                for line in members {
                    let amount = lines[line].amount;
                    let tax = tax_of(amount.minor, code.rate, code.mode, price)?;
                    taxes[line] = Some(money(tax, amount));
                }
            }
            RoundingLevel::Document => {
                let first = lines[members[0]].amount;
                let mut total = first;
                for line in &members[1..] {
                    total = aurion_money::add(total, lines[*line].amount)?;
                }
                let document_tax = money(tax_of(total.minor, code.rate, code.mode, price)?, first);
                let parts = if document_tax.minor == 0 {
                    // Nothing to split: every component is zero.
                    vec![money(0, first); members.len()]
                } else {
                    let weights: Vec<Decimal> = members
                        .iter()
                        .map(|line| Decimal::from(lines[*line].amount.minor))
                        .collect();
                    allocate(document_tax, &weights)?
                };
                for (line, part) in members.iter().zip(parts) {
                    taxes[*line] = Some(part);
                }
            }
        }
    }

    lines
        .iter()
        .zip(taxes)
        .map(|(line, tax)| {
            if line.code >= codes.len() {
                return Err(TaxError::UnknownCode);
            }
            let tax = tax.ok_or(TaxError::UnknownCode)?;
            line_tax(line.amount, tax, price)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::{RoundingUnit, currency, mul, round};

    const MODES: [RoundingMode; 6] = [
        RoundingMode::HalfUp,
        RoundingMode::HalfEven,
        RoundingMode::Down,
        RoundingMode::Up,
        RoundingMode::Floor,
        RoundingMode::Ceiling,
    ];

    /// T20 and T5 of 07 section 3 (test data, no jurisdiction).
    fn rate(percent: &str) -> Decimal {
        percent.parse().expect("a decimal")
    }

    fn gbp(minor: i64) -> Money {
        Money {
            minor,
            currency: currency("GBP").expect("GBP"),
        }
    }

    fn code(percent: &str, mode: RoundingMode, level: RoundingLevel) -> FlatRate {
        FlatRate {
            rate: rate(percent),
            mode,
            level,
        }
    }

    fn one_line(percent: &str, mode: RoundingMode, amount: i64, price: PriceMode) -> LineTax {
        let codes = [code(percent, mode, RoundingLevel::Line)];
        let lines = [LineAmount {
            amount: gbp(amount),
            code: 0,
        }];
        tax_for_lines(&codes, &lines, price).expect("computes")[0]
    }

    fn two_lines(
        percent: &str,
        mode: RoundingMode,
        amounts: [i64; 2],
        price: PriceMode,
    ) -> Vec<LineTax> {
        let codes = [code(percent, mode, RoundingLevel::Document)];
        let lines = [
            LineAmount {
                amount: gbp(amounts[0]),
                code: 0,
            },
            LineAmount {
                amount: gbp(amounts[1]),
                code: 0,
            },
        ];
        tax_for_lines(&codes, &lines, price).expect("computes")
    }

    fn minors(taxes: &[LineTax]) -> Vec<(i64, i64, i64)> {
        taxes
            .iter()
            .map(|t| (t.net.minor, t.tax.minor, t.gross.minor))
            .collect()
    }

    #[test]
    fn the_named_line_level_cases() {
        // HalfUp: T20, N 1003: tax 201, G 1204; T5, N 1010: tax 51, G 1061.
        let t20 = one_line("0.20", RoundingMode::HalfUp, 1003, PriceMode::Exclusive);
        assert_eq!(
            (t20.net.minor, t20.tax.minor, t20.gross.minor),
            (1003, 201, 1204)
        );
        let t5 = one_line("0.05", RoundingMode::HalfUp, 1010, PriceMode::Exclusive);
        assert_eq!(
            (t5.net.minor, t5.tax.minor, t5.gross.minor),
            (1010, 51, 1061)
        );
        // HalfEven: T5, N 1010: tax 50, G 1060.
        let even = one_line("0.05", RoundingMode::HalfEven, 1010, PriceMode::Exclusive);
        assert_eq!(
            (even.net.minor, even.tax.minor, even.gross.minor),
            (1010, 50, 1060)
        );
        // The inclusive twins give the same figures back.
        assert_eq!(
            minors(&[one_line(
                "0.20",
                RoundingMode::HalfUp,
                1204,
                PriceMode::Inclusive
            )]),
            [(1003, 201, 1204)]
        );
        assert_eq!(
            minors(&[one_line(
                "0.05",
                RoundingMode::HalfUp,
                1061,
                PriceMode::Inclusive
            )]),
            [(1010, 51, 1061)]
        );
        assert_eq!(
            minors(&[one_line(
                "0.05",
                RoundingMode::HalfEven,
                1060,
                PriceMode::Inclusive
            )]),
            [(1010, 50, 1060)]
        );
    }

    #[test]
    fn the_named_document_level_cases() {
        // HalfUp, T20, lines 1003 and 1003: document tax 401 (line level would give 402),
        // components [201, 200], G 2407.
        let exclusive = two_lines(
            "0.20",
            RoundingMode::HalfUp,
            [1003, 1003],
            PriceMode::Exclusive,
        );
        assert_eq!(minors(&exclusive), [(1003, 201, 1204), (1003, 200, 1203)]);
        assert_eq!(exclusive.iter().map(|t| t.gross.minor).sum::<i64>(), 2407);
        // The inclusive twin, line grosses 1204 and 1203: tax 401, components [201, 200], nets 1003 and 1003.
        let inclusive = two_lines(
            "0.20",
            RoundingMode::HalfUp,
            [1204, 1203],
            PriceMode::Inclusive,
        );
        assert_eq!(minors(&inclusive), [(1003, 201, 1204), (1003, 200, 1203)]);
        // T5, lines 1010 and 1010: document tax 101 (line level 102), components [51, 50], G 2121.
        let exclusive = two_lines(
            "0.05",
            RoundingMode::HalfUp,
            [1010, 1010],
            PriceMode::Exclusive,
        );
        assert_eq!(minors(&exclusive), [(1010, 51, 1061), (1010, 50, 1060)]);
        assert_eq!(exclusive.iter().map(|t| t.gross.minor).sum::<i64>(), 2121);
        // Its twin, line grosses 1061 and 1060: tax 101, components [51, 50], nets 1010 and 1010.
        let inclusive = two_lines(
            "0.05",
            RoundingMode::HalfUp,
            [1061, 1060],
            PriceMode::Inclusive,
        );
        assert_eq!(minors(&inclusive), [(1010, 51, 1061), (1010, 50, 1060)]);
        // At line level the same lines would give 402 and 102.
        let line_level = |percent: &str, n: i64| {
            let codes = [code(percent, RoundingMode::HalfUp, RoundingLevel::Line)];
            let lines = [LineAmount {
                amount: gbp(n),
                code: 0,
            }; 2];
            tax_for_lines(&codes, &lines, PriceMode::Exclusive)
                .expect("computes")
                .iter()
                .map(|t| t.tax.minor)
                .sum::<i64>()
        };
        assert_eq!(line_level("0.20", 1003), 402);
        assert_eq!(line_level("0.05", 1010), 102);
    }

    /// INV-S01, line level: for every net N from 1 to 20000, at both rates and
    /// in every rounding mode, the tax extracted from the gross of the
    /// exclusive invoice equals the exclusive tax, and the net comes back.
    #[test]
    fn inv_s01_inclusive_and_exclusive_agree_for_every_net_at_line_level() {
        for percent in ["0.20", "0.05"] {
            for mode in MODES {
                let codes = [code(percent, mode, RoundingLevel::Line)];
                for n in 1..=20_000_i64 {
                    let lines = [LineAmount {
                        amount: gbp(n),
                        code: 0,
                    }];
                    let exclusive =
                        tax_for_lines(&codes, &lines, PriceMode::Exclusive).expect("exclusive")[0];
                    let gross = [LineAmount {
                        amount: exclusive.gross,
                        code: 0,
                    }];
                    let inclusive =
                        tax_for_lines(&codes, &gross, PriceMode::Inclusive).expect("inclusive")[0];
                    assert_eq!(inclusive, exclusive, "rate {percent} {mode:?} N {n}");
                }
            }
        }
    }

    /// INV-S01, Document level: two-line invoices whose lines are both N. The
    /// inclusive twin's line grosses are the exclusive line nets plus their
    /// allocated components; document tax, net and gross are equal.
    #[test]
    fn inv_s01_inclusive_and_exclusive_agree_for_every_net_at_document_level() {
        for percent in ["0.20", "0.05"] {
            for mode in MODES {
                for n in 1..=20_000_i64 {
                    let exclusive = two_lines(percent, mode, [n, n], PriceMode::Exclusive);
                    let grosses = [exclusive[0].gross.minor, exclusive[1].gross.minor];
                    let inclusive = two_lines(percent, mode, grosses, PriceMode::Inclusive);
                    assert_eq!(
                        minors(&inclusive),
                        minors(&exclusive),
                        "rate {percent} {mode:?} N {n}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_exclusive_arithmetic_equals_the_money_types_own_rounding() {
        // `aurion-money` rounds an exact product; the ratio rounding here must agree wherever both apply.
        for percent in ["0.20", "0.05", "0.175", "0.0725"] {
            for mode in MODES {
                for n in (-3000..=3000_i64).chain([1_000_003, 9_999_999]) {
                    let expected = round(
                        mul(gbp(n), rate(percent)).expect("product"),
                        mode,
                        RoundingUnit::MinorUnit,
                    )
                    .expect("rounds")
                    .minor;
                    assert_eq!(
                        tax_of(n, rate(percent), mode, PriceMode::Exclusive),
                        Ok(expected),
                        "{percent} {mode:?} {n}"
                    );
                }
            }
        }
    }

    #[test]
    fn each_mode_rounds_a_midpoint_its_own_way() {
        // 0.5 of a minor unit: 10 x 5% = 0.5; 30 x 5% = 1.5; -10 x 5% = -0.5.
        let tax =
            |n: i64, mode| tax_of(n, rate("0.05"), mode, PriceMode::Exclusive).expect("computes");
        assert_eq!(
            [tax(10, RoundingMode::HalfUp), tax(30, RoundingMode::HalfUp)],
            [1, 2]
        );
        assert_eq!(
            [
                tax(10, RoundingMode::HalfEven),
                tax(30, RoundingMode::HalfEven)
            ],
            [0, 2]
        );
        assert_eq!(
            [tax(10, RoundingMode::Down), tax(30, RoundingMode::Down)],
            [0, 1]
        );
        assert_eq!(
            [tax(10, RoundingMode::Up), tax(30, RoundingMode::Up)],
            [1, 2]
        );
        assert_eq!(
            [tax(10, RoundingMode::Floor), tax(10, RoundingMode::Ceiling)],
            [0, 1]
        );
        assert_eq!(
            [
                tax(-10, RoundingMode::Floor),
                tax(-10, RoundingMode::Ceiling)
            ],
            [-1, 0]
        );
        assert_eq!(
            [tax(-10, RoundingMode::HalfUp), tax(-10, RoundingMode::Up)],
            [-1, -1]
        );
    }

    #[test]
    fn a_document_with_two_codes_rounds_each_code_at_its_own_level() {
        let codes = [
            code("0.20", RoundingMode::HalfUp, RoundingLevel::Document),
            code("0.05", RoundingMode::HalfUp, RoundingLevel::Line),
        ];
        let lines = [
            LineAmount {
                amount: gbp(1003),
                code: 0,
            },
            LineAmount {
                amount: gbp(1010),
                code: 1,
            },
            LineAmount {
                amount: gbp(1003),
                code: 0,
            },
            LineAmount {
                amount: gbp(1010),
                code: 1,
            },
        ];
        let taxes = tax_for_lines(&codes, &lines, PriceMode::Exclusive).expect("computes");
        // Code 0 at document level: 401 split [201, 200]; code 1 at line level: 51 and 51.
        assert_eq!(
            taxes.iter().map(|t| t.tax.minor).collect::<Vec<_>>(),
            [201, 51, 200, 51]
        );
    }

    #[test]
    fn a_zero_rate_or_a_zero_amount_gives_zero_tax_and_a_document_of_zeros_splits_to_zeros() {
        let zero = tax_for_lines(
            &[code("0", RoundingMode::HalfUp, RoundingLevel::Document)],
            &[
                LineAmount {
                    amount: gbp(500),
                    code: 0,
                },
                LineAmount {
                    amount: gbp(700),
                    code: 0,
                },
            ],
            PriceMode::Exclusive,
        )
        .expect("computes");
        assert_eq!(minors(&zero), [(500, 0, 500), (700, 0, 700)]);
        let empty = tax_for_lines(
            &[code("0.20", RoundingMode::HalfUp, RoundingLevel::Document)],
            &[
                LineAmount {
                    amount: gbp(0),
                    code: 0,
                },
                LineAmount {
                    amount: gbp(0),
                    code: 0,
                },
            ],
            PriceMode::Inclusive,
        )
        .expect("computes");
        assert_eq!(minors(&empty), [(0, 0, 0), (0, 0, 0)]);
    }

    #[test]
    fn refusals() {
        let ok = code("0.20", RoundingMode::HalfUp, RoundingLevel::Line);
        let line = LineAmount {
            amount: gbp(100),
            code: 3,
        };
        assert_eq!(
            tax_for_lines(&[ok], &[line], PriceMode::Exclusive),
            Err(TaxError::UnknownCode)
        );
        let negative = FlatRate {
            rate: rate("-0.20"),
            ..ok
        };
        assert_eq!(
            tax_for_lines(
                &[negative],
                &[LineAmount {
                    amount: gbp(100),
                    code: 0
                }],
                PriceMode::Exclusive
            ),
            Err(TaxError::InvalidRate)
        );
        let huge = LineAmount {
            amount: gbp(i64::MAX),
            code: 0,
        };
        let steep = FlatRate {
            rate: rate("9999999999999999999999999"),
            ..ok
        };
        assert_eq!(
            tax_for_lines(&[steep], &[huge], PriceMode::Exclusive),
            Err(TaxError::Overflow)
        );
        let usd = Money {
            minor: 100,
            currency: currency("USD").expect("USD"),
        };
        let doc = code("0.20", RoundingMode::HalfUp, RoundingLevel::Document);
        let mixed = [
            LineAmount {
                amount: gbp(100),
                code: 0,
            },
            LineAmount {
                amount: usd,
                code: 0,
            },
        ];
        assert!(matches!(
            tax_for_lines(&[doc], &mixed, PriceMode::Exclusive),
            Err(TaxError::Money(_))
        ));
    }
}
