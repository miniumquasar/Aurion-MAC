//! German VAT on documents, module version 1 (S19): the tax codes, the reference date of
//! each line, its treatment, the computed components and the advance-return period a
//! component belongs to. Pure: it reads only the facts and the rule versions the host
//! passed in (INV-C09).
//!
//! Sources: the Germany outline of `06_CARTRIDGE_CONTRACT.md` ("Invoice taxes", "Purchase
//! taxes"), with the items closed in `docs/research/DE.md` (DE-U01, U04, U06, U08, U12,
//! U17, U26). The EU cross-border treatments wait for the overlay (S25). The calendar of the
//! advance return and its due day (S18) are in `v1/calendar.rs`.

pub mod calendar;

use aurion_cartridge_api::tax::{date_from_days, days_from_date, tax_for_lines};
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartLevel, CartPeriodState, CartPriceMode, CartRole, CartTaxCode,
    ComputedComponent, LineNeed, LineRules, LineTreatment, ObligationId, PeriodAssignment,
    PeriodEvent, PeriodFacts, RoundingSpec, RuleNeeds, TaxError, TaxFacts, TaxTreatment,
    TreatmentPart,
};
use aurion_money::{Decimal, Money, RoundingMode};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 1;

const STANDARD: &str = "de.vat.rate.standard";
const REDUCED: &str = "de.vat.rate.reduced";
const GAS_HEAT: &str = "de.vat.rate.gasheat";
const CATERING: &str = "de.vat.rate.catering";
const SMALL_LIMITS: &str = "de.vat.ku.limits";
const RECIPIENT_MIN: &str = "de.vat.rc13b.min";
const IMPORT: &str = "de.vat.import";

