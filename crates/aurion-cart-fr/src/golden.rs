//! The France golden cases (S22 onward): FR-G05 to FR-G12, FR-G15 and FR-G16 of
//! `06_CARTRIDGE_CONTRACT.md`, as far as the module decides them. The parts the host decides
//! (postings, the releases on payment, the stored contact) are checked by
//! `aurion-cli script s22-fr-treatments` and `s22-fr-recompute`.
//!
//! Each case names its source (INV-C10): a section-8 reference of `01_RESEARCH.md`, or
//! CONSTRUCTED with the rule it derives from. Every expected value is worked by hand in the
//! outline's table and in `docs/research/FR.md` ("Golden tests: hand-worked figures"), never
//! produced by the code under test.
//!
//! The cases are data, not `#[test]` functions, so that the conformance kit can run them: each
//! runs through the cartridge's own version dispatch on the module version it is given
//! (cumulative conformance, D-82). A case panics when it fails; [`run_all`] turns the panic
//! into a result. The module does no input or output.

use std::panic::{AssertUnwindSafe, catch_unwind};

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPriceMode, CartRole, Cartridge, ComputedComponent, ConfigurationValues, LineRules,
    ObligationId, PeriodEvent, PeriodFacts, ResolvedRule, TaxError, TaxFacts,
};
use aurion_money::{Money, currency};

use crate::FrCartridge;

/// One golden case.
#[derive(Clone, Copy)]
pub struct GoldenCase {
    /// The id, `FR-Gnn`.
    pub id: &'static str,
    /// Where the expected value comes from: a `[01 §8.…]` reference, or `CONSTRUCTED from` and
    /// the rule it derives from.
    pub source: &'static str,
    /// The first module version the case holds for.
    pub introduced: u64,
    /// Runs the case on a module version; panics when it fails.
    pub run: fn(u64),
}

/// The outcome of one case on one module version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoldenResult {
    /// The case id.
    pub id: &'static str,
    /// The module version it ran on.
    pub module_version: u64,
    /// Whether it passed.
    pub passed: bool,
    /// The panic text of a failure; empty when it passed.
    pub detail: String,
}

/// Whether `source` names its origin in the shape INV-C10 requires: a `[01 §8.…]` reference,
/// either alone or after `CONSTRUCTED from`.
#[must_use]
pub fn source_is_cited(source: &str) -> bool {
    let reference = source.contains("[01 §8.");
    let shaped = source.starts_with("[01 §8.") || source.starts_with("CONSTRUCTED from ");
    reference && shaped
}

/// Every case, in the order of the outline.
#[must_use]
pub fn cases() -> &'static [GoldenCase] {
    CASES
}

/// Runs every case on every released module version from the one that introduced it, and
/// returns one result per run.
#[must_use]
pub fn run_all() -> Vec<GoldenResult> {
    let versions = FrCartridge.module_versions().to_vec();
    let mut results = Vec::new();
    for case in CASES {
        for &version in versions.iter().filter(|v| **v >= case.introduced) {
            let outcome = catch_unwind(AssertUnwindSafe(|| (case.run)(version)));
            let (passed, detail) = match outcome {
                Ok(()) => (true, String::new()),
                Err(payload) => (
                    false,
                    payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                        .unwrap_or_else(|| "the case panicked".to_owned()),
                ),
            };
            results.push(GoldenResult {
                id: case.id,
                module_version: version,
                passed,
                detail,
            });
        }
    }
    results
}

