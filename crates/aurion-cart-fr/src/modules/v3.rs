//! Module version 3 (S25): the intra-Community and EU-service treatments, each the national
//! mapping of the fact the EU overlay found on the line, the recapitulative statement as a
//! second obligation, and their lines on the CA3. Every other figure and line is version 2's.
//!
//! Sources: the France outline with FR-U10, and the S25 session of `docs/research/FR.md`
//! (notice 3310 N° 50449#29) for the lines; EU-U04, U07, U13 and the decisions D3, D5, D7
//! and D9 of `docs/research/EU.md`.

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartDueDate, CartPeriod, CartPeriodState, CartRole, CartTaxCode,
    CodeBox, CodeBoxes, ConfigurationValues, DraftFacts, ENTITY_STATE, ENTITY_VAT_IDENTIFIED,
    LineRules, LineTreatment, OVERLAY_FACT, OVERLAY_MOVEMENT, OVERLAY_SERVICE_RULE, ObligationId,
    PeriodAssignment, PeriodFacts, RECAP, ResolvedRule, ReturnComponent, RuleNeeds, TaxError,
    TaxFacts, TaxTreatment, TreatmentPart, line_fact_key, round_to_unit,
};

use super::{v1, v2};
use crate::{CA3, CA3_DUE};

/// The return map of this module version.
pub const RETURNS: &str = include_str!("../../data/returns_v3.json");

/// The module version this file is.
pub const MODULE_VERSION: u64 = 3;

/// The entity's own tax identifier; empty means it holds none.
pub const VAT_ID: &str = "fr.vat_id";
/// The rule of the due day of the recapitulative statement.
pub const RECAP_DUE: &str = "fr.recap.due";

const ICS: &str = "fr.s.ics";
const EU_SERVICE: &str = "fr.s.eusrv";
const DISTANCE: &str = "fr.s.ds.";
const ACQUISITION: &str = "fr.p.ica.";
const EU_SERVICE_BOUGHT: &str = "fr.p.srvx.";

const RATE: &str = "eu.vat.rate.standard.";
const DISTANCE_FACT: &str = "eu.fact.ds";

fn check(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION { Ok(()) } else { Err(TaxError::UnsupportedTreatment) }
}

/// Version 2's codes and those across a border.
#[must_use]
pub fn tax_codes() -> Vec<CartTaxCode> {
    let mut codes = v2::tax_codes();
    let code = |id: String, name: String, sales: bool| CartTaxCode { code: id, name, sales };
    codes.push(code(ICS.to_owned(), "Sales: goods to a business in another EU state (intra-Community supply)".to_owned(), true));
    codes.push(code(EU_SERVICE.to_owned(), "Sales: service to a business in another EU state, the customer owes the VAT".to_owned(), true));
    for (rate, words) in [("20", "normal rate"), ("10", "intermediate rate"), ("5_5", "reduced rate"), ("2_1", "super-reduced rate")] {
        codes.push(code(format!("{DISTANCE}{rate}"), format!("Sales: goods sent to a consumer in another EU state, {words}"), true));
        codes.push(code(format!("{ACQUISITION}{rate}"), format!("Purchases: goods from a business in another EU state, the buyer owes the VAT, {words}"), false));
        codes.push(code(format!("{EU_SERVICE_BOUGHT}{rate}"), format!("Purchases: service of a supplier in another EU state, the buyer owes the VAT, {words}"), false));
    }
    codes
}

#[must_use]
pub fn overlay_inputs(facts: &TaxFacts) -> ConfigurationValues {
    let mut values = ConfigurationValues::default();
    for (index, line) in facts.lines.iter().enumerate() {
        let code = line.tax_code.as_str();
        let found = if code == ICS || code.starts_with(DISTANCE) {
            Some((OVERLAY_MOVEMENT, "dispatch"))
        } else if code.starts_with(ACQUISITION) {
            Some((OVERLAY_MOVEMENT, "arrival"))
        } else if code == EU_SERVICE || code.starts_with(EU_SERVICE_BOUGHT) {
            Some((OVERLAY_SERVICE_RULE, "general"))
        } else {
            None
        };
        if let Some((key, value)) = found {
            values.0.insert(line_fact_key(index, key), value.to_owned());
        }
    }
    let identified = facts.configuration.0.get(VAT_ID).is_some_and(|id| !id.is_empty());
    values.0.insert(ENTITY_STATE.to_owned(), "FR".to_owned());
    values.0.insert(ENTITY_VAT_IDENTIFIED.to_owned(), identified.to_string());
    values
}

