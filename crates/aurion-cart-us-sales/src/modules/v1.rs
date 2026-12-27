//! Sales and use tax on documents, module version 1 (S28): the Texas tax codes, the
//! reference date of each line, the place it is taxed at, the stack of state and local
//! taxes, the rounding and the return period. Pure: it reads only the facts and the rule
//! versions the host passed in (INV-C09).
//!
//! Sources: the United States outline of `06_CARTRIDGE_CONTRACT.md` ("Invoice taxes",
//! "Purchase taxes") as `docs/research/US.md` closes and corrects it. The choices this
//! product made where the Owner has not decided are in the plan of S28.
//!
//! What is checked where: `rule_needs` refuses on the facts alone, since it runs only when
//! a document is entered. A posted document recomputes from its tax codes and the rule
//! versions it stored: it has no registration and no place then, and every local rate it
//! stored is one that was charged, in the stored order.

use aurion_cartridge_api::tax::{date_from_days, days_from_date, tax_of};
use aurion_cartridge_api::{
    CartDocumentKind, CartLevel, CartPeriod, CartPeriodState, CartPriceMode, CartRole, CartTaxCode,
    ComputedComponent, ConfigurationValues, LineNeed, LineRules, LineTreatment, ObligationId,
    PeriodAssignment, PeriodEvent, PeriodFacts, REFERENCE_OVERRIDE_FACT, RoundingSpec, RuleNeeds,
    TaxError, TaxFacts, TaxTreatment, TreatmentPart,
};
use aurion_money::{Decimal, Money, RoundingMode, allocate};

use crate::{State, text_of, tx};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 1;

/// The setting of the `us` pack that holds the registrations.
const REGISTRATIONS: &str = "us.sales.registrations";
const DEST: &str = "us.sales.dest";
const OUTLET: &str = "us.sales.outlet";
const ATTEST: &str = "us.sales.attest";

/// The component id of the single local rate: the code the Comptroller's rate file gives it.
const SINGLE_LOCAL_ID: i64 = 1_777_779;

/// A line stores a component id once: the input side of a self-assessed tax is the
/// authority's code (the state: zero) plus this, above every seven-digit code.
const INPUT_SIDE: i64 = 10_000_000;

/// `ustx.cent`: one computation per sale at the combined rate, half a cent up, then split.
const ROUNDING: RoundingSpec = RoundingSpec {
    level: CartLevel::Document,
    mode: RoundingMode::HalfUp,
};

/// What a tax code does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Origin,
    Split,
    Inbound,
    Remote,
    Delivery,
    Certificate,
    ShippedOut,
    Charged,
    Use,
    UseLocal,
    NoTax,
}

use Kind::{Certificate, Charged, Delivery, Inbound, NoTax, Origin, Remote, ShippedOut, Split, Use, UseLocal};

const CATALOGUE: [(&str, &str, Kind); 12] = [
    ("ustx.s.origin", "Texas sale: delivered or picked up at the outlet", Origin),
    ("ustx.s.split", "Texas sale: from the outlet, delivered elsewhere in Texas", Split),
    ("ustx.s.inbound", "Sale shipped into Texas", Inbound),
    ("ustx.s.remote", "Remote sale at the single local rate", Remote),
    ("ustx.s.delivery", "Delivery charge of the taxable items", Delivery),
    ("ustx.s.cert", "Sale under a resale or exemption certificate", Certificate),
    ("ustx.s.out", "Sale shipped out of Texas by the seller", ShippedOut),
    ("ustx.p.charged", "Purchase: the vendor charged Texas tax", Charged),
    ("ustx.p.use", "Own-use purchase: no tax charged, use tax self-assessed", Use),
    ("ustx.p.use_local", "Own-use purchase: state tax charged, local use tax self-assessed", UseLocal),
    ("us.p.cert", "Purchase under a certificate given", NoTax),
    ("us.p.at_cost", "Purchase: no tax computed, the price is cost", NoTax),
];

fn is_sales(kind: Kind) -> bool {
    matches!(kind, Origin | Split | Inbound | Remote | Delivery | Certificate | ShippedOut)
}

