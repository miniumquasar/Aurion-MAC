//! The EU VAT overlay, module version 1 (S25): the fact of each line of an invoice or a bill
//! (06, "EU VAT overlay", "Fact set" and the invoice and purchase tables). It returns no
//! component: the national module maps the fact (06 section 11). It reads only the facts and
//! the rule versions the host passed in (INV-C09).
//!
//! Sources: the outline, with EU-U06, U07, U10, U11 and the decisions D2 to D8 of
//! `docs/research/EU.md`.

use aurion_cartridge_api::{
    CartDocumentKind, CartIdentifierState, CartPartyKind, ENTITY_STATE, ENTITY_VAT_IDENTIFIED,
    LineNeed, LineRules, OVERLAY_MOVEMENT, OVERLAY_SERVICE_RULE, OverlayFact, RuleNeeds,
    ServiceSide, TaxError, TaxFacts,
};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 1;

const PREFIXES: &str = "eu.vat.prefix_list";
const SUPPLY: &str = "eu.fact.ics";
const ACQUISITION: &str = "eu.fact.ica";
const SERVICE: &str = "eu.fact.srv";
const DISTANCE: &str = "eu.fact.ds";
const RATE: &str = "eu.vat.rate.standard.";
/// The prefix of Northern Ireland, refused by this product until EU-U03 is researched.
const NORTHERN_IRELAND: &str = "XI";

fn check(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION { Ok(()) } else { Err(TaxError::UnsupportedTreatment) }
}

fn setting<'a>(facts: &'a TaxFacts, key: &str) -> &'a str {
    facts.configuration.0.get(key).map_or("", String::as_str)
}

/// The day a fact and its rules are looked up on: the day of the supply (EU-U07), and for a
/// credit note that of the line it corrects.
fn reference_day(facts: &TaxFacts, line: usize) -> String {
    let dates = &facts.dates;
    let original = facts.lines[line].original_reference_date.as_ref();
    if facts.kind.is_credit_note() {
        return original.unwrap_or(&dates.date).clone();
    }
    dates.supply_date.as_ref().or(dates.document_date.as_ref()).unwrap_or(&dates.date).clone()
}

/// The contact's country as a VAT prefix writes it (Greece is EL, art. 215).
fn country(facts: &TaxFacts) -> String {
    let typed = facts.party.country.as_deref().unwrap_or_default().trim().to_ascii_uppercase();
    if typed == "GR" { "EL".to_owned() } else { typed }
}

/// The prefix of the contact's tax identifier; empty when the identifier does not count
/// (none, or `Unchecked`).
fn prefix(facts: &TaxFacts) -> &str {
    if facts.party.identifier_state == CartIdentifierState::Unchecked {
        return "";
    }
    let identifier = facts.party.tax_identifier.as_deref().unwrap_or_default().trim();
    identifier.get(0..2).unwrap_or_default()
}

/// The rules each line needs. The host passes on those that are in force: a missing one is
/// refused by `determine_overlay_fact`, and only where the answer depends on it.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check(module_version)?;
    let lines = (0..facts.lines.len())
        .map(|line| {
            let movement = facts.line_fact(line, OVERLAY_MOVEMENT);
            let mut rule_ids = match movement {
                Some("dispatch") if facts.party.kind == CartPartyKind::Consumer => {
                    vec![DISTANCE.to_owned(), format!("{RATE}{}", country(facts))]
                }
                Some("dispatch") => vec![SUPPLY.to_owned()],
                Some("arrival") => vec![ACQUISITION.to_owned()],
                None if facts.line_fact(line, OVERLAY_SERVICE_RULE).is_some() => vec![SERVICE.to_owned()],
                _ => Vec::new(),
            };
            if !rule_ids.is_empty() {
                rule_ids.push(PREFIXES.to_owned());
            }
            LineNeed { reference_date: reference_day(facts, line), rule_ids }
        })
        .collect();
    Ok(RuleNeeds { lines })
}

/// The texts of `"key":["a","b"]` in a payload.
fn list_of<'a>(payload: &'a str, key: &str) -> Vec<&'a str> {
    payload
        .split(&format!("\"{key}\""))
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .and_then(|list| list.split_once('['))
        .map(|(_, items)| items.split('"').skip(1).step_by(2).collect())
        .unwrap_or_default()
}

fn payload_of<'a>(rules: &'a LineRules, rule_id: &str) -> Result<&'a str, TaxError> {
    rules
        .rules
        .iter()
        .find(|rule| rule.rule_id == rule_id)
        .map(|rule| rule.payload.as_str())
        .ok_or_else(|| TaxError::RuleMissing(rule_id.to_owned()))
}

