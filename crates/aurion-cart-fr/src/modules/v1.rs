//! French VAT on documents, module version 1 (S22): the tax codes, the reference date of
//! each line, its treatment, the computed components and the CA3 period a component belongs
//! to. Pure: it reads only the facts and the rule versions the host passed in (INV-C09).
//!
//! Sources: the France outline of `06_CARTRIDGE_CONTRACT.md` ("Invoice taxes", "Purchase
//! taxes"), with the items closed in `docs/research/FR.md` (FR-U07 to FR-U10). Construction
//! subcontracting waits for the Owner's decision D6, purchases under the franchise are not
//! built, and the EU cross-border treatments wait for the overlay (S25). The calendar of the
//! CA3 and the day shown as its due day (S21) are in `v1/calendar.rs`.

pub mod calendar;

use aurion_cartridge_api::tax::tax_for_lines;
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartLevel, CartPeriodState, CartPriceMode, CartRole, CartTaxCode,
    ComputedComponent, LineNeed, LineRules, LineTreatment, ObligationId, PeriodAssignment,
    PeriodEvent, PeriodFacts, RoundingSpec, RuleNeeds, TaxError, TaxFacts, TaxTreatment,
    TreatmentPart,
};
use aurion_money::{Decimal, Money, RoundingMode, allocate};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 1;

const NORMAL: &str = "fr.vat.rate.normal";
const FRANCHISE: &str = "fr.franchise.thresholds";
const DIESEL: &str = "fr.deduct.diesel";
const IMPORT: &str = "fr.import.on_return";

/// The four rates of mainland France [01 §8.7 #31][01 §8.7 #30]: the suffix of a code and of
/// its component, the rate rule and the words shown.
const RATES: [(&str, &str, &str); 4] = [
    ("20", NORMAL, "normal rate"),
    ("10", "fr.vat.rate.r10", "intermediate rate"),
    ("5_5", "fr.vat.rate.r5_5", "reduced rate"),
    ("2_1", "fr.vat.rate.p2_1", "super-reduced rate"),
];

/// What a tax code does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Goods sold: chargeable on delivery [01 §8.7 #34 269-2-a].
    Goods,
    /// Services sold: chargeable when the price is received, or when the invoice is issued
    /// under the option for debits [01 §8.7 #34 269-2-c].
    Services,
    /// A sale under the franchise [01 §8.7 #32 293 B I]: no tax and no component.
    Franchise,
    /// Deductible tax on goods, and on services whose supplier pays on debits.
    Input,
    /// Deductible tax on a fixed asset.
    FixedAsset,
    /// Deductible tax on services, deductible when the bill is paid [01 §8.7 #36 271 I-2].
    ServicesBought,
    /// Tax that is not deductible [01 §8.7 #48 206 IV-2], added to the line's own account.
    NotDeductible,
    /// Diesel for vehicles excluded from deduction: the share `fr.deduct.diesel` names is
    /// deductible [01 §8.7 #47 s.150].
    Diesel,
    /// The buyer owes the tax of a supplier not established in France
    /// [01 §8.7 #39 283-1 al.2] (services: CGI 283-2, research FR-U10).
    NotEstablished,
    /// Import VAT, declared on the return [01 §8.7 #40].
    Import,
}

/// The families that exist at each of the four rates.
const FAMILIES: [(&str, &str, bool, Shape); 8] = [
    ("fr.s.goods", "Sales: goods", true, Shape::Goods),
    ("fr.s.srv", "Sales: services", true, Shape::Services),
    (
        "fr.p.std",
        "Purchases: goods, and services billed by a supplier who pays VAT on debits",
        false,
        Shape::Input,
    ),
    ("fr.p.immo", "Purchases: fixed assets", false, Shape::FixedAsset),
    ("fr.p.srv", "Purchases: services, VAT deductible when paid", false, Shape::ServicesBought),
    ("fr.p.nd", "Purchases: VAT not deductible", false, Shape::NotDeductible),
    (
        "fr.p.rc.ne",
        "Purchases: supplier not established in France, the buyer owes the VAT",
        false,
        Shape::NotEstablished,
    ),
    (
        "fr.p.rc.imp",
        "Purchases: import, VAT declared on the return (base and release date of the customs declaration)",
        false,
        Shape::Import,
    ),
];

struct Entry {
    code: CartTaxCode,
    shape: Shape,
    /// The index of the rate in `RATES`.
    rate: usize,
}

