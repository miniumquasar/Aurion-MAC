//! UAE VAT on documents, module version 1 (S16): the tax codes, the date of supply, the
//! treatment of each line, the computed components, the quarterly VAT calendar and the
//! period a component belongs to. Pure: it reads only the facts and the rule versions the
//! host passed in (INV-C09).
//!
//! Sources: the United Arab Emirates outline of `06_CARTRIDGE_CONTRACT.md` ("Invoice
//! taxes", "Purchase taxes", "Calendar"), with the items closed in `docs/research/AE.md`
//! (AE-U06, AE-U08, AE-U13). The Emirate of a sales line is not a tax fact here: Box 1 is
//! split by the line's `ae.emirate` tracking value when the return is drafted (S17).

use aurion_cartridge_api::tax::days_from_date;
use aurion_cartridge_api::{
    CartLevel, CartPeriod, CartPeriodState, CartRole, CartTaxCode,
    ComputedComponent, ConfigurationValues, LineNeed, LineRules, LineTreatment, ObligationId,
    PeriodAssignment, PeriodEvent, PeriodFacts, RoundingSpec, RuleNeeds, TaxError, TaxFacts,
    TaxTreatment, TreatmentPart,
};
use aurion_money::{Decimal, Money, RoundingMode};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 1;

const STANDARD: &str = "ae.vat.rate.standard";
const ZERO: &str = "ae.vat.rate.zero";
const EXEMPT: &str = "ae.vat.exempt";
const ZONE: &str = "ae.vat.dz";