/// What a tax code does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Output tax at the rate of the first rule, as the named component; a second rule
    /// must be in force too.
    Output(&'static str, Option<&'static str>, &'static str),
    /// Output kept for the return with tax 0 and no account; its rule, when it has one,
    /// must be in force.
    OutputNil(Option<&'static str>, &'static str),
    /// The supply of a small business [01 §7.7 #52 s.19(1)]: tax 0, only under that regime.
    Small,
    /// Input tax at the rate of the rule, as the named component.
    Input(&'static str, &'static str),
    /// Input tax that is not deductible, added to the line's own account.
    Irrecoverable(&'static str),
    /// The recipient owes the tax [01 §7.7 #44 s.13b(2)]: rate rule, component.
    Recipient(&'static str, &'static str),
    /// The cases with a minimum per transaction [01 §7.7 #44 s.13b(2) Nr.10, 11]: at or
    /// above it the recipient owes the tax, below it the supplier charged it.
    RecipientFrom,
    /// Import VAT [01 §7.7 #48 s.15(1) S.1 Nr.2]: the line's amount is the tax customs
    /// assessed, with no base and no rate (research DE-U26).
    Import,
}

fn catalogue() -> Vec<(CartTaxCode, Shape)> {
    let code = |id: &str, name: &str, sales: bool, shape: Shape| {
        (
            CartTaxCode {
                code: id.to_owned(),
                name: name.to_owned(),
                sales,
            },
            shape,
        )
    };
    vec![
        code("de.s.19", "Sales: standard rate", true, Shape::Output(STANDARD, None, "out.19")),
        code("de.s.7", "Sales: reduced rate", true, Shape::Output(REDUCED, None, "out.7")),
        code(
            "de.s.7gh",
            "Sales: gas by grid and district heat, reduced rate",
            true,
            Shape::Output(REDUCED, Some(GAS_HEAT), "out.7"),
        ),
        code(
            "de.s.cat",
            "Sales: restaurant and catering, drinks excluded",
            true,
            Shape::Output(CATERING, None, "out.cat"),
        ),
        code("de.s.ex43", "Sales: exempt with input tax deduction", true, Shape::OutputNil(None, "out.ex43")),
        code(
            "de.s.rc",
            "Sales: the recipient owes the tax (s.13b)",
            true,
            Shape::OutputNil(Some(RECIPIENT_MIN), "out.rc"),
        ),
        code("de.s.ku", "Sales: small business (s.19), no tax", true, Shape::Small),
        code("de.p.19", "Purchases: standard rate", false, Shape::Input(STANDARD, "in.19")),
        code("de.p.7", "Purchases: reduced rate", false, Shape::Input(REDUCED, "in.7")),
        code("de.p.cat", "Purchases: restaurant and catering", false, Shape::Input(CATERING, "in.cat")),
        code("de.p.irr", "Purchases: not deductible, standard rate", false, Shape::Irrecoverable(STANDARD)),
        code("de.p.irr7", "Purchases: not deductible, reduced rate", false, Shape::Irrecoverable(REDUCED)),
        code(
            "de.p.rc.n3",
            "Purchases: recipient owes the tax, land transfer (s.13b(2) Nr.3)",
            false,
            Shape::Recipient(STANDARD, "rc.n3"),
        ),
        code(
            "de.p.rc.nx",
            "Purchases: recipient owes the tax, other cases, standard rate",
            false,
            Shape::Recipient(STANDARD, "rc.nx"),
        ),
        code(
            "de.p.rc.nx7",
            "Purchases: recipient owes the tax, other cases, reduced rate",
            false,
            Shape::Recipient(REDUCED, "rc.nx"),
        ),
        code(
            "de.p.rc.n10",
            "Purchases: phones, tablets, consoles, circuits, metals (s.13b(2) Nr.10, 11): this bill is the whole transaction",
            false,
            Shape::RecipientFrom,
        ),
        code(
            "de.p.imp",
            "Purchases: import VAT, the amount on the customs notice",
            false,
            Shape::Import,
        ),
    ]
}

/// The codes the module offers.
#[must_use]
pub fn tax_codes() -> Vec<CartTaxCode> {
    catalogue().into_iter().map(|(code, _)| code).collect()
}

fn entry_of(code: &str) -> Result<(CartTaxCode, Shape), TaxError> {
    catalogue()
        .into_iter()
        .find(|(entry, _)| entry.code == code)
        .ok_or(TaxError::UnsupportedTreatment)
}

fn check_module(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION {
        Ok(())
    } else {
        Err(TaxError::UnsupportedTreatment)
    }
}

/// The rules a shape needs, in order.
fn needed(shape: Shape) -> Vec<&'static str> {
    match shape {
        Shape::Output(rate, Some(also), _) => vec![rate, also],
        Shape::Output(rule, None, _)
        | Shape::OutputNil(Some(rule), _)
        | Shape::Input(rule, _)
        | Shape::Irrecoverable(rule)
        | Shape::Recipient(rule, _) => vec![rule],
        Shape::Small => vec![SMALL_LIMITS],
        Shape::RecipientFrom => vec![STANDARD, RECIPIENT_MIN],
        Shape::Import => vec![IMPORT],
        Shape::OutputNil(None, _) => Vec::new(),
    }
}

/// The last day of the month after the month of `date`.
fn end_of_next_month(date: &str) -> Option<String> {
    days_from_date(date)?;
    let year: i64 = date.get(0..4)?.parse().ok()?;
    let month: i64 = date.get(5..7)?.parse().ok()?;
    // The month two on, counted from zero: its first day less one is the day wanted.
    let index = year * 12 + month + 1;
    let first = format!("{:04}-{:02}-01", index.div_euclid(12), index.rem_euclid(12) + 1);
    Some(date_from_days(days_from_date(&first)? - 1))
}

/// `ls`: the day the supply was performed (research DE-U01). With none entered: the invoice
/// date, else the document's date. That fallback is this product's; the law gives none.
fn supply_day(dates: &CartDates) -> String {
    dates
        .supply_date
        .clone()
        .or_else(|| dates.document_date.clone())
        .unwrap_or_else(|| dates.date.clone())
}

