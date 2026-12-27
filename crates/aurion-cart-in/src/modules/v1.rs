//! GST on documents in India, module version 1 (S31): the tax codes, the reference date of
//! each line, the place of supply, the treatment, the computed components and the GSTR-3B
//! period a component belongs to. Pure: it reads only the facts and the rule versions the
//! host passed in (INV-C09).
//!
//! Sources: the India outline of `06_CARTRIDGE_CONTRACT.md` ("Invoice taxes", "Purchase
//! taxes") as `docs/research/IN.md` closes and corrects it. The choices this product made
//! where the Owner has not decided (IN.md D3 to D6, D9, D10) are in the plan of S31. The
//! calendar of the GSTR-3B (S30) is in `v1/calendar.rs`.
//!
//! What is checked where: `rule_needs` refuses on the facts alone (side, State of
//! registration, place of supply, GSTR-2B and reversal attestations), since it runs only
//! when a document is entered; the two checks that read a rule's payload (classification
//! code, cut-off) are made in `determine_tax` when the host passed that rule. A posted
//! document stores the versions of its rate rules only, so it recomputes from them without
//! the configuration or the line values of the day.

pub mod calendar;

use aurion_cartridge_api::tax::{days_from_date, tax_of};
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartLevel, CartPeriodState, CartPriceMode, CartRole, CartTaxCode,
    ComputedComponent, LineNeed, LineRules, LineTreatment, ObligationId, PeriodAssignment,
    PeriodEvent, PeriodFacts, RoundingSpec, RuleNeeds, TaxError, TaxFacts, TaxTreatment,
    TreatmentPart,
};
use aurion_money::{Decimal, RoundingMode};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 1;

const HSN: &str = "in.hsn.digits";
const CUTOFF: &str = "in.gst.cutoff";

/// The day from which a credit note to a registered recipient needs their reversal
/// (`in.gst.cn_rev`, its first day).
const CN_REV_FROM: &str = "2025-10-01";

/// The days within which the invoice of a service fixes its time of supply
/// (`in.gst.svc_invoice_days`).
// shortcut: the 45 days of an insurer, a bank or a financial company have no setting; such a
// vault overrides the reference date until one is added.
const SERVICE_INVOICE_DAYS: i64 = 30;

/// The rate bands a code names: the Schedules of goods (Notification 09/2025) and the two
/// service rates of decision D10.
const BANDS: [(&str, &str); 9] = [
    ("sch1", "goods, Schedule I"),
    ("sch2", "goods, Schedule II"),
    ("sch3", "goods, Schedule III"),
    ("sch4", "goods, Schedule IV"),
    ("sch5", "goods, Schedule V"),
    ("sch6", "goods, Schedule VI"),
    ("sch7", "goods, Schedule VII"),
    ("srv.5", "services, band 5%"),
    ("srv.18", "services, band 18%"),
];

/// What a tax code does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// A taxed supply; the place of supply decides the components.
    Sale,
    /// Zero-rated (IGST s.16(1)): an integrated component of zero.
    SaleZero,
    /// Nil-rated or exempt: no component.
    SaleNoTax,
    /// Input tax of an intra-State or an inter-State purchase.
    Buy { inter: bool },
    /// Input tax that s.17(5) blocks: added to the line's own account.
    Blocked { inter: bool },
    /// Import of a service: the buyer owes the integrated tax (IGST s.5(3)).
    ImportService,
    /// A supply notified under s.9(3): the buyer owes the tax.
    ReverseCharge { inter: bool },
    /// Exempt, nil-rated or untaxed purchase.
    BuyNoTax,
}

struct Entry {
    code: CartTaxCode,
    side: Side,
    /// The band of a taxed code.
    band: Option<&'static str>,
}