fn eur(minor: i64) -> Money {
    Money {
        minor,
        currency: currency("EUR").expect("EUR"),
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

fn settings(pairs: &[(&str, &str)]) -> ConfigurationValues {
    ConfigurationValues(
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
    )
}

fn facts(kind: CartDocumentKind, lines: &[(i64, &str)]) -> TaxFacts {
    TaxFacts {
        kind,
        dates: dates("2026-03-02", None, None),
        party: CartPartyFacts {
            country: Some("FR".to_owned()),
            tax_identifier: None,
            identifier_state: CartIdentifierState::Unchecked,
            kind: CartPartyKind::Business,
        },
        lines: lines
            .iter()
            .map(|(minor, code)| CartLine {
                amount: eur(*minor),
                tax_code: (*code).to_owned(),
                original_reference_date: None,
            })
            .collect(),
        price_mode: CartPriceMode::Exclusive,
        configuration: ConfigurationValues::default(),
    }
}

/// A version of each rule a line asks for, as the pack holds it on the line's reference
/// date. The pack covers from 2014-01-01; FR-G05 and FR-G06 are worked in the outline at the
/// 19,6 % that preceded the 20 % [01 §8.7 #31], which the pack does not ship (research
/// FR-U03, decision D7), so a line dated before 2014 is given that rate here.
fn rules_of(version: u64, facts: &TaxFacts) -> Vec<LineRules> {
    let needs = FrCartridge.rule_needs(version, facts).expect("needs");
    needs
        .lines
        .iter()
        .map(|need| {
            let before_2014 = need.reference_date.as_str() < "2014-01-01";
            LineRules {
                rules: need
                    .rule_ids
                    .iter()
                    .map(|id| ResolvedRule {
                        rule_id: id.clone(),
                        version_id: format!("fr/1/{id}/V1"),
                        payload: match id.as_str() {
                            "fr.vat.rate.normal" if before_2014 => r#"{"rate": "0.196"}"#,
                            "fr.vat.rate.normal" => r#"{"rate": "0.20"}"#,
                            "fr.vat.rate.r10" => r#"{"rate": "0.10"}"#,
                            "fr.vat.rate.r5_5" => r#"{"rate": "0.055"}"#,
                            "fr.vat.rate.p2_1" => r#"{"rate": "0.021"}"#,
                            "fr.deduct.diesel" => r#"{"deductible_share": "0.80"}"#,
                            "fr.franchise.thresholds" => r#"{"total_prior_year": "85000.00"}"#,
                            _ => r#"{"in_force": true}"#,
                        }
                        .to_owned(),
                    })
                    .collect(),
            }
        })
        .collect()
}

fn compute(version: u64, facts: &TaxFacts) -> Vec<ComputedComponent> {
    let rules = rules_of(version, facts);
    let treatment = FrCartridge
        .determine_tax(version, facts, &rules)
        .expect("a treatment");
    FrCartridge
        .compute_tax(version, &treatment, facts, &rules)
        .expect("components")
}

/// The treatment the module stores for the first line.
fn treatment_of(version: u64, facts: &TaxFacts) -> String {
    let rules = rules_of(version, facts);
    let treatment = FrCartridge
        .determine_tax(version, facts, &rules)
        .expect("a treatment");
    treatment.lines[0].treatment.clone()
}

fn reference_of(version: u64, facts: &TaxFacts) -> String {
    FrCartridge.rule_needs(version, facts).expect("needs").lines[0]
        .reference_date
        .clone()
}

/// Each component as `(component, role, base, tax, account role)`.
fn shown(components: &[ComputedComponent]) -> Vec<(&str, CartRole, i64, i64, Option<&str>)> {
    components
        .iter()
        .map(|c| (c.component.as_str(), c.role, c.base.minor, c.tax.minor, c.account_role.as_deref()))
        .collect()
}

fn ca3() -> ObligationId {
    ObligationId(crate::CA3.to_owned())
}

/// The monthly period a component falls in.
fn period_of(
    version: u64,
    event: PeriodEvent,
    role: CartRole,
    date: &str,
    reference: &str,
    received: Option<&str>,
) -> Result<String, TaxError> {
    let monthly = settings(&[("fr.ca3_periodicity", "monthly")]);
    let periods = FrCartridge
        .statutory_calendar(version, &ca3(), &monthly, reference)
        .expect("periods");
    let facts = PeriodFacts {
        event,
        date: date.to_owned(),
        reference_date: reference.to_owned(),
        received_date: received.map(str::to_owned),
        role,
        periods,
    };
    FrCartridge
        .statutory_period_of(version, &ca3(), &facts)
        .map(|assignment| assignment.period_code)
}

fn month(code: &str) -> Result<String, TaxError> {
    Ok(code.to_owned())
}

/// A service invoiced on 1 June, net 150 000 at 19,6 %: VAT 29 400, deferred until the price
/// is received; the payment of 1 September places it in September.
fn fr_g05(version: u64) {
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(15_000_000, "fr.s.srv.20")]);
    sale.dates = dates("2013-06-01", Some("2013-06-01"), Some("2013-06-01"));
    let components = compute(version, &sale);
    assert_eq!(
        shown(&components),
        [("vat.20", CartRole::DeferredOutput, 15_000_000, 2_940_000, Some("deferred_output_tax"))]
    );
    assert_eq!(components[0].rate, "0.196");
    let paid = "2013-09-01";
    assert_eq!(period_of(version, PeriodEvent::Release, CartRole::Output, paid, paid, None), month("2013-09"));
}