/// `rc2` [01 §7.7 #44 s.13b(2)]: the day the invoice was issued, at the latest the last day
/// of the month after the supply. With no invoice date the document's date stands for it.
fn recipient_day(dates: &CartDates) -> String {
    let issued = dates.document_date.as_ref().unwrap_or(&dates.date);
    match dates.supply_date.as_deref().and_then(end_of_next_month) {
        Some(latest) if latest.as_str() < issued.as_str() => latest,
        _ => issued.clone(),
    }
}

/// The reference date of one line: the date its rate is looked up on. A credit note takes
/// the reference date of the line it corrects, so the rate is the original supply's
/// (research DE-U06); its return period follows its own date (`period_date`).
fn reference_date(facts: &TaxFacts, line: usize, shape: Shape) -> String {
    if facts.kind.is_credit_note() {
        return facts.lines[line]
            .original_reference_date
            .clone()
            .unwrap_or_else(|| facts.dates.date.clone());
    }
    match shape {
        Shape::Recipient(..) | Shape::RecipientFrom => recipient_day(&facts.dates),
        // The day on the customs notice, on which the tax arose (research DE-U26).
        Shape::Import => facts.dates.document_date.clone().unwrap_or_else(|| facts.dates.date.clone()),
        _ => supply_day(&facts.dates),
    }
}

/// The date that decides the return period when it is not the reference date: a credit
/// note's own `date`, the day the base changed (research DE-U06; the proxy is this
/// product's).
#[must_use]
pub fn period_date(module_version: u64, kind: CartDocumentKind, dates: &CartDates) -> Option<String> {
    (module_version == MODULE_VERSION && kind.is_credit_note()).then(|| dates.date.clone())
}

fn setting<'a>(facts: &'a TaxFacts, key: &str) -> &'a str {
    facts.configuration.0.get(key).map_or("", String::as_str)
}

/// Whether the small-business scheme applies on `reference`: the regime is chosen and the
/// day is before `de.ku_end_date`, the day of the supply that crossed the limit
/// [01 §7.7 #68 UStAE 19.1(2) S.4].
fn small(facts: &TaxFacts, reference: &str) -> bool {
    let end = setting(facts, "de.ku_end_date");
    setting(facts, "de.vat_regime") == "kleinunternehmer" && (end.is_empty() || reference < end)
}

/// `rule_needs`: the reference date and the rule ids of each line. Under the small-business
/// scheme the only sales code is `de.s.ku`; outside it that code is refused.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let (code, shape) = entry_of(&line.tax_code)?;
        if code.sales != facts.kind.is_sales() {
            return Err(TaxError::UnsupportedTreatment);
        }
        // Price reductions do not move the minimum (research DE-U17): a credit note
        // follows the treatment of the bill it corrects, which the human names.
        if shape == Shape::RecipientFrom && facts.kind.is_credit_note() {
            return Err(TaxError::UnsupportedTreatment);
        }
        let reference = reference_date(facts, index, shape);
        if code.sales && small(facts, &reference) != (shape == Shape::Small) {
            return Err(TaxError::UnsupportedTreatment);
        }
        lines.push(LineNeed {
            reference_date: reference,
            rule_ids: needed(shape).into_iter().map(str::to_owned).collect(),
        });
    }
    Ok(RuleNeeds { lines })
}

fn part(component: &str, role: CartRole, account_role: Option<&str>) -> TreatmentPart {
    TreatmentPart {
        component: component.to_owned(),
        role,
        account_role: account_role.map(str::to_owned),
        percent: 100,
    }
}

/// A whole or decimal number of a payload, written `"key": "5000.00"`.
fn text_of<'a>(rules: &'a LineRules, rule_id: &str, key: &str) -> Result<&'a str, TaxError> {
    let missing = || TaxError::RuleMissing(rule_id.to_owned());
    let resolved = rules
        .rules
        .iter()
        .find(|resolved| resolved.rule_id == rule_id)
        .ok_or_else(missing)?;
    resolved
        .payload
        .split(&format!("\"{key}\""))
        .nth(1)
        .and_then(|rest| rest.split('"').nth(1))
        .ok_or_else(missing)
}