/// The codes the module offers.
#[must_use]
pub fn tax_codes() -> Vec<CartTaxCode> {
    CATALOGUE
        .iter()
        .map(|(code, name, kind)| CartTaxCode {
            code: (*code).to_owned(),
            name: (*name).to_owned(),
            sales: is_sales(*kind),
        })
        .collect()
}

fn kind_of(code: &str) -> Result<Kind, TaxError> {
    CATALOGUE
        .iter()
        .find(|entry| entry.0 == code)
        .map(|entry| entry.2)
        .ok_or(TaxError::UnsupportedTreatment)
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

/// A registration row as the `us` pack wrote and checked it. This crate does not depend on
/// that pack's crate (06, "United States", Composition), so it reads the text itself.
struct Row<'a> {
    state: &'a str,
    from: &'a str,
    to: &'a str,
    frequency: &'a str,
    single_local: bool,
    outlets: Vec<&'a str>,
}

impl Row<'_> {
    fn covers(&self, date: &str) -> bool {
        self.from <= date && (self.to == "open" || date <= self.to)
    }
}

fn rows(configuration: &ConfigurationValues) -> Result<Vec<Row<'_>>, TaxError> {
    let text = configuration.0.get(REGISTRATIONS).map_or("", String::as_str);
    text.split(';')
        .map(str::trim)
        .filter(|row| !row.is_empty())
        .map(|row| match row.split(' ').collect::<Vec<_>>().as_slice() {
            [state, from, to, frequency, local, outlets @ ..] => Ok(Row {
                state,
                from,
                to,
                frequency,
                single_local: *local == "single_local",
                outlets: outlets.to_vec(),
            }),
            _ => Err(TaxError::UnsupportedTreatment),
        })
        .collect()
}

/// The date a line is taxed on: a human's override of the computed one, when there is one.
fn applied_date(facts: &TaxFacts, line: usize, computed: String) -> String {
    facts.line_fact(line, REFERENCE_OVERRIDE_FACT).map_or(computed, str::to_owned)
}

/// The computed reference date of one line: of a credit note, the date of
/// the original line (the link is required); else the delivery date, else the document's.
fn reference_date(facts: &TaxFacts, line: usize, kind: Kind) -> Result<String, TaxError> {
    if facts.kind.is_credit_note() && kind != NoTax {
        return facts.lines[line].original_reference_date.clone().ok_or(TaxError::UnsupportedTreatment);
    }
    let dates = &facts.dates;
    Ok(dates.supply_date.as_ref().or(dates.document_date.as_ref()).unwrap_or(&dates.date).clone())
}

/// The line whose code and place a line takes: itself, or, of a delivery charge, the
/// taxable items of the document, which must all be taxed alike.
fn items_of(facts: &TaxFacts, line: usize) -> Result<usize, TaxError> {
    if kind_of(&facts.lines[line].tax_code)? != Delivery {
        return Ok(line);
    }
    let mut found: Option<usize> = None;
    for (other, item) in facts.lines.iter().enumerate() {
        let kind = kind_of(&item.tax_code)?;
        if kind == Delivery {
            continue;
        }
        ensure(matches!(kind, Origin | Split | Inbound | Remote))?;
        if let Some(first) = found {
            let same = |category: &str| facts.line_fact(first, category) == facts.line_fact(other, category);
            ensure(facts.lines[first].tax_code == item.tax_code && same(DEST) && same(OUTLET))?;
        }
        found = Some(other);
    }
    found.ok_or(TaxError::UnsupportedTreatment)
}

/// Where a registered line is taxed: the local authorities whose sales tax applies and
/// those whose use tax may be added.
struct Place {
    sales: Vec<String>,
    used: Vec<String>,
}

/// A destination value as its state and the local authority codes (of this state's only).
fn destination<'a>(state: &State, key: &'a str) -> Result<(&'a str, Vec<String>), TaxError> {
    let named = key.split(' ').next().unwrap_or(key);
    if named != state.code {
        return Ok((named, Vec::new()));
    }
    let codes = state.destination_authorities(key).ok_or(TaxError::UnsupportedTreatment)?;
    Ok((named, codes.into_iter().map(str::to_owned).collect()))
}

