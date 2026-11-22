//! UK VAT on documents, module version 1 (S10): the tax codes, the tax reference
//! date, the treatment of each line and the computed components. Pure: it reads
//! only the facts and the rule versions the host passed in (INV-C09).
//!
//! Sources are the United Kingdom outline of `06_CARTRIDGE_CONTRACT.md`, "Invoice
//! taxes" and "Purchase taxes", which cite `01_RESEARCH.md` section 1.7.

use aurion_cartridge_api::tax::days_between;
use aurion_cartridge_api::{
    CartDocumentKind, CartLevel, CartRole, CartTaxCode, ComputedComponent, LineNeed, LineRules,
    LineTreatment, RoundingSpec, RuleNeeds, TaxError, TaxFacts, TaxTreatment, TreatmentPart,
};
use aurion_money::{Decimal, Money, RoundingMode};

use crate::MODULE_VERSION;

const STANDARD: &str = "uk.vat.rate.standard";
const REDUCED: &str = "uk.vat.rate.reduced";
const ZERO: &str = "uk.vat.rate.zero";
const HOSPITALITY: &str = "uk.vat.rate.hospitality";
const CHILDREN: &str = "uk.vat.rate.children_family";
const ELECTRICITY: &str = "uk.vat.rate.dom_elec_gb";
const DRC: &str = "uk.vat.drc_construction";
const PVA: &str = "uk.vat.pva";

