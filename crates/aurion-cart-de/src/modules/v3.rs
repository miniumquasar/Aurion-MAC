//! Module version 3 (S25): the intra-Community and EU-service treatments, each the national
//! mapping of the fact the EU overlay found on the line, and the recapitulative statement as
//! a second obligation. Every other figure is version 1's and every other line of the return
//! version 2's.
//!
//! Sources: the Germany outline ("Invoice taxes", "Purchase taxes", return map) with DE-U11,
//! U13, U24 of `docs/research/DE.md`, and EU-U07, U13 and the decisions D2, D3 and D7 of
//! `docs/research/EU.md`. The line of a distance sale (Zeile 36, Kz 45) is inferred from the
//! form's wording.

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartDueDate, CartPeriod, CartPeriodState, CartRole, CartTaxCode,
    CodeBox, CodeBoxes, ConfigurationValues, DraftFacts, ENTITY_STATE, ENTITY_VAT_IDENTIFIED,
    LineRules, LineTreatment, OVERLAY_FACT, OVERLAY_MOVEMENT, OVERLAY_SERVICE_RULE, ObligationId,
    PeriodAssignment, PeriodFacts, RECAP, ResolvedRule, ReturnComponent, RuleNeeds, TaxError,
    TaxFacts, TaxTreatment, TreatmentPart, line_fact_key, round_to_unit,
};

use super::{v1, v2};
use crate::{USTVA, USTVA_DUE};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 3;

/// The return map of this module version.
pub const RETURNS: &str = include_str!("../../data/returns_v3.json");

/// The entity's own tax identifier; empty means it holds none.
pub const VAT_ID: &str = "de.vat_id";
/// Whether the statement of services is filed by the month (UStG s.18a(3)).
pub const SERVICES_MONTHLY: &str = "de.zm_services_monthly";
const GOODS_PERIOD: &str = "de.zm_goods_period";
const RECAP_DUE: &str = "de.zm.due";

/// Above this goods total of a quarter the statement of goods is monthly
/// [UStG s.18a(1) S.2].
pub const GOODS_QUARTERLY_UP_TO: i64 = 5_000_000;

const ICS: &str = "de.s.ics";
const EU_SERVICE: &str = "de.s.eusrv";
const DISTANCE: &str = "de.s.ds";
const DISTANCE_REDUCED: &str = "de.s.ds7";
const ACQUISITION: &str = "de.p.ica";
const EU_SERVICE_BOUGHT: &str = "de.p.eusrv";

const RATE: &str = "eu.vat.rate.standard.";
const DISTANCE_FACT: &str = "eu.fact.ds";

fn check(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION { Ok(()) } else { Err(TaxError::UnsupportedTreatment) }
}

/// Version 1's codes and the six across a border.
#[must_use]
pub fn tax_codes() -> Vec<CartTaxCode> {
    let mut codes = v1::tax_codes();
    codes.extend(
        [
            (ICS, "Sales: goods to a business in another EU state (intra-Community supply)", true),
            (EU_SERVICE, "Sales: service to a business in another EU state, the customer owes the tax", true),
            (DISTANCE, "Sales: goods sent to a consumer in another EU state, standard rate", true),
            (DISTANCE_REDUCED, "Sales: goods sent to a consumer in another EU state, reduced rate", true),
            (ACQUISITION, "Purchases: goods from a business in another EU state (intra-Community acquisition)", false),
            (EU_SERVICE_BOUGHT, "Purchases: service of a supplier in another EU state, the buyer owes the tax", false),
        ]
        .map(|(code, name, sales)| CartTaxCode { code: code.to_owned(), name: name.to_owned(), sales }),
    );
    codes
}

/// The movement or the service rule of a code; a domestic code has neither.
fn attribute(code: &str) -> Option<(&'static str, &'static str)> {
    Some(match code {
        ICS | DISTANCE | DISTANCE_REDUCED => (OVERLAY_MOVEMENT, "dispatch"),
        ACQUISITION => (OVERLAY_MOVEMENT, "arrival"),
        EU_SERVICE | EU_SERVICE_BOUGHT => (OVERLAY_SERVICE_RULE, "general"),
        _ => return None,
    })
}

#[must_use]
pub fn overlay_inputs(facts: &TaxFacts) -> ConfigurationValues {
    let mut values = ConfigurationValues::default();
    for (index, line) in facts.lines.iter().enumerate() {
        if let Some((key, value)) = attribute(&line.tax_code) {
            values.0.insert(line_fact_key(index, key), value.to_owned());
        }
    }
    let identified = facts.configuration.0.get(VAT_ID).is_some_and(|id| !id.is_empty());
    values.0.insert(ENTITY_STATE.to_owned(), "DE".to_owned());
    values.0.insert(ENTITY_VAT_IDENTIFIED.to_owned(), identified.to_string());
    values
}