/// The place of a line on `date`, or `None` when no registration of its state covers the
/// date (the line is untaxed).
fn place(state: &State, facts: &TaxFacts, line: usize, date: &str) -> Result<Option<Place>, TaxError> {
    let at = items_of(facts, line)?;
    let kind = kind_of(&facts.lines[at].tax_code)?;
    if kind == NoTax {
        return Ok(None);
    }
    let dest = facts.line_fact(at, DEST).map(|key| destination(state, key)).transpose()?;
    let in_state = match (kind, &dest) {
        (Inbound, None) => return Err(TaxError::UnsupportedTreatment),
        (Inbound | Remote | Charged | Use | UseLocal, Some((named, _))) => named,
        _ => state.code,
    };
    let rows = rows(&facts.configuration)?;
    let Some(row) = rows.iter().find(|row| row.state == in_state && row.covers(date)) else {
        return Ok(None);
    };
    // Registered in a state this pack holds no rates of: refused, never untaxed in silence.
    ensure(in_state == state.code)?;
    let outlet = |required: bool| -> Result<Vec<String>, TaxError> {
        let Some(id) = facts.line_fact(at, OUTLET) else {
            ensure(!required)?;
            return Ok(Vec::new());
        };
        let codes = row
            .outlets
            .iter()
            .find_map(|outlet| outlet.split_once('=').filter(|(named, _)| *named == id))
            .ok_or(TaxError::UnsupportedTreatment)?
            .1;
        Ok(codes.split('+').filter(|code| !code.is_empty()).map(str::to_owned).collect())
    };
    let dest_codes = dest.as_ref().filter(|(named, _)| *named == state.code).map(|(_, codes)| codes.clone());
    let (sales, used) = match kind {
        Origin => (outlet(true)?, Vec::new()),
        Split => (outlet(true)?, dest_codes.ok_or(TaxError::UnsupportedTreatment)?),
        Inbound => {
            ensure(!row.single_local)?;
            (Vec::new(), dest_codes.ok_or(TaxError::UnsupportedTreatment)?)
        }
        Remote => {
            ensure(row.single_local)?;
            (Vec::new(), Vec::new())
        }
        ShippedOut => {
            ensure(dest.as_ref().is_none_or(|(named, _)| *named != state.code))?;
            (Vec::new(), Vec::new())
        }
        Charged | Use | UseLocal => {
            let codes = match dest_codes {
                Some(codes) => codes,
                None => {
                    ensure(facts.line_fact(at, OUTLET).is_some())?;
                    outlet(true)?
                }
            };
            (Vec::new(), codes)
        }
        Certificate | Delivery | NoTax => (Vec::new(), Vec::new()),
    };
    Ok(Some(Place { sales, used }))
}

/// `rule_needs`: the reference date and the rule ids of each line, after the refusals that
/// the facts alone decide.
pub fn rule_needs(state: &State, module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let kind = kind_of(&line.tax_code)?;
        ensure(is_sales(kind) == facts.kind.is_sales())?;
        let computed = reference_date(facts, index, kind)?;
        let date = applied_date(facts, index, computed.clone());
        let mut rule_ids = Vec::new();
        if let Some(place) = place(state, facts, index, &date)? {
            let attested = |value: &str| facts.line_fact(index, ATTEST) == Some(value);
            match kind {
                Certificate => ensure(attested("certificate"))?,
                ShippedOut => ensure(attested("shipped_out"))?,
                // Inclusive pricing only with the written statement (34 TAC §3.286(d)(2)(B)).
                _ if is_sales(kind) && facts.price_mode == CartPriceMode::Inclusive => {
                    ensure(attested("tax_included"))?;
                }
                _ => {}
            }
            rule_ids.push(state.state_rate.to_owned());
            for code in place.sales.iter().chain(&place.used) {
                let id = format!("{}{code}", state.local_rate);
                if !rule_ids.contains(&id) {
                    rule_ids.push(id);
                }
            }
            if rule_ids.len() > 1 {
                rule_ids.push(state.local_cap.to_owned());
            }
            if kind_of(&facts.lines[items_of(facts, index)?].tax_code)? == Remote {
                rule_ids.push(tx::RATE_SINGLE_LOCAL.to_owned());
            }
        }
        lines.push(LineNeed {
            // The host applies the override itself and stores both dates.
            reference_date: computed,
            rule_ids,
        });
    }
    Ok(RuleNeeds { lines })
}

