//! Module version 2 (S23): the draft of the CA3 (form 3310-CA3-SD 2026). Every figure on a
//! document is version 1's; this version only
//! - adds `fr.p.rc.neg.R`, the goods and art. 259 A services of a supplier not established in
//!   France, which the form puts on line B4 and not with the services of line A3;
//! - builds the lines of the draft from the stored components (`code_boxes`);
//! - gives a Finalised period as the period of a component dated in it, so that the ledger
//!   refuses the commit as `StatutoryPeriodFinalised`.
//!
//! Sources: the form and its notice as recorded in `docs/research/FR.md` (S23 session).

use std::collections::BTreeMap;

use aurion_cartridge_api::{
    CartPeriodState, CartRole, CartTaxCode, CodeBox, CodeBoxes, ComputedComponent, DraftFacts,
    LineRules, ObligationId, PeriodAssignment, PeriodFacts, ReturnComponent, RuleNeeds, TaxError,
    TaxFacts, TaxTreatment, round_to_unit,
};
use aurion_money::Decimal;

use super::v1;

/// The module version this file is.
pub const MODULE_VERSION: u64 = 2;

/// The return map of this module version.
pub const RETURNS: &str = include_str!("../../data/returns.json");

/// The setting that holds line 22, written `YYYY-MM euros`: the month is the first of the
/// period whose return takes the credit.
pub const CREDIT: &str = "fr.ca3_credit_brought_forward";

/// The new codes and the version 1 codes they compute as.
const GOODS: &str = "fr.p.rc.neg.";
const AS: &str = "fr.p.rc.ne.";

fn check(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION { Ok(()) } else { Err(TaxError::UnsupportedTreatment) }
}

/// Version 1's codes and the four of goods bought from a supplier not established in France.
#[must_use]
pub fn tax_codes() -> Vec<CartTaxCode> {
    let mut codes = v1::tax_codes();
    let goods: Vec<CartTaxCode> = codes
        .iter()
        .filter_map(|code| {
            let rate = code.code.strip_prefix(AS)?;
            let words = code.name.rsplit_once(", ").map_or("", |(_, words)| words);
            Some(CartTaxCode {
                code: format!("{GOODS}{rate}"),
                name: format!("Purchases: goods, or services of art. 259 A, of a supplier not established in France, the buyer owes the VAT, {words}"),
                sales: false,
            })
        })
        .collect();
    codes.extend(goods);
    codes
}

/// The facts as version 1 reads them.
fn as_version_one(facts: &TaxFacts) -> TaxFacts {
    let mut facts = facts.clone();
    for line in &mut facts.lines {
        if let Some(rate) = line.tax_code.strip_prefix(GOODS) {
            line.tax_code = format!("{AS}{rate}");
        }
    }
    facts
}

pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check(module_version)?;
    v1::rule_needs(v1::MODULE_VERSION, &as_version_one(facts))
}