fn catalogue() -> Vec<Entry> {
    let entry = |id: String, name: String, sales: bool, shape: Shape, rate: usize| Entry {
        code: CartTaxCode { code: id, name, sales },
        shape,
        rate,
    };
    let mut entries = Vec::new();
    for (stem, words, sales, shape) in FAMILIES {
        for (rate, (suffix, _, rate_words)) in RATES.iter().enumerate() {
            entries.push(entry(format!("{stem}.{suffix}"), format!("{words}, {rate_words}"), sales, shape, rate));
        }
    }
    entries.push(entry(
        "fr.s.fr".to_owned(),
        "Sales: franchise en base, no VAT (invoice mention to 2026-12-31: TVA non applicable, art. 293 B du CGI)"
            .to_owned(),
        true,
        Shape::Franchise,
        0,
    ));
    entries.push(entry(
        "fr.p.diesel".to_owned(),
        "Purchases: diesel for vehicles excluded from deduction".to_owned(),
        false,
        Shape::Diesel,
        0,
    ));
    entries
}

/// The codes the module offers.
#[must_use]
pub fn tax_codes() -> Vec<CartTaxCode> {
    catalogue().into_iter().map(|entry| entry.code).collect()
}

fn entry_of(code: &str) -> Result<Entry, TaxError> {
    catalogue()
        .into_iter()
        .find(|entry| entry.code.code == code)
        .ok_or(TaxError::UnsupportedTreatment)
}

fn check_module(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION {
        Ok(())
    } else {
        Err(TaxError::UnsupportedTreatment)
    }
}

/// The rules a line needs, in order.
fn needed(entry: &Entry) -> Vec<&'static str> {
    let rate = RATES[entry.rate].1;
    match entry.shape {
        Shape::Franchise => vec![FRANCHISE],
        Shape::Diesel => vec![NORMAL, DIESEL],
        Shape::Import => vec![rate, IMPORT],
        _ => vec![rate],
    }
}

fn setting<'a>(facts: &'a TaxFacts, key: &str) -> &'a str {
    facts.configuration.0.get(key).map_or("", String::as_str)
}

fn franchise(facts: &TaxFacts) -> bool {
    setting(facts, "fr.regime") == "franchise"
}

/// Whether the vault pays the VAT of its services when it invoices them ("d'après les
/// débits") instead of when it is paid.
fn on_debits(facts: &TaxFacts) -> bool {
    setting(facts, "fr.debit_option") == "true"
}

/// The day of the supply: the delivery of goods, the performance of a service, on which the
/// rate is fixed (CGI 269-1-a; research FR-U08). With none entered: the invoice date, else
/// the document's date. That fallback is this product's; the law gives none.
fn supply_day(dates: &CartDates) -> String {
    dates
        .supply_date
        .clone()
        .or_else(|| dates.document_date.clone())
        .unwrap_or_else(|| dates.date.clone())
}

/// The day the invoice was issued; the document's date stands for it when none is entered.
fn issued_day(dates: &CartDates) -> String {
    dates.document_date.clone().unwrap_or_else(|| dates.date.clone())
}

/// The reference date of one line: the date its rate is looked up on, and the date that
/// places it in a return period. A credit note takes the reference date of the line it
/// corrects, so the rate is the original operation's (research FR-U08); its return period
/// follows its own date (`period_date`).
fn reference_date(facts: &TaxFacts, line: usize, shape: Shape) -> String {
    if facts.kind.is_credit_note() {
        return facts.lines[line]
            .original_reference_date
            .clone()
            .unwrap_or_else(|| facts.dates.date.clone());
    }
    match shape {
        // On debits the tax is chargeable when the invoice is issued (research FR-U09).
        // shortcut: the rate is then the invoice day's, not the day of the service; they
        // differ only across a rate change, where the human overrides the reference date.
        Shape::Services if on_debits(facts) => issued_day(&facts.dates),
        // The franchise is tested on the invoice's day. An import bill carries the release
        // day of the customs declaration as its document date (research FR-U10).
        Shape::Franchise | Shape::Import => issued_day(&facts.dates),
        _ => supply_day(&facts.dates),
    }
}

/// The date that decides the return period when it is not the reference date: a credit
/// note's own `date`.
#[must_use]
pub fn period_date(module_version: u64, kind: CartDocumentKind, dates: &CartDates) -> Option<String> {
    (module_version == MODULE_VERSION && kind.is_credit_note()).then(|| dates.date.clone())
}

