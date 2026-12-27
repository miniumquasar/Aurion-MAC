//! Module version 2 (S32): what the GSTR-3B draft needs on top of version 1. Every figure is
//! version 1's; this version only
//! - gives a nil-rated and an exempt sale a component of no tax (`nil`, `ex`), so that row
//!   3.1(c) is built from stored components;
//! - stores on an inter-State sale to an unregistered person the version of the rule
//!   `in.gstr3b.ur`, so that Table 3.2 shows the sale as it was posted even after the
//!   contact registers;
//! - names each stored component for the box selectors of the return map.
//!
//! A Finalised month refuses, as in version 1.

use aurion_cartridge_api::{
    CartRole, ComputedComponent, LineRules, RuleNeeds, TaxError, TaxFacts, TaxTreatment,
    TreatmentPart,
};

use super::v1;

/// The module version this file is.
pub const MODULE_VERSION: u64 = 2;

/// The rule whose stored version marks a sale of Table 3.2.
const UNREGISTERED: &str = "in.gstr3b.ur";

/// The return map of this module version.
pub const RETURNS: &str = include_str!("../../data/returns.json");

fn check(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION { Ok(()) } else { Err(TaxError::UnsupportedTreatment) }
}

/// Version 1's needs, plus the marker on an inter-State sale to an unregistered person.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check(module_version)?;
    let mut needs = v1::rule_needs(v1::MODULE_VERSION, facts)?;
    let registered = facts.party.tax_identifier.as_deref().is_some_and(|id| !id.trim().is_empty());
    for (line, need) in facts.lines.iter().zip(&mut needs.lines) {
        // The integrated rate rule of a sale: `in.igst.<band>` or `in.srv.igst.<rate>`.
        let inter = need.rule_ids.iter().any(|id| id.split('.').any(|part| part == "igst"));
        if !registered && inter && line.tax_code.starts_with("in.s.") {
            need.rule_ids.push(UNREGISTERED.to_owned());
        }
    }
    Ok(needs)
}

fn marker(rules: &LineRules) -> Option<&str> {
    rules.rules.iter().find(|rule| rule.rule_id == UNREGISTERED).map(|rule| rule.version_id.as_str())
}

pub fn determine_tax(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check(module_version)?;
    let mut treatment = v1::determine_tax(v1::MODULE_VERSION, facts, rules)?;
    for (decided, own) in treatment.lines.iter_mut().zip(rules) {
        let none = match decided.treatment.as_str() {
            "in.s.nil" => Some("nil"),
            "in.s.ex" => Some("ex"),
            _ => None,
        };
        if let Some(component) = none {
            decided.parts.push(TreatmentPart {
                component: component.to_owned(),
                role: CartRole::Output,
                account_role: None,
                percent: 100,
            });
        }
        // The marker, not the contact of today, says who the buyer was.
        for part in &mut decided.parts {
            if part.component == "igst" || part.component == "igst.ur" {
                part.component = if marker(own).is_some() { "igst.ur" } else { "igst" }.to_owned();
            }
        }
    }
    Ok(treatment)
}

pub fn compute_tax(
    module_version: u64,
    treatment: &TaxTreatment,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<Vec<ComputedComponent>, TaxError> {
    check(module_version)?;
    let mut components = v1::compute_tax(v1::MODULE_VERSION, treatment, facts, rules)?;
    for component in &mut components {
        if component.component == "igst.ur"
            && let Some(version) = rules.get(component.line).and_then(marker)
        {
            component.rule_version_ids.push(version.to_owned());
        }
    }
    Ok(components)
}

/// The name the return map selects a stored component by: the tax head of its rate rule,
/// with `.ur`, `.in`, `.rc` or (import of a service) `.rc.imp`.
#[must_use]
pub fn component_name(tax_code: &str, role: CartRole, rule_version_ids: &[String]) -> Option<String> {
    match tax_code {
        "in.s.zero" => return Some("igst.zero".to_owned()),
        "in.s.nil" => return Some("nil".to_owned()),
        "in.s.ex" => return Some("ex".to_owned()),
        _ => {}
    }
    // A version id is `in/<pack>/<rule>/V<n>`.
    let rules = || rule_version_ids.iter().filter_map(|id| id.split('/').nth(2));
    let head = rules().find_map(|rule| rule.split('.').find(|part| ["cgst", "sgst", "utgst", "igst"].contains(part)))?;
    let suffix = match role {
        CartRole::Output if rules().any(|rule| rule == UNREGISTERED) => ".ur",
        CartRole::InputRecoverable | CartRole::InputIrrecoverable => ".in",
        CartRole::ReverseChargeOutput | CartRole::ReverseChargeInput if tax_code.starts_with("in.p.rc.imp.") => ".rc.imp",
        CartRole::ReverseChargeOutput | CartRole::ReverseChargeInput => ".rc",
        _ => "",
    };
    Some(format!("{head}{suffix}"))
}