fn rate_of(rules: &LineRules, rule_id: &str) -> Result<(Decimal, String), TaxError> {
    let text = text_of(rules, rule_id, "rate")?;
    let rate = text.parse().map_err(|_| TaxError::RuleMissing(rule_id.to_owned()))?;
    Ok((rate, text.to_owned()))
}

/// Whether the lines coded `de.p.rc.n10` reach the minimum, taking this bill as the whole
/// transaction (a per-document test is this product's approximation, research DE-U17).
/// Net amounts are compared. A price that includes tax is refused where the answer would
/// depend on whether tax is in it: the human then picks `de.p.rc.nx` or `de.p.19`.
fn reaches_minimum(facts: &TaxFacts, rules: &LineRules) -> Result<bool, TaxError> {
    let minimum: Decimal = text_of(rules, RECIPIENT_MIN, "min_net")?
        .parse()
        .map_err(|_| TaxError::RuleMissing(RECIPIENT_MIN.to_owned()))?;
    let mut total = 0_i64;
    let mut exponent = 2_u8;
    for line in &facts.lines {
        if line.tax_code == "de.p.rc.n10" {
            total = total.checked_add(line.amount.minor).ok_or(TaxError::Overflow)?;
            exponent = line.amount.currency.exponent();
        }
    }
    let entered = Decimal::new(total, u32::from(exponent));
    if facts.price_mode == CartPriceMode::Exclusive {
        return Ok(entered >= minimum);
    }
    // With tax in the price, the net reaches the minimum only from the minimum plus its tax.
    let (rate, _) = rate_of(rules, STANDARD)?;
    let with_tax = minimum.checked_mul(Decimal::ONE + rate).ok_or(TaxError::Overflow)?;
    if entered >= with_tax {
        Ok(true)
    } else if entered < minimum {
        Ok(false)
    } else {
        Err(TaxError::UnsupportedTreatment)
    }
}

