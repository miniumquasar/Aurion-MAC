//! VAT on documents in Bangladesh, module version 1 (S34): the tax codes, the reference date
//! of each line, the treatment, the computed components, the conditions of input credit and
//! the return period a component belongs to. Pure: it reads only the facts and the rule
//! versions the host passed in (INV-C09).
//!
//! Sources: the Bangladesh outline of `06_CARTRIDGE_CONTRACT.md` ("Invoice taxes",
//! "Purchase taxes") as `docs/research/BD.md` closes and corrects it. The choices this
//! product made where the Owner has not decided (BD.md D1, D2, D3, D5, D8, D10, D11) are in
//! the plan of S34. The calendar of the VAT return (S33) is in `v1/calendar.rs`.
//!
//! What is checked where: `rule_needs` refuses on the facts alone (side, supplier BIN, the
//! bill's attestations, a bill of before the first return period), since it runs only when a
//! document is entered; the checks that read a rule's payload (bank channel, credit window,
//! recipient of an invoice or a credit note) are made in `determine_tax` when the host passed
//! that rule. A posted document stores the versions of its rate rules only, so it recomputes
//! from them without the contact or the line values of the day.

pub mod calendar;

use aurion_cartridge_api::tax::tax_of;
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartLevel, CartPeriodState, CartPriceMode, CartRole, CartTaxCode,
    ComputedComponent, LineNeed, LineRules, LineTreatment, ObligationId, PeriodAssignment,
    PeriodEvent, PeriodFacts, RoundingSpec, RuleNeeds, TaxError, TaxFacts, TaxTreatment,
    TreatmentPart,
};
use aurion_money::{Decimal, Money, RoundingMode};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 1;

const EXEMPT: &str = "bd.vat.exempt";
const BANK: &str = "bd.vat.itc.bank_threshold";
const WINDOW: &str = "bd.vat.itc.window";
const INVOICE_RECIPIENT: &str = "bd.vat.invoice.recipient";
const NOTE_RECIPIENT: &str = "bd.vat.cn.recipient";

/// The first day a return period covers: a bill of before it takes no credit (research
/// decision D8, a choice of this product).
const FIRST_DAY: &str = "2026-07-01";

/// Rounding `bd.round` (research decision D1, a choice of this product: no rule was found):
/// each line to the paisa, half up.
const ROUNDING: RoundingSpec = RoundingSpec {
    level: CartLevel::Line,
    mode: RoundingMode::HalfUp,
};

/// What a tax code does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Sale,
    /// Input tax the business may take credit for, under the conditions of s.46.
    Credit,
    /// Input tax with no credit: added to the line's own account.
    NoCredit,
}

/// One code: `(code, name, side, component, rate rule)`. No rate rule is an exempt supply.
type Entry = (&'static str, &'static str, Side, &'static str, Option<&'static str>);

const STANDARD: Option<&str> = Some("bd.vat.rate.standard");
const ZERO: Option<&str> = Some("bd.vat.rate.zero");
const RED_5: Option<&str> = Some("bd.vat.rate.reduced.5");
const RED_7_5: Option<&str> = Some("bd.vat.rate.reduced.7_5");
const RED_10: Option<&str> = Some("bd.vat.rate.reduced.10");

const CATALOGUE: [Entry; 14] = [
    ("bd.s.std", "Sales: standard rate", Side::Sale, "out.std", STANDARD),
    ("bd.s.red.5", "Sales: reduced rate 5% (Third Schedule)", Side::Sale, "out.red.5", RED_5),
    ("bd.s.red.7_5", "Sales: reduced rate 7.5% (Third Schedule)", Side::Sale, "out.red.7_5", RED_7_5),
    ("bd.s.red.10", "Sales: reduced rate 10% (Third Schedule)", Side::Sale, "out.red.10", RED_10),
    ("bd.s.zero", "Sales: zero-rated", Side::Sale, "out.zero", ZERO),
    ("bd.s.ex", "Sales: exempt", Side::Sale, "out.ex", None),
    ("bd.p.std", "Purchases: standard rate, credit taken", Side::Credit, "in.std", STANDARD),
    ("bd.p.red.5", "Purchases: reduced rate 5%, credit taken", Side::Credit, "in.red.5", RED_5),
    ("bd.p.red.7_5", "Purchases: reduced rate 7.5%, credit taken", Side::Credit, "in.red.7_5", RED_7_5),
    ("bd.p.red.10", "Purchases: reduced rate 10%, credit taken", Side::Credit, "in.red.10", RED_10),
    (
        "bd.p.nc",
        "Purchases: no credit, for supplies below 15%, at a specific tax or exempt",
        Side::NoCredit,
        "in.nc",
        STANDARD,
    ),
    ("bd.p.blk", "Purchases: no credit, a condition of credit not met", Side::NoCredit, "in.blk", STANDARD),
    ("bd.p.zero", "Purchases: zero-rated", Side::NoCredit, "in.zero", ZERO),
    ("bd.p.ex", "Purchases: exempt", Side::NoCredit, "in.ex", None),
];