/// The fact the host found on the line, or none when no overlay was asked.
fn fact(facts: &TaxFacts, line: usize) -> Option<&str> {
    facts.line_fact(line, OVERLAY_FACT)
}

fn sold_across(facts: &TaxFacts, line: usize) -> bool {
    fact(facts, line) == Some("DistanceSaleOss")
}

/// Each code across a border is that of its fact: with another fact, or with no overlay, it
/// is refused, and so is a domestic code that carries a fact.
fn check_facts(facts: &TaxFacts) -> Result<(), TaxError> {
    for (index, line) in facts.lines.iter().enumerate() {
        let found = fact(facts, index);
        let fits = match line.tax_code.as_str() {
            ICS => found == Some("IcSupplyGoods"),
            EU_SERVICE => found == Some("B2bServiceReverseCharge(Sold)"),
            ACQUISITION => found == Some("IcAcquisitionGoods"),
            EU_SERVICE_BOUGHT => found == Some("B2bServiceReverseCharge(Bought)"),
            DISTANCE => matches!(found, Some("DistanceSaleOss" | "None")),
            // Reduced rates of the other states are not researched (EU-U02).
            DISTANCE_REDUCED => found == Some("None"),
            _ => matches!(found, None | Some("None")),
        };
        if !fits {
            return Err(TaxError::UnsupportedTreatment);
        }
    }
    Ok(())
}

/// The lines that carry no German tax: intra-Community supplies, EU services sold and
/// distance sales taxed where the goods arrive.
fn foreign(facts: &TaxFacts, line: usize) -> bool {
    matches!(facts.lines[line].tax_code.as_str(), ICS | EU_SERVICE) || sold_across(facts, line)
}

/// The facts as versions 1 and 2 read them.
fn as_version_two(facts: &TaxFacts) -> TaxFacts {
    let mut known = facts.clone();
    for (index, line) in known.lines.iter_mut().enumerate() {
        let stand_in = match line.tax_code.as_str() {
            _ if foreign(facts, index) => "de.s.ex43",
            DISTANCE => "de.s.19",
            DISTANCE_REDUCED => "de.s.7",
            ACQUISITION | EU_SERVICE_BOUGHT => "de.p.rc.nx",
            _ => continue,
        };
        line.tax_code = stand_in.to_owned();
    }
    known
}

/// The last day of the month of `date`.
fn month_end(year: i64, month: i64) -> Option<String> {
    let index = year * 12 + month;
    let next = format!("{:04}-{:02}-01", index.div_euclid(12), index.rem_euclid(12) + 1);
    Some(date_from_days(days_from_date(&next)? - 1))
}

fn year_month(date: &str) -> Option<(i64, i64)> {
    Some((date.get(0..4)?.parse().ok()?, date.get(5..7)?.parse().ok()?))
}

/// `ig` [Directive 2006/112/EC arts. 67, 69, 222]: the day the invoice was issued, at the
/// latest the 15th of the month after the supply.
fn invoice_day(dates: &CartDates) -> String {
    let issued = dates.document_date.as_ref().unwrap_or(&dates.date);
    let latest = dates.supply_date.as_deref().and_then(year_month).map(|(year, month)| {
        let index = year * 12 + month;
        format!("{:04}-{:02}-15", index.div_euclid(12), index.rem_euclid(12) + 1)
    });
    match latest {
        Some(latest) if latest < *issued => latest,
        _ => issued.clone(),
    }
}

pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check(module_version)?;
    check_facts(facts)?;
    let mut needs = v2::rule_needs(v2::MODULE_VERSION, &as_version_two(facts))?;
    let dates = &facts.dates;
    for (index, (line, need)) in facts.lines.iter().zip(&mut needs.lines).enumerate() {
        let code = line.tax_code.as_str();
        // Money received before the supply of a service or a distance sale is refused
        // (decision D3).
        let early = facts.kind == CartDocumentKind::BankReceive
            && (code == EU_SERVICE || sold_across(facts, index))
            && dates.supply_date.as_ref().is_some_and(|supply| *supply > dates.date);
        if early {
            return Err(TaxError::UnsupportedTreatment);
        }
        if !facts.kind.is_credit_note() {
            match code {
                ICS => need.reference_date = invoice_day(dates),
                // The end of the return period of the performance [UStG s.13b(1)].
                EU_SERVICE_BOUGHT => {
                    need.reference_date = dates
                        .supply_date
                        .as_ref()
                        .or(dates.document_date.as_ref())
                        .unwrap_or(&dates.date)
                        .clone();
                }
                _ => {}
            }
        }
        // No German rate applies to these.
        if foreign(facts, index) {
            need.rule_ids.clear();
        }
    }
    Ok(needs)
}

