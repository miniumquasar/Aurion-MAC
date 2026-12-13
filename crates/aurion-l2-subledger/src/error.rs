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
    /// The account named for statement lines or a reconciliation does not carry
    /// the Bank control flag (S07).
    AccountNotBank,
    /// A statement line or ledger posting is in a live match already (S07).
    AlreadyMatched,
    /// The statement lines and ledger postings of a match do not add up to the
    /// same amount (S07).
    AmountMismatch,
    /// The match is unknown, is an un-match, or was cancelled already (S07).
    NotMatched,
    /// A finalised reconciliation recorded the match (S07).
    ReconciliationFinalised,
    /// The reconciliation is Finalised already (S07).
    AlreadyFinalised,
    /// Ledger balance minus the unreconciled items is not the statement balance
    /// (S07).
    EquationFails,
    /// The statement line to code is matched already (S07).
    LineAlreadyMatched,
    /// The reconciliation is not Finalised, so it cannot be reopened (S08).
    NotFinalised,
    /// The reconciliation was superseded already (S08).
    AlreadySuperseded,
    /// A reconciliation that a later one supersedes is read-only (S08).
    Superseded,
    /// A TaxRelease changes only through un-allocation (S11).
    TaxReleaseNotReversible,
    /// The book has a live opening balance already; reverse it before posting another
    /// (owner decision of 13 December 2026, AC13).
    OpeningAlreadyPosted,
    /// The guided exit from the cash scheme is dated on the last day of a VAT period only
    /// (AC23, HMRC VAT Notice 731 section 6).
    ExitNotAtPeriodEnd,
    /// A line names no tax code: a person decides how it is treated, never the program
    /// (AC21, UK-U06).
    TaxCodeRequired,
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
            DocumentError::AccountNotBank => "AccountNotBank",
            DocumentError::AlreadyMatched => "AlreadyMatched",
            DocumentError::AmountMismatch => "AmountMismatch",
            DocumentError::NotMatched => "NotMatched",
            DocumentError::ReconciliationFinalised => "ReconciliationFinalised",
            DocumentError::AlreadyFinalised => "AlreadyFinalised",
            DocumentError::EquationFails => "EquationFails",
            DocumentError::LineAlreadyMatched => "LineAlreadyMatched",
            DocumentError::NotFinalised => "NotFinalised",
            DocumentError::AlreadySuperseded => "AlreadySuperseded",
            DocumentError::Superseded => "Superseded",
            DocumentError::TaxReleaseNotReversible => "TaxReleaseNotReversible",
            DocumentError::OpeningAlreadyPosted => "OpeningAlreadyPosted",
            DocumentError::ExitNotAtPeriodEnd => "ExitNotAtPeriodEnd",
            DocumentError::TaxCodeRequired => "TaxCodeRequired",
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
