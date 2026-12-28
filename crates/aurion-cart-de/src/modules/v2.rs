//! Module version 2 (S20): the draft of the advance return (form USt 1 A 2026). Every figure on
//! a document is version 1's; this version only
//! - builds the lines of the draft from the stored components (`code_boxes`);
//! - names each stored component for them;
//! - marks a small business's reverse-charge line with the version of `de.vat.ku.limits`, so
//!   that its input side, which is not deductible, can be told apart once stored;
//! - gives a Finalised period as the period of a component dated in it, so that the ledger
//!   refuses the commit as `StatutoryPeriodFinalised` (06, Germany, Calendar).
//!
//! Sources: the return map of the Germany outline, with DE-U06, U10, U19 to U22 and U26 of
//! `docs/research/DE.md`. Whole-euro rounding (half up) and the multiplicand of Zeilen 13, 14
//! and 25 (the whole-euro base) are product choices: no official text states either.

use std::collections::BTreeMap;

use aurion_cartridge_api::{
    CartPeriodState, CartRole, CodeBox, CodeBoxes, DraftFacts, ObligationId, PeriodAssignment,
    PeriodFacts, ReturnComponent, RuleNeeds, TaxError, TaxFacts, round_to_unit,
};
use aurion_money::Decimal;

use super::v1;

/// The module version this file is.
pub const MODULE_VERSION: u64 = 2;

/// The return map of this module version.
pub const RETURNS: &str = include_str!("../../data/returns.json");

/// The setting that holds the assessed special prepayment, written `YYYY amount`.
pub const PREPAYMENT: &str = "de.special_prepayment";

const SMALL_LIMITS: &str = "de.vat.ku.limits";

fn check(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION { Ok(()) } else { Err(TaxError::UnsupportedTreatment) }
}

/// Version 1's needs, plus the marker on a small business's reverse-charge line.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check(module_version)?;
    let mut needs = v1::rule_needs(v1::MODULE_VERSION, facts)?;
    let setting = |key: &str| facts.configuration.0.get(key).map_or("", String::as_str);
    let (small, end) = (setting("de.vat_regime") == "kleinunternehmer", setting("de.ku_end_date"));
    for (line, need) in facts.lines.iter().zip(&mut needs.lines) {
        if small && line.tax_code.starts_with("de.p.rc.") && (end.is_empty() || need.reference_date.as_str() < end) {
            need.rule_ids.push(SMALL_LIMITS.to_owned());
        }
    }
    Ok(needs)
}