pub fn determine_tax(module_version: u64, facts: &TaxFacts, rules: &[LineRules]) -> Result<TaxTreatment, TaxError> {
    check(module_version)?;
    check_facts(facts)?;
    let mut treatment = v1::determine_tax(v1::MODULE_VERSION, &as_version_two(facts), rules)?;
    for (index, ((line, decided), own)) in facts.lines.iter().zip(&mut treatment.lines).zip(rules).enumerate() {
        let code = line.tax_code.as_str();
        let component = match code {
            ICS => "out.ics",
            EU_SERVICE => "out.eusrv",
            ACQUISITION => "rc.ica",
            EU_SERVICE_BOUGHT => "rc.eusrv",
            _ if sold_across(facts, index) => "out.oss",
            DISTANCE | DISTANCE_REDUCED => {
                decided.treatment = code.to_owned();
                continue;
            }
            _ => continue,
        };
        decided.treatment = code.to_owned();
        if component == "out.oss" {
            // The tax of a receipts-basis vault would be released to the home tax account.
            if facts.configuration.0.get("de.taxation_basis").is_some_and(|basis| basis == "receipts") {
                return Err(TaxError::UnsupportedTreatment);
            }
            let rate = own
                .rules
                .iter()
                .find(|rule| rule.rule_id.starts_with(RATE))
                .ok_or_else(|| TaxError::RuleMissing(RATE.to_owned()))?;
            *decided = LineTreatment {
                treatment: code.to_owned(),
                parts: vec![TreatmentPart {
                    component: component.to_owned(),
                    role: CartRole::Output,
                    account_role: Some("output_tax".to_owned()),
                    percent: 100,
                }],
                rate_rule: Some(rate.rule_id.clone()),
                reverse_charge: false,
            };
        } else {
            for part in &mut decided.parts {
                // A small business's input side stays the one that is not deductible.
                if part.component != "rc.irr" {
                    part.component = component.to_owned();
                }
            }
        }
    }
    Ok(treatment)
}

/// The name of the component a code gives; `rule_version_ids` tells a distance sale taxed
/// abroad from one taxed at home.
#[must_use]
pub fn component_name(tax_code: &str, role: CartRole, rule_version_ids: &[String]) -> Option<String> {
    let held = |rule: &str| rule_version_ids.iter().any(|id| id.split('/').nth(2) == Some(rule));
    let name = match tax_code {
        ICS => "out.ics",
        EU_SERVICE => "out.eusrv",
        DISTANCE if held(DISTANCE_FACT) => "out.oss",
        DISTANCE => "out.19",
        DISTANCE_REDUCED => "out.7",
        ACQUISITION | EU_SERVICE_BOUGHT => {
            let stand_in = v2::component_name("de.p.rc.nx", role, rule_version_ids)?;
            return Some(match stand_in.as_str() {
                "rc.irr" => stand_in,
                _ if tax_code == ACQUISITION => "rc.ica".to_owned(),
                _ => "rc.eusrv".to_owned(),
            });
        }
        _ => return v2::component_name(tax_code, role, rule_version_ids),
    };
    Some(name.to_owned())
}

/// The last day of the calendar quarter of `date`.
fn quarter_end(date: &str) -> Option<String> {
    let (year, month) = year_month(date)?;
    month_end(year, (month + 2) / 3 * 3)
}

fn services_monthly(configuration: &ConfigurationValues) -> bool {
    configuration.0.get(SERVICES_MONTHLY).is_some_and(|value| value == "true")
}

/// The date that picks the `recap` period: the reference date, a credit note's own date
/// (EU-U13), and for a service filed by the quarter the last day of that quarter, so that it
/// falls in the statement of its last month [UStG s.18a(2)].
#[must_use]
pub fn recap_date(facts: &TaxFacts, line: usize, reference: &str) -> Option<String> {
    let code = facts.lines.get(line)?.tax_code.as_str();
    if !matches!(code, ICS | EU_SERVICE) {
        return None;
    }
    let dates = &facts.dates;
    let day = if facts.kind.is_credit_note() {
        dates.document_date.clone().unwrap_or_else(|| dates.date.clone())
    } else {
        reference.to_owned()
    };
    if code == EU_SERVICE && !services_monthly(&facts.configuration) {
        return quarter_end(&day);
    }
    Some(day)
}

#[must_use]
pub fn recap_goods_limit(configuration: &ConfigurationValues) -> Option<i64> {
    let quarterly = configuration.0.get(GOODS_PERIOD).is_some_and(|value| value == "quarterly");
    quarterly.then_some(GOODS_QUARTERLY_UP_TO)
}

fn return_like(obligation: &ObligationId) -> ObligationId {
    ObligationId(if obligation.0 == RECAP { USTVA.to_owned() } else { obligation.0.clone() })
}

