//! The `TaxDeterminer` trait and the built-in `ManualTaxDeterminer` (D-20).
//!
//! L2 calls a determiner and never computes tax inline. Until a cartridge is
//! pinned the determiner is [`ManualTaxDeterminer`], whose rules are the
//! user-defined flat-rate codes of the vault.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::chart::{AccountId, TrackingValueId};
use aurion_l1_ledger::posting::{
    DocumentDates, DocumentType, ObligationPeriod, TaxComponent, TaxRole,
};
use aurion_money::{Decimal, Money, RoundingMode, allocate};

use super::tax::{FlatRate, LineAmount, PriceMode, RoundingLevel, TaxError, tax_for_lines};
use crate::ids::TaxCodeId;

/// A manual tax code as the determiner needs it, resolved by L2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaxCodeRef {
    /// The code.
    pub tax_code_id: TaxCodeId,
    /// The rate as a fraction.
    pub rate: Decimal,
    /// The rounding mode.
    pub mode: RoundingMode,
    /// The rounding level.
    pub level: RoundingLevel,
    /// The account the Output component credits.
    pub output_account: AccountId,
    /// The account the InputRecoverable component debits.
    pub input_account: AccountId,
    /// The share of input tax that is recoverable, in percent.
    pub recoverable_percent: Decimal,
    /// The code is Retired.
    pub retired: bool,
}

/// One line of a tax request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxRequestLine {
    /// The amount: net for an exclusive document, gross for an inclusive one.
    pub amount: Money,
    /// Its tax code.
    pub code: TaxCodeRef,
    /// The key of the cartridge's own tax code the vault code stands for (S10).
    pub cartridge_code: Option<String>,
    /// For a credit note, the tax reference date of the original line (S10).
    pub original_reference_date: Option<Date>,
    /// A human's override of the computed tax reference date (S10).
    pub reference_date_override: Option<Date>,
    /// The tracking values the line carries; only a cartridge interprets them (S31).
    pub tracking: Vec<TrackingValueId>,
}

/// What the determiner is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxRequest {
    /// The document type: it decides which roles the tax is split into.
    pub document_type: DocumentType,
    /// The price mode of the document.
    pub price_mode: PriceMode,
    /// The lines.
    pub lines: Vec<TaxRequestLine>,
    /// The document's dates; only a cartridge interprets them.
    pub dates: DocumentDates,
    /// The neutral facts about the contact, when the document names one (S10).
    pub party: Option<PartyFacts>,
}

/// The neutral party facts a contact carries; only a cartridge interprets them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartyFacts {
    /// The country as typed.
    pub country: Option<String>,
    /// The tax identifier as typed.
    pub tax_identifier: Option<String>,
    /// The identifier state.
    pub identifier_state: super::types::IdentifierState,
    /// Business or consumer.
    pub kind: super::types::PartyKind,
}

/// One component of a line's tax and the account it posts to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineComponent {
    /// The component (its role says which side it posts to).
    pub component: TaxComponent,
    /// The account the component posts to; `None` means the line's own account
    /// (InputIrrecoverable: the tax is added to the line's cost).
    pub account: Option<AccountId>,
}

/// The tax of one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineTaxResult {
    /// Net of tax.
    pub net: Money,
    /// The tax.
    pub tax: Money,
    /// Net plus tax.
    pub gross: Money,
    /// The components: one Output for a sales document; for a purchase
    /// document the InputRecoverable and the InputIrrecoverable part, each
    /// present when its weight is above zero. They sum to `tax`.
    pub components: Vec<LineComponent>,
}

/// What the determiner answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxResult {
    /// One result per request line, in order.
    pub lines: Vec<LineTaxResult>,
    /// The pin set; absent for manual codes.
    pub pin_set_id: Option<String>,
    /// The module version of every cartridge whose code ran; empty here.
    pub module_versions: Vec<String>,
    /// The tax reference date applied to each line (after any override); empty
    /// for manual codes (S10).
    pub reference_dates: Vec<Date>,
    /// The reference date the cartridge computed for each line, before any
    /// override; empty for manual codes (S10).
    pub computed_dates: Vec<Date>,
}