fn catalogue() -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut add = |code: String, name: String, side: Side, band: Option<&'static str>| {
        let sales = matches!(side, Side::Sale | Side::SaleZero | Side::SaleNoTax);
        entries.push(Entry {
            code: CartTaxCode { code, name, sales },
            side,
            band,
        });
    };
    for (band, words) in BANDS {
        add(format!("in.s.{band}"), format!("Sales: {words}"), Side::Sale, Some(band));
    }
    add("in.s.zero".to_owned(), "Sales: zero-rated (export or SEZ, without payment of tax)".to_owned(), Side::SaleZero, None);
    add("in.s.nil".to_owned(), "Sales: nil-rated".to_owned(), Side::SaleNoTax, None);
    add("in.s.ex".to_owned(), "Sales: exempt".to_owned(), Side::SaleNoTax, None);
    let families: [(&str, &str, Side); 6] = [
        ("in.p.intra", "Purchases: intra-State", Side::Buy { inter: false }),
        ("in.p.inter", "Purchases: inter-State", Side::Buy { inter: true }),
        ("in.p.blk.intra", "Purchases: blocked credit, intra-State", Side::Blocked { inter: false }),
        ("in.p.blk.inter", "Purchases: blocked credit, inter-State", Side::Blocked { inter: true }),
        ("in.p.rc.dom.intra", "Purchases: notified reverse charge, intra-State", Side::ReverseCharge { inter: false }),
        ("in.p.rc.dom.inter", "Purchases: notified reverse charge, inter-State", Side::ReverseCharge { inter: true }),
    ];
    for (stem, words, side) in families {
        for (band, band_words) in BANDS {
            add(format!("{stem}.{band}"), format!("{words}, {band_words}"), side, Some(band));
        }
    }
    for (band, words) in BANDS.iter().filter(|(band, _)| band.starts_with("srv")) {
        add(format!("in.p.rc.imp.{band}"), format!("Purchases: import of {words}, reverse charge"), Side::ImportService, Some(*band));
    }
    add("in.p.nil".to_owned(), "Purchases: exempt, nil-rated or untaxed".to_owned(), Side::BuyNoTax, None);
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

fn ensure(holds: bool) -> Result<(), TaxError> {
    if holds { Ok(()) } else { Err(TaxError::UnsupportedTreatment) }
}

/// The rate rule of a tax head at a band. Union territory and Delhi State tax have their own
/// rules; a service band has its own, since no Schedule of goods is its source.
fn rate_rule(head: &str, band: &str) -> String {
    let head = if head == "sgst" { "sgst.07" } else { head };
    match band.strip_prefix("srv.") {
        Some(rate) => format!("in.srv.{head}.{rate}"),
        None => format!("in.{head}.{band}"),
    }
}

fn setting<'a>(facts: &'a TaxFacts, key: &str) -> &'a str {
    facts.configuration.0.get(key).map_or("", String::as_str)
}

fn registered(facts: &TaxFacts) -> bool {
    facts.party.tax_identifier.as_deref().is_some_and(|id| !id.trim().is_empty())
}

/// A contact with a country written that is not India.
fn overseas(facts: &TaxFacts) -> bool {
    facts.party.country.as_deref().map(str::trim).is_some_and(|country| {
        !country.is_empty() && !country.eq_ignore_ascii_case("IN") && !country.eq_ignore_ascii_case("India")
    })
}

/// The State or Union territory the vault is registered in, one this pack holds a rate for.
fn reg_state(facts: &TaxFacts) -> Result<&str, TaxError> {
    let state = setting(facts, "in.reg_state");
    ensure(crate::REG_STATES.contains(&state))?;
    Ok(state)
}

/// Whether a taxed sale is inter-State, from the place of supply (IGST ss.7(1), 8(1), 10, 12;
/// decision D6 for unregistered buyers). The entered place `in.pos` must be the derived one
/// unless `in.pos_src` says a person chose it.
fn sale_is_inter(facts: &TaxFacts, line: usize, services: bool) -> Result<bool, TaxError> {
    let fact = |category: &str| facts.line_fact(line, category);
    let home = reg_state(facts)?;
    let recipient = fact("in.recip_state");
    let derived = if !registered(facts) {
        // IGST s.10(1)(ca) for goods, s.12(2)(b) for services: the address on record, else
        // the supplier's State.
        Some(recipient.unwrap_or(home))
    } else if services {
        recipient
    } else if fact("in.btst") == Some("yes") {
        // Bill to, ship to: the third person who directs the delivery (s.10(1)(b)).
        recipient
    } else {
        fact("in.ship_to").or(recipient)
    };
    let entered = fact("in.pos");
    let place = match entered {
        None => derived,
        Some(place) if derived == Some(place) || fact("in.pos_src") == Some("human") => Some(place),
        Some(_) => None,
    }
    .ok_or(TaxError::UnsupportedTreatment)?;
    let inter = place != home;
    // The return groups inter-State supplies to unregistered persons by place of supply, so
    // the line carries it (this product's rule for S32).
    ensure(!(inter && !registered(facts) && entered.is_none()))?;
    Ok(inter)
}

/// The day the invoice was issued; the document's date stands for it when none is entered.
fn issued_day(dates: &CartDates) -> String {
    dates.document_date.clone().unwrap_or_else(|| dates.date.clone())
}

