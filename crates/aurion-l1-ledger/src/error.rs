//! Error codes of the L1 ledger kernel.

use std::fmt;

use aurion_money::MoneyError;

/// One reason a unit of work was refused: the object it concerns and the
/// error code it would have returned. `UnitRefused` lists every one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocker {
    /// The object the blocker names, such as `document:7` or a table.
    pub object_ref: String,
    /// The error code.
    pub code: String,
}

/// A named error code of `l1.chart`, `l1.journal`, `l1.posting` or
/// `l1.audit`. A function that returns one has written nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerError {
    /// A record named by id does not exist.
    NotFound,
    /// The store refused or failed an operation; the text is the cause.
    StorageFailed(String),
    /// The connection already holds its one book.
    BookExists,
    /// Another account of the book has this code.
    CodeTaken,
    /// Another record of the same kind has this name.
    NameTaken,
    /// A combination of account flags that the chart refuses.
    InvalidFlags,
    /// An input that cannot become an intent or a record: no lines, an
    /// empty code, name or key, or text outside its form.
    ShapeInvalid,
    /// The draft is posted, so it is no longer a draft.
    NotADraft,
    /// A unit of work was refused whole; it lists every blocker (D-98).
    UnitRefused(Vec<Blocker>),
    /// Code of a unit wrote to the table of another layer (INV-A05).
    ForeignTablePrefix,
    /// A control account that refuses this document type (D-47, INV-S10).
    ControlAccountRule,
    /// The amounts do not sum to zero.
    Unbalanced,
    /// The document is not a manual journal.
    NotAManualJournal,
    /// A line names an account that is not active.
    AccountInactive,
    /// A combination of provenance facts that the commit refuses.
    ProvenanceInvalid,
    /// The document already has a reversal.
    AlreadyReversed,
    /// The document is itself a reversal.
    ReversalOfReversal,
    /// An audit code or actor kind registered twice.
    DuplicateAction,
    /// An audit code or actor kind that is neither L1's own nor registered.
    UnknownAction,
    /// The audit chain does not verify.
    ChainBroken,
    /// An act that needs a reason was given none (D-149).
    ReasonRequired,
    /// The date is on or before the lock date.
    DateLocked,
    /// No fiscal year of the book contains the date.
    NoFiscalYear,
    /// The adjustment flag is set where the year has no adjustment period.
    NoAdjustmentPeriod,
    /// The ledger policy does not allow an adjustment period.
    AdjustmentPeriodNotAllowed,
    /// The ledger policy refuses a posting into a period whose following period has ended.
    BackPostingRefused,
    /// A tax-affecting posting into a Finalised statutory period.
    StatutoryPeriodFinalised,
    /// A YearEndClose is reversed only by `reopen_year`.
    CloseReversalRefused,
    /// The fiscal year overlaps another.
    OverlapsYear,
    /// The fiscal year is longer than the ledger policy allows.
    YearTooLong,
    /// The ledger policy does not list this kind of longer fiscal year.
    LongYearExceptionNotAllowed,
    /// The numbering scheme is not available in this slice (`PerFiscalYear`
    /// arrives in S12).
    NumberingSchemeUnavailable,
    /// The statutory period overlaps another of its obligation.
    OverlapsPeriod,
    /// A range whose end is before its start.
    InvalidRange,
    /// A policy change that relaxes a rule of the policy in force (D-187).
    RelaxationRefused,
    /// The ledger policy does not allow the lock date to move back.
    MoveBackNotAllowed,
    /// Moving the lock date back needs the person's own passphrase, re-entered in the same
    /// action (owner decision of 13 December 2026).
    PassphraseRequired,
    /// The re-entered passphrase does not open the person's own key slot.
    PassphraseWrong,
    /// The lock date would move before an unreversed year-end close.
    BeforeUnreversedClose,
    /// The statutory period does not move between these states.
    TransitionNotAllowed,
    /// The fiscal year is closed already.
    YearAlreadyClosed,
    /// The book has no active retained-earnings account.
    NoRetainedEarningsAccount,
    /// The ledger policy does not allow a year to be reopened.
    ReopenNotAllowed,
    /// The fiscal year is not closed.
    YearNotClosed,
    /// No rate of the currency and purpose is dated on or before the date (INV-X01).
    NoRate,
    /// A rate is zero.
    RateNotPositive,
    /// A rate has more decimal places than a rate may carry.
    ScaleTooLarge,
    /// An Elimination document names a book that is not a group book (INV-X02).
    StatutoryBookTarget,
    /// A second book is asked of a vault in single-country mode (INV-X03).
    SingleCountryMode,
    /// The vault has a second book but no recogniser was given for this connection, so the
    /// document cannot be recognised in every book (INV-X03).
    SecondBookUnrecognised,
    /// An error of `l1.money` passed through.
    Money(MoneyError),
}

