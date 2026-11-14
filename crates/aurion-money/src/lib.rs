//! L1 `money`: integer minor-unit money and fixed-point decimal arithmetic
//! with explicit rounding.
//!
//! The public functions are the `l1.money.*` contract: [`parse`],
//! [`currency`], [`table_edition`], [`add`], [`sub`], [`mul`], [`round`] and
//! [`allocate`]. No binary floating point is used anywhere in this crate
//! (INV-M01), no rounding has a default mode (INV-M04) and overflow is an
//! error, never a wrap (INV-M06).
//!
//! `round` takes its mode explicitly. With the mode the call compiles:
//!
//! ```
//! use aurion_money::{Decimal, Money, RoundingMode, RoundingUnit, currency, mul, round};
//! let gbp = currency("GBP").unwrap();
//! let product = mul(Money { minor: 1005, currency: gbp }, Decimal::new(5, 1)).unwrap();
//! let rounded = round(product, RoundingMode::HalfUp, RoundingUnit::MinorUnit).unwrap();
//! assert_eq!(rounded.minor, 503);
//! ```
//!
//! Without a mode the same call does not compile (INV-M04):
//!
//! ```compile_fail
//! use aurion_money::{Decimal, Money, RoundingUnit, currency, mul, round};
//! let gbp = currency("GBP").unwrap();
//! let product = mul(Money { minor: 1005, currency: gbp }, Decimal::new(5, 1)).unwrap();
//! let rounded = round(product, RoundingUnit::MinorUnit).unwrap();
//! ```
//!
//! `RoundingMode` has no default value either:
//!
//! ```compile_fail
//! use aurion_money::RoundingMode;
//! let mode: RoundingMode = Default::default();
//! ```
#![forbid(unsafe_code)]
#![deny(clippy::float_arithmetic)]

mod allocation;
mod amount;
mod error;
pub mod invariant_checks;
mod rounding;
mod table;
mod wide;

pub use rust_decimal::Decimal;

pub use crate::allocation::allocate;
pub use crate::amount::{Money, MoneyText, add, parse, sub};
pub use crate::error::MoneyError;
pub use crate::rounding::{RoundingMode, RoundingUnit, UnroundedAmount, mul, round};
pub use crate::table::{CurrencyCode, currency, table_edition};