/// One component of a line before its amount.
struct Part {
    name: &'static str,
    id: i64,
    role: CartRole,
    account_role: Option<&'static str>,
    rate: Decimal,
    text: String,
    versions: Vec<String>,
}

/// The number `key` of the rule `rule_id` among `rules`, with its text and version.
fn number(rules: &LineRules, rule_id: &str, key: &str) -> Result<(Decimal, String, String), TaxError> {
    let missing = || TaxError::RuleMissing(rule_id.to_owned());
    let rule = rules.rules.iter().find(|rule| rule.rule_id == rule_id).ok_or_else(missing)?;
    let text = text_of(&rule.payload, key).ok_or_else(missing)?;
    let value = text.parse().map_err(|_| missing())?;
    Ok((value, text.to_owned(), rule.version_id.clone()))
}

/// The order local taxes take room under the cap: city (and combined area), county,
/// special purpose district, transit (34 TAC §3.334(d); the first digit of a code).
fn layer(code: &str) -> u8 {
    match code.as_bytes().first() {
        Some(b'2' | b'6') => 0,
        Some(b'4') => 1,
        Some(b'5') => 2,
        _ => 3,
    }
}

/// The local authorities a line is charged: the sales taxes of the outlet, then the use
/// taxes of the other place that fit under the cap, each dropped whole when it does not.
fn fill(state: &State, rules: &LineRules, place: &Place) -> Result<(Vec<String>, Vec<String>), TaxError> {
    let in_order = |codes: &[String]| {
        let mut codes = codes.to_vec();
        codes.sort_by(|a, b| (layer(a), a).cmp(&(layer(b), b)));
        codes
    };
    let (sales, mut used) = (in_order(&place.sales), in_order(&place.used));
    if sales.is_empty() && used.is_empty() {
        return Ok((sales, used));
    }
    let cap = number(rules, state.local_cap, "cap")?.0;
    let rate = |code: &String| number(rules, &format!("{}{code}", state.local_rate), "rate").map(|found| found.0);
    let mut total = Decimal::ZERO;
    for code in &sales {
        total += rate(code)?;
    }
    // Local sales taxes alone above the cap: no rule read says which to drop (US-U12).
    ensure(total <= cap)?;
    // No use tax of a type whose sales tax was charged (34 TAC §3.334(d)(1)(C)).
    used.retain(|code| sales.iter().all(|charged| layer(charged) != layer(code)));
    // What a combined area stands for is not in the rate file: it is not stacked with more.
    ensure(sales.is_empty() || used.is_empty() || !sales.iter().chain(&used).any(|code| code.starts_with('6')))?;
    let mut kept = Vec::new();
    for group in used.chunk_by(|a, b| layer(a) == layer(b)) {
        let mut sum = Decimal::ZERO;
        for code in group {
            sum += rate(code)?;
        }
        // Several of one type and not room for all: their effective dates would decide,
        // and the pack holds none (research decision D10).
        ensure(group.len() == 1 || total + sum <= cap)?;
        for code in group {
            let one = rate(code)?;
            if total + one <= cap {
                total += one;
                kept.push(code.clone());
            }
        }
    }
    Ok((sales, kept))
}