/// The time of supply `tos` of one line: the date its rate is looked up on. A credit note
/// takes its own date (06 section 4.1); a bank document its date. Reverse charge: the
/// supplier's invoice date (decision D5). Goods: the earlier of the invoice and the supply
/// (CGST s.12(2)(a); a payment does not move it). Services: the invoice date when issued
/// within the days of r.47, else the day of supply (s.13(2); decision D4).
fn reference_date(facts: &TaxFacts, side: Side, services: bool) -> String {
    if facts.kind.is_credit_note() || matches!(facts.kind, CartDocumentKind::BankSpend | CartDocumentKind::BankReceive) {
        return facts.dates.date.clone();
    }
    let issued = issued_day(&facts.dates);
    let reverse = matches!(side, Side::ImportService | Side::ReverseCharge { .. });
    match &facts.dates.supply_date {
        Some(supplied) if !reverse && services => {
            let late = days_from_date(&issued)
                .zip(days_from_date(supplied))
                .is_some_and(|(issued, supplied)| issued - supplied > SERVICE_INVOICE_DAYS);
            if late { supplied.clone() } else { issued }
        }
        Some(supplied) if !reverse && *supplied < issued => supplied.clone(),
        _ => issued,
    }
}

/// The date that decides the return period when it is not the reference date: a credit
/// note's own `date`.
#[must_use]
pub fn period_date(module_version: u64, kind: CartDocumentKind, dates: &CartDates) -> Option<String> {
    (module_version == MODULE_VERSION && kind.is_credit_note()).then(|| dates.date.clone())
}

/// `rule_needs`: the reference date and the rule ids of each line, after the refusals that
/// the facts alone decide.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let entry = entry_of(&line.tax_code)?;
        ensure(entry.code.sales == facts.kind.is_sales())?;
        let services = entry.band.is_some_and(|band| band.starts_with("srv"));
        let import = entry.side == Side::ImportService;
        // A supplier outside India charges no Indian tax and only a service of theirs is
        // reverse charged here; no export with payment of tax is built.
        let needs_home_party = !matches!(entry.side, Side::SaleZero | Side::SaleNoTax | Side::BuyNoTax | Side::ImportService);
        ensure(!(needs_home_party && overseas(facts)))?;
        ensure(!import || overseas(facts))?;
        let heads: Vec<&str> = match entry.side {
            Side::SaleZero | Side::SaleNoTax | Side::BuyNoTax => Vec::new(),
            side => {
                let home = reg_state(facts)?;
                let inter = match side {
                    Side::Sale => sale_is_inter(facts, index, services)?,
                    Side::Buy { inter } | Side::Blocked { inter } | Side::ReverseCharge { inter } => inter,
                    _ => true,
                };
                if inter {
                    vec!["igst"]
                } else {
                    // Delhi has its own State tax notification; the others this pack holds a
                    // rate for are Union territories.
                    vec!["cgst", if home == "07" { "sgst" } else { "utgst" }]
                }
            }
        };
        let mut rule_ids: Vec<String> = entry
            .band
            .map(|band| heads.iter().map(|head| rate_rule(head, band)).collect())
            .unwrap_or_default();
        let bill = matches!(facts.kind, CartDocumentKind::PurchaseBill | CartDocumentKind::BankSpend);
        // Input credit needs the supply to be in GSTR-2B (r.36(4)(b)).
        if bill && matches!(entry.side, Side::Buy { .. }) {
            ensure(facts.line_fact(index, "in.itc_2b") == Some("yes"))?;
        }
        if bill && matches!(entry.side, Side::Buy { .. } | Side::ImportService | Side::ReverseCharge { .. }) {
            rule_ids.push(CUTOFF.to_owned());
        }
        if facts.kind == CartDocumentKind::SalesCreditNote {
            // A credit note names the invoice it corrects (r.53(1A)(g)).
            ensure(line.original_reference_date.is_some())?;
            rule_ids.push(CUTOFF.to_owned());
            if facts.dates.date.as_str() >= CN_REV_FROM && registered(facts) {
                ensure(facts.line_fact(index, "in.cn_rev") == Some("yes"))?;
            }
        }
        if facts.kind == CartDocumentKind::SalesInvoice {
            rule_ids.push(HSN.to_owned());
        }
        lines.push(LineNeed {
            reference_date: reference_date(facts, entry.side, services),
            rule_ids,
        });
    }
    Ok(RuleNeeds { lines })
}

fn payload<'a>(rules: &'a LineRules, rule_id: &str) -> Option<&'a str> {
    rules.rules.iter().find(|rule| rule.rule_id == rule_id).map(|rule| rule.payload.as_str())
}