/// What a tax code does, by its id.
#[derive(Clone, Copy)]
enum Shape {
    /// Output tax at the rate of the rule.
    Output(&'static str, &'static str),
    /// Output with no tax and no rate rule: exempt, outside the scope.
    OutputNone(&'static str),
    /// Domestic reverse charge on a sale: base only, tax 0, needs the DRC rule.
    OutputDrc,
    /// Recoverable input tax at the rate of the rule.
    Input(&'static str, &'static str),
    /// Input with no tax and no rate rule.
    InputNone(&'static str),
    /// Irrecoverable input tax: added to the line's own cost.
    Irrecoverable(&'static str),
    /// Reverse charge on a purchase: the rate rule, a component name and an extra
    /// rule that must be in force (none for services from abroad).
    ReverseCharge(&'static str, &'static str, Option<&'static str>),
}

/// The codes the module offers, with their names and shapes.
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
        code(
            "uk.s.std",
            "Sales: standard rate",
            true,
            Shape::Output(STANDARD, "out.std"),
        ),
        code(
            "uk.s.red",
            "Sales: reduced rate",
            true,
            Shape::Output(REDUCED, "out.red"),
        ),
        code(
            "uk.s.zero",
            "Sales: zero rate",
            true,
            Shape::Output(ZERO, "out.zero"),
        ),
        code(
            "uk.s.cat.hospitality",
            "Sales: hospitality rate",
            true,
            Shape::Output(HOSPITALITY, "out.cat"),
        ),
        code(
            "uk.s.cat.children",
            "Sales: children and family items rate",
            true,
            Shape::Output(CHILDREN, "out.cat"),
        ),
        code(
            "uk.s.cat.electricity",
            "Sales: domestic electricity rate",
            true,
            Shape::Output(ELECTRICITY, "out.cat"),
        ),
        code(
            "uk.s.ex",
            "Sales: exempt",
            true,
            Shape::OutputNone("out.ex"),
        ),
        code(
            "uk.s.oos",
            "Sales: outside the scope of UK VAT",
            true,
            Shape::OutputNone("out.oos"),
        ),
        code(
            "uk.s.drc",
            "Sales: construction, customer accounts for the VAT",
            true,
            Shape::OutputDrc,
        ),
        code(
            "uk.p.std",
            "Purchases: standard rate",
            false,
            Shape::Input(STANDARD, "in.std"),
        ),
        code(
            "uk.p.red",
            "Purchases: reduced rate",
            false,
            Shape::Input(REDUCED, "in.red"),
        ),
        code(
            "uk.p.zero",
            "Purchases: zero rate",
            false,
            Shape::Input(ZERO, "in.zero"),
        ),
        code(
            "uk.p.ex",
            "Purchases: exempt",
            false,
            Shape::InputNone("in.ex"),
        ),
        code(
            "uk.p.oos",
            "Purchases: outside the scope of UK VAT",
            false,
            Shape::InputNone("in.oos"),
        ),
        code(
            "uk.p.irr.std",
            "Purchases: standard rate, VAT not recoverable",
            false,
            Shape::Irrecoverable(STANDARD),
        ),
        code(
            "uk.p.irr.red",
            "Purchases: reduced rate, VAT not recoverable",
            false,
            Shape::Irrecoverable(REDUCED),
        ),
        code(
            "uk.p.rcs.std",
            "Purchases: services from abroad, standard rate",
            false,
            Shape::ReverseCharge(STANDARD, "rc.srv", None),
        ),
        code(
            "uk.p.rcs.red",
            "Purchases: services from abroad, reduced rate",
            false,
            Shape::ReverseCharge(REDUCED, "rc.srv", None),
        ),
        code(
            "uk.p.drc.std",
            "Purchases: construction received, standard rate",
            false,
            Shape::ReverseCharge(STANDARD, "rc.con", Some(DRC)),
        ),
        code(
            "uk.p.drc.red",
            "Purchases: construction received, reduced rate",
            false,
            Shape::ReverseCharge(REDUCED, "rc.con", Some(DRC)),
        ),
        code(
            "uk.p.pva.std",
            "Purchases: postponed import VAT, standard rate",
            false,
            Shape::ReverseCharge(STANDARD, "rc.imp", Some(PVA)),
        ),
        code(
            "uk.p.pva.red",
            "Purchases: postponed import VAT, reduced rate",
            false,
            Shape::ReverseCharge(REDUCED, "rc.imp", Some(PVA)),
        ),
    ]
}

/// The tax codes of the module.
#[must_use]
pub fn tax_codes() -> Vec<CartTaxCode> {
    catalogue().into_iter().map(|(code, _)| code).collect()
}

fn shape_of(code: &str) -> Result<Shape, TaxError> {
    catalogue()
        .into_iter()
        .find(|(entry, _)| entry.code == code)
        .map(|(_, shape)| shape)
        .ok_or(TaxError::UnsupportedTreatment)
}

fn configured<'a>(facts: &'a TaxFacts, key: &str, default: &'a str) -> &'a str {
    facts
        .configuration
        .0
        .get(key)
        .map_or(default, String::as_str)
}

fn check_module(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION {
        Ok(())
    } else {
        Err(TaxError::UnsupportedTreatment)
    }
}

/// The tax reference date of one line (06 "Invoice taxes").
///
/// A credit note takes the tax point of the original line, else its own date.
/// Otherwise the tax point is the supply date, else the document date, moved to
/// the document date when the invoice is issued up to 14 days after the supply or
/// at any time before it; zero-rated and exempt supplies do not move.
fn reference_date(facts: &TaxFacts, line: usize, shape: Shape) -> String {
    let own = &facts.dates;
    if facts.kind.is_credit_note() {
        return facts.lines[line]
            .original_reference_date
            .clone()
            .unwrap_or_else(|| own.date.clone());
    }
    let supply = own.supply_date.as_ref();
    let document = own.document_date.as_ref();
    let moves = !matches!(
        shape,
        Shape::OutputNone(_) | Shape::InputNone(_) | Shape::Output(ZERO, _) | Shape::Input(ZERO, _)
    );
    match (supply, document) {
        (Some(supply), Some(document)) => {
            let within = days_between(supply, document).is_some_and(|days| days <= 14);
            if moves && within {
                document.clone()
            } else {
                supply.clone()
            }
        }
        (Some(supply), None) => supply.clone(),
        (None, Some(document)) => document.clone(),
        (None, None) => own.date.clone(),
    }
}

fn rate_rule(shape: Shape) -> Option<&'static str> {
    match shape {
        Shape::Output(rule, _)
        | Shape::Input(rule, _)
        | Shape::Irrecoverable(rule)
        | Shape::ReverseCharge(rule, _, _) => Some(rule),
        Shape::OutputNone(_) | Shape::OutputDrc | Shape::InputNone(_) => None,
    }
}

fn extra_rule(shape: Shape) -> Option<&'static str> {
    match shape {
        Shape::OutputDrc => Some(DRC),
        Shape::ReverseCharge(_, _, extra) => extra,
        _ => None,
    }
}

