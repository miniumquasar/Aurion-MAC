//! Error codes of L2 `documents` and `open_items`. A function that returns one
//! has written nothing.

use std::fmt;

use aurion_l1_ledger::LedgerError;

use crate::documents::DeterminerError;

/// A named error code of L2. The codes L1 also has pass through unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentError {
    /// An error of L1 passed through: `ShapeInvalid`, `NotFound`, `NotADraft`,
    /// `CodeTaken`, `Unbalanced`, `UnitRefused` and the rest.
    Ledger(LedgerError),
    /// The document type enters in a later slice.
    TypeNotYetAvailable,
    /// The tax code is Retired.
    TaxCodeRetired,
    /// An account named as a tax account does not carry the Tax control flag.
    AccountNotTaxControl,
    /// An amount is not in the book's base currency.
    CurrencyMismatch,
    /// The tax determiner refused.
    Determiner(DeterminerError),
    /// An allocation would exceed the open amount of the payment or of the
    /// invoice or bill it names (S06).
    ExceedsOpenAmount,
    /// An allocation pairs a payment with a document of the other side (S06).
    SideMismatch,
    /// The allocation has been un-allocated already (S06).
    AlreadyUnallocated,
    /// The document has live allocations: un-allocate first (S06).
    LiveAllocations,
}

impl DocumentError {
    /// The code as written in the blueprint.
    pub fn code(&self) -> &str {
        match self {
            DocumentError::Ledger(error) => error.code(),
            DocumentError::TypeNotYetAvailable => "TypeNotYetAvailable",
            DocumentError::TaxCodeRetired => "TaxCodeRetired",
            DocumentError::ExceedsOpenAmount => "ExceedsOpenAmount",
            DocumentError::SideMismatch => "SideMismatch",
            DocumentError::AlreadyUnallocated => "AlreadyUnallocated",
            DocumentError::LiveAllocations => "LiveAllocations",
            DocumentError::AccountNotTaxControl => "AccountNotTaxControl",
            DocumentError::CurrencyMismatch => "CurrencyMismatch",
            DocumentError::Determiner(error) => error.code(),
        }
    }
}

impl fmt::Display for DocumentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocumentError::Ledger(error) => error.fmt(formatter),
            other => formatter.write_str(other.code()),
        }
    }
}

impl std::error::Error for DocumentError {}

impl From<LedgerError> for DocumentError {
    fn from(error: LedgerError) -> Self {
        DocumentError::Ledger(error)
    }
}

impl From<rusqlite::Error> for DocumentError {
    fn from(error: rusqlite::Error) -> Self {
        DocumentError::Ledger(LedgerError::from(error))
    }
}

impl From<aurion_money::MoneyError> for DocumentError {
    fn from(error: aurion_money::MoneyError) -> Self {
        DocumentError::Ledger(LedgerError::from(error))
    }
}

impl From<DeterminerError> for DocumentError {
    fn from(error: DeterminerError) -> Self {
        DocumentError::Determiner(error)
    }
}