/// Why a statutory period is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodCause {
    /// A new document.
    Document,
    /// A reversal.
    Reversal,
    /// A tax release (S11).
    Release,
}

/// The question `statutory_period_for` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodRequest {
    /// The document type.
    pub document_type: DocumentType,
    /// The document's dates.
    pub dates: DocumentDates,
    /// The tax reference date, when a cartridge computed one.
    pub reference_date: Option<Date>,
    /// Why the period is asked for.
    pub cause: PeriodCause,
}

/// Why a determiner refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeterminerError {
    /// A tax code is Retired.
    TaxCodeRetired,
    /// No rule is in force for the date (cartridges, from S10).
    NoRuleInForce,
    /// The treatment is not supported (cartridges, from S10).
    UnsupportedTreatment,
    /// No statutory period for the date (cartridge vaults, from S11).
    NoStatutoryPeriod,
    /// The arithmetic refused.
    Tax(TaxError),
}

impl DeterminerError {
    /// The code as written in the blueprint.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            DeterminerError::TaxCodeRetired => "TaxCodeRetired",
            DeterminerError::NoRuleInForce => "NoRuleInForce",
            DeterminerError::UnsupportedTreatment => "UnsupportedTreatment",
            DeterminerError::NoStatutoryPeriod => "NoStatutoryPeriod",
            DeterminerError::Tax(TaxError::Overflow) => "Overflow",
            DeterminerError::Tax(_) => "ShapeInvalid",
        }
    }
}

impl From<TaxError> for DeterminerError {
    fn from(error: TaxError) -> Self {
        DeterminerError::Tax(error)
    }
}

/// The four accounts a TaxRelease posts between (S11): per side, the deferred account
/// and the account the release moves the tax to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReleaseAccounts {
    /// The deferred output tax account.
    pub deferred_output: AccountId,
    /// The output tax account.
    pub output: AccountId,
    /// The deferred input tax account.
    pub deferred_input: AccountId,
    /// The input tax account.
    pub input: AccountId,
}

/// The only way L2 obtains tax (D-20). L3 implements it over a pinned
/// cartridge; until then [`ManualTaxDeterminer`] does.
pub trait TaxDeterminer {
    /// The accounts a TaxRelease posts between; a determiner that never defers tax
    /// has none.
    fn release_accounts(&self) -> Result<ReleaseAccounts, DeterminerError> {
        Err(DeterminerError::UnsupportedTreatment)
    }
    /// The tax of every line of a document.
    fn tax_for_document(&self, request: &TaxRequest) -> Result<TaxResult, DeterminerError>;
    /// The statutory periods a document belongs to, per obligation.
    fn statutory_period_for(
        &self,
        request: &PeriodRequest,
    ) -> Result<Vec<ObligationPeriod>, DeterminerError>;
}

