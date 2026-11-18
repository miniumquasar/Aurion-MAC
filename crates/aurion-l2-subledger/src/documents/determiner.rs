//! The `TaxDeterminer` trait and the built-in `ManualTaxDeterminer` (D-20).
//!
//! L2 calls a determiner and never computes tax inline. Until a cartridge is
//! pinned the determiner is [`ManualTaxDeterminer`], whose rules are the
//! user-defined flat-rate codes of the vault.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::posting::{
    DocumentDates, DocumentType, ObligationPeriod, TaxComponent, TaxRole,
};
use aurion_money::{Decimal, Money, RoundingMode};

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
    /// The code is Retired.
    pub retired: bool,
}

/// One line of a tax request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaxRequestLine {
    /// The amount: net for an exclusive document, gross for an inclusive one.
    pub amount: Money,
    /// Its tax code.
    pub code: TaxCodeRef,
}

/// What the determiner is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxRequest {
    /// The price mode of the document.
    pub price_mode: PriceMode,
    /// The lines.
    pub lines: Vec<TaxRequestLine>,
    /// The document's dates; only a cartridge interprets them.
    pub dates: DocumentDates,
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
    /// The component (role Output, no rule versions for a manual code).
    pub component: TaxComponent,
    /// The account the component credits.
    pub output_account: AccountId,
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

/// The only way L2 obtains tax (D-20). L3 implements it over a pinned
/// cartridge; until then [`ManualTaxDeterminer`] does.
pub trait TaxDeterminer {
    /// The tax of every line of a document.
    fn tax_for_document(&self, request: &TaxRequest) -> Result<TaxResult, DeterminerError>;
    /// The statutory periods a document belongs to, per obligation.
    fn statutory_period_for(
        &self,
        request: &PeriodRequest,
    ) -> Result<Vec<ObligationPeriod>, DeterminerError>;
}

/// `l2.documents.manual_tax_for_document`: one flat-rate Output component per
/// line, rounded with the code's own mode at the code's level.
pub fn manual_tax_for_document(request: &TaxRequest) -> Result<TaxResult, DeterminerError> {
    let mut codes: Vec<TaxCodeRef> = Vec::new();
    let mut lines = Vec::with_capacity(request.lines.len());
    for line in &request.lines {
        if line.code.retired {
            return Err(DeterminerError::TaxCodeRetired);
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
    let results = request
        .lines
        .iter()
        .zip(taxes)
        .map(|(line, tax)| LineTaxResult {
            net: tax.net,
            tax: tax.tax,
            gross: tax.gross,
            component: TaxComponent {
                component_id: 0,
                role: TaxRole::Output,
                base_minor: tax.net.minor,
                tax_minor: tax.tax.minor,
                rate: line.code.rate.to_string(),
                rule_version_ids: Vec::new(),
                deferred: false,
                obligation_periods: Vec::new(),
            },
            output_account: line.code.output_account,
        })
        .collect();
    Ok(TaxResult {
        lines: results,
        pin_set_id: None,
        module_versions: Vec::new(),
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