/// A goods bill of net 565,00 at 19,6 %: input tax 110,74, payable 675,74.
fn fr_g06(version: u64) {
    let mut bill = facts(CartDocumentKind::PurchaseBill, &[(56_500, "fr.p.std.20")]);
    bill.dates = dates("2013-03-04", None, None);
    let components = compute(version, &bill);
    assert_eq!(shown(&components), [("in.20", CartRole::InputRecoverable, 56_500, 11_074, Some("input_tax"))]);
    assert_eq!(components[0].base.minor + components[0].tax.minor, 67_574);
}

/// A vehicle excluded from deduction, net 15 000,00: nothing is deductible; the tax of
/// 3 000,00 at 20 % joins the cost of the line.
fn fr_g07(version: u64) {
    let components = compute(version, &facts(CartDocumentKind::PurchaseBill, &[(1_500_000, "fr.p.nd.20")]));
    assert_eq!(shown(&components), [("nd.20", CartRole::InputIrrecoverable, 1_500_000, 300_000, None)]);
    let deductible: i64 = components
        .iter()
        .filter(|c| c.role == CartRole::InputRecoverable)
        .map(|c| c.tax.minor)
        .sum();
    assert_eq!(deductible, 0);
}

/// Goods supplied on 2026-03-30 and invoiced on 2026-04-02: the tax is chargeable on
/// delivery, so the line belongs to March.
fn fr_g08(version: u64) {
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(100_000, "fr.s.goods.20")]);
    sale.dates = dates("2026-04-02", Some("2026-04-02"), Some("2026-03-30"));
    assert_eq!(reference_of(version, &sale), "2026-03-30");
    assert_eq!(shown(&compute(version, &sale)), [("vat.20", CartRole::Output, 100_000, 20_000, Some("output_tax"))]);
    assert_eq!(
        period_of(version, PeriodEvent::Document, CartRole::Output, "2026-04-02", "2026-03-30", None),
        month("2026-03")
    );
    // With no supply date entered the invoice date stands for it.
    sale.dates = dates("2026-04-02", Some("2026-04-02"), None);
    assert_eq!(reference_of(version, &sale), "2026-04-02");
}

/// A service of net 1 000,00 at 20 %: 200,00 deferred until the price is received, and each
/// receipt falls in the month it is received (the amounts released are the host's: 80,00 and
/// 120,00 in `s22-fr-treatments`). Under the option for debits the tax is owed on the
/// invoice's day.
fn fr_g09(version: u64) {
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(100_000, "fr.s.srv.20")]);
    sale.dates = dates("2026-04-20", Some("2026-04-20"), Some("2026-04-10"));
    assert_eq!(treatment_of(version, &sale), "fr.s.srv.20");
    assert_eq!(
        shown(&compute(version, &sale)),
        [("vat.20", CartRole::DeferredOutput, 100_000, 20_000, Some("deferred_output_tax"))]
    );
    // The rate is the one of the day the service was performed.
    assert_eq!(reference_of(version, &sale), "2026-04-10");
    for (paid, code) in [("2026-05-12", "2026-05"), ("2026-06-09", "2026-06")] {
        assert_eq!(period_of(version, PeriodEvent::Release, CartRole::Output, paid, paid, None), month(code));
    }
    // A sale paid as it is entered waits for nothing.
    let mut cash = sale.clone();
    cash.kind = CartDocumentKind::BankReceive;
    assert_eq!(shown(&compute(version, &cash)), [("vat.20", CartRole::Output, 100_000, 20_000, Some("output_tax"))]);
    // The option for debits.
    sale.configuration = settings(&[("fr.debit_option", "true")]);
    assert_eq!(treatment_of(version, &sale), "fr.s.srvd.20");
    assert_eq!(shown(&compute(version, &sale)), [("vat.20", CartRole::Output, 100_000, 20_000, Some("output_tax"))]);
    assert_eq!(reference_of(version, &sale), "2026-04-20");
}