/// `rule_needs`: the reference date and the rule ids of each line. Under the franchise the
/// only code is `fr.s.fr`; outside it that code is refused.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let entry = entry_of(&line.tax_code)?;
        if entry.code.sales != facts.kind.is_sales() {
            return Err(TaxError::UnsupportedTreatment);
        }
        // A purchase under the franchise deducts nothing and may still owe tax (CGI 293 E;
        // research FR-U16); that treatment is not built, so its codes are refused.
        if franchise(facts) != (entry.shape == Shape::Franchise) {
            return Err(TaxError::UnsupportedTreatment);
        }
        lines.push(LineNeed {
            reference_date: reference_date(facts, index, entry.shape),
            rule_ids: needed(&entry).into_iter().map(str::to_owned).collect(),
        });
    }
    Ok(RuleNeeds { lines })
}

fn part(component: &str, role: CartRole, account_role: Option<&str>, percent: u32) -> TreatmentPart {
    TreatmentPart {
        component: component.to_owned(),
        role,
        account_role: account_role.map(str::to_owned),
        percent,
    }
}

/// A number of a payload, written `"key": "0.20"`.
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

/// A share below one, written `0.80` or `0.8`, in whole percent.
fn percent_of(share: &str) -> Option<u32> {
    let digits = share.strip_prefix("0.")?;
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value: u32 = digits.parse().ok()?;
    Some(if digits.len() == 1 { value * 10 } else { value })
}