/// The components of one line, in the order they are stored.
fn stack(state: &State, facts: &TaxFacts, line: usize, rules: &LineRules) -> Result<Vec<Part>, TaxError> {
    // No rule was asked for: no registration covers the line, or its code computes no tax.
    if rules.rules.is_empty() {
        return Ok(Vec::new());
    }
    // A document being recomputed carries no registration and no place.
    let entered = facts.configuration.0.contains_key(REGISTRATIONS);
    let at = if entered { items_of(facts, line)? } else { line };
    let kind = kind_of(&facts.lines[at].tax_code)?;
    let (state_rate, state_text, state_version) = number(rules, state.state_rate, "rate")?;
    let part = |name, id, role, account_role, rate, text: &str, version: &str| Part {
        name,
        id,
        role,
        account_role,
        rate,
        text: text.to_owned(),
        versions: vec![version.to_owned()],
    };
    if matches!(kind, Certificate | ShippedOut) {
        return Ok(vec![part("st.exempt", 0, CartRole::Output, None, Decimal::ZERO, "0", &state_version)]);
    }
    // The local rules of the line: (code, rate, text, version, whether sales tax).
    let mut local: Vec<(String, Decimal, String, String, bool)> = Vec::new();
    let mut add = |code: &str, sales: bool| -> Result<(), TaxError> {
        let (rate, text, version) = number(rules, &format!("{}{code}", state.local_rate), "rate")?;
        local.push((code.to_owned(), rate, text, version, sales));
        Ok(())
    };
    if entered {
        let date = applied_date(facts, line, reference_date(facts, line, kind)?);
        if let Some(place) = place(state, facts, line, &date)? {
            let (sales, used) = fill(state, rules, &place)?;
            for code in &sales {
                add(code, true)?;
            }
            for code in &used {
                add(code, false)?;
            }
        }
    } else {
        for rule in &rules.rules {
            if let Some(code) = rule.rule_id.strip_prefix(state.local_rate) {
                add(code, kind == Origin)?;
            }
        }
    }
    let cap = if local.is_empty() { None } else { Some(number(rules, state.local_cap, "cap")?.2) };
    let pair = |parts: &mut Vec<Part>, name, id, rate, text: &str, versions: &[String]| {
        for (role, account_role, id) in [
            (CartRole::ReverseChargeOutput, Some("reverse_charge_output_tax"), id),
            (CartRole::ReverseChargeInput, None, INPUT_SIDE + id),
        ] {
            parts.push(Part { name, id, role, account_role, rate, text: text.to_owned(), versions: versions.to_vec() });
        }
    };
    let mut parts = Vec::new();
    match kind {
        Use => pair(&mut parts, "st.use.self", 0, state_rate, &state_text, std::slice::from_ref(&state_version)),
        Charged | UseLocal => {
            parts.push(part("st.sales", 0, CartRole::InputIrrecoverable, None, state_rate, &state_text, &state_version));
        }
        Inbound | Remote => {
            parts.push(part("st.use", 0, CartRole::Output, Some("output_tax"), state_rate, &state_text, &state_version));
        }
        _ => parts.push(part("st.sales", 0, CartRole::Output, Some("output_tax"), state_rate, &state_text, &state_version)),
    }
    // The order a document stores them in (by component id), so a recomputation, which gets
    // the rules in that order, gives a half cent to the same authority.
    local.sort_by(|a, b| a.0.cmp(&b.0));
    for (code, rate, text, version, sales) in local {
        let id = code.parse().map_err(|_| TaxError::UnsupportedTreatment)?;
        let mut versions = vec![version];
        versions.extend(cap.clone());
        match kind {
            Use | UseLocal => pair(&mut parts, "lc.use.self", id, rate, &text, &versions),
            _ => {
                let name = if sales || kind == Charged { "lc.sales" } else { "lc.use" };
                let (role, account_role) = if kind == Charged {
                    (CartRole::InputIrrecoverable, None)
                } else {
                    (CartRole::Output, Some("output_tax"))
                };
                parts.push(Part { name, id, role, account_role, rate, text, versions });
            }
        }
    }
    if rules.rules.iter().any(|rule| rule.rule_id == tx::RATE_SINGLE_LOCAL) {
        let (rate, text, version) = number(rules, tx::RATE_SINGLE_LOCAL, "rate")?;
        parts.push(part("lc.use.single", SINGLE_LOCAL_ID, CartRole::Output, Some("output_tax"), rate, &text, &version));
    }
    Ok(parts)
}

fn stacks(state: &State, facts: &TaxFacts, rules: &[LineRules]) -> Result<Vec<Vec<Part>>, TaxError> {
    ensure(rules.len() == facts.lines.len())?;
    rules.iter().enumerate().map(|(line, own)| stack(state, facts, line, own)).collect()
}

