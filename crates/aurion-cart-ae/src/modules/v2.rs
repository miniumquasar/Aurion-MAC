//! Module version 2 (S17): the VAT201 draft. Every figure on a document is version 1's; this
//! version only
//! - routes a component whose period is Finalised to the earliest later period that is not,
//!   keeping its origin (06, United Arab Emirates, "Finalised period");
//! - names the date that chose a stored component's period, so that the draft can tell a
//!   routed one;
//! - names the rule and words of the Voluntary Disclosure flag on routed tax.
//!
//! The boxes are selectors of the report map (`data/returns.json`); no box is computed here.
//! Measuring the AED 10,000 limit per origin period is provisional: no primary text says
//! whether it is per error or in aggregate (AE-U17).

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartPeriodState, CartRole, ObligationId, PeriodAssignment,
    PeriodFacts, RoutedWatch, TaxError,
};

use super::v1;

/// The module version this file is.
pub const MODULE_VERSION: u64 = 2;

/// The return map of this module version.
pub const RETURNS: &str = include_str!("../../data/returns.json");

/// Version 1's period; a Finalised one gives the earliest later period that is not Finalised,
/// with the Finalised one as the origin. `NoStatutoryPeriod` when there is none.
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    if module_version != MODULE_VERSION {
        return Err(TaxError::UnsupportedTreatment);
    }
    let mut open = facts.clone();
    for period in &mut open.periods {
        period.state = CartPeriodState::Open;
    }
    let home = v1::statutory_period_of(v1::MODULE_VERSION, obligation, &open)?;
    // The periods come in order of their start.
    let mut from_home = facts.periods.iter().skip_while(|period| period.code != home.period_code);
    if from_home.clone().next().is_none_or(|period| period.state != CartPeriodState::Finalised) {
        return Ok(home);
    }
    let target = from_home
        .find(|period| period.state != CartPeriodState::Finalised)
        .ok_or(TaxError::NoStatutoryPeriod)?;
    Ok(PeriodAssignment {
        period_code: target.code.clone(),
        origin_code: Some(home.period_code),
    })
}

/// The date version 1 chooses a document's period by: for input tax the day the bill was held
/// (`received_date`, else `date`); for output tax the date of supply, or the reference date a
/// human put in its place.
#[must_use]
pub fn routed_from(
    kind: CartDocumentKind,
    role: CartRole,
    dates: &CartDates,
    reference_override: Option<&str>,
) -> String {
    let input_side = matches!(
        role,
        CartRole::InputRecoverable | CartRole::InputIrrecoverable | CartRole::ReverseChargeInput
    );
    // A reverse-charge document's output tax is stored with the period of its input side.
    if input_side || role == CartRole::ReverseChargeOutput {
        return dates.received_date.clone().unwrap_or_else(|| dates.date.clone());
    }
    if let Some(date) = reference_override {
        return date.to_owned();
    }
    if kind.is_credit_note() {
        return dates.date.clone();
    }
    [dates.supply_date.as_ref(), dates.document_date.as_ref()]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(&dates.date)
        .clone()
}

/// The flag on routed net tax above `ae.vat.err.limit` [01 §3.7 #23 Art.10(1)(b)].
#[must_use]
pub fn routed_watch() -> RoutedWatch {
    RoutedWatch {
        item_id: "ae.voluntary_disclosure".to_owned(),
        rule_id: "ae.vat.err.limit".to_owned(),
        limit_key: "aed".to_owned(),
        note: "Voluntary Disclosure flag: net VAT routed from a Finalised period is above the \
               limit of ae.vat.err.limit (AED 10,000.00), measured per origin period \
               (provisional, AE-U17). A person decides; AURION files nothing."
            .to_owned(),
    }
}