/// What a tax code does.
#[derive(Clone, Copy)]
enum Shape {
    /// Output tax at the rate of the rule, posted to `output_tax`.
    Output(&'static str, &'static str),
    /// Output kept for the return with tax 0, no account: needs its rule in force.
    OutputNil(&'static str, &'static str),
    /// Recoverable input tax at the rate of the rule.
    Input(&'static str, &'static str),
    /// Input kept with tax 0, no account: needs its rule in force.
    InputNil(&'static str, &'static str),
    /// Blocked input tax, added to the line's own cost [01 §3.7 #28 Art.53(1)(b)].
    Blocked,
    /// Reverse charge on an import: the component name.
    ReverseCharge(&'static str),
    /// No component and no box (AE-U09). `Some` rule must be in force when the document is
    /// decided (Designated Zone goods); `None` for outside the scope.
    Nothing(Option<&'static str>),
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
        code("ae.s.std", "Sales: standard rate", true, Shape::Output(STANDARD, "out.std")),
        code("ae.s.zero", "Sales: zero rate", true, Shape::Output(ZERO, "out.zero")),
        code("ae.s.ex", "Sales: exempt", true, Shape::OutputNil(EXEMPT, "out.ex")),
        code("ae.s.oos", "Sales: outside the scope", true, Shape::Nothing(None)),
        code("ae.s.dz", "Sales: goods in a Designated Zone", true, Shape::Nothing(Some(ZONE))),
        code("ae.p.std", "Purchases: standard rate", false, Shape::Input(STANDARD, "in.std")),
        code("ae.p.zero", "Purchases: zero rate", false, Shape::InputNil(ZERO, "in.zero")),
        code("ae.p.ex", "Purchases: exempt", false, Shape::InputNil(EXEMPT, "in.ex")),
        code("ae.p.oos", "Purchases: outside the scope", false, Shape::Nothing(None)),
        code("ae.p.dz", "Purchases: goods in a Designated Zone", false, Shape::Nothing(Some(ZONE))),
        code("ae.p.blk", "Purchases: blocked (motor vehicle for personal use)", false, Shape::Blocked),
        code("ae.p.rcs", "Purchases: imported services, reverse charge", false, Shape::ReverseCharge("rc.srv")),
        code("ae.p.rcg", "Purchases: imported goods, reverse charge", false, Shape::ReverseCharge("rc.imp")),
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
        Shape::Output(rule, _)
        | Shape::OutputNil(rule, _)
        | Shape::Input(rule, _)
        | Shape::InputNil(rule, _)
        | Shape::Nothing(Some(rule)) => vec![rule],
        Shape::Blocked | Shape::ReverseCharge(_) => vec![STANDARD],
        Shape::Nothing(None) => Vec::new(),
    }
}

/// The date of supply of one line [01 §3.7 #27 Art.25]: a credit note's own `date`;
/// otherwise the earliest of the supply date and the invoice date, else the document's
/// `date`. A payment received earlier fixes the date only through the human's override of
/// the reference date (INV-C12), which the host applies.
fn date_of_supply(facts: &TaxFacts) -> String {
    let own = &facts.dates;
    if facts.kind.is_credit_note() {
        return own.date.clone();
    }
    [own.supply_date.as_ref(), own.document_date.as_ref()]
        .into_iter()
        .flatten()
        .min()
        .cloned()
        .unwrap_or_else(|| own.date.clone())
}

/// `rule_needs`: the date of supply and the rule ids of each line.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for line in &facts.lines {
        let (code, shape) = entry_of(&line.tax_code)?;
        if code.sales != facts.kind.is_sales() {
            return Err(TaxError::UnsupportedTreatment);
        }
        lines.push(LineNeed {
            reference_date: date_of_supply(facts),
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

/// `determine_tax`: the treatment of each line. Rounding is per line to the nearest fils,
/// half up [01 §3.7 #28 Art.61] (AE-U08).
pub fn determine_tax(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let (_, shape) = entry_of(&line.tax_code)?;
        // A line with no component stores no rule version: the host resolved its rule when
        // the document was decided, and a recomputation has none to hand back.
        let asked = if matches!(shape, Shape::Nothing(_)) { Vec::new() } else { needed(shape) };
        for rule in asked {
            let passed = rules
                .get(index)
                .is_some_and(|set| set.rules.iter().any(|resolved| resolved.rule_id == rule));
            if !passed {
                return Err(TaxError::RuleMissing(rule.to_owned()));
            }
        }
        let (parts, rate, reverse) = match shape {
            Shape::Output(rule, component) => {
                (vec![part(component, CartRole::Output, Some("output_tax"))], Some(rule), false)
            }
            Shape::OutputNil(_, component) => (vec![part(component, CartRole::Output, None)], None, false),
            Shape::Input(rule, component) => (
                vec![part(component, CartRole::InputRecoverable, Some("input_tax"))],
                Some(rule),
                false,
            ),
            Shape::InputNil(_, component) => {
                (vec![part(component, CartRole::InputRecoverable, None)], None, false)
            }
            Shape::Blocked => (vec![part("in.blk", CartRole::InputIrrecoverable, None)], Some(STANDARD), false),
            Shape::ReverseCharge(component) => (
                vec![
                    part(component, CartRole::ReverseChargeOutput, Some("reverse_charge_output_tax")),
                    part(component, CartRole::ReverseChargeInput, Some("reverse_charge_input_tax")),
                ],
                Some(STANDARD),
                true,
            ),
            Shape::Nothing(_) => (Vec::new(), None, false),
        };
        lines.push(LineTreatment {
            treatment: line.tax_code.clone(),
            parts,
            rate_rule: rate.map(str::to_owned),
            reverse_charge: reverse,
        });
    }
    Ok(TaxTreatment {
        lines,
        rounding: RoundingSpec {
            level: CartLevel::Line,
            mode: RoundingMode::HalfUp,
        },
    })
}

fn rate_of(rules: &LineRules, rule_id: &str) -> Result<(Decimal, String), TaxError> {
    let missing = || TaxError::RuleMissing(rule_id.to_owned());
    let resolved = rules
        .rules
        .iter()
        .find(|resolved| resolved.rule_id == rule_id)
        .ok_or_else(missing)?;
    let text = resolved
        .payload
        .split("\"rate\"")
        .nth(1)
        .and_then(|rest| rest.split('"').nth(1))
        .ok_or_else(missing)?;
    Ok((text.parse().map_err(|_| missing())?, text.to_owned()))
}

/// `compute_tax`: the components of every line; a credit note's are negative.
pub fn compute_tax(
    module_version: u64,
    treatment: &TaxTreatment,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<Vec<ComputedComponent>, TaxError> {
    check_module(module_version)?;
    let mut amounts = Vec::new();
    let mut rates = Vec::new();
    let mut texts = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let line_rules = rules.get(index).ok_or(TaxError::UnsupportedTreatment)?;
        let decided = treatment.lines.get(index).ok_or(TaxError::UnsupportedTreatment)?;
        let (rate, text) = match &decided.rate_rule {
            Some(rule) => rate_of(line_rules, rule)?,
            None => (Decimal::ZERO, "0".to_owned()),
        };
        amounts.push(line.amount);
        rates.push(rate);
        texts.push(text);
    }
    // A reverse-charge line's price never holds tax (the supplier charges none), so its
    // amount is its net in both price modes. Rounding is per line, so each line is taxed alone.
    let price_of = |index: usize| {
        if treatment.lines[index].reverse_charge {
            aurion_cartridge_api::CartPriceMode::Exclusive
        } else {
            facts.price_mode
        }
    };
    let sign: i64 = if facts.kind.is_credit_note() { -1 } else { 1 };
    let mut components = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let price = price_of(index);
        let tax = aurion_cartridge_api::tax::tax_for_lines(
            &amounts[index..=index],
            &rates[index..=index],
            treatment.rounding,
            price,
        )?[0]
            .minor;
        let base = match price {
            aurion_cartridge_api::CartPriceMode::Exclusive => line.amount.minor,
            aurion_cartridge_api::CartPriceMode::Inclusive => {
                line.amount.minor.checked_sub(tax).ok_or(TaxError::Overflow)?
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
                tax: money(tax),
                rate: texts[index].clone(),
                rule_version_ids: ids.clone(),
                account_role: part.account_role.clone(),
                component: part.component.clone(),
            });
        }
    }
    Ok(components)
}

