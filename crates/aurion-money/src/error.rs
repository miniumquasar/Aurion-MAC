//! Error codes of L1 `money`.

use std::fmt;

/// A named error code of `l1.money`. A function that returns one returns no
/// value: the caller builds nothing from a partial result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoneyError {
    /// Text outside the `MoneyText` grammar, or a negative allocation weight.
    InvalidAmount,
    /// A currency code that is not in the compiled table.
    UnknownCurrency,
    /// A fractional part longer than the currency's minor-unit exponent.
    TooManyDecimals,
    /// Addition or subtraction across two currencies.
    CurrencyMismatch,
    /// A result outside the range of the type that holds it.
    Overflow,
    /// An empty list of allocation weights, or weights that are all zero.
    ZeroWeights,
}

impl MoneyError {
    /// The code as written in the blueprint.
    pub fn code(self) -> &'static str {
        match self {
            MoneyError::InvalidAmount => "InvalidAmount",
            MoneyError::UnknownCurrency => "UnknownCurrency",
            MoneyError::TooManyDecimals => "TooManyDecimals",
            MoneyError::CurrencyMismatch => "CurrencyMismatch",
            MoneyError::Overflow => "Overflow",
            MoneyError::ZeroWeights => "ZeroWeights",
        }
    }
}

impl fmt::Display for MoneyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl std::error::Error for MoneyError {}