/// The codes the module offers.
#[must_use]
pub fn tax_codes() -> Vec<CartTaxCode> {
    CATALOGUE
        .iter()
        .map(|(code, name, side, _, _)| CartTaxCode {
            code: (*code).to_owned(),
            name: (*name).to_owned(),
            sales: *side == Side::Sale,
        })
        .collect()
}

fn entry_of(code: &str) -> Result<Entry, TaxError> {
    CATALOGUE.into_iter().find(|entry| entry.0 == code).ok_or(TaxError::UnsupportedTreatment)
}

fn check_module(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION {
        Ok(())
    } else {
        Err(TaxError::UnsupportedTreatment)
    }
}

fn ensure(holds: bool) -> Result<(), TaxError> {
    if holds { Ok(()) } else { Err(TaxError::UnsupportedTreatment) }
}

fn has_bin(facts: &TaxFacts) -> bool {
    facts.party.tax_identifier.as_deref().is_some_and(|bin| !bin.trim().is_empty())
}

/// The day of the supplier's invoice, or of the supply's invoice; the document's date stands
/// for it when none is entered.
fn issued_day(dates: &CartDates) -> &str {
    dates.document_date.as_deref().unwrap_or(&dates.date)
}

/// The reference date of one line. A credit note takes its own date, a purchase the
/// invoice's (`doc`), a sale the tax point `tp`: the earlier of the invoice and the supply
/// (VAT and SD Act s.33(1)). A receipt that fixed the tax point is the human's override.
fn reference_date(facts: &TaxFacts) -> String {
    if facts.kind.is_credit_note() {
        return facts.dates.date.clone();
    }
    let issued = issued_day(&facts.dates);
    match facts.dates.supply_date.as_deref() {
        Some(supplied) if facts.kind.is_sales() && supplied < issued => supplied.to_owned(),
        _ => issued.to_owned(),
    }
}

/// The date that decides the return period when it is not the reference date: a credit
/// note's own `date`.
#[must_use]
pub fn period_date(module_version: u64, kind: CartDocumentKind, dates: &CartDates) -> Option<String> {
    (module_version == MODULE_VERSION && kind.is_credit_note()).then(|| dates.date.clone())
}

/// Whether the document takes credit: a bill or money spent (a purchase credit note gives it
/// back and needs no condition).
fn claims(kind: CartDocumentKind) -> bool {
    matches!(kind, CartDocumentKind::PurchaseBill | CartDocumentKind::BankSpend)
}

/// `rule_needs`: the reference date and the rule ids of each line, after the refusals that
/// the facts alone decide.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let (_, _, side, _, rate_rule) = entry_of(&line.tax_code)?;
        ensure((side == Side::Sale) == facts.kind.is_sales())?;
        let mut rule_ids = vec![rate_rule.unwrap_or(EXEMPT).to_owned()];
        if side == Side::Credit && claims(facts.kind) {
            // s.46(1)(cha): name, address and BIN of both parties on the invoice; the other
            // attestation is research decision D11 (purchase book, input-output coefficient).
            ensure(has_bin(facts))?;
            ensure(facts.line_fact(index, "bd.invoice_complete") == Some("yes"))?;
            ensure(facts.line_fact(index, "bd.purchase_book") == Some("yes"))?;
            if issued_day(&facts.dates) < FIRST_DAY {
                return Err(TaxError::NoStatutoryPeriod);
            }
            rule_ids.extend([BANK.to_owned(), WINDOW.to_owned()]);
        }
        match facts.kind {
            CartDocumentKind::SalesInvoice => rule_ids.push(INVOICE_RECIPIENT.to_owned()),
            CartDocumentKind::SalesCreditNote => rule_ids.push(NOTE_RECIPIENT.to_owned()),
            _ => {}
        }
        lines.push(LineNeed {
            reference_date: reference_date(facts),
            rule_ids,
        });
    }
    Ok(RuleNeeds { lines })
}