/// `l2.documents.manual_tax_for_document`: one flat-rate component per line for a
/// sales document (role Output), and for a purchase document the line's tax,
/// rounded with the code's own mode at the code's level, split between
/// InputRecoverable and InputIrrecoverable by `l1.money.allocate` with weights
/// [recoverable percent, 100 - recoverable percent] in that order (D-156).
pub fn manual_tax_for_document(request: &TaxRequest) -> Result<TaxResult, DeterminerError> {
    if !matches!(
        request.document_type,
        DocumentType::SalesInvoice
            | DocumentType::PurchaseBill
            | DocumentType::BankSpend
            | DocumentType::BankReceive
    ) {
        return Err(DeterminerError::UnsupportedTreatment);
    }
    let mut codes: Vec<TaxCodeRef> = Vec::new();
    let mut lines = Vec::with_capacity(request.lines.len());
    for line in &request.lines {
        if line.code.retired {
            return Err(DeterminerError::TaxCodeRetired);
        }
        // A cartridge code needs a cartridge determiner; the manual one would tax it at nothing.
        if line.cartridge_code.is_some() {
            return Err(DeterminerError::UnsupportedTreatment);
        }
        let index = match codes
            .iter()
            .position(|code| code.tax_code_id == line.code.tax_code_id)
        {
            Some(index) => index,
            None => {
                codes.push(line.code);
                codes.len() - 1
            }
        };
        lines.push(LineAmount {
            amount: line.amount,
            code: index,
        });
    }
    let flat: Vec<FlatRate> = codes
        .iter()
        .map(|code| FlatRate {
            rate: code.rate,
            mode: code.mode,
            level: code.level,
        })
        .collect();
    let taxes = tax_for_lines(&flat, &lines, request.price_mode)?;
    let mut results = Vec::with_capacity(taxes.len());
    for (line, tax) in request.lines.iter().zip(taxes) {
        let component = |id: i64, role: TaxRole, amount: Money| TaxComponent {
            component_id: id,
            role,
            base_minor: tax.net.minor,
            tax_minor: amount.minor,
            rate: line.code.rate.to_string(),
            rule_version_ids: Vec::new(),
            deferred: false,
            obligation_periods: Vec::new(),
        };
        let components = match request.document_type {
            DocumentType::PurchaseBill | DocumentType::BankSpend => {
                let recoverable = line.code.recoverable_percent;
                let rest = Decimal::from(100_i64) - recoverable;
                let parts = allocate(tax.tax, &[recoverable, rest]).map_err(TaxError::from)?;
                let mut out = Vec::new();
                if recoverable > Decimal::ZERO {
                    out.push(LineComponent {
                        component: component(0, TaxRole::InputRecoverable, parts[0]),
                        account: Some(line.code.input_account),
                    });
                }
                if rest > Decimal::ZERO {
                    out.push(LineComponent {
                        component: component(1, TaxRole::InputIrrecoverable, parts[1]),
                        account: None,
                    });
                }
                out
            }
            _ => vec![LineComponent {
                component: component(0, TaxRole::Output, tax.tax),
                account: Some(line.code.output_account),
            }],
        };
        results.push(LineTaxResult {
            net: tax.net,
            tax: tax.tax,
            gross: tax.gross,
            components,
        });
    }
    Ok(TaxResult {
        lines: results,
        pin_set_id: None,
        module_versions: Vec::new(),
        reference_dates: Vec::new(),
        computed_dates: Vec::new(),
    })
}

/// `l2.documents.manual_statutory_period_for`: per obligation, the statutory
/// period that contains the document's date. There are no period records
/// before S08, so the list is empty.
pub fn manual_statutory_period_for(
    _request: &PeriodRequest,
) -> Result<Vec<ObligationPeriod>, DeterminerError> {
    Ok(Vec::new())
}

/// `l2.documents.manual_statutory_period_for` over the ledger: the statutory period of
/// obligation `manual` that contains the document's date, when one is defined (S08).
/// A tax-affecting posting into a Finalised one is refused by `l1.posting.validate`.
///
/// Errors: `NotFound` when the book has no record.
pub fn manual_statutory_periods(
    ledger: &(impl aurion_l1_ledger::LedgerRead + ?Sized),
    request: &PeriodRequest,
) -> Result<Vec<ObligationPeriod>, aurion_l1_ledger::LedgerError> {
    let book = aurion_l1_ledger::chart::book(ledger)?;
    let found = aurion_l1_ledger::period::list_statutory_periods(
        ledger,
        &aurion_l1_ledger::period::StatutoryPeriodFilter {
            book_id: book.book_id,
            obligation: Some(aurion_l1_ledger::period::MANUAL_OBLIGATION.to_owned()),
            containing: Some(request.dates.date),
            state: None,
        },
    )?;
    Ok(found
        .into_iter()
        .map(|period| ObligationPeriod {
            obligation: period.obligation,
            period_id: period.statutory_period_id.to_string(),
        })
        .collect())
}

/// The determiner of a vault with no cartridge pinned (D-20).
#[derive(Debug, Clone, Copy, Default)]
pub struct ManualTaxDeterminer;

impl TaxDeterminer for ManualTaxDeterminer {
    fn tax_for_document(&self, request: &TaxRequest) -> Result<TaxResult, DeterminerError> {
        manual_tax_for_document(request)
    }

    fn statutory_period_for(
        &self,
        request: &PeriodRequest,
    ) -> Result<Vec<ObligationPeriod>, DeterminerError> {
        manual_statutory_period_for(request)
    }
}
