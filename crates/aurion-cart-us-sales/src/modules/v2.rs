//! Module version 2 (S29): what the draft of Form 01-114 needs on top of version 1. Every
//! figure on a document is version 1's; this version
//! - names each stored component for the boxes of the return map;
//! - computes Items 5, 7a, 7b and 8, which a box selector cannot say (a line per authority,
//!   base times rate);
//! - lets the ledger refuse a document dated in a Finalised period by that name
//!   (`StatutoryPeriodFinalised`); no document is routed to a later period.
//!
//! Sources: `docs/research/US.md` (US-U09, U13, U18 to U21). The choices made where the Owner
//! has not decided (D1, D5, D7, D11) are in the plan of S29.

use std::collections::{BTreeMap, BTreeSet};

use aurion_cartridge_api::tax::tax_of;
use aurion_cartridge_api::{
    CartDueDate, CartPeriod, CartPeriodState, CartPriceMode, CartRole, CodeBox, CodeBoxes,
    ObligationId, PeriodAssignment, PeriodEvent, PeriodFacts, ResolvedRule, ReturnComponent,
    ReviewFigure, TaxError, round_to_unit,
};
use aurion_money::{Decimal, RoundingMode};

use super::v1;
use crate::{State, tx};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 2;

/// The return map of this module version.
pub const RETURNS: &str = include_str!("../../data/tx/returns.json");

/// The layout box whose lines this module computes.
const COMPUTED: &str = "local_and_tax";

/// The name of a stored component: `st` (state tax on a sale) or `st.self` (self-assessed),
/// `st.exempt`, `lc` (a local authority's), `lc.use_local` (local use tax on a purchase whose
/// state tax the seller charged) or `lc.single` (the remote seller's single rate).
#[must_use]
pub fn component_name(state: &State, tax_code: &str, role: CartRole, rule_version_ids: &[String]) -> Option<String> {
    if matches!(tax_code, "ustx.s.cert" | "ustx.s.out") {
        return Some("st.exempt".to_owned());
    }
    // A version id is `<cartridge>/<pack>/<rule>/V<n>`.
    let rules = || rule_version_ids.iter().filter_map(|id| id.split('/').nth(2));
    let name = if rules().any(|rule| rule == tx::RATE_SINGLE_LOCAL) {
        "lc.single"
    } else if rules().any(|rule| rule.starts_with(state.local_rate)) {
        if tax_code == "ustx.p.use_local" { "lc.use_local" } else { "lc" }
    } else if !rules().any(|rule| rule == state.state_rate) {
        return None;
    } else if matches!(role, CartRole::ReverseChargeOutput | CartRole::ReverseChargeInput) {
        "st.self"
    } else {
        "st"
    };
    Some(name.to_owned())
}

/// Version 1's period, except that a document dated in the Finalised period it belongs to is
/// given that period: the ledger then refuses the posting as `StatutoryPeriodFinalised`. A
/// component of a Finalised period on a document dated outside it stays refused here.
pub fn statutory_period_of(
    state: &State,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    let refused = match v1::statutory_period_of(state, v1::MODULE_VERSION, obligation, facts) {
        Err(TaxError::NoStatutoryPeriod) => TaxError::NoStatutoryPeriod,
        other => return other,
    };
    let chosen = match facts.event {
        PeriodEvent::Reversal => facts.date.as_str(),
        _ => facts.reference_date.as_str(),
    };
    let holds = |period: &CartPeriod, date: &str| period.start.as_str() <= date && date <= period.end.as_str();
    facts
        .periods
        .iter()
        .find(|period| period.state == CartPeriodState::Finalised && holds(period, chosen) && holds(period, &facts.date))
        .map(|period| PeriodAssignment { period_code: period.code.clone(), origin_code: None })
        .ok_or(refused)
}