fn fact(facts: &TaxFacts, line: usize) -> Option<&str> {
    facts.line_fact(line, OVERLAY_FACT)
}

fn sold_across(facts: &TaxFacts, line: usize) -> bool {
    fact(facts, line) == Some("DistanceSaleOss")
}

/// The lines that carry no French tax.
fn foreign(facts: &TaxFacts, line: usize) -> bool {
    matches!(facts.lines[line].tax_code.as_str(), ICS | EU_SERVICE) || sold_across(facts, line)
}

/// Each code across a border is that of its fact; a domestic code carries none.
fn check_facts(facts: &TaxFacts) -> Result<(), TaxError> {
    for (index, line) in facts.lines.iter().enumerate() {
        let (code, found) = (line.tax_code.as_str(), fact(facts, index));
        let fits = if code == ICS {
            found == Some("IcSupplyGoods")
        } else if code == EU_SERVICE {
            found == Some("B2bServiceReverseCharge(Sold)")
        } else if code.starts_with(ACQUISITION) {
            found == Some("IcAcquisitionGoods")
        } else if code.starts_with(EU_SERVICE_BOUGHT) {
            found == Some("B2bServiceReverseCharge(Bought)")
        } else if let Some(rate) = code.strip_prefix(DISTANCE) {
            // Reduced rates of the other states are not researched (EU-U02).
            found == Some("None") || (rate == "20" && found == Some("DistanceSaleOss"))
        } else {
            matches!(found, None | Some("None"))
        };
        if !fits {
            return Err(TaxError::UnsupportedTreatment);
        }
    }
    Ok(())
}

/// The facts as versions 1 and 2 read them.
fn as_version_two(facts: &TaxFacts) -> TaxFacts {
    let mut known = facts.clone();
    for line in &mut known.lines {
        let code = line.tax_code.as_str();
        let stand_in = if code == ICS || code == EU_SERVICE {
            "fr.s.goods.20".to_owned()
        } else if let Some(rate) = code.strip_prefix(DISTANCE) {
            format!("fr.s.goods.{rate}")
        } else if let Some(rate) = code.strip_prefix(ACQUISITION).or_else(|| code.strip_prefix(EU_SERVICE_BOUGHT)) {
            format!("fr.p.rc.ne.{rate}")
        } else {
            continue;
        };
        line.tax_code = stand_in;
    }
    known
}