/// A service bill of net 1 000,00 at 20 %: 200,00 deferred until the bill is paid; when the
/// supplier pays on debits (`fr.p.std.20`) the 200,00 is deductible once the invoice is held.
fn fr_g10(version: u64) {
    let mut bill = facts(CartDocumentKind::PurchaseBill, &[(100_000, "fr.p.srv.20")]);
    bill.dates = dates("2026-03-20", Some("2026-03-20"), None);
    assert_eq!(
        shown(&compute(version, &bill)),
        [("in.20", CartRole::DeferredInput, 100_000, 20_000, Some("deferred_input_tax"))]
    );
    let paid = "2026-05-04";
    assert_eq!(period_of(version, PeriodEvent::Release, CartRole::Output, paid, paid, None), month("2026-05"));
    // A service paid as it is entered is deductible at once.
    let mut cash = bill.clone();
    cash.kind = CartDocumentKind::BankSpend;
    assert_eq!(compute(version, &cash)[0].role, CartRole::InputRecoverable);
    bill.lines[0].tax_code = "fr.p.std.20".to_owned();
    assert_eq!(shown(&compute(version, &bill)), [("in.20", CartRole::InputRecoverable, 100_000, 20_000, Some("input_tax"))]);
    // Held on 2026-04-02: deductible in April, not in the March of the invoice.
    let input = CartRole::InputRecoverable;
    assert_eq!(
        period_of(version, PeriodEvent::Document, input, "2026-04-02", "2026-03-20", Some("2026-04-02")),
        month("2026-04")
    );
    assert_eq!(period_of(version, PeriodEvent::Document, input, "2026-03-20", "2026-03-20", None), month("2026-03"));
}

/// Diesel of net 1 000,00 at 20 %: 80 % of the 200,00 is deductible (160,00) and 40,00 joins
/// the cost. An odd cent goes to the larger remainder: 0,07 on net 0,33 splits 0,06 and 0,01.
fn fr_g11(version: u64) {
    let components = compute(version, &facts(CartDocumentKind::PurchaseBill, &[(100_000, "fr.p.diesel")]));
    assert_eq!(
        shown(&components),
        [
            ("in.20", CartRole::InputRecoverable, 100_000, 16_000, Some("input_tax")),
            ("nd.20", CartRole::InputIrrecoverable, 100_000, 4_000, None),
        ]
    );
    assert_eq!(components[0].rule_version_ids, ["fr/1/fr.vat.rate.normal/V1", "fr/1/fr.deduct.diesel/V1"]);
    let small = compute(version, &facts(CartDocumentKind::PurchaseBill, &[(33, "fr.p.diesel")]));
    assert_eq!(small.iter().map(|c| c.tax.minor).collect::<Vec<_>>(), [6, 1]);
}

/// An import of net 5 000,00 at 20 %: the tax of 1 000,00 is owed and deducted on the return,
/// and nothing is added to what the supplier is owed (the host's sum, in `s22-fr-treatments`).
/// The amount is the base in both price modes.
fn fr_g12(version: u64) {
    let mut bill = facts(CartDocumentKind::PurchaseBill, &[(500_000, "fr.p.rc.imp.20")]);
    bill.dates = dates("2026-03-16", Some("2026-03-12"), None);
    for mode in [CartPriceMode::Exclusive, CartPriceMode::Inclusive] {
        bill.price_mode = mode;
        assert_eq!(
            shown(&compute(version, &bill)),
            [
                ("rc.imp.20", CartRole::ReverseChargeOutput, 500_000, 100_000, Some("reverse_charge_output_tax")),
                ("rc.imp.20", CartRole::ReverseChargeInput, 500_000, 100_000, Some("reverse_charge_input_tax")),
            ]
        );
    }
    // The release day of the customs declaration, entered as the document date.
    assert_eq!(reference_of(version, &bill), "2026-03-12");
    // Both sides stay in the period of that day, whenever the bill was held.
    for role in [CartRole::ReverseChargeOutput, CartRole::ReverseChargeInput] {
        assert_eq!(
            period_of(version, PeriodEvent::Document, role, "2026-04-03", "2026-03-12", Some("2026-04-03")),
            month("2026-03")
        );
    }
}