pub fn determine_tax(module_version: u64, facts: &TaxFacts, rules: &[LineRules]) -> Result<TaxTreatment, TaxError> {
    check(module_version)?;
    let mut treatment = v1::determine_tax(v1::MODULE_VERSION, &as_version_one(facts), rules)?;
    for (line, decided) in facts.lines.iter().zip(&mut treatment.lines) {
        if let Some(rate) = line.tax_code.strip_prefix(GOODS) {
            decided.treatment.clone_from(&line.tax_code);
            for part in &mut decided.parts {
                part.component = format!("rc.neg.{rate}");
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
    v1::compute_tax(v1::MODULE_VERSION, treatment, facts, rules)
}

#[must_use]
pub fn component_name(tax_code: &str) -> Option<String> {
    match tax_code.strip_prefix(GOODS) {
        Some(rate) => v1::component_name(v1::MODULE_VERSION, &format!("{AS}{rate}"))
            .map(|name| name.replacen("rc.ne.", "rc.neg.", 1)),
        None => v1::component_name(v1::MODULE_VERSION, tax_code),
    }
}

/// Version 1's period. Where version 1 refuses a document dated inside the Finalised period it
/// belongs to, the period itself is given, so that the ledger refuses the commit by its name.
/// The ledger looks at the document's date only, so a document dated outside a Finalised
/// period stays refused here (`NoStatutoryPeriod`): it must never slip into that return.
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check(module_version)?;
    let refused = match v1::statutory_period_of(v1::MODULE_VERSION, obligation, facts) {
        Err(TaxError::NoStatutoryPeriod) => TaxError::NoStatutoryPeriod,
        other => return other,
    };
    let mut open = facts.clone();
    for period in &mut open.periods {
        period.state = CartPeriodState::Open;
    }
    let chosen = v1::statutory_period_of(v1::MODULE_VERSION, obligation, &open)?;
    facts
        .periods
        .iter()
        .find(|period| period.code == chosen.period_code)
        .filter(|period| period.start.as_str() <= facts.date.as_str() && facts.date.as_str() <= period.end.as_str())
        .map(|_| chosen)
        .ok_or(refused)
}

/// Where a component goes: the line of its operation, or of its deduction.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    /// Output tax of a sale: A1.
    Sale,
    /// Tax the buyer owes on a service (A3), on goods (B4), on an import (A4).
    Service,
    Goods,
    Import,
    /// Deductions: line 19; line 20; line 20 and also line 24.
    Asset,
    Other,
    Imported,
}

#[derive(Default, Clone)]
struct Sum {
    base: i64,
    tax: i64,
    parts: Vec<usize>,
}

impl Sum {
    fn add(&mut self, base: i64, tax: i64, parts: &[usize]) -> Result<(), TaxError> {
        self.base = self.base.checked_add(base).ok_or(TaxError::Overflow)?;
        self.tax = self.tax.checked_add(tax).ok_or(TaxError::Overflow)?;
        self.parts.extend_from_slice(parts);
        Ok(())
    }

    fn negative(&self) -> bool {
        self.tax < 0 || (self.tax == 0 && self.base < 0)
    }
}

/// The source of a component and, for output tax, the rate line it sits on; `None` for a
/// component on no line.
fn place(component: &ReturnComponent) -> Option<(Source, &'static str)> {
    let name = component.name.as_deref()?;
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let source = match (component.role, stem) {
        (CartRole::Output, "vat") => Source::Sale,
        (CartRole::ReverseChargeOutput, "rc.ne") => Source::Service,
        (CartRole::ReverseChargeOutput, "rc.neg") => Source::Goods,
        (CartRole::ReverseChargeOutput, "rc.imp") => Source::Import,
        (CartRole::InputRecoverable, "in.immo") => return Some((Source::Asset, "")),
        (CartRole::InputRecoverable, "in") | (CartRole::ReverseChargeInput, "rc.ne" | "rc.neg") => {
            return Some((Source::Other, ""));
        }
        (CartRole::ReverseChargeInput, "rc.imp") => return Some((Source::Imported, "")),
        _ => return None,
    };
    let rate = component.rate.parse::<Decimal>().ok()?;
    let is = |text: &str| text.parse() == Ok(rate);
    let import = source == Source::Import;
    let line = if is("0.20") {
        if import { "I1" } else { "08" }
    } else if is("0.10") {
        if import { "I2" } else { "9B" }
    } else if is("0.055") {
        if import { "I4" } else { "09" }
    } else if is("0.021") {
        if import { "I5" } else { "T6" }
    } else {
        return None;
    };
    Some((source, line))
}

/// Line 22 as the setting holds it: the month and the amount in whole euros.
#[must_use]
pub fn credit(text: &str) -> Option<(&str, i64)> {
    let (month, amount) = text.split_once(' ')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (year, number) = month.split_once('-')?;
    let real = year.len() == 4 && digits(year) && number.len() == 2 && matches!(number.parse::<u8>(), Ok(1..=12));
    (real && digits(amount)).then_some(())?;
    Some((month, amount.parse().ok()?))
}

fn money(minor: i64) -> String {
    let sign = if minor < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", minor.unsigned_abs() / 100, minor.unsigned_abs() % 100)
}

/// The lines of the form this draft leaves out.
const OMITTED: &[&str] = &[
    "A2", "A5", "B1", "B3", "E1", "E2", "E3", "E4", "E5", "E6", "F1", "F3", "F4", "F5", "F6", "F7",
    "F8", "F9", "10", "11", "T1", "T2", "TC", "T3", "T4", "T5", "T7", "13", "P1", "P2", "I3", "I6",
    "5B", "17", "18", "22A", "2C", "2E", "26", "AA", "27", "29", "X5", "Z5", "Y5", "Y6", "AB", "32",
];

/// Every line of the draft, in the order of the form, with the components on no line. The
/// form takes no negative amount: a credit note of a sale goes to lines B5 and 21 and a
/// supplier's to line 15 (notice), and so does whatever else brings a line below zero.
pub fn code_boxes(
    module_version: u64,
    unit: i64,
    components: &[ReturnComponent],
    draft: &DraftFacts<'_>,
) -> Result<CodeBoxes, TaxError> {
    check(module_version)?;
    if unit <= 0 {
        return Err(TaxError::UnsupportedTreatment);
    }
    // For each source and rate line: what documents and releases come to, and what credit
    // notes (and their reversals) come to.
    let mut sums: BTreeMap<(Source, &str), [Sum; 2]> = BTreeMap::new();
    // Components on no line, by name: count, base, tax.
    let mut unmapped: BTreeMap<String, (usize, i64, i64)> = BTreeMap::new();
    for (at, component) in components.iter().enumerate() {
        if let Some(key) = place(component) {
            let note = usize::from(draft.credit_notes.contains(&at));
            sums.entry(key).or_default()[note].add(component.base_minor, component.tax_minor, &[at])?;
        } else {
            let mut name = component.name.clone().unwrap_or_else(|| "with no name".to_owned());
            match component.role {
                CartRole::DeferredOutput | CartRole::DeferredInput => name.push_str(" waiting for payment"),
                CartRole::InputIrrecoverable => name.push_str(" not deductible"),
                _ => {}
            }
            let entry = unmapped.entry(name).or_default();
            entry.0 += 1;
            entry.1 = entry.1.checked_add(component.base_minor).ok_or(TaxError::Overflow)?;
            entry.2 = entry.2.checked_add(component.tax_minor).ok_or(TaxError::Overflow)?;
        }
    }
    for [own, notes] in sums.values_mut() {
        if notes.tax > 0 || (notes.tax == 0 && notes.base > 0) {
            own.add(notes.base, notes.tax, &notes.parts)?;
            *notes = Sum::default();
        }
        if own.negative() {
            notes.add(own.base, own.tax, &own.parts)?;
            *own = Sum::default();
        }
    }

    // The sum of the chosen sources, documents (0) or corrections (1), on one rate line or all.
    let pick = |sources: &[Source], line: Option<&str>, at: usize| -> Result<Sum, TaxError> {
        let mut total = Sum::default();
        for ((source, on), both) in &sums {
            if sources.contains(source) && line.is_none_or(|line| line == *on) {
                total.add(both[at].base, both[at].tax, &both[at].parts)?;
            }
        }
        Ok(total)
    };
    let negated = |value: i64| value.checked_neg().ok_or(TaxError::Overflow);

    let mut out = CodeBoxes::default();
    let mut add = |id: &str, label: &str, value: i64, parts: Vec<usize>| {
        out.boxes.push(CodeBox {
            box_id: id.to_owned(),
            label: label.to_owned(),
            value_minor: value,
            whole_units: true,
            parts,
        });
    };
    use Source::{Asset, Goods, Import, Imported, Other, Sale, Service};

    for (id, sources, label) in [
        ("A1", &[Sale][..], "A1 (0979) Ventes, prestations de services"),
        ("A3", &[Service][..], "A3 (0044) Achats de prestations de services réalisés auprès d'un assujetti non établi en France (article 283-2 du CGI)"),
        ("A4", &[Import][..], "A4 (0056) Importations (autres que les produits pétroliers)"),
    ] {
        let sum = pick(sources, None, 0)?;
        add(id, label, round_to_unit(sum.base, unit), sum.parts);
    }
    add("B2", "B2 (0031) Acquisitions intracommunautaires", 0, Vec::new());
    let sum = pick(&[Goods], None, 0)?;
    add("B4", "B4 (0040) Achats de biens ou de prestations de services réalisés auprès d'un assujetti non établi en France (article 283-1 du CGI)", round_to_unit(sum.base, unit), sum.parts);
    let returned = pick(&[Sale], None, 1)?;
    add("B5", "B5 (0036) Régularisations", round_to_unit(negated(returned.base)?, unit), returned.parts);
    add("F2", "F2 (0034) Livraisons intracommunautaires à destination d'une personne assujettie", 0, Vec::new());

    // The lines that add to 16, and those of 23.
    let (mut gross, mut deductible) = (Sum::default(), Sum::default());
    for (line, sources, label) in [
        ("08", &[Sale, Service, Goods][..], "08 (0207) Taux normal 20 %"),
        ("09", &[Sale, Service, Goods][..], "09 (0105) Taux réduit 5,5 %"),
        ("9B", &[Sale, Service, Goods][..], "9B (0151) Taux réduit 10 %"),
        ("T6", &[Sale, Service, Goods][..], "T6 (1010) Opérations réalisées en France continentale au taux de 2,1 %"),
        ("I1", &[Import][..], "I1 (0210) Importations, taux normal 20 %"),
        ("I2", &[Import][..], "I2 (0211) Importations, taux réduit 10 %"),
        ("I4", &[Import][..], "I4 (0213) Importations, taux réduit 5,5 %"),
        ("I5", &[Import][..], "I5 (0214) Importations, taux réduit 2,1 %"),
    ] {
        let sum = pick(sources, Some(line), 0)?;
        let tax = round_to_unit(sum.tax, unit);
        add(&format!("{line}/base"), &format!("{label}, base hors taxe"), round_to_unit(sum.base, unit), sum.parts.clone());
        add(&format!("{line}/tax"), &format!("{label}, taxe due"), tax, sum.parts.clone());
        gross.add(0, tax, &sum.parts)?;
    }
    let repaid = pick(&[Asset, Other, Imported], None, 1)?;
    let back = round_to_unit(negated(repaid.tax)?, unit);
    add("15", "15 (0600) TVA antérieurement déduite à reverser", back, repaid.parts.clone());
    gross.add(0, back, &repaid.parts)?;
    add("16", "16 Total de la TVA brute due (lignes 08 à 5B)", gross.tax, gross.parts.clone());

    let asset = pick(&[Asset], None, 0)?;
    let other = pick(&[Other, Imported], None, 0)?;
    let cancelled = pick(&[Sale, Service, Goods, Import], None, 1)?;
    for (id, label, value, parts) in [
        ("19", "19 (0703) Biens constituant des immobilisations", round_to_unit(asset.tax, unit), asset.parts),
        ("20", "20 (0702) Autres biens et services", round_to_unit(other.tax, unit), other.parts),
        ("21", "21 (0059) Autre TVA à déduire", round_to_unit(negated(cancelled.tax)?, unit), cancelled.parts),
    ] {
        add(id, label, value, parts.clone());
        deductible.add(0, value, &parts)?;
    }
    let setting = draft.configuration.0.get(CREDIT).map_or("", String::as_str);
    let brought = match credit(setting) {
        Some((month, amount)) if draft.start.starts_with(month) => {
            Some(amount.checked_mul(unit).ok_or(TaxError::Overflow)?)
        }
        _ => None,
    };
    add("22", "22 (8001) Report du crédit apparaissant ligne 27 de la précédente déclaration", brought.unwrap_or(0), Vec::new());
    deductible.add(0, brought.unwrap_or(0), &[])?;
    add("23", "23 Total TVA déductible (ligne 19 à 2C)", deductible.tax, deductible.parts.clone());
    let imported = pick(&[Imported], None, 0)?;
    add("24", "24 (0710) Dont TVA déductible sur importations hors produits pétroliers", round_to_unit(imported.tax, unit), imported.parts);

    let left = gross.tax.checked_sub(deductible.tax).ok_or(TaxError::Overflow)?;
    let mut all = gross.parts;
    all.extend(deductible.parts);
    all.sort_unstable();
    all.dedup();
    add("TD", "TD (8900) TVA due (ligne 16 – ligne 23)", left.max(0), all.clone());
    add("25", "25 (0705) Crédit de TVA (ligne 23 – ligne 16)", negated(left)?.max(0), all.clone());
    add("28", "28 (8901) TVA nette due (ligne TD – ligne X5)", left.max(0), all);

    out.omitted = OMITTED.iter().map(|line| (*line).to_owned()).collect();
    if brought.is_none() {
        out.notes.push(format!(
            "Line 22 is zero. A credit carried from the previous return is entered in {CREDIT}, written as the first month of this period, a space and whole euros."
        ));
    }
    if draft.start >= "2027" {
        out.notes.push("This period is after 2026: the 2027 form has not been read, so the 2026 lines are shown.".to_owned());
    }
    for (name, (count, base, tax)) in unmapped {
        out.notes.push(format!(
            "On no line: {name}, {count} component(s), base {}, tax {}.",
            money(base),
            money(tax)
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use aurion_cartridge_api::ConfigurationValues;

    use super::*;

    fn part(name: &str, role: CartRole, base: i64, tax: i64, rate: &str) -> ReturnComponent {
        ReturnComponent { name: Some(name.to_owned()), role, component_id: 0, base_minor: base, tax_minor: tax, rate: rate.to_owned() }
    }

    fn lines(components: &[ReturnComponent], credit_notes: &[usize]) -> (BTreeMap<String, i64>, Vec<String>) {
        let configuration = ConfigurationValues::default();
        let draft = DraftFacts { start: "2027-01-01", end: "2027-01-31", configuration: &configuration, credit_notes };
        let made = code_boxes(2, 100, components, &draft).expect("lines");
        (made.boxes.into_iter().map(|b| (b.box_id, b.value_minor)).collect(), made.notes)
    }

    /// No line is negative: what brings one below zero moves to the correction lines, and a
    /// reversed credit note goes back to the line of the operation.
    #[test]
    fn no_line_goes_below_zero() {
        let reversed = [
            part("vat.20", CartRole::Output, -10_000, -2_000, "0.20"),
            part("in.20", CartRole::InputRecoverable, -5_000, -1_000, "0.20"),
        ];
        let (values, _) = lines(&reversed, &[]);
        for (id, value) in [("A1", 0), ("B5", 10_000), ("08/base", 0), ("08/tax", 0), ("21", 2_000), ("20", 0), ("15", 1_000)] {
            assert_eq!(values[id], value, "{id}");
        }
        assert!(values.values().all(|value| *value >= 0));
        // The reversal of a credit note: a positive component of a credit note.
        let back = [part("vat.20", CartRole::Output, 10_000, 2_000, "0.20")];
        let (values, notes) = lines(&back, &[0]);
        assert_eq!((values["A1"], values["B5"], values["08/tax"]), (10_000, 0, 2_000));
        assert!(notes.iter().any(|note| note.contains("2027 form has not been read")));
    }

    #[test]
    fn a_rate_with_no_line_is_listed_and_the_carried_credit_is_a_month_and_euros() {
        let (values, notes) = lines(&[part("vat.20", CartRole::Output, 10_000, 1_960, "0.196")], &[]);
        assert_eq!(values["A1"], 0);
        assert!(notes.iter().any(|note| note == "On no line: vat.20, 1 component(s), base 100.00, tax 19.60."), "{notes:?}");
        assert_eq!(credit("2026-04 150"), Some(("2026-04", 150)));
        for bad in ["2026-4 150", "2026-13 1", "2026-04 -1", "2026-04 1.5", "2026-04", "150"] {
            assert_eq!(credit(bad), None, "{bad}");
        }
    }
}