/// `determine_tax`: the components of each line. A share in percent means nothing here (the
/// rates of a stack are its shares) and is left zero.
pub fn determine_tax(
    state: &State,
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check_module(module_version)?;
    let lines = stacks(state, facts, rules)?
        .into_iter()
        .zip(&facts.lines)
        .map(|(parts, line)| LineTreatment {
            treatment: line.tax_code.clone(),
            rate_rule: (!parts.is_empty()).then(|| state.state_rate.to_owned()),
            reverse_charge: parts.iter().any(|part| part.role == CartRole::ReverseChargeOutput),
            parts: parts
                .into_iter()
                .map(|part| TreatmentPart {
                    component: part.name.to_owned(),
                    role: part.role,
                    account_role: part.account_role.map(str::to_owned),
                    percent: 0,
                })
                .collect(),
        })
        .collect();
    Ok(TaxTreatment { lines, rounding: ROUNDING })
}

/// `total` split by `weights`; nothing to nobody when it is nothing.
fn split(total: i64, weights: &[Decimal], like: Money) -> Result<Vec<i64>, TaxError> {
    if total == 0 {
        return Ok(vec![0; weights.len()]);
    }
    let total = Money { minor: total, currency: like.currency };
    Ok(allocate(total, weights)?.into_iter().map(|part| part.minor).collect())
}

/// The tax of the parts `wanted` of every line, into `taxes`: the lines under the same
/// authorities at the same rates are one sale, rounded once at the combined rate, split to
/// the authorities by rate and each of those to the lines by amount (D-37).
fn round_sales(
    stacks: &[Vec<Part>],
    amounts: &[Money],
    wanted: CartRole,
    also: CartRole,
    price: CartPriceMode,
    taxes: &mut [Vec<i64>],
) -> Result<(), TaxError> {
    let own = |line: usize| -> Vec<usize> {
        (0..stacks[line].len()).filter(|at| [wanted, also].contains(&stacks[line][*at].role)).collect()
    };
    let signature = |line: usize| -> Vec<(i64, Decimal)> {
        own(line).into_iter().map(|at| (stacks[line][at].id, stacks[line][at].rate)).collect()
    };
    let mut done = vec![false; stacks.len()];
    for first in 0..stacks.len() {
        let key = signature(first);
        if done[first] || key.is_empty() {
            continue;
        }
        let members: Vec<usize> = (first..stacks.len()).filter(|line| signature(*line) == key).collect();
        let mut total = 0_i64;
        for &line in &members {
            done[line] = true;
            total = total.checked_add(amounts[line].minor).ok_or(TaxError::Overflow)?;
        }
        let rates: Vec<Decimal> = key.iter().map(|(_, rate)| *rate).collect();
        let tax = tax_of(total, rates.iter().sum(), ROUNDING.mode, price)?;
        let weights: Vec<Decimal> = members.iter().map(|line| Decimal::from(amounts[*line].minor)).collect();
        for (component, share) in split(tax, &rates, amounts[first])?.into_iter().enumerate() {
            for (&line, part) in members.iter().zip(split(share, &weights, amounts[first])?) {
                let at = own(line)[component];
                taxes[line][at] = part;
            }
        }
    }
    Ok(())
}

