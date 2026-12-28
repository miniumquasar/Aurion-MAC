//! The draft of a recapitulative statement (S26, 06 "EU VAT overlay"): the overlay's map for
//! the pinned national cartridge, one line per customer identifier and box, built from the
//! stored components of a `recap` period. The customer's identifier is read here and never
//! handed to a cartridge (D-189).

use std::collections::btree_map::{BTreeMap, Entry};

use aurion_cartridge_api::round_to_unit;
use aurion_l1_ledger::period::StatutoryPeriodView;
use aurion_l1_ledger::posting::DocumentId;
use aurion_l1_ledger::{LedgerError, LedgerRead, chart};
use aurion_l2_subledger::documents::{document_contact, party_facts};

use super::{
    BoxValue, Definition, DrillRef, Keep, PeriodSelector, ReturnDraft, ReturnError, compile_map,
    facts_of, raw,
};
use crate::tax_module::PinnedTaxDeterminer;

/// The customer's tax identifier as it stands now, spaces left out, which groups the lines:
/// one line per identifier, not per contact record.
fn identifier_of(ledger: &(impl LedgerRead + ?Sized), document: DocumentId) -> Result<String, ReturnError> {
    let broken = |_| ReturnError::Ledger(LedgerError::ShapeInvalid);
    let Some(contact) = document_contact(ledger, document).map_err(broken)? else {
        return Ok(format!("no contact (document {document})"));
    };
    let identifier: String = party_facts(ledger, contact)
        .map_err(broken)?
        .tax_identifier
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    Ok(if identifier.is_empty() { format!("no identifier (contact {contact})") } else { identifier })
}

pub(super) fn build(
    ledger: &(impl LedgerRead + ?Sized),
    determiner: &PinnedTaxDeterminer,
    view: &StatutoryPeriodView,
) -> Result<ReturnDraft, ReturnError> {
    let text = determiner.overlay_report_map().ok_or(ReturnError::NotFound)?;
    let layouts = compile_map(PeriodSelector::Statutory(view.statutory_period_id), text)?;
    let end = view.end.to_string();
    // A layout with no box is a tombstone: no map is in force from that day.
    let layout = layouts
        .iter()
        .rev()
        .find(|layout| layout.cartridge.as_deref() == Some(determiner.national_id()) && layout.valid_from <= end)
        .filter(|layout| !layout.boxes.is_empty())
        .ok_or(ReturnError::NoLayoutInForce)?;
    let facts = facts_of(ledger, determiner, view)?;
    let unit = 10_i64.pow(u32::from(chart::book(ledger)?.base_currency.exponent()));
    let mut identifiers = BTreeMap::new();
    for fact in &facts {
        if let Entry::Vacant(slot) = identifiers.entry(fact.source) {
            slot.insert(identifier_of(ledger, fact.source)?);
        }
    }
    let mut boxes = Vec::new();
    let mut notes = layout.notes.clone();
    for spec in &layout.boxes {
        let Definition::Terms(terms) = &spec.definition else {
            return Err(ReturnError::LayoutInvalid("a statement box takes terms".to_owned()));
        };
        let mut groups: BTreeMap<&str, (i64, Vec<DrillRef>)> = BTreeMap::new();
        for term in terms {
            for fact in facts.iter().filter(|fact| {
                term.roles.contains(&fact.role)
                    && spec.credit_notes.is_none_or(|wanted| wanted == fact.credit_note)
                    && term.components.as_ref().is_none_or(|names| {
                        fact.name.as_ref().is_some_and(|name| names.contains(name))
                    })
            }) {
                let group = groups.entry(identifiers[&fact.source].as_str()).or_default();
                let amount = if term.tax { fact.tax } else { fact.base };
                group.0 = group.0.checked_add(amount).ok_or(ReturnError::Ledger(LedgerError::ShapeInvalid))?;
                group.1.push(DrillRef {
                    document_id: fact.document_id.to_string(),
                    line_index: fact.line_index,
                    component_id: fact.component_id,
                    base_minor: fact.base,
                    tax_minor: fact.tax,
                });
            }
        }
        for (identifier, (sum, drill)) in groups {
            let sum = if spec.negate { -sum } else { sum };
            // Rounded once, after the customer's amounts are summed.
            let value = if spec.round { round_to_unit(sum, unit) } else { sum };
            let box_id = format!("{}/{identifier}", spec.id);
            let kept = match spec.keep {
                Keep::All => true,
                Keep::Positive => value > 0,
                Keep::NonZero => value != 0,
            };
            if !spec.checked || !kept {
                notes.push(format!("{box_id}: no line; the amount rounds to zero or is negative."));
                continue;
            }
            if value < 0 && spec.keep == Keep::NonZero {
                notes.push(format!("{box_id}: the balance is negative. No source read says how to declare it."));
            }
            boxes.push(BoxValue {
                box_id,
                label: format!("{}: {identifier}", spec.label),
                value_minor: value,
                whole_units: spec.whole_units,
                direction: None,
                drill,
            });
        }
    }
    if facts.is_empty() {
        notes.push("No supply of the statement falls in this period: there is no line.".to_owned());
    }
    let finalised: bool = ledger.read_sql().query_row(
        "SELECT EXISTS (SELECT 1 FROM l1_statutory_period_state \
         WHERE statutory_period_id = ?1 AND state = 'finalised')",
        [raw(view.statutory_period_id)?],
        |row| row.get(0),
    )?;
    if finalised {
        notes.extend(layout.correction.clone());
    }
    Ok(ReturnDraft {
        obligation: aurion_cartridge_api::RECAP.to_owned(),
        statutory_period_id: view.statutory_period_id.to_string(),
        period_code: view.code.clone(),
        start: view.start.to_string(),
        end,
        layout_valid_from: layout.valid_from.clone(),
        boxes,
        omitted: Vec::new(),
        notes,
        review: None,
    })
}