fn check_side(facts: &TaxFacts, code: &CartTaxCode) -> Result<(), TaxError> {
    if code.sales == facts.kind.is_sales() {
        Ok(())
    } else {
        Err(TaxError::UnsupportedTreatment)
    }
}

/// `rule_needs`: the tax reference date and the rule ids of each line.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check_module(module_version)?;
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let (code, shape) = catalogue()
            .into_iter()
            .find(|(entry, _)| entry.code == line.tax_code)
            .ok_or(TaxError::UnsupportedTreatment)?;
        check_side(facts, &code)?;
        let mut rule_ids: Vec<String> = Vec::new();
        if let Some(rule) = rate_rule(shape) {
            rule_ids.push(rule.to_owned());
        }
        if let Some(rule) = extra_rule(shape) {
            rule_ids.push(rule.to_owned());
        }
        lines.push(LineNeed {
            reference_date: reference_date(facts, index, shape),
            rule_ids,
        });
    }
    Ok(RuleNeeds { lines })
}

/// The rounding the pack configuration declares (06 "Invoice taxes").
fn rounding(facts: &TaxFacts) -> RoundingSpec {
    if configured(facts, "vat.rounding", "line") == "document_down" {
        RoundingSpec {
            level: CartLevel::Document,
            mode: RoundingMode::Down,
        }
    } else {
        RoundingSpec {
            level: CartLevel::Line,
            mode: RoundingMode::HalfUp,
        }
    }
}

fn part(component: &str, role: CartRole, account_role: Option<&str>) -> TreatmentPart {
    TreatmentPart {
        component: component.to_owned(),
        role,
        account_role: account_role.map(str::to_owned),
        percent: 100,
    }
}

/// `determine_tax`: the treatment of each line. The cash scheme and an
/// unregistered business are not decided here (cash accounting is S11).
pub fn determine_tax(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check_module(module_version)?;
    if configured(facts, "vat.scheme", "standard") != "standard" {
        return Err(TaxError::UnsupportedTreatment);
    }
    let mut lines = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let shape = shape_of(&line.tax_code)?;
        // Every rule the line needed must have been passed to the cartridge.
        let needed: Vec<&str> = rate_rule(shape)
            .into_iter()
            .chain(extra_rule(shape))
            .collect();
        for rule in needed {
            let passed = rules
                .get(index)
                .is_some_and(|set| set.rules.iter().any(|resolved| resolved.rule_id == rule));
            if !passed {
                return Err(TaxError::RuleMissing(rule.to_owned()));
            }
        }
        let treatment =
            |name: &str, parts: Vec<TreatmentPart>, rate: Option<&str>, reverse: bool| {
                LineTreatment {
                    treatment: name.to_owned(),
                    parts,
                    rate_rule: rate.map(str::to_owned),
                    reverse_charge: reverse,
                }
            };
        lines.push(match shape {
            Shape::Output(rule, component) => treatment(
                &line.tax_code,
                vec![part(component, CartRole::Output, Some("output_tax"))],
                Some(rule),
                false,
            ),
            Shape::OutputNone(component) => treatment(
                &line.tax_code,
                vec![part(component, CartRole::Output, Some("output_tax"))],
                None,
                false,
            ),
            Shape::OutputDrc => treatment(
                &line.tax_code,
                vec![part("out.drc", CartRole::Output, Some("output_tax"))],
                None,
                false,
            ),
            Shape::Input(rule, component) => treatment(
                &line.tax_code,
                vec![part(
                    component,
                    CartRole::InputRecoverable,
                    Some("input_tax"),
                )],
                Some(rule),
                false,
            ),
            Shape::InputNone(component) => treatment(
                &line.tax_code,
                vec![part(
                    component,
                    CartRole::InputRecoverable,
                    Some("input_tax"),
                )],
                None,
                false,
            ),
            Shape::Irrecoverable(rule) => treatment(
                &line.tax_code,
                vec![part("in.irr", CartRole::InputIrrecoverable, None)],
                Some(rule),
                false,
            ),
            Shape::ReverseCharge(rule, component, _) => treatment(
                &line.tax_code,
                vec![
                    part(
                        component,
                        CartRole::ReverseChargeOutput,
                        Some("reverse_charge_output_tax"),
                    ),
                    part(
                        component,
                        CartRole::ReverseChargeInput,
                        Some("reverse_charge_input_tax"),
                    ),
                ],
                Some(rule),
                true,
            ),
        });
    }
    Ok(TaxTreatment {
        lines,
        rounding: rounding(facts),
    })
}

