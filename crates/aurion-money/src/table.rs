//! The compiled ISO 4217 minor-unit table.

use crate::error::MoneyError;

/// An ISO 4217 currency of the compiled table.
///
/// A value is obtained only through [`currency`] or [`crate::parse`]; both
/// fields are read-only (D-165).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CurrencyCode {
    alpha3: &'static str,
    exponent: u8,
}

impl CurrencyCode {
    /// The ISO 4217 alpha-3 code.
    pub fn alpha3(&self) -> &'static str {
        self.alpha3
    }

    /// The minor-unit exponent: the number of decimal places of one unit.
    pub fn exponent(&self) -> u8 {
        self.exponent
    }
}

/// The edition date of ISO 4217 list one from which the table is compiled.
const EDITION: &str = "2026-09-17";

/// The compiled codes with their minor-unit exponents: exactly eleven at
/// S00 (01_RESEARCH.md Appendix B.7). Any other code is `UnknownCurrency`.
const TABLE: [CurrencyCode; 11] = [
    CurrencyCode {
        alpha3: "AED",
        exponent: 2,
    },
    CurrencyCode {
        alpha3: "BDT",
        exponent: 2,
    },
    CurrencyCode {
        alpha3: "BHD",
        exponent: 3,
    },
    CurrencyCode {
        alpha3: "CLF",
        exponent: 4,
    },
    CurrencyCode {
        alpha3: "EUR",
        exponent: 2,
    },
    CurrencyCode {
        alpha3: "GBP",
        exponent: 2,
    },
    CurrencyCode {
        alpha3: "INR",
        exponent: 2,
    },
    CurrencyCode {
        alpha3: "JPY",
        exponent: 0,
    },
    CurrencyCode {
        alpha3: "KWD",
        exponent: 3,
    },
    CurrencyCode {
        alpha3: "USD",
        exponent: 2,
    },
    CurrencyCode {
        alpha3: "UYW",
        exponent: 4,
    },
];

/// `l1.money.currency`: resolves alpha-3 text against the compiled table.
/// The match is exact: `gbp` is not a code of the table.
pub fn currency(alpha3: &str) -> Result<CurrencyCode, MoneyError> {
    TABLE
        .iter()
        .copied()
        .find(|entry| entry.alpha3 == alpha3)
        .ok_or(MoneyError::UnknownCurrency)
}

/// `l1.money.table_edition`: the edition date of the compiled table,
/// `YYYY-MM-DD`.
pub fn table_edition() -> &'static str {
    EDITION
}