impl LedgerError {
    /// The code as written in the blueprint.
    pub fn code(&self) -> &'static str {
        match self {
            LedgerError::NotFound => "NotFound",
            LedgerError::StorageFailed(_) => "StorageFailed",
            LedgerError::BookExists => "BookExists",
            LedgerError::CodeTaken => "CodeTaken",
            LedgerError::NameTaken => "NameTaken",
            LedgerError::InvalidFlags => "InvalidFlags",
            LedgerError::ShapeInvalid => "ShapeInvalid",
            LedgerError::NotADraft => "NotADraft",
            LedgerError::UnitRefused(_) => "UnitRefused",
            LedgerError::ForeignTablePrefix => "ForeignTablePrefix",
            LedgerError::ControlAccountRule => "ControlAccountRule",
            LedgerError::Unbalanced => "Unbalanced",
            LedgerError::NotAManualJournal => "NotAManualJournal",
            LedgerError::AccountInactive => "AccountInactive",
            LedgerError::ProvenanceInvalid => "ProvenanceInvalid",
            LedgerError::AlreadyReversed => "AlreadyReversed",
            LedgerError::ReversalOfReversal => "ReversalOfReversal",
            LedgerError::DuplicateAction => "DuplicateAction",
            LedgerError::UnknownAction => "UnknownAction",
            LedgerError::ChainBroken => "ChainBroken",
            LedgerError::ReasonRequired => "ReasonRequired",
            LedgerError::DateLocked => "DateLocked",
            LedgerError::NoFiscalYear => "NoFiscalYear",
            LedgerError::NoAdjustmentPeriod => "NoAdjustmentPeriod",
            LedgerError::AdjustmentPeriodNotAllowed => "AdjustmentPeriodNotAllowed",
            LedgerError::BackPostingRefused => "BackPostingRefused",
            LedgerError::StatutoryPeriodFinalised => "StatutoryPeriodFinalised",
            LedgerError::CloseReversalRefused => "CloseReversalRefused",
            LedgerError::OverlapsYear => "OverlapsYear",
            LedgerError::YearTooLong => "YearTooLong",
            LedgerError::LongYearExceptionNotAllowed => "LongYearExceptionNotAllowed",
            LedgerError::NumberingSchemeUnavailable => "NumberingSchemeUnavailable",
            LedgerError::OverlapsPeriod => "OverlapsPeriod",
            LedgerError::InvalidRange => "InvalidRange",
            LedgerError::RelaxationRefused => "RelaxationRefused",
            LedgerError::MoveBackNotAllowed => "MoveBackNotAllowed",
            LedgerError::PassphraseRequired => "PassphraseRequired",
            LedgerError::PassphraseWrong => "PassphraseWrong",
            LedgerError::BeforeUnreversedClose => "BeforeUnreversedClose",
            LedgerError::TransitionNotAllowed => "TransitionNotAllowed",
            LedgerError::YearAlreadyClosed => "YearAlreadyClosed",
            LedgerError::NoRetainedEarningsAccount => "NoRetainedEarningsAccount",
            LedgerError::ReopenNotAllowed => "ReopenNotAllowed",
            LedgerError::YearNotClosed => "YearNotClosed",
            LedgerError::NoRate => "NoRate",
            LedgerError::RateNotPositive => "RateNotPositive",
            LedgerError::ScaleTooLarge => "ScaleTooLarge",
            LedgerError::StatutoryBookTarget => "StatutoryBookTarget",
            LedgerError::SingleCountryMode => "SingleCountryMode",
            LedgerError::SecondBookUnrecognised => "SecondBookUnrecognised",
            LedgerError::Money(error) => error.code(),
        }
    }
}

impl fmt::Display for LedgerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LedgerError::StorageFailed(cause) => write!(formatter, "StorageFailed: {cause}"),
            other => formatter.write_str(other.code()),
        }
    }
}

impl std::error::Error for LedgerError {}

impl From<MoneyError> for LedgerError {
    fn from(error: MoneyError) -> Self {
        LedgerError::Money(error)
    }
}

impl From<rusqlite::Error> for LedgerError {
    fn from(error: rusqlite::Error) -> Self {
        LedgerError::StorageFailed(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_money_error_keeps_its_own_code() {
        let error = LedgerError::from(MoneyError::TooManyDecimals);
        assert_eq!(error.code(), "TooManyDecimals");
        assert_eq!(error.to_string(), "TooManyDecimals");
    }

    #[test]
    fn a_storage_failure_shows_its_cause_and_keeps_one_code() {
        let error = LedgerError::StorageFailed("disk full".to_owned());
        assert_eq!(error.code(), "StorageFailed");
        assert_eq!(error.to_string(), "StorageFailed: disk full");
    }
}