/// The day the invoice was issued, at the latest the 15th of the month after the supply
/// [CGI 269-2 a bis and b ter; notice 3310, line B2].
fn invoice_day(dates: &CartDates) -> String {
    let issued = dates.document_date.as_ref().unwrap_or(&dates.date);
    let latest = dates.supply_date.as_deref().and_then(|date| {
        let year: i64 = date.get(0..4)?.parse().ok()?;
        let month: i64 = date.get(5..7)?.parse().ok()?;
        let index = year * 12 + month;
        Some(format!("{:04}-{:02}-15", index.div_euclid(12), index.rem_euclid(12) + 1))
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
        // Money received before the supply is refused (decision D3).
        let early = facts.kind == CartDocumentKind::BankReceive
            && (code == EU_SERVICE || sold_across(facts, index))
            && dates.supply_date.as_ref().is_some_and(|supply| *supply > dates.date);
        if early {
            return Err(TaxError::UnsupportedTreatment);
        }
        if !facts.kind.is_credit_note() && (code == ICS || code.starts_with(ACQUISITION)) {
            need.reference_date = invoice_day(dates);
        }
        if foreign(facts, index) {
            need.rule_ids.clear();
        }
    }
    Ok(needs)
}

pub fn determine_tax(module_version: u64, facts: &TaxFacts, rules: &[LineRules]) -> Result<TaxTreatment, TaxError> {
    check(module_version)?;
    check_facts(facts)?;
    // A line with no French tax goes through version 2 as a sale of goods: its rate rule is
    // stood in for, and the whole treatment is replaced below.
    let mut known = rules.to_vec();
    for (index, own) in known.iter_mut().enumerate().take(facts.lines.len()) {
        if foreign(facts, index) {
            own.rules.push(ResolvedRule {
                rule_id: "fr.vat.rate.normal".to_owned(),
                version_id: String::new(),
                payload: String::new(),
            });
        }
    }
    let mut treatment = v2::determine_tax(v2::MODULE_VERSION, &as_version_two(facts), &known)?;
    for (index, ((line, decided), own)) in facts.lines.iter().zip(&mut treatment.lines).zip(rules).enumerate() {
        let code = line.tax_code.as_str();
        if foreign(facts, index) {
            let (component, rate_rule) = if code == ICS {
                ("ics", None)
            } else if code == EU_SERVICE {
                ("eusrv", None)
            } else {
                let rate = own
                    .rules
                    .iter()
                    .find(|rule| rule.rule_id.starts_with(RATE))
                    .ok_or_else(|| TaxError::RuleMissing(RATE.to_owned()))?;
                ("oss", Some(rate.rule_id.clone()))
            };
            *decided = LineTreatment {
                treatment: code.to_owned(),
                parts: vec![TreatmentPart {
                    component: component.to_owned(),
                    role: CartRole::Output,
                    account_role: rate_rule.is_some().then(|| "output_tax".to_owned()),
                    percent: 100,
                }],
                rate_rule,
                reverse_charge: false,
            };
            continue;
        }
        for (prefix, stem) in [(ACQUISITION, "rc.ica"), (EU_SERVICE_BOUGHT, "rc.srvx")] {
            if let Some(rate) = code.strip_prefix(prefix) {
                decided.treatment = code.to_owned();
                for part in &mut decided.parts {
                    part.component = format!("{stem}.{rate}");
                }
            }
        }
        if code.starts_with(DISTANCE) {
            decided.treatment = code.to_owned();
        }
    }
    Ok(treatment)
}

#[must_use]
pub fn component_name(tax_code: &str, rule_version_ids: &[String]) -> Option<String> {
    let held = |rule: &str| rule_version_ids.iter().any(|id| id.split('/').nth(2) == Some(rule));
    Some(if tax_code == ICS {
        "ics".to_owned()
    } else if tax_code == EU_SERVICE {
        "eusrv".to_owned()
    } else if let Some(rate) = tax_code.strip_prefix(DISTANCE) {
        if held(DISTANCE_FACT) { "oss".to_owned() } else { format!("vat.{rate}") }
    } else if let Some(rate) = tax_code.strip_prefix(ACQUISITION) {
        format!("rc.ica.{rate}")
    } else if let Some(rate) = tax_code.strip_prefix(EU_SERVICE_BOUGHT) {
        format!("rc.srvx.{rate}")
    } else {
        return v2::component_name(tax_code);
    })
}

/// The date that picks the `recap` period: the reference date, or a credit note's own date
/// (EU-U13).
#[must_use]
pub fn recap_date(facts: &TaxFacts, line: usize, reference: &str) -> Option<String> {
    let code = facts.lines.get(line)?.tax_code.as_str();
    if !matches!(code, ICS | EU_SERVICE) {
        return None;
    }
    let dates = &facts.dates;
    Some(if facts.kind.is_credit_note() {
        dates.document_date.clone().unwrap_or_else(|| dates.date.clone())
    } else {
        reference.to_owned()
    })
}

/// The `recap` periods are calendar months (decision D5: goods and services alike).
pub fn recap_periods(date: &str) -> Result<Vec<CartPeriod>, TaxError> {
    let mut monthly = ConfigurationValues::default();
    monthly.0.insert("fr.ca3_periodicity".to_owned(), "monthly".to_owned());
    v1::calendar::periods(v1::MODULE_VERSION, &ObligationId(CA3.to_owned()), &monthly, date)
}

/// Easter Sunday of `year` (the Gregorian computus), as days.
fn easter(year: i64) -> Option<i64> {
    let (a, b, c) = (year % 19, year / 100, year % 100);
    let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let sum = h + l - 7 * m + 114;
    days_from_date(&format!("{year:04}-{:02}-{:02}", sum / 31, sum % 31 + 1))
}

/// Whether the day is one the count skips: a Sunday or one of the eleven French public
/// holidays. Saturdays count.
fn skipped(days: i64) -> bool {
    // 1970-01-01 was a Thursday, so 6 is a Sunday.
    if (days + 3).rem_euclid(7) == 6 {
        return true;
    }
    let date = date_from_days(days);
    let fixed = ["01-01", "05-01", "05-08", "07-14", "08-15", "11-01", "11-11", "12-25"];
    let moving = date
        .get(0..4)
        .and_then(|year| year.parse().ok())
        .and_then(easter)
        .is_some_and(|easter| [1, 39, 50].contains(&(days - easter)));
    moving || date.get(5..).is_some_and(|day| fixed.contains(&day))
}

/// The 10th working day of the month after the period [CGI ann. III arts. 96 K, 96 N]: the
/// count that gives every day of the customs calendar of 2023 to 2027 (decision D9).
#[must_use]
pub fn recap_due_date(period: &CartPeriod, rules: &[ResolvedRule]) -> Option<CartDueDate> {
    let payload = &rules.iter().find(|rule| rule.rule_id == RECAP_DUE)?.payload;
    let wanted: u32 = payload
        .split("\"working_day_of_next_month\"")
        .nth(1)?
        .trim_start_matches([':', ' '])
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()?;
    let mut days = days_from_date(&period.end)?;
    let mut counted = 0;
    while counted < wanted {
        days += 1;
        counted += u32::from(!skipped(days));
    }
    Some(CartDueDate { date: date_from_days(days), holidays_applied: true })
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

/// The deadline rules of the recapitulative statement; the CA3's otherwise.
#[must_use]
pub fn deadline_rule(obligation: &ObligationId) -> Option<&'static str> {
    match obligation.0.as_str() {
        RECAP => Some(RECAP_DUE),
        CA3 => Some(CA3_DUE),
        _ => None,
    }
}

/// Version 2's lines with the intra-Community ones filled: B2 and 17 for acquisitions, F2,
/// E2 and E3 for supplies, services and distance sales, F8 for their corrections.
pub fn code_boxes(
    module_version: u64,
    unit: i64,
    components: &[ReturnComponent],
    draft: &DraftFacts<'_>,
) -> Result<CodeBoxes, TaxError> {
    check(module_version)?;
    let stem = |at: usize| {
        let name = components[at].name.as_deref().unwrap_or_default();
        match name {
            "ics" | "eusrv" | "oss" => name,
            _ => name.rsplit_once('.').map_or(name, |(stem, _)| stem),
        }
    };
    // Version 2 knows the buyer's tax as `rc.ne` (line A3) and `rc.neg` (line B4).
    let renamed = |at: usize| {
        let mut component = components[at].clone();
        component.name = component.name.map(|name| name.replacen("rc.srvx.", "rc.ne.", 1).replacen("rc.ica.", "rc.neg.", 1));
        component
    };
    let run = |places: &[usize]| -> Result<CodeBoxes, TaxError> {
        let parts: Vec<ReturnComponent> = places.iter().map(|&at| renamed(at)).collect();
        let notes: Vec<usize> = (0..places.len()).filter(|&at| draft.credit_notes.contains(&places[at])).collect();
        let mut made = v2::code_boxes(v2::MODULE_VERSION, unit, &parts, &DraftFacts { credit_notes: &notes, ..*draft })?;
        for line in &mut made.boxes {
            for part in &mut line.parts {
                *part = places.get(*part).copied().ok_or(TaxError::UnsupportedTreatment)?;
            }
        }
        Ok(made)
    };
    let supplies = ["ics", "eusrv", "oss"];
    let home: Vec<usize> = (0..components.len()).filter(|&at| !supplies.contains(&stem(at))).collect();
    let (acquired, rest): (Vec<usize>, Vec<usize>) = home.iter().partition(|&&at| stem(at) == "rc.ica");
    let (mut out, ica, other) = (run(&home)?, run(&acquired)?, run(&rest)?);

    let line_of = |made: &CodeBoxes, id: &str| made.boxes.iter().find(|line| line.box_id == id).cloned();
    let mut set = |id: &str, from: Option<CodeBox>| {
        if let (Some(line), Some(from)) = (out.boxes.iter_mut().find(|line| line.box_id == id), from) {
            line.value_minor = from.value_minor;
            line.parts = from.parts;
        }
    };
    set("B4", line_of(&other, "B4"));
    set("B2", line_of(&ica, "B4"));

    let new = |id: &str, label: &str, value: i64, parts: Vec<usize>| CodeBox {
        box_id: id.to_owned(),
        label: label.to_owned(),
        value_minor: value,
        whole_units: true,
        parts,
    };
    // What documents come to, and what credit notes take off; no line goes below zero.
    let split = |name: &str| -> Result<(i64, i64, Vec<usize>, Vec<usize>), TaxError> {
        let (mut own, mut notes) = (0_i64, 0_i64);
        let (mut own_parts, mut note_parts) = (Vec::new(), Vec::new());
        for at in (0..components.len()).filter(|&at| stem(at) == name) {
            let note = draft.credit_notes.contains(&at);
            let (sum, parts) = if note { (&mut notes, &mut note_parts) } else { (&mut own, &mut own_parts) };
            *sum = sum.checked_add(components[at].base_minor).ok_or(TaxError::Overflow)?;
            parts.push(at);
        }
        if notes > 0 {
            own = own.checked_add(notes).ok_or(TaxError::Overflow)?;
            own_parts.append(&mut note_parts);
            notes = 0;
        }
        if own < 0 {
            notes = notes.checked_add(own).ok_or(TaxError::Overflow)?;
            note_parts.append(&mut own_parts);
            own = 0;
        }
        Ok((own, notes, own_parts, note_parts))
    };
    let (mut corrections, mut corrected) = (0_i64, Vec::new());
    let mut lines = Vec::new();
    for (id, name, label) in [
        ("E2", "eusrv", "E2 Autres opérations non imposables"),
        ("E3", "oss", "E3 Ventes à distance taxables dans un autre État membre au profit de personnes non assujetties"),
        ("F2", "ics", "F2 (0034) Livraisons intracommunautaires à destination d'une personne assujettie"),
    ] {
        let (own, notes, own_parts, note_parts) = split(name)?;
        lines.push(new(id, label, round_to_unit(own, unit), own_parts));
        corrections = corrections.checked_sub(notes).ok_or(TaxError::Overflow)?;
        corrected.extend(note_parts);
    }
    lines.push(new("F8", "F8 Régularisations des opérations non imposables", round_to_unit(corrections, unit), corrected));
    out.boxes.retain(|line| line.box_id != "F2");
    // E2 and E3 stand before F2 on the form, F8 after it; all before the rate lines.
    let at = out.boxes.iter().position(|line| line.box_id == "08/base").unwrap_or(out.boxes.len());
    out.boxes.splice(at..at, lines);

    let mut tax = 0_i64;
    let mut parts = Vec::new();
    for id in ["08/tax", "09/tax", "9B/tax", "T6/tax"] {
        if let Some(line) = line_of(&ica, id) {
            tax = tax.checked_add(line.value_minor).ok_or(TaxError::Overflow)?;
            parts.extend(line.parts);
        }
    }
    let at = out.boxes.iter().position(|line| line.box_id == "19").unwrap_or(out.boxes.len());
    out.boxes.insert(at, new("17", "17 Dont TVA sur acquisitions intracommunautaires", tax, parts));
    out.omitted.retain(|line| !["E2", "E3", "F8", "17"].contains(&line.as_str()));
    Ok(out)
}