/// `determine_tax`: the treatment of each line. The invoice shows, per rate, the net total
/// and the tax (CGI ann. II art. 242 nonies A I-11°), so tax is worked per rate on the
/// document's total. No text gives a rounding mode: half up to the cent is this product's
/// rule until the Owner decides (research FR-U07, decision D3).
pub fn determine_tax(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check_module(module_version)?;
    // The tax of a service is chargeable when its price is received (CGI 269-2-c), and the
    // buyer deducts it then: on an invoice or a bill it waits for the payment. A bank
    // document is paid as it is entered.
    let sale_waits = !on_debits(facts)
        && matches!(facts.kind, CartDocumentKind::SalesInvoice | CartDocumentKind::SalesCreditNote);
    let bill_waits =
        matches!(facts.kind, CartDocumentKind::PurchaseBill | CartDocumentKind::PurchaseCreditNote);
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let entry = entry_of(&line.tax_code)?;
        let own = rules.get(index).ok_or(TaxError::UnsupportedTreatment)?;
        for rule in needed(&entry) {
            if !own.rules.iter().any(|resolved| resolved.rule_id == rule) {
                return Err(TaxError::RuleMissing(rule.to_owned()));
            }
        }
        let (suffix, rate_rule, _) = RATES[entry.rate];
        let named = |stem: &str| format!("{stem}.{suffix}");
        let one = |stem: &str, role: CartRole, account: Option<&str>| vec![part(&named(stem), role, account, 100)];
        // The buyer owes the tax and deducts it: two components, the amount owed unchanged.
        let both = |stem: &str| {
            vec![
                part(&named(stem), CartRole::ReverseChargeOutput, Some("reverse_charge_output_tax"), 100),
                part(&named(stem), CartRole::ReverseChargeInput, Some("reverse_charge_input_tax"), 100),
            ]
        };
        let mut treatment = line.tax_code.clone();
        let (parts, reverse) = match entry.shape {
            Shape::Goods => (one("vat", CartRole::Output, Some("output_tax")), false),
            Shape::Services if sale_waits => {
                (one("vat", CartRole::DeferredOutput, Some("deferred_output_tax")), false)
            }
            Shape::Services => {
                if on_debits(facts) {
                    treatment = named("fr.s.srvd");
                }
                (one("vat", CartRole::Output, Some("output_tax")), false)
            }
            Shape::Franchise => (Vec::new(), false),
            Shape::Input => (one("in", CartRole::InputRecoverable, Some("input_tax")), false),
            Shape::FixedAsset => (one("in.immo", CartRole::InputRecoverable, Some("input_tax")), false),
            Shape::ServicesBought if bill_waits => {
                (one("in", CartRole::DeferredInput, Some("deferred_input_tax")), false)
            }
            Shape::ServicesBought => (one("in", CartRole::InputRecoverable, Some("input_tax")), false),
            Shape::NotDeductible => (one("nd", CartRole::InputIrrecoverable, None), false),
            Shape::Diesel => {
                let share = percent_of(text_of(own, DIESEL, "deductible_share")?)
                    .ok_or_else(|| TaxError::RuleMissing(DIESEL.to_owned()))?;
                (
                    vec![
                        part(&named("in"), CartRole::InputRecoverable, Some("input_tax"), share),
                        part(&named("nd"), CartRole::InputIrrecoverable, None, 100 - share),
                    ],
                    false,
                )
            }
            Shape::NotEstablished => (both("rc.ne"), true),
            Shape::Import => (both("rc.imp"), true),
        };
        lines.push(LineTreatment {
            treatment,
            rate_rule: (entry.shape != Shape::Franchise).then(|| rate_rule.to_owned()),
            parts,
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
/// one rate are taxed on their total and the tax is split back to them; the lines whose tax
/// the buyer owes are totalled apart, since no invoice shows that tax.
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
    let price_of = |reverse: bool| {
        if reverse {
            CartPriceMode::Exclusive
        } else {
            facts.price_mode
        }
    };
    let mut taxes = vec![0_i64; count];
    for reverse in [false, true] {
        let members: Vec<usize> = (0..count)
            .filter(|index| treatment.lines[*index].reverse_charge == reverse)
            .collect();
        let amounts: Vec<Money> = members.iter().map(|index| facts.lines[*index].amount).collect();
        let member_rates: Vec<Decimal> = members.iter().map(|index| rates[*index]).collect();
        let split = tax_for_lines(&amounts, &member_rates, treatment.rounding, price_of(reverse))?;
        for (index, tax) in members.iter().zip(split) {
            taxes[*index] = tax.minor;
        }
    }
    let sign: i64 = if facts.kind.is_credit_note() { -1 } else { 1 };
    let mut components = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let decided = &treatment.lines[index];
        let base = match price_of(decided.reverse_charge) {
            CartPriceMode::Exclusive => line.amount.minor,
            CartPriceMode::Inclusive => {
                line.amount.minor.checked_sub(taxes[index]).ok_or(TaxError::Overflow)?
            }
        };
        let whole = Money {
            minor: taxes[index],
            currency: line.amount.currency,
        };
        // Parts at 100 percent each carry the whole tax (the two sides of a reverse charge);
        // otherwise the tax is split by the shares, the odd cent to the largest remainder.
        let shares: Vec<i64> = if whole.minor == 0 || decided.parts.iter().all(|part| part.percent == 100) {
            vec![whole.minor; decided.parts.len()]
        } else {
            let weights: Vec<Decimal> =
                decided.parts.iter().map(|part| Decimal::from(i64::from(part.percent))).collect();
            allocate(whole, &weights)?.into_iter().map(|share| share.minor).collect()
        };
        let ids: Vec<String> = rules[index].rules.iter().map(|rule| rule.version_id.clone()).collect();
        for ((component_id, part), share) in (0_i64..).zip(&decided.parts).zip(shares) {
            let money = |minor: i64| Money {
                minor: minor.saturating_mul(sign),
                currency: line.amount.currency,
            };
            components.push(ComputedComponent {
                line: index,
                component_id,
                role: part.role,
                // Every part carries the line's net: the host reads it from the first one.
                base: money(base),
                tax: money(share),
                rate: texts[index].clone(),
                rule_version_ids: ids.clone(),
                account_role: part.account_role.clone(),
                component: part.component.clone(),
            });
        }
    }
    Ok(components)
}

/// The component a code produces, for drill and report maps: its first one. The franchise
/// code produces none.
#[must_use]
pub fn component_name(module_version: u64, tax_code: &str) -> Option<String> {
    if module_version != MODULE_VERSION {
        return None;
    }
    let entry = entry_of(tax_code).ok()?;
    let stem = match entry.shape {
        Shape::Goods | Shape::Services => "vat",
        Shape::Franchise => return None,
        Shape::Input | Shape::ServicesBought | Shape::Diesel => "in",
        Shape::FixedAsset => "in.immo",
        Shape::NotDeductible => "nd",
        Shape::NotEstablished => "rc.ne",
        Shape::Import => "rc.imp",
    };
    Some(format!("{stem}.{}", RATES[entry.rate].0))
}

/// `statutory_period_of` for `fr.ca3`. Output tax belongs to the period of its reference
/// date; a release to the period of the payment [01 §8.7 #34 269-2-c]; input tax to the
/// later of that period and the period in which the bill was held (`received_date`, else
/// `date`), since the deduction needs the invoice [01 §8.7 #36 271 I-2]; a reversal to its
/// own `date`. Tax the buyer owes, and its deduction, stay in the period of the reference
/// date whenever the bill arrived. Version 1 routes nothing: a Finalised period refuses
/// (`NoStatutoryPeriod`); the later-period rule waits for the CA3 lines (research FR-U06).
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check_module(module_version)?;
    if obligation.0 != crate::CA3 {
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