/// `compute_tax`: the components of every line. Tax charged by the seller is in the price of
/// an inclusive amount; self-assessed tax is on the net beside it. A credit note's are
/// negative.
pub fn compute_tax(
    state: &State,
    module_version: u64,
    treatment: &TaxTreatment,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<Vec<ComputedComponent>, TaxError> {
    check_module(module_version)?;
    ensure(treatment.lines.len() == facts.lines.len())?;
    let stacks = stacks(state, facts, rules)?;
    let amounts: Vec<Money> = facts.lines.iter().map(|line| line.amount).collect();
    let mut taxes: Vec<Vec<i64>> = stacks.iter().map(|parts| vec![0; parts.len()]).collect();
    round_sales(&stacks, &amounts, CartRole::Output, CartRole::InputIrrecoverable, facts.price_mode, &mut taxes)?;
    let mut nets = amounts.clone();
    if facts.price_mode == CartPriceMode::Inclusive {
        for (net, own) in nets.iter_mut().zip(&taxes) {
            net.minor -= own.iter().sum::<i64>();
        }
    }
    // The self-assessed pair: the same figure on each side.
    for side in [CartRole::ReverseChargeOutput, CartRole::ReverseChargeInput] {
        round_sales(&stacks, &nets, side, side, CartPriceMode::Exclusive, &mut taxes)?;
    }
    let sign: i64 = if facts.kind.is_credit_note() { -1 } else { 1 };
    let mut components = Vec::new();
    for (line, parts) in stacks.into_iter().enumerate() {
        let money = |minor: i64| Money {
            minor: minor.saturating_mul(sign),
            currency: amounts[line].currency,
        };
        // By component id, the order a document stores and compares them in.
        let mut own: Vec<(Part, i64)> = parts.into_iter().zip(taxes[line].iter().copied()).collect();
        own.sort_by_key(|(part, _)| part.id);
        for (part, tax) in own {
            components.push(ComputedComponent {
                line,
                component_id: part.id,
                role: part.role,
                base: money(nets[line].minor),
                tax: money(tax),
                rate: part.text,
                rule_version_ids: part.versions,
                account_role: part.account_role.map(str::to_owned),
                component: part.name.to_owned(),
            });
        }
    }
    Ok(components)
}

/// A credit note's components belong to the period of its own date.
#[must_use]
pub fn period_date(module_version: u64, kind: CartDocumentKind, date: &str) -> Option<String> {
    (module_version == MODULE_VERSION && kind.is_credit_note()).then(|| date.to_owned())
}

/// `period_applies`: a business with no registration in the state has no period of its
/// return.
#[must_use]
pub fn period_applies(state: &State, module_version: u64, configuration: &ConfigurationValues) -> bool {
    module_version == MODULE_VERSION && rows(configuration).map_or(true, |rows| rows.iter().any(|row| row.state == state.code))
}

/// `statutory_calendar`: the periods of the calendar years around `date`, at the frequency
/// of the registration that covers it, else of the last one (Tax Code §151.401; 34 TAC
/// §3.286(g)). A return period never follows the fiscal year.
pub fn calendar(
    state: &State,
    module_version: u64,
    obligation: &ObligationId,
    configuration: &ConfigurationValues,
    date: &str,
) -> Result<Vec<CartPeriod>, TaxError> {
    check_module(module_version)?;
    ensure(obligation.0 == state.obligation)?;
    let year: i64 = date.get(0..4).and_then(|text| text.parse().ok()).ok_or(TaxError::UnsupportedTreatment)?;
    let rows = rows(configuration)?;
    let mut own = rows.iter().filter(|row| row.state == state.code);
    let row = own
        .clone()
        .find(|row| row.covers(date))
        .or_else(|| own.next_back())
        .ok_or(TaxError::NoStatutoryPeriod)?;
    let months: i64 = match row.frequency {
        "monthly" => 1,
        "quarterly" => 3,
        "yearly" => 12,
        _ => return Err(TaxError::UnsupportedTreatment),
    };
    let first_day = |index: i64| format!("{:04}-{:02}-01", index.div_euclid(12), index.rem_euclid(12) + 1);
    let mut periods = Vec::new();
    for month in ((year - 1) * 12..(year + 2) * 12).step_by(months as usize) {
        let next = days_from_date(&first_day(month + months)).ok_or(TaxError::UnsupportedTreatment)?;
        let (in_year, of_year) = (month.div_euclid(12), month.rem_euclid(12));
        periods.push(CartPeriod {
            code: match months {
                1 => format!("{in_year:04}-{:02}", of_year + 1),
                3 => format!("{in_year:04}-Q{}", of_year / 3 + 1),
                _ => format!("{in_year:04}"),
            },
            start: first_day(month),
            end: date_from_days(next - 1),
            state: CartPeriodState::Open,
        });
    }
    Ok(periods)
}

/// `statutory_period_of`, accrual basis: the period that holds the reference date (a credit
/// note: its own date, which the host passes as the reference date); a reversal its own
/// date. A Finalised period refuses: no document is routed to a later one.
pub fn statutory_period_of(
    state: &State,
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check_module(module_version)?;
    ensure(obligation.0 == state.obligation)?;
    let chosen = match facts.event {
        PeriodEvent::Reversal => facts.date.as_str(),
        _ => facts.reference_date.as_str(),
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