/// `determine_tax`: the treatment of each line. Rounding is per document and component,
/// half up, to the cent [01 §7.7 #68 UStAE 14.5(20) S.3].
pub fn determine_tax(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check_module(module_version)?;
    // Receipts basis [01 §7.7 #54 s.20]: the tax of an invoice arises when it is paid, so its
    // output is deferred (research DE-U08). A bank document is paid as it is entered.
    let deferred = setting(facts, "de.taxation_basis") == "receipts"
        && matches!(facts.kind, CartDocumentKind::SalesInvoice | CartDocumentKind::SalesCreditNote);
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let (_, shape) = entry_of(&line.tax_code)?;
        let own = rules.get(index).ok_or(TaxError::UnsupportedTreatment)?;
        for rule in needed(shape) {
            if !own.rules.iter().any(|resolved| resolved.rule_id == rule) {
                return Err(TaxError::RuleMissing(rule.to_owned()));
            }
        }
        // A small business deducts no input tax (research DE-U12).
        let exempt_buyer = !facts.kind.is_sales() && small(facts, &reference_date(facts, index, shape));
        let recipient = |rate: &'static str, component: &str| {
            let input = if exempt_buyer {
                part("rc.irr", CartRole::ReverseChargeInput, None)
            } else {
                part(component, CartRole::ReverseChargeInput, Some("reverse_charge_input_tax"))
            };
            (
                vec![
                    part(component, CartRole::ReverseChargeOutput, Some("reverse_charge_output_tax")),
                    input,
                ],
                Some(rate),
                true,
            )
        };
        let input = |rate: &'static str, component: &str| {
            let one = if exempt_buyer {
                part(component, CartRole::InputIrrecoverable, None)
            } else {
                part(component, CartRole::InputRecoverable, Some("input_tax"))
            };
            (vec![one], Some(rate), false)
        };
        // The code with a minimum stores the treatment it came out as.
        let treatment = match shape {
            Shape::RecipientFrom if reaches_minimum(facts, own)? => "de.p.rc.nx",
            Shape::RecipientFrom => "de.p.19",
            _ => line.tax_code.as_str(),
        };
        let (parts, rate, reverse) = match shape {
            Shape::Output(rate, _, component) if deferred => (
                vec![part(component, CartRole::DeferredOutput, Some("deferred_output_tax"))],
                Some(rate),
                false,
            ),
            Shape::Output(rate, _, component) => {
                (vec![part(component, CartRole::Output, Some("output_tax"))], Some(rate), false)
            }
            Shape::OutputNil(_, component) => (vec![part(component, CartRole::Output, None)], None, false),
            Shape::Small => (vec![part("out.ku", CartRole::Output, None)], None, false),
            Shape::Input(rate, component) => input(rate, component),
            Shape::Irrecoverable(rate) => {
                (vec![part("in.irr", CartRole::InputIrrecoverable, None)], Some(rate), false)
            }
            Shape::Recipient(rate, component) => recipient(rate, component),
            Shape::RecipientFrom if treatment == "de.p.rc.nx" => recipient(STANDARD, "rc.nx"),
            Shape::RecipientFrom => input(STANDARD, "in.19"),
            Shape::Import => {
                let (parts, _, reverse) = input(STANDARD, "in.imp");
                (parts, None, reverse)
            }
        };
        lines.push(LineTreatment {
            treatment: treatment.to_owned(),
            parts,
            rate_rule: rate.map(str::to_owned),
            reverse_charge: reverse,
        });
    }
    Ok(TaxTreatment {
        lines,
        rounding: RoundingSpec {
            level: CartLevel::Document,
            mode: RoundingMode::HalfUp,
        },
    })
}

/// `compute_tax`: the components of every line; a credit note's are negative. The lines of
/// one component and one rate are taxed on their total, and the tax is split back to them.
pub fn compute_tax(
    module_version: u64,
    treatment: &TaxTreatment,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<Vec<ComputedComponent>, TaxError> {
    check_module(module_version)?;
    let count = facts.lines.len();
    if treatment.lines.len() != count || rules.len() != count {
        return Err(TaxError::UnsupportedTreatment);
    }
    let mut rates = Vec::with_capacity(count);
    let mut texts = Vec::with_capacity(count);
    for (decided, line_rules) in treatment.lines.iter().zip(rules) {
        let (rate, text) = match &decided.rate_rule {
            Some(rule) => rate_of(line_rules, rule)?,
            None => (Decimal::ZERO, "0".to_owned()),
        };
        rates.push(rate);
        texts.push(text);
    }
    // A reverse-charge line's price never holds tax (the supplier charges none), so its
    // amount is its net in both price modes.
    let price_of = |index: usize| {
        if treatment.lines[index].reverse_charge {
            CartPriceMode::Exclusive
        } else {
            facts.price_mode
        }
    };
    let group_of = |index: usize| {
        treatment.lines[index]
            .parts
            .first()
            .map(|part| (part.component.as_str(), price_of(index)))
    };
    let mut taxes = vec![0_i64; count];
    let mut done = vec![false; count];
    for start in 0..count {
        if done[start] {
            continue;
        }
        let members: Vec<usize> = (start..count)
            .filter(|index| !done[*index] && group_of(*index) == group_of(start))
            .collect();
        let amounts: Vec<Money> = members.iter().map(|index| facts.lines[*index].amount).collect();
        let member_rates: Vec<Decimal> = members.iter().map(|index| rates[*index]).collect();
        let split = tax_for_lines(&amounts, &member_rates, treatment.rounding, price_of(start))?;
        for (index, tax) in members.iter().zip(split) {
            taxes[*index] = tax.minor;
            done[*index] = true;
        }
    }
    let sign: i64 = if facts.kind.is_credit_note() { -1 } else { 1 };
    let mut components = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        // Import VAT is entered, not computed: the whole amount is tax in both price modes.
        let import = treatment.lines[index].treatment == "de.p.imp";
        if import {
            taxes[index] = line.amount.minor;
        }
        let base = match price_of(index) {
            _ if import => 0,
            CartPriceMode::Exclusive => line.amount.minor,
            CartPriceMode::Inclusive => {
                line.amount.minor.checked_sub(taxes[index]).ok_or(TaxError::Overflow)?
            }
        };
        let ids: Vec<String> = rules[index].rules.iter().map(|rule| rule.version_id.clone()).collect();
        for (component_id, part) in (0_i64..).zip(&treatment.lines[index].parts) {
            let money = |minor: i64| Money {
                minor: minor.saturating_mul(sign),
                currency: line.amount.currency,
            };
            components.push(ComputedComponent {
                line: index,
                component_id,
                role: part.role,
                base: money(base),
                tax: money(taxes[index]),
                rate: texts[index].clone(),
                rule_version_ids: ids.clone(),
                account_role: part.account_role.clone(),
                component: part.component.clone(),
            });
        }
    }
    Ok(components)
}