/// A sale under the franchise: no tax and no component; the invoice mention is the code's
/// name. A taxed sale and every purchase are refused under the franchise, and the franchise
/// code outside it.
fn fr_g15(version: u64) {
    let franchise = settings(&[("fr.regime", "franchise")]);
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(50_000, "fr.s.fr")]);
    sale.configuration = franchise.clone();
    let needs = FrCartridge.rule_needs(version, &sale).expect("needs");
    assert_eq!(needs.lines[0].rule_ids, ["fr.franchise.thresholds"]);
    assert!(compute(version, &sale).is_empty());
    assert_eq!(FrCartridge.component_name(version, "fr.s.fr"), None);
    let codes = FrCartridge.tax_codes();
    let code = codes.iter().find(|code| code.code == "fr.s.fr").expect("the franchise code");
    assert!(code.name.contains("TVA non applicable, art. 293 B du CGI"), "{}", code.name);
    for (kind, refused) in [
        (CartDocumentKind::SalesInvoice, "fr.s.goods.20"),
        (CartDocumentKind::PurchaseBill, "fr.p.std.20"),
        (CartDocumentKind::PurchaseBill, "fr.p.rc.ne.20"),
    ] {
        let mut other = facts(kind, &[(50_000, refused)]);
        other.configuration = franchise.clone();
        assert_eq!(FrCartridge.rule_needs(version, &other), Err(TaxError::UnsupportedTreatment), "{refused}");
    }
    sale.configuration = ConfigurationValues::default();
    assert_eq!(FrCartridge.rule_needs(version, &sale), Err(TaxError::UnsupportedTreatment));
}

/// INV-S01 at the module: for every code, a document of two lines entered net and the same
/// document entered at its prices with tax give the same components, cent for cent. Every
/// rate is a whole number of tenths of a percent, so 150 cents a line covers the cycle.
fn fr_g16(version: u64) {
    let each = |components: &[ComputedComponent]| -> Vec<(usize, CartRole, i64, i64)> {
        components.iter().map(|c| (c.line, c.role, c.base.minor, c.tax.minor)).collect()
    };
    // Version 2 added the codes of goods bought from a supplier abroad.
    // The codes across a border need the overlay's fact: the host golden checks them (S25).
    let codes = crate::modules::v2::tax_codes().into_iter().filter(|code| version > 1 || !code.code.starts_with("fr.p.rc.neg."));
    for code in codes {
        let kind = if code.sales { CartDocumentKind::SalesInvoice } else { CartDocumentKind::PurchaseBill };
        for net in 1..=150_i64 {
            let mut document = facts(kind, &[(net, code.code.as_str()), (net, code.code.as_str())]);
            if code.code == "fr.s.fr" {
                document.configuration = settings(&[("fr.regime", "franchise")]);
            }
            let exclusive = compute(version, &document);
            for line in 0..2 {
                // Tax the buyer owes is never part of the price.
                let added: i64 = exclusive
                    .iter()
                    .filter(|c| c.line == line)
                    .filter(|c| !matches!(c.role, CartRole::ReverseChargeOutput | CartRole::ReverseChargeInput))
                    .map(|c| c.tax.minor)
                    .sum();
                document.lines[line].amount = eur(net + added);
            }
            document.price_mode = CartPriceMode::Inclusive;
            assert_eq!(each(&compute(version, &document)), each(&exclusive), "{} net {net}", code.code);
        }
    }
}