/// The last day a credit note may be issued, or a bill's credit taken, for the financial
/// year of `date`: the earlier of 30 November after it and the day its annual return was
/// furnished (CGST ss.16(4), 34(2)).
// shortcut: s.34(2) limits the declaration of a credit note, not its issue; refusing the
// note itself is this product's choice (IN.md).
fn cutoff(facts: &TaxFacts, date: &str, rule: &str) -> Result<String, TaxError> {
    let missing = || TaxError::RuleMissing(CUTOFF.to_owned());
    let year = crate::financial_year(date).ok_or(TaxError::UnsupportedTreatment)?;
    let month = calendar::number(rule, "month").ok_or_else(missing)?;
    let day = calendar::number(rule, "day").ok_or_else(missing)?;
    let statutory = format!("{:04}-{month:02}-{day:02}", year + 1);
    let furnished = crate::per_year(setting(facts, "in.gst.annual_return_on"))
        .and_then(|rows| rows.into_iter().find(|(start, _)| *start == year).map(|(_, day)| day.to_owned()));
    Ok(match furnished {
        Some(day) if day < statutory => day,
        _ => statutory,
    })
}

/// The classification code of an invoice line, checked for the turnover band of the
/// invoice's financial year (IN-G03). No band attested refuses.
fn check_code(facts: &TaxFacts, line: usize, rule: &str) -> Result<(), TaxError> {
    let band = crate::aato_band(&facts.configuration, &issued_day(&facts.dates)).ok_or(TaxError::UnsupportedTreatment)?;
    let code = facts.line_fact(line, "in.hsn").unwrap_or_default();
    crate::check_hsn(code, &band, registered(facts), rule).map_err(|_| TaxError::UnsupportedTreatment)
}

fn part(component: String, role: CartRole, account_role: Option<&str>) -> TreatmentPart {
    TreatmentPart {
        component,
        role,
        account_role: account_role.map(str::to_owned),
        percent: 100,
    }
}