/// The component a code produces, for drill and report maps. The code with a minimum
/// names its reverse-charge component; below the minimum the line stores `in.19`.
#[must_use]
pub fn component_name(module_version: u64, tax_code: &str) -> Option<String> {
    if module_version != MODULE_VERSION {
        return None;
    }
    let (_, shape) = entry_of(tax_code).ok()?;
    let name = match shape {
        Shape::Output(_, _, name)
        | Shape::OutputNil(_, name)
        | Shape::Input(_, name)
        | Shape::Recipient(_, name) => name,
        Shape::Small => "out.ku",
        Shape::Irrecoverable(_) => "in.irr",
        Shape::RecipientFrom => "rc.nx",
        Shape::Import => "in.imp",
    };
    Some(name.to_owned())
}

/// `statutory_period_of` for `de.ustva`. Output tax belongs to the period of its reference
/// date, the day of the supply [01 §7.7 #43 s.13(1) Nr.1(a)]; a release to the period of the
/// payment [01 §7.7 #54 s.20]; input tax to the later of that period and the period in which
/// the bill was held (`received_date`, else `date`; research DE-U04); a reversal to its own
/// `date`. Tax the recipient owes, and its deduction, stay in the period of the reference
/// date whenever the bill arrived (s.13b(2), s.15(1) S.1 Nr.4): the host asks for those lines
/// with the role `ReverseChargeInput`. Version 1 routes nothing: a Finalised period refuses
/// (`NoStatutoryPeriod`), since German law corrects the return of the period itself
/// (research DE-U05).
// shortcut: import VAT waits for the day its bill is held like ordinary input tax, although
// it is deductible when it arises; upgrade when the host tells the two kinds of line apart.
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check_module(module_version)?;
    if obligation.0 != crate::USTVA {
        return Err(TaxError::UnsupportedTreatment);
    }
    let waits_for_bill = matches!(facts.role, CartRole::InputRecoverable | CartRole::InputIrrecoverable);
    let mut chosen = match facts.event {
        PeriodEvent::Reversal => facts.date.as_str(),
        PeriodEvent::Release | PeriodEvent::Document => facts.reference_date.as_str(),
    };
    if waits_for_bill && facts.event == PeriodEvent::Document {
        let held = facts.received_date.as_deref().unwrap_or(&facts.date);
        if held > chosen {
            chosen = held;
        }
    }
    let period = facts
        .periods
        .iter()
        .find(|period| period.start.as_str() <= chosen && chosen <= period.end.as_str())
        .filter(|period| period.state != CartPeriodState::Finalised)
        .ok_or(TaxError::NoStatutoryPeriod)?;
    Ok(PeriodAssignment {
        period_code: period.code.clone(),
        origin_code: None,
    })
}