/// The due day the Comptroller prints for the return of `period`: the printed date that
/// falls in the month after it. A period with no printed date has none here: a computed date
/// may only be shown labelled "computed, not printed" (research D2), which has no place yet.
#[must_use]
pub fn due_date(period: &CartPeriod, rules: &[ResolvedRule]) -> Option<CartDueDate> {
    let payload = &rules.iter().find(|rule| rule.rule_id == tx::DUE)?.payload;
    let year: u32 = period.end.get(0..4)?.parse().ok()?;
    let month: u32 = period.end.get(5..7)?.parse().ok()?;
    let next = format!("{:04}-{:02}-", year + month / 12, month % 12 + 1);
    let printed = payload.split("\"printed\"").nth(1)?.split(']').next()?;
    let date = printed.split('"').find(|text| text.starts_with(&next))?;
    Some(CartDueDate { date: date.to_owned(), holidays_applied: true })
}

/// What one group of components comes to: their bases, their tax, where they are and the
/// rates they were computed at.
#[derive(Default)]
struct Group {
    base: i64,
    tax: i64,
    parts: Vec<usize>,
    rates: BTreeSet<String>,
}

impl Group {
    fn add(&mut self, at: usize, component: &ReturnComponent) -> Result<(), TaxError> {
        self.base = self.base.checked_add(component.base_minor).ok_or(TaxError::Overflow)?;
        self.tax = self.tax.checked_add(component.tax_minor).ok_or(TaxError::Overflow)?;
        self.parts.push(at);
        self.rates.insert(component.rate.clone());
        Ok(())
    }

    /// `base` times the group's rate, half a cent up; `None` when the group holds two rates,
    /// which the form's one rate cannot take.
    fn due(&self, base: i64) -> Result<Option<i64>, TaxError> {
        if base == 0 {
            return Ok(Some(0));
        }
        let mut rates = self.rates.iter();
        let (Some(rate), None) = (rates.next(), rates.next()) else {
            return Ok(None);
        };
        let rate: Decimal = rate.parse().map_err(|_| TaxError::UnsupportedTreatment)?;
        tax_of(base, rate, RoundingMode::HalfUp, CartPriceMode::Exclusive).map(Some)
    }
}

fn money(minor: i64, unit: i64) -> String {
    let digits = unit.to_string().len() - 1;
    let sign = if minor < 0 { "-" } else { "" };
    let (whole, rest) = (minor.unsigned_abs() / unit.unsigned_abs(), minor.unsigned_abs() % unit.unsigned_abs());
    format!("{sign}{whole}.{rest:0digits$}")
}

fn line(box_id: &str, label: &str, value_minor: i64, whole_units: bool, parts: Vec<usize>) -> CodeBox {
    CodeBox { box_id: box_id.to_owned(), label: label.to_owned(), value_minor, whole_units, parts }
}