/// The rate of a resolved rate rule: its payload `{"rate":"0.20"}`.
fn rate_of(rules: &LineRules, rule_id: &str) -> Result<(Decimal, String), TaxError> {
    let resolved = rules
        .rules
        .iter()
        .find(|resolved| resolved.rule_id == rule_id)
        .ok_or_else(|| TaxError::RuleMissing(rule_id.to_owned()))?;
    let text = resolved
        .payload
        .split("\"rate\"")
        .nth(1)
        .and_then(|rest| rest.split('"').nth(1))
        .ok_or_else(|| TaxError::RuleMissing(rule_id.to_owned()))?;
    let rate: Decimal = text
        .parse()
        .map_err(|_| TaxError::RuleMissing(rule_id.to_owned()))?;
    Ok((rate, text.to_owned()))
}

/// `compute_tax`: the components of every line. A credit note's components are
/// negative, so that a return built from signed components deducts them.
pub fn compute_tax(
    module_version: u64,
    treatment: &TaxTreatment,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<Vec<ComputedComponent>, TaxError> {
    check_module(module_version)?;
    let mut amounts: Vec<Money> = Vec::new();
    let mut rates: Vec<Decimal> = Vec::new();
    let mut rate_texts: Vec<String> = Vec::new();
    let mut ids: Vec<Vec<String>> = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let line_rules = rules.get(index).ok_or(TaxError::UnsupportedTreatment)?;
        let decided = treatment
            .lines
            .get(index)
            .ok_or(TaxError::UnsupportedTreatment)?;
        amounts.push(line.amount);
        let (rate, text) = match &decided.rate_rule {
            Some(rule) => rate_of(line_rules, rule)?,
            None => (Decimal::ZERO, "0".to_owned()),
        };
        rates.push(rate);
        rate_texts.push(text);
        ids.push(
            line_rules
                .rules
                .iter()
                .map(|resolved| resolved.version_id.clone())
                .collect(),
        );
    }
    let price = facts.price_mode;
    let taxes =
        aurion_cartridge_api::tax::tax_for_lines(&amounts, &rates, treatment.rounding, price)?;
    let sign: i64 = if facts.kind.is_credit_note() { -1 } else { 1 };
    let mut components = Vec::new();
    for (index, line) in facts.lines.iter().enumerate() {
        let tax = taxes[index];
        let base_minor = match price {
            aurion_cartridge_api::CartPriceMode::Exclusive => line.amount.minor,
            aurion_cartridge_api::CartPriceMode::Inclusive => line
                .amount
                .minor
                .checked_sub(tax.minor)
                .ok_or(TaxError::Overflow)?,
        };
        let decided = &treatment.lines[index];
        for (component_id, part) in (0_i64..).zip(&decided.parts) {
            let money = |minor: i64| Money {
                minor: minor.saturating_mul(sign),
                currency: line.amount.currency,
            };
            components.push(ComputedComponent {
                line: index,
                component_id,
                role: part.role,
                base: money(base_minor),
                tax: money(tax.minor),
                rate: rate_texts[index].clone(),
                rule_version_ids: ids[index].clone(),
                account_role: part.account_role.clone(),
                component: part.component.clone(),
            });
        }
    }
    Ok(components)
}