/// The name the return map reads a stored component by: the name of its code, except for the
/// two cases where one code gives a component of another kind.
#[must_use]
pub fn component_name(tax_code: &str, role: CartRole, rule_version_ids: &[String]) -> Option<String> {
    // A version id is `de/<pack>/<rule>/V<n>`.
    let marked = rule_version_ids.iter().any(|id| id.split('/').nth(2) == Some(SMALL_LIMITS));
    match role {
        // Below the minimum, the supplier charged the tax [01 §7.7 #44 s.13b(2) Nr.10, 11].
        CartRole::InputRecoverable | CartRole::InputIrrecoverable if tax_code == "de.p.rc.n10" => {
            Some("in.19".to_owned())
        }
        CartRole::ReverseChargeInput if marked => Some("rc.irr".to_owned()),
        _ => v1::component_name(v1::MODULE_VERSION, tax_code),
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

/// The line a component belongs to, by the Kennzahl of its base (or of its tax, on the input
/// lines); `None` for a component on no line.
fn line_of(component: &ReturnComponent) -> Option<&'static str> {
    let name = component.name.as_deref()?;
    let rate = |text: &str| component.rate.parse::<Decimal>().ok() == text.parse().ok();
    Some(match (component.role, name) {
        (CartRole::Output, "out.19" | "out.7" | "out.cat") if rate("0.19") => "81",
        (CartRole::Output, "out.19" | "out.7" | "out.cat") if rate("0.07") => "86",
        // A correction of a supply taxed at 16% or 5% (research DE-U06).
        (CartRole::Output, "out.19" | "out.7" | "out.cat") => "35",
        (CartRole::Output, "out.ics") => "41",
        (CartRole::Output, "out.ex43") => "43",
        (CartRole::Output, "out.ku") => "48",
        (CartRole::Output, "out.rc") => "60",
        (CartRole::ReverseChargeOutput, "rc.ica") if rate("0.19") => "89",
        (CartRole::ReverseChargeOutput, "rc.eusrv") => "46",
        (CartRole::ReverseChargeOutput, "rc.n3") => "73",
        (CartRole::ReverseChargeOutput, "rc.nx") => "84",
        (CartRole::InputRecoverable, "in.19" | "in.7" | "in.cat") => "66",
        (CartRole::InputRecoverable, "in.imp") => "62",
        (CartRole::ReverseChargeInput, "rc.ica") => "61",
        (CartRole::ReverseChargeInput, "rc.eusrv" | "rc.n3" | "rc.nx") => "67",
        _ => return None,
    })
}

/// The amount of the setting `YYYY amount`: the year, and the amount in units of `unit_minor`
/// per euro; `None` when it is not written so.
#[must_use]
pub fn prepayment(text: &str, unit_minor: i64) -> Option<(&str, i64)> {
    let (year, amount) = text.split_once(' ')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (whole, cents) = amount.split_once('.').unwrap_or((amount, ""));
    if year.len() != 4 || !digits(year) || !digits(whole) || cents.len() > 2 || (amount.contains('.') && !digits(cents)) {
        return None;
    }
    let cents: i64 = format!("{cents:0<2}").parse().ok()?;
    let minor = whole.parse::<i64>().ok()?.checked_mul(unit_minor)?.checked_add(cents)?;
    Some((year, minor))
}

/// What the components of one line come to.
#[derive(Default, Clone)]
struct Sum {
    base: i64,
    tax: i64,
    parts: Vec<usize>,
}

fn money(minor: i64) -> String {
    let sign = if minor < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", minor.unsigned_abs() / 100, minor.unsigned_abs() % 100)
}

/// Every line of the draft, in the order of the form, with the components on no line.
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
    let mut sums: BTreeMap<&str, Sum> = BTreeMap::new();
    // Components on no line, by name: count, base, tax.
    let mut unmapped: BTreeMap<String, (usize, i64, i64)> = BTreeMap::new();
    for (at, component) in components.iter().enumerate() {
        if let Some(line) = line_of(component) {
            let sum = sums.entry(line).or_default();
            sum.base = sum.base.checked_add(component.base_minor).ok_or(TaxError::Overflow)?;
            sum.tax = sum.tax.checked_add(component.tax_minor).ok_or(TaxError::Overflow)?;
            sum.parts.push(at);
        } else {
            let mut name = component.name.clone().unwrap_or_else(|| "with no name".to_owned());
            if component.role == CartRole::DeferredOutput {
                name.push_str(" waiting for payment");
            }
            let entry = unmapped.entry(name).or_default();
            entry.0 += 1;
            entry.1 = entry.1.checked_add(component.base_minor).ok_or(TaxError::Overflow)?;
            entry.2 = entry.2.checked_add(component.tax_minor).ok_or(TaxError::Overflow)?;
        }
    }

    let mut out = CodeBoxes::default();
    let mut add = |id: &str, label: &str, value: i64, whole: bool, parts: Vec<usize>| {
        out.boxes.push(CodeBox {
            box_id: id.to_owned(),
            label: label.to_owned(),
            value_minor: value,
            whole_units: whole,
            parts,
        });
    };
    let sum = |line: &str| sums.get(line).cloned().unwrap_or_default();
    let base = |line: &str| round_to_unit(sum(line).base, unit);
    // The tax of the lines that add to Zeile 37, and of those Zeile 45 takes off.
    let (mut output, mut input) = (Vec::new(), Vec::new());

    for (line, zeile, percent, label) in [
        ("81", "Z13", 19, "Zeile 13 (Kz 81): Steuerpflichtige Umsätze zum Steuersatz von 19 %"),
        ("86", "Z14", 7, "Zeile 14 (Kz 86): Steuerpflichtige Umsätze zum Steuersatz von 7 %"),
    ] {
        let tax = base(line).checked_mul(percent).ok_or(TaxError::Overflow)? / 100;
        add(line, label, base(line), true, sum(line).parts);
        add(zeile, &format!("{label}, Steuer"), tax, false, sum(line).parts);
        output.push((tax, sum(line).parts));
    }
    add("35", "Zeile 16 (Kz 35): Umsätze zu anderen Steuersätzen", base("35"), true, sum("35").parts);
    add("36", "Zeile 16 (Kz 36): Umsätze zu anderen Steuersätzen, Steuer", sum("35").tax, false, sum("35").parts);
    output.push((sum("35").tax, sum("35").parts));
    for (line, label) in [
        ("41", "Zeile 19 (Kz 41): Innergemeinschaftliche Lieferungen an Abnehmer mit Umsatzsteuer-Identifikationsnummer"),
        ("43", "Zeile 22 (Kz 43): Weitere steuerfreie Umsätze mit Vorsteuerabzug"),
        ("48", "Zeile 23 (Kz 48): Steuerfreie Umsätze ohne Vorsteuerabzug"),
    ] {
        add(line, label, base(line), true, sum(line).parts);
    }
    let acquired = base("89").checked_mul(19).ok_or(TaxError::Overflow)? / 100;
    let label = "Zeile 25 (Kz 89): Steuerpflichtige innergemeinschaftliche Erwerbe zum Steuersatz von 19 %";
    add("89", label, base("89"), true, sum("89").parts);
    add("Z25", &format!("{label}, Steuer"), acquired, false, sum("89").parts);
    output.push((acquired, sum("89").parts));
    for (line, tax_box, label) in [
        ("46", "47", "Zeile 30 (Kz 46, 47): Sonstige Leistungen eines im übrigen Gemeinschaftsgebiet ansässigen Unternehmers (§ 13b Absatz 1 UStG)"),
        ("73", "74", "Zeile 31 (Kz 73, 74): Umsätze, die unter das GrEStG fallen (§ 13b Absatz 2 Nummer 3 UStG)"),
        ("84", "85", "Zeile 32 (Kz 84, 85): Andere Leistungen (§ 13b Absatz 2 Nummer 1, 2, 4 bis 12 UStG)"),
    ] {
        add(line, label, base(line), true, sum(line).parts);
        add(tax_box, &format!("{label}, Steuer"), sum(line).tax, false, sum(line).parts);
        output.push((sum(line).tax, sum(line).parts));
    }
    let label = "Zeile 34 (Kz 60): Steuerpflichtige Umsätze, für die der Leistungsempfänger die Steuer nach § 13b Absatz 5 UStG schuldet";
    add("60", label, base("60"), true, sum("60").parts);

    let total = |terms: &[(i64, Vec<usize>)]| -> Result<(i64, Vec<usize>), TaxError> {
        let mut value = 0_i64;
        let mut parts: Vec<usize> = Vec::new();
        for (tax, from) in terms {
            value = value.checked_add(*tax).ok_or(TaxError::Overflow)?;
            parts.extend(from);
        }
        parts.sort_unstable();
        parts.dedup();
        Ok((value, parts))
    };
    let (due, due_parts) = total(&output)?;
    add("Z37", "Zeile 37: Umsatzsteuer", due, false, due_parts.clone());
    for (line, label) in [
        ("66", "Zeile 38 (Kz 66): Vorsteuerbeträge aus Rechnungen von anderen Unternehmern"),
        ("61", "Zeile 39 (Kz 61): Vorsteuerbeträge aus dem innergemeinschaftlichen Erwerb von Gegenständen"),
        ("62", "Zeile 40 (Kz 62): Entstandene Einfuhrumsatzsteuer"),
        ("67", "Zeile 41 (Kz 67): Vorsteuerbeträge aus Leistungen im Sinne des § 13b UStG"),
    ] {
        add(line, label, sum(line).tax, false, sum(line).parts);
        input.push((sum(line).tax, sum(line).parts));
    }
    let (deducted, deducted_parts) = total(&input)?;
    let left = due.checked_sub(deducted).ok_or(TaxError::Overflow)?;
    let (_, all) = total(&[(0, due_parts), (0, deducted_parts)])?;
    add("Z45", "Zeile 45: Verbleibender Betrag", left, false, all.clone());
    add("Z48", "Zeile 48: Umsatzsteuer-Vorauszahlung/Überschuss", left, false, all.clone());

    // Kz 39 is credited on the last return of the year of a monthly filer with the standing
    // extension [UStDV s.48(4)] (research DE-U22); the amount is the Owner's to enter.
    let setting = |key: &str| draft.configuration.0.get(key).map_or("", String::as_str);
    let december = draft.start.ends_with("-12-01") && draft.end.ends_with("-12-31");
    let extended = december && setting("de.standing_extension") == "true";
    let credit = prepayment(setting(PREPAYMENT), unit)
        .filter(|(year, _)| extended && draft.start.starts_with(year))
        .map(|(_, amount)| amount);
    if let Some(amount) = credit {
        add("39", "Zeile 49 (Kz 39): Abzug der festgesetzten Sondervorauszahlung für Dauerfristverlängerung", amount, false, Vec::new());
    }
    let remaining = left.checked_sub(credit.unwrap_or(0)).ok_or(TaxError::Overflow)?;
    add("83", "Zeile 50 (Kz 83): Verbleibende Umsatzsteuer-Vorauszahlung / Verbleibender Überschuss", remaining, false, all);

    if credit.is_none() {
        out.omitted.push("Z49 Kz 39".to_owned());
        if extended {
            out.notes.push(format!(
                "No special prepayment is deducted: enter the year's assessed amount in {PREPAYMENT}, written as the year, a space and the amount."
            ));
        }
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