/// The component a code produces, for drill and report maps.
#[must_use]
pub fn component_name(module_version: u64, tax_code: &str) -> Option<String> {
    if module_version != MODULE_VERSION {
        return None;
    }
    let (_, shape) = entry_of(tax_code).ok()?;
    let name = match shape {
        Shape::Output(_, name)
        | Shape::OutputNil(_, name)
        | Shape::Input(_, name)
        | Shape::InputNil(_, name)
        | Shape::ReverseCharge(name) => name,
        Shape::Blocked => "in.blk",
        Shape::Nothing(_) => return None,
    };
    Some(name.to_owned())
}

fn month_index(date: &str) -> Option<i64> {
    days_from_date(date)?;
    let year: i64 = date.get(0..4)?.parse().ok()?;
    let month: i64 = date.get(5..7)?.parse().ok()?;
    Some(year * 12 + month - 1)
}

fn month_end(index: i64) -> String {
    let (year, month) = (index.div_euclid(12), index.rem_euclid(12) + 1);
    let next = index + 1;
    let first_next = format!("{:04}-{:02}-01", next.div_euclid(12), next.rem_euclid(12) + 1);
    let last_day = days_from_date(&first_next).unwrap_or(0) - days_from_date(&format!("{year:04}-{month:02}-01")).unwrap_or(0);
    format!("{year:04}-{month:02}-{last_day:02}")
}

/// `statutory_calendar` for `ae.vat`: three-month periods [01 §3.7 #28 Art.62(1)] from the
/// FTA-assigned end of the first period, `ae.vat_first_period_end` (AE-U05: the cartridge
/// takes the end as data). The window covers the year of `date` and the years either side.
/// No first period end, no period: a commit refuses with `NoStatutoryPeriod`.
pub fn calendar(
    module_version: u64,
    obligation: &ObligationId,
    configuration: &ConfigurationValues,
    date: &str,
) -> Result<Vec<CartPeriod>, TaxError> {
    check_module(module_version)?;
    if obligation.0 != crate::VAT {
        return Err(TaxError::UnsupportedTreatment);
    }
    let first_end = configuration
        .0
        .get("ae.vat_first_period_end")
        .and_then(|end| month_index(end))
        .ok_or(TaxError::NoStatutoryPeriod)?;
    let year: i64 = date.get(0..4).and_then(|text| text.parse().ok()).ok_or(TaxError::UnsupportedTreatment)?;
    let last = (year + 1) * 12 + 11;
    // The first period end in the window, stepping in quarters from the first period end.
    let window_start = (year - 1) * 12;
    let mut end = first_end;
    if end < window_start {
        end += (window_start - end + 2) / 3 * 3;
    }
    let mut periods = Vec::new();
    while end <= last {
        let start = end - 2;
        periods.push(CartPeriod {
            code: format!("{:04}-{:02}", end.div_euclid(12), end.rem_euclid(12) + 1),
            start: format!("{:04}-{:02}-01", start.div_euclid(12), start.rem_euclid(12) + 1),
            end: month_end(end),
            state: CartPeriodState::Open,
        });
        end += 3;
    }
    Ok(periods)
}

/// `statutory_period_of` for `ae.vat` (06, "Calendar"): output tax goes to the period of
/// its date of supply; input tax to the period of the day the bill was held
/// (`received_date`, else `date`) [01 §3.7 #27 Art.55(1)]; a reversal to its own `date`.
/// Version 1 routes nothing: a Finalised period refuses (`NoStatutoryPeriod`) until module
/// version 2 (S17).
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check_module(module_version)?;
    if obligation.0 != crate::VAT {
        return Err(TaxError::UnsupportedTreatment);
    }
    let input_side = matches!(
        facts.role,
        CartRole::InputRecoverable | CartRole::InputIrrecoverable | CartRole::ReverseChargeInput
    );
    let chosen = match facts.event {
        PeriodEvent::Reversal => facts.date.as_str(),
        PeriodEvent::Document if input_side => facts.received_date.as_deref().unwrap_or(&facts.date),
        PeriodEvent::Release | PeriodEvent::Document => facts.reference_date.as_str(),
    };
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