/// Whether a sale of goods to a consumer of another Member State is taxed there: the owner
/// chose destination from a day, or, from 2027-01-01, registered for the Union scheme (the
/// option of art. 59c(3), decision D7). Destination without the scheme is a registration
/// in that state, which this product does not do.
fn at_destination(facts: &TaxFacts, day: &str, rule: &str) -> Result<bool, TaxError> {
    let started = |key: &str| {
        let from = setting(facts, key);
        !from.is_empty() && from <= day
    };
    let registered = started("eu.oss_union_from");
    let chosen = setting(facts, "eu.ds_taxation") == "destination" && started("eu.ds_taxation_from");
    if chosen && !registered {
        return Err(TaxError::UnsupportedTreatment);
    }
    Ok(chosen || (registered && rule.contains("registration_is_option")))
}

fn fact_of(facts: &TaxFacts, line: usize, rules: &LineRules) -> Result<OverlayFact, TaxError> {
    let movement = facts.line_fact(line, OVERLAY_MOVEMENT);
    let service = facts.line_fact(line, OVERLAY_SERVICE_RULE);
    match movement {
        // Chains and call-off stock are out of scope.
        Some("chain" | "call_off") => return Err(TaxError::UnsupportedTreatment),
        None if service.is_none() => return Ok(OverlayFact::None),
        _ => {}
    }
    let list = payload_of(rules, PREFIXES)?;
    let members = list_of(list, "prefixes");
    let entity = setting(facts, ENTITY_STATE);
    let (country, prefix) = (country(facts), prefix(facts));
    // Another Member State than the entity's.
    let elsewhere = |state: &str| state != entity && members.contains(&state);
    let cross = |fact: OverlayFact, rule: &str| {
        payload_of(rules, rule)?;
        if setting(facts, ENTITY_VAT_IDENTIFIED) != "true" {
            return Err(TaxError::UnsupportedTreatment);
        }
        Ok(fact)
    };
    let northern = prefix == NORTHERN_IRELAND || country == NORTHERN_IRELAND;
    let consumer = facts.party.kind == CartPartyKind::Consumer;
    // A business of another state, known by its identifier; one that only the country puts
    // there has no identifier that counts and is refused.
    let business = |fact: OverlayFact, rule: &str| {
        if elsewhere(prefix) {
            cross(fact, rule)
        } else if prefix != entity && elsewhere(&country) {
            Err(TaxError::UnsupportedTreatment)
        } else {
            Ok(OverlayFact::None)
        }
    };
    if northern {
        return Err(TaxError::UnsupportedTreatment);
    }
    match movement {
        Some("dispatch") if consumer => {
            if !elsewhere(&country) {
                return Ok(OverlayFact::None);
            }
            let rule = payload_of(rules, DISTANCE)?;
            if !at_destination(facts, &reference_day(facts, line), rule)? {
                return Ok(OverlayFact::None);
            }
            payload_of(rules, &format!("{RATE}{country}"))?;
            cross(OverlayFact::DistanceSaleOss, DISTANCE)
        }
        Some("dispatch") => business(OverlayFact::IcSupplyGoods, SUPPLY),
        Some("arrival") => business(OverlayFact::IcAcquisitionGoods, ACQUISITION),
        Some(_) => Err(TaxError::UnsupportedTreatment),
        None => {
            let sold = facts.kind.is_sales();
            // Special place rules and consumer services across a border are EU-U08.
            if service != Some("general") || (sold && consumer) {
                return if elsewhere(&country) || elsewhere(prefix) {
                    Err(TaxError::UnsupportedTreatment)
                } else {
                    Ok(OverlayFact::None)
                };
            }
            if sold {
                business(OverlayFact::B2bServiceReverseCharge(ServiceSide::Sold), SERVICE)
            } else if elsewhere(&country) {
                // The buyer owes when the supplier is not established (art. 196).
                cross(OverlayFact::B2bServiceReverseCharge(ServiceSide::Bought), SERVICE)
            } else {
                Ok(OverlayFact::None)
            }
        }
    }
}

/// `determine_overlay_fact`: one fact per line.
pub fn determine_overlay_fact(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<Vec<OverlayFact>, TaxError> {
    check(module_version)?;
    if rules.len() != facts.lines.len() {
        return Err(TaxError::UnsupportedTreatment);
    }
    rules.iter().enumerate().map(|(line, own)| fact_of(facts, line, own)).collect()
}

/// The fact a posted line carried, from the version ids its components stored
/// (`eu/<pack>/<rule>/V<n>`).
#[must_use]
pub fn stored_fact(rule_version_ids: &[String], kind: CartDocumentKind) -> OverlayFact {
    let held = |rule: &str| rule_version_ids.iter().any(|id| id.split('/').nth(2) == Some(rule));
    if held(SUPPLY) {
        OverlayFact::IcSupplyGoods
    } else if held(ACQUISITION) {
        OverlayFact::IcAcquisitionGoods
    } else if held(SERVICE) {
        let side = if kind.is_sales() { ServiceSide::Sold } else { ServiceSide::Bought };
        OverlayFact::B2bServiceReverseCharge(side)
    } else if held(DISTANCE) {
        OverlayFact::DistanceSaleOss
    } else {
        OverlayFact::None
    }
}