/// `determine_tax`: the treatment of each line. The heads of a line are those whose rate
/// rule the host passed. Tax is worked per line and component to the paisa, half up
/// (decision D3).
pub fn determine_tax(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let entry = entry_of(&line.tax_code)?;
        let own = rules.get(index).ok_or(TaxError::UnsupportedTreatment)?;
        if let Some(rule) = payload(own, HSN) {
            check_code(facts, index, rule)?;
        }
        if let Some(rule) = payload(own, CUTOFF) {
            let original = line.original_reference_date.clone().unwrap_or_else(|| issued_day(&facts.dates));
            ensure(facts.dates.date <= cutoff(facts, &original, rule)?)?;
        }
        let heads: Vec<&str> = match entry.band {
            Some(band) => ["cgst", "sgst", "utgst", "igst"]
                .into_iter()
                .filter(|head| payload(own, &rate_rule(head, band)).is_some())
                .collect(),
            None => Vec::new(),
        };
        let inter = heads == ["igst"];
        let intra = heads.len() == 2 && heads[0] == "cgst" && heads[1] != "igst";
        if entry.band.is_some() && !(inter || intra) {
            return Err(TaxError::RuleMissing(format!("a rate of {}", line.tax_code)));
        }
        let mut parts = Vec::new();
        for head in &heads {
            match entry.side {
                Side::Sale => {
                    let name = if *head == "igst" && !registered(facts) { "igst.ur" } else { head };
                    parts.push(part(name.to_owned(), CartRole::Output, Some("output_tax")));
                }
                Side::Buy { .. } => {
                    parts.push(part(format!("{head}.in"), CartRole::InputRecoverable, Some("input_tax")));
                }
                Side::Blocked { .. } => {
                    parts.push(part(format!("{head}.in"), CartRole::InputIrrecoverable, None));
                }
                Side::ImportService | Side::ReverseCharge { .. } => {
                    let name = format!("{head}.rc");
                    parts.push(part(name.clone(), CartRole::ReverseChargeOutput, Some("reverse_charge_output_tax")));
                    parts.push(part(name, CartRole::ReverseChargeInput, Some("reverse_charge_input_tax")));
                }
                Side::SaleZero | Side::SaleNoTax | Side::BuyNoTax => {}
            }
        }
        if entry.side == Side::SaleZero {
            parts.push(part("igst.zero".to_owned(), CartRole::Output, None));
        }
        lines.push(LineTreatment {
            treatment: line.tax_code.clone(),
            rate_rule: entry.band.and_then(|band| heads.first().map(|head| rate_rule(head, band))),
            parts,
            reverse_charge: matches!(entry.side, Side::ImportService | Side::ReverseCharge { .. }),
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

/// A rate written `"rate": "0.09"`.
fn rate_of(rules: &LineRules, rule_id: &str) -> Result<(Decimal, String, String), TaxError> {
    let missing = || TaxError::RuleMissing(rule_id.to_owned());
    let resolved = rules.rules.iter().find(|rule| rule.rule_id == rule_id).ok_or_else(missing)?;
    let text = resolved
        .payload
        .split("\"rate\"")
        .nth(1)
        .and_then(|rest| rest.split('"').nth(1))
        .ok_or_else(missing)?;
    let rate = text.parse().map_err(|_| missing())?;
    Ok((rate, text.to_owned(), resolved.version_id.clone()))
}

/// The tax of one component of an amount that holds all of `others` + `rate`: `gross x rate /
/// (1 + rate + others)`, half up, so the components of one inclusive price are each rounded
/// from the price (D-56).
fn tax_within(gross: i64, rate: Decimal, others: Decimal) -> Result<i64, TaxError> {
    let scale = rate.scale().max(others.scale());
    let units = |value: Decimal| {
        10_i128
            .checked_pow(scale - value.scale())
            .and_then(|up| value.mantissa().checked_mul(up))
            .ok_or(TaxError::Overflow)
    };
    let one = 10_i128.checked_pow(scale).ok_or(TaxError::Overflow)?;
    let denominator = one + units(rate)? + units(others)?;
    let numerator = i128::from(gross).checked_mul(units(rate)?).ok_or(TaxError::Overflow)?;
    // Both are positive or the amount is negative; half goes away from zero.
    let half = if numerator < 0 { -denominator } else { denominator };
    let doubled = numerator.checked_mul(2).and_then(|twice| twice.checked_add(half)).ok_or(TaxError::Overflow)?;
    i64::try_from(doubled / (denominator * 2)).map_err(|_| TaxError::Overflow)
}

/// `compute_tax`: the components of every line; a credit note's are negative. Each head is
/// its own figure; the two sides of a reverse charge carry the same tax, on a price that
/// holds none.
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
        let decided = &treatment.lines[index];
        let entry = entry_of(&line.tax_code)?;
        // The rate, its text and its version of each part; a zero-rated part has none.
        let mut rated = Vec::with_capacity(decided.parts.len());
        for part in &decided.parts {
            rated.push(match entry.band {
                Some(band) => {
                    let head = part.component.split('.').next().unwrap_or_default();
                    Some(rate_of(&rules[index], &rate_rule(head, band))?)
                }
                None => None,
            });
        }
        // The rates the price holds: a reverse-charge price holds none.
        let held: Vec<Decimal> = if decided.reverse_charge || facts.price_mode == CartPriceMode::Exclusive {
            Vec::new()
        } else {
            rated.iter().flatten().map(|(rate, _, _)| *rate).collect()
        };
        let total: Decimal = held.iter().copied().sum();
        let mut taxes = Vec::with_capacity(rated.len());
        for rate in &rated {
            taxes.push(match rate {
                Some((rate, _, _)) if !held.is_empty() => tax_within(line.amount.minor, *rate, total - *rate)?,
                Some((rate, _, _)) => {
                    tax_of(line.amount.minor, *rate, treatment.rounding.mode, CartPriceMode::Exclusive)?
                }
                None => 0,
            });
        }
        let base = if held.is_empty() {
            line.amount.minor
        } else {
            taxes.iter().try_fold(line.amount.minor, |left, tax| left.checked_sub(*tax)).ok_or(TaxError::Overflow)?
        };
        for ((component_id, part), (rate, tax)) in (0_i64..).zip(&decided.parts).zip(rated.iter().zip(&taxes)) {
            let money = |minor: i64| aurion_money::Money {
                minor: minor.saturating_mul(sign),
                currency: line.amount.currency,
            };
            components.push(ComputedComponent {
                line: index,
                component_id,
                role: part.role,
                // Every part carries the line's net: the host reads it from the first one.
                base: money(base),
                tax: money(*tax),
                rate: rate.as_ref().map_or_else(|| "0".to_owned(), |(_, text, _)| text.clone()),
                rule_version_ids: rate.iter().map(|(_, _, id)| id.clone()).collect(),
                account_role: part.account_role.clone(),
                component: part.component.clone(),
            });
        }
    }
    Ok(components)
}

/// `statutory_period_of` for `in.gstr3b`: tax on a sale belongs to the month of its time of
/// supply (a credit note: of its own date, which the host passes as the reference date); tax
/// on a purchase, reverse charge included, to the month of the bill's `date`; a reversal to
/// its own `date`. A Finalised month refuses (`NoStatutoryPeriod`); routing to a later
/// month is S32's.
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check_module(module_version)?;
    ensure(obligation.0 == crate::GSTR3B)?;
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