/// The `recap` periods are quarters when goods are filed by the quarter and services are not
/// filed by the month; months otherwise (filing by the month is always open).
pub fn recap_periods(configuration: &ConfigurationValues, date: &str) -> Result<Vec<CartPeriod>, TaxError> {
    let quarterly = recap_goods_limit(configuration).is_some() && !services_monthly(configuration);
    let frequency = if quarterly { "quarterly" } else { "monthly" };
    let mut as_return = ConfigurationValues::default();
    as_return.0.insert("de.ustva_frequency".to_owned(), frequency.to_owned());
    v1::calendar::periods(v1::MODULE_VERSION, &return_like(&ObligationId(RECAP.to_owned())), &as_return, date)
}

/// The statement is due on the 25th day after its period [UStG s.18a(1)], off a weekend to
/// the next working day (decision D11); the standing extension does not apply to it.
#[must_use]
pub fn recap_due_date(period: &CartPeriod, rules: &[ResolvedRule]) -> Option<CartDueDate> {
    let rule = rules.iter().find(|rule| rule.rule_id == RECAP_DUE)?;
    let day: String = rule
        .payload
        .split("\"goods_day_after_month\"")
        .nth(1)?
        .trim_start_matches([':', ' '])
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let as_return = ResolvedRule {
        rule_id: USTVA_DUE.to_owned(),
        version_id: rule.version_id.clone(),
        payload: format!("{{\"day_after_period_end\":{day},\"standing_extension_months\":0}}"),
    };
    v1::calendar::due_date(
        v1::MODULE_VERSION,
        &ObligationId(USTVA.to_owned()),
        &ConfigurationValues::default(),
        period,
        &[as_return],
    )
}

/// The return's period is version 2's. A `recap` period is the one that holds the date; a
/// Finalised one is given only to a document dated in it, so that the ledger refuses the
/// commit by its name, and nothing is filed late (decision D12).
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check(module_version)?;
    if obligation.0 != RECAP {
        return v2::statutory_period_of(v2::MODULE_VERSION, obligation, facts);
    }
    let holds = |period: &CartPeriod, day: &str| period.start.as_str() <= day && day <= period.end.as_str();
    facts
        .periods
        .iter()
        .find(|period| holds(period, &facts.reference_date))
        .filter(|period| period.state != CartPeriodState::Finalised || holds(period, &facts.date))
        .map(|period| PeriodAssignment { period_code: period.code.clone(), origin_code: None })
        .ok_or(TaxError::NoStatutoryPeriod)
}

/// Version 2's lines, with Zeilen 35 and 36 for EU services sold and distance sales.
pub fn code_boxes(
    module_version: u64,
    unit: i64,
    components: &[ReturnComponent],
    draft: &DraftFacts<'_>,
) -> Result<CodeBoxes, TaxError> {
    check(module_version)?;
    let own = [
        ("21", "out.eusrv", "Zeile 35 (Kz 21): Nicht steuerbare sonstige Leistungen gemäß § 18b Satz 1 Nummer 2 UStG"),
        ("45", "out.oss", "Zeile 36 (Kz 45): Übrige nicht steuerbare Umsätze (Leistungsort nicht im Inland)"),
    ];
    let named = |component: &ReturnComponent| own.iter().any(|(_, name, _)| component.name.as_deref() == Some(*name));
    // The places of the others among all the components.
    let kept: Vec<usize> = (0..components.len()).filter(|&at| !named(&components[at])).collect();
    let others: Vec<ReturnComponent> = kept.iter().map(|&at| components[at].clone()).collect();
    let notes: Vec<usize> = (0..kept.len()).filter(|&at| draft.credit_notes.contains(&kept[at])).collect();
    let inner = DraftFacts { credit_notes: &notes, ..*draft };
    let mut out = v2::code_boxes(v2::MODULE_VERSION, unit, &others, &inner)?;
    for made in &mut out.boxes {
        for part in &mut made.parts {
            *part = kept.get(*part).copied().ok_or(TaxError::UnsupportedTreatment)?;
        }
    }
    let before = out.boxes.iter().position(|made| made.box_id == "Z37").unwrap_or(out.boxes.len());
    for (at, (id, name, label)) in (before..).zip(own) {
        let parts: Vec<usize> =
            (0..components.len()).filter(|&at| components[at].name.as_deref() == Some(name)).collect();
        let base = parts
            .iter()
            .try_fold(0_i64, |sum, &at| sum.checked_add(components[at].base_minor))
            .ok_or(TaxError::Overflow)?;
        out.boxes.insert(at, CodeBox {
            box_id: id.to_owned(),
            label: label.to_owned(),
            value_minor: round_to_unit(base, unit),
            whole_units: true,
            parts,
        });
    }
    Ok(out)
}