/// Whether `kind` is a document the module decides.
#[must_use]
pub fn decides(kind: CartDocumentKind) -> bool {
    matches!(
        kind,
        CartDocumentKind::SalesInvoice
            | CartDocumentKind::SalesCreditNote
            | CartDocumentKind::PurchaseBill
            | CartDocumentKind::PurchaseCreditNote
            | CartDocumentKind::BankSpend
            | CartDocumentKind::BankReceive
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_cartridge_api::{
        CartDates, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind, CartPriceMode,
        ConfigurationValues, ResolvedRule,
    };
    use aurion_money::currency;

    // Every case below is CONSTRUCTED from the UK outline of 06_CARTRIDGE_CONTRACT.md
    // ("Invoice taxes", "Purchase taxes"), whose rules cite 01_RESEARCH.md section 1.7.

    fn gbp(minor: i64) -> Money {
        Money {
            minor,
            currency: currency("GBP").expect("GBP"),
        }
    }

    fn dates(date: &str, document: Option<&str>, supply: Option<&str>) -> CartDates {
        CartDates {
            date: date.to_owned(),
            document_date: document.map(str::to_owned),
            supply_date: supply.map(str::to_owned),
            received_date: None,
            due_date: None,
        }
    }

    fn facts(kind: CartDocumentKind, dates: CartDates, lines: &[(i64, &str)]) -> TaxFacts {
        TaxFacts {
            kind,
            dates,
            party: CartPartyFacts {
                country: Some("GB".to_owned()),
                tax_identifier: None,
                identifier_state: CartIdentifierState::Unchecked,
                kind: CartPartyKind::Business,
            },
            lines: lines
                .iter()
                .map(|(minor, code)| CartLine {
                    amount: gbp(*minor),
                    tax_code: (*code).to_owned(),
                    original_reference_date: None,
                })
                .collect(),
            price_mode: CartPriceMode::Exclusive,
            configuration: ConfigurationValues::default(),
        }
    }

    fn rule(id: &str, version: u64, payload: &str) -> ResolvedRule {
        ResolvedRule {
            rule_id: id.to_owned(),
            version_id: format!("uk/1/{id}/V{version}"),
            payload: payload.to_owned(),
        }
    }

    fn rules_for(facts: &TaxFacts) -> Vec<LineRules> {
        facts
            .lines
            .iter()
            .map(|line| LineRules {
                rules: match line.tax_code.as_str() {
                    c if c.ends_with(".std") || c == "uk.s.std" => vec![
                        rule(STANDARD, 3, r#"{"rate":"0.20"}"#),
                        rule(DRC, 1, r#"{"in_force":true}"#),
                        rule(PVA, 1, r#"{"in_force":true}"#),
                    ],
                    c if c.ends_with(".red") || c == "uk.s.red" => vec![
                        rule(REDUCED, 1, r#"{"rate":"0.05"}"#),
                        rule(DRC, 1, r#"{"in_force":true}"#),
                        rule(PVA, 1, r#"{"in_force":true}"#),
                    ],
                    "uk.s.zero" | "uk.p.zero" => vec![rule(ZERO, 1, r#"{"rate":"0.00"}"#)],
                    "uk.s.drc" => vec![rule(DRC, 1, r#"{"in_force":true}"#)],
                    "uk.s.cat.hospitality" => vec![rule(HOSPITALITY, 1, r#"{"rate":"0.05"}"#)],
                    "uk.s.cat.children" => vec![rule(CHILDREN, 1, r#"{"rate":"0.05"}"#)],
                    "uk.s.cat.electricity" => vec![rule(ELECTRICITY, 1, r#"{"rate":"0.00"}"#)],
                    _ => Vec::new(),
                },
            })
            .collect()
    }

    fn compute(facts: &TaxFacts) -> Result<Vec<ComputedComponent>, TaxError> {
        let rules = rules_for(facts);
        let treatment = determine_tax(1, facts, &rules)?;
        compute_tax(1, &treatment, facts, &rules)
    }

    #[test]
    fn a_standard_rated_sale_takes_twenty_percent_and_stores_the_version_id() {
        let facts = facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-08-01", None, None),
            &[(10_000, "uk.s.std")],
        );
        let components = compute(&facts).expect("computes");
        assert_eq!(components.len(), 1);
        assert_eq!(components[0].role, CartRole::Output);
        assert_eq!(
            (components[0].base.minor, components[0].tax.minor),
            (10_000, 2_000)
        );
        assert_eq!(components[0].rate, "0.20");
        assert_eq!(
            components[0].rule_version_ids[0],
            "uk/1/uk.vat.rate.standard/V3"
        );
        assert_eq!(components[0].account_role.as_deref(), Some("output_tax"));
    }

    #[test]
    fn an_inclusive_amount_extracts_its_tax_and_keeps_the_gross() {
        let mut facts = facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-08-01", None, None),
            &[(12_000, "uk.s.std")],
        );
        facts.price_mode = CartPriceMode::Inclusive;
        let components = compute(&facts).expect("computes");
        assert_eq!(
            (components[0].base.minor, components[0].tax.minor),
            (10_000, 2_000)
        );
    }

    #[test]
    fn the_tax_point_follows_the_supply_the_invoice_and_the_fourteen_day_rule() {
        let needs = |document: Option<&str>, supply: Option<&str>, code: &str| {
            let facts = facts(
                CartDocumentKind::SalesInvoice,
                dates("2030-08-01", document, supply),
                &[(10_000, code)],
            );
            rule_needs(1, &facts).expect("needs").lines[0]
                .reference_date
                .clone()
        };
        // No supply date: the document date, else the accounting date.
        assert_eq!(needs(Some("2030-07-02"), None, "uk.s.std"), "2030-07-02");
        assert_eq!(needs(None, None, "uk.s.std"), "2030-08-01");
        // An invoice within 14 days after the supply moves the tax point to the invoice.
        assert_eq!(
            needs(Some("2030-07-04"), Some("2030-06-20"), "uk.s.std"),
            "2030-07-04"
        );
        assert_eq!(
            needs(Some("2030-07-05"), Some("2030-06-20"), "uk.s.std"),
            "2030-06-20"
        );
        // An invoice before the supply moves it back to the invoice date.
        assert_eq!(
            needs(Some("2030-06-10"), Some("2030-06-20"), "uk.s.std"),
            "2030-06-10"
        );
        // Zero-rated and exempt supplies keep the supply date.
        assert_eq!(
            needs(Some("2030-06-25"), Some("2030-06-20"), "uk.s.zero"),
            "2030-06-20"
        );
        assert_eq!(
            needs(Some("2030-06-25"), Some("2030-06-20"), "uk.s.ex"),
            "2030-06-20"
        );
    }

    #[test]
    fn a_credit_note_takes_the_original_tax_point_or_its_own_date_and_is_negative() {
        let mut facts = facts(
            CartDocumentKind::SalesCreditNote,
            dates("2030-08-01", None, None),
            &[(1_000, "uk.s.std")],
        );
        assert_eq!(
            rule_needs(1, &facts).expect("needs").lines[0].reference_date,
            "2030-08-01"
        );
        facts.lines[0].original_reference_date = Some("2030-06-30".to_owned());
        assert_eq!(
            rule_needs(1, &facts).expect("needs").lines[0].reference_date,
            "2030-06-30"
        );
        let components = compute(&facts).expect("computes");
        assert_eq!(
            (components[0].base.minor, components[0].tax.minor),
            (-1_000, -200)
        );
    }

    #[test]
    fn document_round_down_rounds_the_total_once() {
        let mut facts = facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-08-01", None, None),
            &[(333, "uk.s.std"), (333, "uk.s.std"), (333, "uk.s.std")],
        );
        let line_total: i64 = compute(&facts)
            .expect("computes")
            .iter()
            .map(|c| c.tax.minor)
            .sum();
        assert_eq!(line_total, 201);
        facts
            .configuration
            .0
            .insert("vat.rounding".to_owned(), "document_down".to_owned());
        let document_total: i64 = compute(&facts)
            .expect("computes")
            .iter()
            .map(|c| c.tax.minor)
            .sum();
        // 999 x 20% = 199.8, rounded down once to 199.
        assert_eq!(document_total, 199);
    }

    #[test]
    fn a_purchase_takes_recoverable_input_tax_and_an_irrecoverable_code_adds_it_to_cost() {
        let facts = facts(
            CartDocumentKind::PurchaseBill,
            dates("2030-08-01", None, None),
            &[(10_000, "uk.p.std"), (10_000, "uk.p.irr.std")],
        );
        let components = compute(&facts).expect("computes");
        assert_eq!(components[0].role, CartRole::InputRecoverable);
        assert_eq!(components[0].account_role.as_deref(), Some("input_tax"));
        assert_eq!(components[1].role, CartRole::InputIrrecoverable);
        assert_eq!(components[1].account_role, None);
        assert_eq!(components[1].tax.minor, 2_000);
    }

    #[test]
    fn a_reverse_charge_purchase_has_an_output_and_an_input_component_of_the_same_tax() {
        let facts = facts(
            CartDocumentKind::PurchaseBill,
            dates("2030-08-01", None, None),
            &[(10_000, "uk.p.rcs.std")],
        );
        let components = compute(&facts).expect("computes");
        assert_eq!(components.len(), 2);
        assert_eq!(components[0].role, CartRole::ReverseChargeOutput);
        assert_eq!(components[1].role, CartRole::ReverseChargeInput);
        assert_eq!(
            (components[0].tax.minor, components[1].tax.minor),
            (2_000, 2_000)
        );
        assert_eq!(
            components[0].account_role.as_deref(),
            Some("reverse_charge_output_tax")
        );
    }

    #[test]
    fn an_exempt_or_outside_scope_line_has_a_base_and_no_tax() {
        let facts = facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-08-01", None, None),
            &[(5_000, "uk.s.ex"), (5_000, "uk.s.oos"), (5_000, "uk.s.drc")],
        );
        let components = compute(&facts).expect("computes");
        assert!(
            components
                .iter()
                .all(|c| c.tax.minor == 0 && c.base.minor == 5_000)
        );
    }

    #[test]
    fn what_the_module_cannot_decide_is_refused_not_guessed() {
        let sale = |code: &str| {
            facts(
                CartDocumentKind::SalesInvoice,
                dates("2030-08-01", None, None),
                &[(1_000, code)],
            )
        };
        // A purchase code on a sale, an unknown code and a withdrawn car-lease code.
        assert_eq!(
            rule_needs(1, &sale("uk.p.std")),
            Err(TaxError::UnsupportedTreatment)
        );
        assert_eq!(
            rule_needs(1, &sale("nope")),
            Err(TaxError::UnsupportedTreatment)
        );
        assert_eq!(
            rule_needs(1, &sale("uk.p.car50")),
            Err(TaxError::UnsupportedTreatment)
        );
        // A module version this build does not know.
        assert_eq!(
            rule_needs(2, &sale("uk.s.std")),
            Err(TaxError::UnsupportedTreatment)
        );
        // Cash accounting is S11: the module fails closed.
        let mut cash = sale("uk.s.std");
        cash.configuration
            .0
            .insert("vat.scheme".to_owned(), "cash".to_owned());
        assert_eq!(
            determine_tax(1, &cash, &rules_for(&cash)),
            Err(TaxError::UnsupportedTreatment)
        );
        // A rule the host did not pass.
        let plain = sale("uk.s.std");
        assert_eq!(
            determine_tax(1, &plain, &[LineRules::default()]),
            Err(TaxError::RuleMissing(STANDARD.to_owned()))
        );
    }

    #[test]
    fn every_code_of_the_catalogue_is_decided_and_the_sides_do_not_mix() {
        for code in tax_codes() {
            let kind = if code.sales {
                CartDocumentKind::SalesInvoice
            } else {
                CartDocumentKind::PurchaseBill
            };
            let facts = facts(
                kind,
                dates("2030-08-01", None, None),
                &[(10_000, &code.code)],
            );
            let components =
                compute(&facts).unwrap_or_else(|error| panic!("{}: {error:?}", code.code));
            assert!(!components.is_empty(), "{}", code.code);
        }
        assert!(decides(CartDocumentKind::BankSpend) && decides(CartDocumentKind::BankReceive));
    }
}