fn payload<'a>(rules: &'a LineRules, rule_id: &str) -> Option<&'a str> {
    rules.rules.iter().find(|rule| rule.rule_id == rule_id).map(|rule| rule.payload.as_str())
}

/// The text of `"key": "value"` in a payload.
fn text_of<'a>(payload: &'a str, key: &str) -> Option<&'a str> {
    payload.split(&format!("\"{key}\"")).nth(1)?.split('"').nth(1)
}

/// An amount of a payload written with two decimals (`"100000.00"`), in paisa.
fn amount_of(payload: &str, key: &str) -> Option<i64> {
    let (whole, paisa) = text_of(payload, key)?.split_once('.')?;
    if paisa.len() != 2 {
        return None;
    }
    format!("{whole}{paisa}").parse().ok()
}

/// The rate of a line, its text and the version it comes from; an exempt line has no rate.
fn rate_of(rules: &LineRules, rate_rule: Option<&str>) -> Result<(Decimal, String, String), TaxError> {
    let rule_id = rate_rule.unwrap_or(EXEMPT);
    let missing = || TaxError::RuleMissing(rule_id.to_owned());
    let resolved = rules.rules.iter().find(|rule| rule.rule_id == rule_id).ok_or_else(missing)?;
    let text = match rate_rule {
        Some(_) => text_of(&resolved.payload, "rate").ok_or_else(missing)?,
        None => "0",
    };
    let rate = text.parse().map_err(|_| missing())?;
    Ok((rate, text.to_owned(), resolved.version_id.clone()))
}

/// The value without VAT and the VAT of the whole document, in paisa: the "supply" the
/// limits of s.46(1)(ka), r.40(1)(c)(iv) and s.52(1)(cha) measure.
fn totals(facts: &TaxFacts, rules: &[LineRules]) -> Result<(i64, i64), TaxError> {
    let (mut value, mut vat) = (0_i64, 0_i64);
    for (line, own) in facts.lines.iter().zip(rules) {
        let (rate, _, _) = rate_of(own, entry_of(&line.tax_code)?.4)?;
        let Money { minor, .. } = line.amount;
        let tax = tax_of(minor, rate, ROUNDING.mode, facts.price_mode)?;
        let net = if facts.price_mode == CartPriceMode::Inclusive { minor - tax } else { minor };
        value = value.checked_add(net).ok_or(TaxError::Overflow)?;
        vat = vat.checked_add(tax).ok_or(TaxError::Overflow)?;
    }
    Ok((value, vat))
}

/// The calendar month of a date, counted from year zero.
fn month_of(date: &str) -> Result<i64, TaxError> {
    let number = |range: std::ops::Range<usize>| {
        date.get(range).and_then(|text| text.parse::<i64>().ok()).ok_or(TaxError::UnsupportedTreatment)
    };
    Ok(number(0..4)? * 12 + number(5..7)?)
}