const CASES: &[GoldenCase] = &[
    GoldenCase {
        id: "FR-G05",
        source: "[01 §8.7 #35 s.100]; chargeable on receipt [01 §8.7 #34 269-2-c]",
        introduced: 1,
        run: fr_g05,
    },
    GoldenCase {
        id: "FR-G06",
        source: "[01 §8.7 #13 s.100 ex.1]",
        introduced: 1,
        run: fr_g06,
    },
    GoldenCase {
        id: "FR-G07",
        source: "[01 §8.7 #54 ex.1]; exclusion [01 §8.7 #48 206 IV-2]",
        introduced: 1,
        run: fr_g07,
    },
    GoldenCase {
        id: "FR-G08",
        source: "CONSTRUCTED from [01 §8.7 #34 269-2-a]",
        introduced: 1,
        run: fr_g08,
    },
    GoldenCase {
        id: "FR-G09",
        source: "CONSTRUCTED from [01 §8.7 #34 269-2-c]; the option for debits [01 §8.7 #59 s.70]",
        introduced: 1,
        run: fr_g09,
    },
    GoldenCase {
        id: "FR-G10",
        source: "CONSTRUCTED from [01 §8.7 #36 271 I-2] and [01 §8.7 #59 s.80]",
        introduced: 1,
        run: fr_g10,
    },
    GoldenCase {
        id: "FR-G11",
        source: "CONSTRUCTED from [01 §8.7 #47 s.150]",
        introduced: 1,
        run: fr_g11,
    },
    GoldenCase {
        id: "FR-G12",
        source: "CONSTRUCTED from [01 §8.7 #40] and [01 §8.7 #41]",
        introduced: 1,
        run: fr_g12,
    },
    GoldenCase {
        id: "FR-G15",
        source: "CONSTRUCTED from [01 §8.7 #33] and [01 §8.7 #32 293 B I]",
        introduced: 1,
        run: fr_g15,
    },
    GoldenCase {
        id: "FR-G16",
        source: "CONSTRUCTED from 06 §5 (INV-S01) and the totals per rate of [01 §8.7 #38 I-11°]",
        introduced: 1,
        run: fr_g16,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_cartridge_api::CartPeriodState;

    #[test]
    fn every_case_passes_on_every_released_module_version() {
        let results = run_all();
        let failed: Vec<&GoldenResult> = results.iter().filter(|r| !r.passed).collect();
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(results.len(), CASES.len() * FrCartridge.module_versions().len());
    }

    #[test]
    fn every_case_cites_a_research_source_and_the_ids_are_unique() {
        for case in CASES {
            assert!(source_is_cited(case.source), "{}: {}", case.id, case.source);
        }
        let mut ids: Vec<&str> = CASES.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), CASES.len(), "an id is repeated");
        assert!(!source_is_cited("CONSTRUCTED"));
        assert!(!source_is_cited("[01 §7.7 #42 s.12(1)]"));
    }

    #[test]
    fn a_code_that_is_not_built_or_not_of_this_side_is_refused() {
        let refused = |kind: CartDocumentKind, code: &str| {
            FrCartridge.rule_needs(1, &facts(kind, &[(10_000, code)]))
        };
        let sale = CartDocumentKind::SalesInvoice;
        let bill = CartDocumentKind::PurchaseBill;
        assert_eq!(refused(sale, "fr.p.std.20"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(refused(bill, "fr.s.goods.20"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(refused(sale, "de.s.19"), Err(TaxError::UnsupportedTreatment));
        // Construction subcontracting waits for its date (research FR-U10, decision D6).
        assert_eq!(refused(sale, "fr.s.btp"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(refused(bill, "fr.p.rc.btp.20"), Err(TaxError::UnsupportedTreatment));
        let codes = FrCartridge.tax_codes();
        assert_eq!(codes.len(), 52);
        assert!(codes.iter().all(|code| !code.code.contains("btp")));
        let goods = facts(sale, &[(10_000, "fr.s.goods.20")]);
        assert_eq!(FrCartridge.rule_needs(4, &goods), Err(TaxError::UnsupportedTreatment));
        assert_eq!(
            FrCartridge.determine_tax(1, &goods, &[LineRules::default()]),
            Err(TaxError::RuleMissing("fr.vat.rate.normal".to_owned()))
        );
    }

    #[test]
    fn the_four_rates_tax_their_total_once_and_half_a_cent_goes_up() {
        let lines = [
            (100_000, "fr.s.goods.20"),
            (20_000, "fr.s.goods.10"),
            (10_000, "fr.s.goods.5_5"),
            (10_000, "fr.s.goods.2_1"),
        ];
        let taxes = |lines: &[(i64, &str)]| -> Vec<i64> {
            compute(1, &facts(CartDocumentKind::SalesInvoice, lines)).iter().map(|c| c.tax.minor).collect()
        };
        assert_eq!(taxes(&lines), [20_000, 2_000, 550, 210]);
        // Three lines of 0,33 at 20 %: 0,198 on the total of 0,99 is 0,20, not three times 0,07.
        assert_eq!(taxes(&[(33, "fr.s.goods.20"); 3]).iter().sum::<i64>(), 20);
        // Exact halves: 10,5 cents and 0,5 cent.
        assert_eq!(taxes(&[(500, "fr.s.goods.2_1")]), [11]);
        assert_eq!(taxes(&[(5, "fr.s.goods.10")]), [1]);
    }

    #[test]
    fn a_credit_note_follows_the_line_it_corrects_and_its_own_date() {
        let mut note = facts(CartDocumentKind::SalesCreditNote, &[(10_000, "fr.s.goods.20")]);
        note.dates = dates("2026-05-05", None, None);
        note.lines[0].original_reference_date = Some("2026-03-02".to_owned());
        assert_eq!(reference_of(1, &note), "2026-03-02");
        assert_eq!(shown(&compute(1, &note)), [("vat.20", CartRole::Output, -10_000, -2_000, Some("output_tax"))]);
        assert_eq!(
            FrCartridge.period_date(1, CartDocumentKind::SalesCreditNote, &note.dates),
            Some("2026-05-05".to_owned())
        );
        assert_eq!(FrCartridge.period_date(1, CartDocumentKind::SalesInvoice, &note.dates), None);
        // The credit note of a service that waits for its payment waits too.
        note.lines[0].tax_code = "fr.s.srv.20".to_owned();
        assert_eq!(
            shown(&compute(1, &note)),
            [("vat.20", CartRole::DeferredOutput, -10_000, -2_000, Some("deferred_output_tax"))]
        );
        let mut bought = facts(CartDocumentKind::PurchaseCreditNote, &[(10_000, "fr.p.diesel")]);
        bought.lines[0].original_reference_date = Some("2026-03-02".to_owned());
        let diesel: Vec<(i64, i64)> = compute(1, &bought).iter().map(|c| (c.base.minor, c.tax.minor)).collect();
        assert_eq!(diesel, [(-10_000, -1_600), (-10_000, -400)]);
    }

    #[test]
    fn a_finalised_period_refuses_and_a_reversal_keeps_its_own_date() {
        let monthly = settings(&[("fr.ca3_periodicity", "monthly")]);
        let mut periods = FrCartridge
            .statutory_calendar(1, &ca3(), &monthly, "2026-03-02")
            .expect("periods");
        let mut facts = PeriodFacts {
            event: PeriodEvent::Reversal,
            date: "2026-04-08".to_owned(),
            reference_date: "2026-03-02".to_owned(),
            received_date: None,
            role: CartRole::Output,
            periods: periods.clone(),
        };
        let code = |facts: &PeriodFacts| FrCartridge.statutory_period_of(1, &ca3(), facts).map(|found| found.period_code);
        assert_eq!(code(&facts), month("2026-04"));
        facts.event = PeriodEvent::Document;
        assert_eq!(code(&facts), month("2026-03"));
        for period in periods.iter_mut().filter(|period| period.code == "2026-03") {
            period.state = CartPeriodState::Finalised;
        }
        facts.periods = periods;
        assert_eq!(code(&facts), Err(TaxError::NoStatutoryPeriod));
        let other = ObligationId("fr.recap".to_owned());
        assert_eq!(FrCartridge.statutory_period_of(1, &other, &facts), Err(TaxError::UnsupportedTreatment));
        assert_eq!(FrCartridge.statutory_period_of(4, &ca3(), &facts), Err(TaxError::UnsupportedTreatment));
    }
}