/// Items 5, 7a, 7b, 8, 8a and 8b, then the tax booked on documents beside them (D1).
///
/// # Errors
/// `UnsupportedTreatment` for another box id; `Overflow`.
pub fn code_boxes(
    box_id: &str,
    unit: i64,
    earlier: &BTreeMap<String, i64>,
    components: &[ReturnComponent],
) -> Result<CodeBoxes, TaxError> {
    if box_id != COMPUTED || unit <= 0 {
        return Err(TaxError::UnsupportedTreatment);
    }
    let mut state = Group::default();
    let mut authorities: BTreeMap<i64, Group> = BTreeMap::new();
    let (mut use_local, mut single) = (0_i64, 0_i64);
    for (at, component) in components.iter().enumerate() {
        // Tax charged by a seller is on no line of the form; the input side of a
        // self-assessed tax repeats its output side.
        if !matches!(component.role, CartRole::Output | CartRole::ReverseChargeOutput) {
            continue;
        }
        match component.name.as_deref() {
            Some("st" | "st.self") => state.add(at, component)?,
            Some("lc") => authorities.entry(component.component_id).or_default().add(at, component)?,
            Some("lc.use_local") => use_local += component.tax_minor,
            Some("lc.single") => single += component.tax_minor,
            _ => {}
        }
    }
    let mut out = CodeBoxes::default();
    for (left_out, amount, what) in [
        ("5/use_local", use_local, "local use tax on purchases whose seller charged state tax only (research US-U13, D11)"),
        ("5/single_local", single, "the single local rate of remote sales (no line of the form is checked for it)"),
    ] {
        if amount != 0 {
            out.omitted.push(left_out.to_owned());
            out.notes.push(format!(
                "Left out of Items 5, 7b and 8: tax of {} booked as {what}. Add it yourself.",
                money(amount, unit)
            ));
        }
    }
    let incomplete = use_local != 0 || single != 0;

    let mut bases = BTreeSet::new();
    let (mut local_due, mut local_booked, mut local_parts) = (Some(0_i64), 0_i64, Vec::new());
    for (code, group) in &authorities {
        let base = round_to_unit(group.base, unit);
        bases.insert(base);
        out.boxes.push(line(
            &format!("5/{code}"),
            &format!("Amount subject to local tax, authority {code}"),
            base,
            true,
            group.parts.clone(),
        ));
        match group.due(base)? {
            Some(due) => local_due = local_due.map(|total| total + due),
            None => {
                local_due = None;
                out.notes.push(format!(
                    "Authority {code} was charged at more than one rate in this period, so Item 7b is not worked out."
                ));
            }
        }
        local_booked += group.tax;
        local_parts.extend_from_slice(&group.parts);
    }
    if bases.len() <= 1 && !incomplete {
        out.boxes.push(line(
            "5",
            "Amount subject to local tax (Amount for city, transit, county and SPD must be equal.)",
            bases.first().copied().unwrap_or(0),
            true,
            local_parts.clone(),
        ));
    } else {
        out.omitted.push("5".to_owned());
        if bases.len() > 1 {
            out.notes.push(
                "The local amounts differ between authorities: the instructions ask for the List Supplement \
                 (Form 01-116-A), which AURION does not draft."
                    .to_owned(),
            );
        }
    }

    let state_due = state.due(earlier.get("4").copied().unwrap_or(0))?;
    match state_due {
        Some(due) => {
            out.boxes.push(line("7a", "State tax (include in Item 8a)", due, false, state.parts.clone()));
            out.boxes.push(line("8a", "Total tax due (from all outlets or list supplements): STATE TAX - Column a", due, false, state.parts.clone()));
        }
        None => {
            out.omitted.extend(["7a".to_owned(), "8a".to_owned()]);
            out.notes.push(
                "State tax was charged at more than one rate in this period (for example a credit note for a \
                 sale before a rate change), so Items 7a and 8 are not worked out."
                    .to_owned(),
            );
        }
    }
    match local_due {
        Some(due) => {
            out.boxes.push(line("7b", "Local tax (include in Item 8b)", due, false, local_parts.clone()));
            out.boxes.push(line("8b", "Total tax due (from all outlets or list supplements): LOCAL TAX - Column b", due, false, local_parts.clone()));
        }
        None => out.omitted.extend(["7b".to_owned(), "8b".to_owned()]),
    }
    let total = state_due.zip(local_due).map(|(a, b)| a + b);
    let mut all = state.parts.clone();
    all.extend_from_slice(&local_parts);
    match total {
        Some(total) => out.boxes.push(line("8", "Total tax due (from all outlets or list supplements)", total, false, all.clone())),
        None => out.omitted.push("8".to_owned()),
    }
    out.boxes.push(line("booked.state", "Tax booked on documents: state (not a line of the form)", state.tax, false, state.parts));
    out.boxes.push(line("booked.local", "Tax booked on documents: local (not a line of the form)", local_booked, false, local_parts));
    let difference = total.map(|due| state.tax + local_booked - due);
    if let Some(difference) = difference {
        out.boxes.push(line("difference", "Booked on documents less the tax of Item 8 (not a line of the form)", difference, false, Vec::new()));
    }
    out.review = Some(ReviewFigure {
        item_id: "us.sales_return_difference".to_owned(),
        note: match difference {
            Some(_) => "tax booked on documents less the tax of the Texas return draft".to_owned(),
            None => "the Texas return draft has no total: see its notes".to_owned(),
        },
        value_minor: difference.unwrap_or(0),
        pass: difference == Some(0) && !incomplete,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn component(name: &str, id: i64, base: i64, tax: i64, rate: &str) -> ReturnComponent {
        ReturnComponent {
            name: Some(name.to_owned()),
            role: CartRole::Output,
            component_id: id,
            base_minor: base,
            tax_minor: tax,
            rate: rate.to_owned(),
        }
    }

    fn boxes(four: i64, components: &[ReturnComponent]) -> (Vec<String>, Vec<String>) {
        let earlier = BTreeMap::from([("4".to_owned(), four)]);
        let out = code_boxes(COMPUTED, 100, &earlier, components).expect("boxes");
        let shown = out.boxes.iter().map(|entry| format!("{} {}", entry.box_id, entry.value_minor)).collect();
        (shown, out.omitted)
    }

    #[test]
    fn two_rates_in_a_period_leave_the_tax_items_out() {
        let (shown, omitted) = boxes(
            0,
            &[component("st", 0, 10_000, 700, "0.07"), component("st", 0, -10_000, -625, "0.0625")],
        );
        // Item 4 is nothing: nothing is due, whatever the rates.
        assert!(shown.contains(&"7a 0".to_owned()), "{shown:?} {omitted:?}");
        let (shown, omitted) = boxes(
            20_000,
            &[component("st", 0, 30_000, 2_100, "0.07"), component("st", 0, -10_000, -625, "0.0625")],
        );
        assert_eq!(omitted, ["7a", "8a", "8"]);
        assert!(shown.contains(&"7b 0".to_owned()) && !shown.iter().any(|row| row.starts_with("difference")), "{shown:?}");
    }

    /// Items 5 of unequal authorities are lines only; the single rate is left out.
    #[test]
    fn unequal_local_amounts_and_the_single_rate_are_not_item_5() {
        let (shown, omitted) = boxes(
            30_000,
            &[
                component("st", 0, 30_000, 1_875, "0.0625"),
                component("lc", 2_227_016, 30_000, 300, "0.01"),
                component("lc", 4_175_009, 10_050, 50, "0.005"),
                component("lc.single", 1_777_779, 10_000, 175, "0.0175"),
            ],
        );
        assert_eq!(omitted, ["5/single_local", "5"]);
        // 100.50 to the whole dollar is 101, at 0.5 per cent 0.51 (half a cent up of 0.505).
        for row in ["5/2227016 30000", "5/4175009 10100", "7a 1875", "7b 351", "8 2226", "booked.local 350", "difference -1"] {
            assert!(shown.contains(&row.to_owned()), "{row} in {shown:?}");
        }
    }

    #[test]
    fn the_printed_due_date_is_the_one_of_the_month_after_the_period() {
        let rules = [ResolvedRule {
            rule_id: tx::DUE.to_owned(),
            version_id: "v".to_owned(),
            payload: r#"{"day":"20","printed":["2026-11-20","2026-12-21","2027-01-20"]}"#.to_owned(),
        }];
        let due = |end: &str| {
            let period = CartPeriod { code: String::new(), start: String::new(), end: end.to_owned(), state: CartPeriodState::Open };
            due_date(&period, &rules).map(|due| due.date)
        };
        assert_eq!(due("2026-11-30").as_deref(), Some("2026-12-21"));
        assert_eq!(due("2026-12-31").as_deref(), Some("2027-01-20"));
        assert_eq!(due("2027-01-31"), None);
    }
}