/// The conditions of one line that read the payload of a rule the host passed.
fn check_conditions(facts: &TaxFacts, line: usize, rules: &[LineRules]) -> Result<(), TaxError> {
    let own = &rules[line];
    let fact = |category: &str| facts.line_fact(line, category);
    let missing = |rule: &str| TaxError::RuleMissing(rule.to_owned());
    // The recipient has a BIN on file, or a person says they have none (decision D10).
    let recipient_known =
        || has_bin(facts) || (0..facts.lines.len()).any(|i| facts.line_fact(i, "bd.no_bin") == Some("yes"));
    if let Some(rule) = payload(own, BANK) {
        let limit = amount_of(rule, "value_above").ok_or_else(|| missing(BANK))?;
        if totals(facts, rules)?.0 > limit {
            ensure(matches!(fact("bd.bank_paid"), Some("yes" | "same_owner")))?;
        }
    }
    if let Some(rule) = payload(own, WINDOW) {
        let periods = calendar::number(rule, "tax_periods").ok_or_else(|| missing(WINDOW))?;
        ensure(month_of(&facts.dates.date)? - month_of(issued_day(&facts.dates))? <= periods)?;
    }
    if let Some(rule) = payload(own, INVOICE_RECIPIENT) {
        let limit = amount_of(rule, "value_above").ok_or_else(|| missing(INVOICE_RECIPIENT))?;
        if totals(facts, rules)?.0 > limit {
            ensure(recipient_known())?;
        }
    }
    if let Some(rule) = payload(own, NOTE_RECIPIENT) {
        let limit = amount_of(rule, "vat_effect_above").ok_or_else(|| missing(NOTE_RECIPIENT))?;
        if totals(facts, rules)?.1 > limit {
            ensure(recipient_known())?;
        }
    }
    Ok(())
}

/// `determine_tax`: the treatment of each line, one component each.
pub fn determine_tax(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check_module(module_version)?;
    ensure(rules.len() == facts.lines.len())?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let (code, _, side, component, rate_rule) = entry_of(&line.tax_code)?;
        rate_of(&rules[index], rate_rule)?;
        check_conditions(facts, index, rules)?;
        // A zero-rated or exempt line posts nothing to a Tax account.
        let taxed = rate_rule.is_some() && rate_rule != ZERO;
        let (role, account_role) = match side {
            Side::Sale => (CartRole::Output, taxed.then_some("output_tax")),
            Side::Credit => (CartRole::InputRecoverable, Some("input_tax")),
            Side::NoCredit => (CartRole::InputIrrecoverable, None),
        };
        lines.push(LineTreatment {
            treatment: code.to_owned(),
            rate_rule: rate_rule.map(str::to_owned),
            parts: vec![TreatmentPart {
                component: component.to_owned(),
                role,
                account_role: account_role.map(str::to_owned),
                percent: 100,
            }],
            reverse_charge: false,
        });
    }
    Ok(TaxTreatment {
        lines,
        rounding: ROUNDING,
    })
}

/// `compute_tax`: the component of every line, `net x rate` or, of a price with tax,
/// `gross x R / (100 + R)` (s.2(29)); a credit note's are negative.
pub fn compute_tax(
    module_version: u64,
    treatment: &TaxTreatment,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<Vec<ComputedComponent>, TaxError> {
    check_module(module_version)?;
    ensure(treatment.lines.len() == facts.lines.len() && rules.len() == facts.lines.len())?;
    let sign: i64 = if facts.kind.is_credit_note() { -1 } else { 1 };
    let mut components = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let (rate, text, version) = rate_of(&rules[index], entry_of(&line.tax_code)?.4)?;
        let tax = tax_of(line.amount.minor, rate, treatment.rounding.mode, facts.price_mode)?;
        let base = if facts.price_mode == CartPriceMode::Inclusive { line.amount.minor - tax } else { line.amount.minor };
        let money = |minor: i64| Money {
            minor: minor.saturating_mul(sign),
            currency: line.amount.currency,
        };
        for part in &treatment.lines[index].parts {
            components.push(ComputedComponent {
                line: index,
                component_id: 0,
                role: part.role,
                base: money(base),
                tax: money(tax),
                rate: text.clone(),
                rule_version_ids: vec![version.clone()],
                account_role: part.account_role.clone(),
                component: part.component.clone(),
            });
        }
    }
    Ok(components)
}

/// `statutory_period_of` for `bd.vat`: tax on a sale belongs to the period of its tax point
/// (a credit note: of its own date, which the host passes as the reference date); tax on a
/// purchase to the period of the bill's `date`; a reversal to its own `date`. A Finalised
/// period refuses; routing to a later one is module version 2's.
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check_module(module_version)?;
    ensure(obligation.0 == crate::VAT)?;
    let sale = matches!(facts.role, CartRole::Output | CartRole::DeferredOutput);
    let chosen = match facts.event {
        PeriodEvent::Reversal => facts.date.as_str(),
        _ if sale => facts.reference_date.as_str(),
        _ => facts.date.as_str(),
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
