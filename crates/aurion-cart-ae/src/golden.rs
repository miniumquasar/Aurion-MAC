//! The UAE golden cases (S16 onward): AE-G01, G03, G06 to G11, G16 (from module version 2) and G18 of
//! `06_CARTRIDGE_CONTRACT.md`, as far as the module decides them. The parts the host decides
//! (postings, the stored override, the close checklist) are checked by
//! `aurion-cli script s16-ae-treatments`.
//!
//! Each case names its source (INV-C10): a section-3 reference of `01_RESEARCH.md`, or
//! CONSTRUCTED with the rule it derives from. Every expected value is worked by hand in the
//! outline's table, never produced by the code under test.
//!
//! The cases are data, not `#[test]` functions, so that the conformance kit can run them: each
//! runs through the cartridge's own version dispatch on the module version it is given
//! (cumulative conformance, D-82). A case panics when it fails; [`run_all`] turns the panic
//! into a result. The module does no input or output.

use std::panic::{AssertUnwindSafe, catch_unwind};

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPeriodState,
    CartPriceMode, CartRole, Cartridge, ComputedComponent, ConfigurationValues,
    LineRules, ObligationId, PeriodEvent, PeriodFacts, ResolvedRule, TaxFacts,
};
use aurion_money::{Money, currency};

use crate::AeCartridge;

/// One golden case.
#[derive(Clone, Copy)]
pub struct GoldenCase {
    /// The id, `AE-Gnn`.
    pub id: &'static str,
    /// Where the expected value comes from: a `[01 §3.…]` reference, or `CONSTRUCTED from` and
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

/// Whether `source` names its origin in the shape INV-C10 requires: a `[01 §3.…]` reference,
/// either alone or after `CONSTRUCTED from`.
#[must_use]
pub fn source_is_cited(source: &str) -> bool {
    let reference = source.contains("[01 §3.");
    let shaped = source.starts_with("[01 §3.") || source.starts_with("CONSTRUCTED from ");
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
    let versions = AeCartridge.module_versions().to_vec();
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

fn aed(minor: i64) -> Money {
    Money {
        minor,
        currency: currency("AED").expect("AED"),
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

fn facts(kind: CartDocumentKind, lines: &[(i64, &str)]) -> TaxFacts {
    TaxFacts {
        kind,
        dates: dates("2026-04-10", None, None),
        party: CartPartyFacts {
            country: Some("AE".to_owned()),
            tax_identifier: None,
            identifier_state: CartIdentifierState::Unchecked,
            kind: CartPartyKind::Business,
        },
        lines: lines
            .iter()
            .map(|(minor, code)| CartLine {
                amount: aed(*minor),
                tax_code: (*code).to_owned(),
                original_reference_date: None,
            })
            .collect(),
        price_mode: CartPriceMode::Exclusive,
        configuration: ConfigurationValues::default(),
    }
}

/// A version of each rule a line asks for: 5% [01 §3.7 #27 Art.3], 0% [01 §3.7 #27 Art.45].
fn rules_of(version: u64, facts: &TaxFacts) -> Vec<LineRules> {
    let needs = AeCartridge.rule_needs(version, facts).expect("needs");
    needs
        .lines
        .iter()
        .map(|need| LineRules {
            rules: need
                .rule_ids
                .iter()
                .map(|id| ResolvedRule {
                    rule_id: id.clone(),
                    version_id: format!("ae/1/{id}/V1"),
                    payload: match id.as_str() {
                        "ae.vat.rate.standard" => r#"{"rate":"0.05"}"#,
                        "ae.vat.rate.zero" => r#"{"rate":"0.00"}"#,
                        _ => r#"{"in_force":true}"#,
                    }
                    .to_owned(),
                })
                .collect(),
        })
        .collect()
}

fn compute(version: u64, facts: &TaxFacts) -> Vec<ComputedComponent> {
    let rules = rules_of(version, facts);
    let treatment = AeCartridge
        .determine_tax(version, facts, &rules)
        .expect("a treatment");
    AeCartridge
        .compute_tax(version, &treatment, facts, &rules)
        .expect("components")
}

fn base_tax(component: &ComputedComponent) -> (i64, i64) {
    (component.base.minor, component.tax.minor)
}

fn vat() -> ObligationId {
    ObligationId(crate::VAT.to_owned())
}

fn configured(end: &str) -> ConfigurationValues {
    ConfigurationValues([("ae.vat_first_period_end".to_owned(), end.to_owned())].into())
}

/// The period a component falls in, for a vault whose first VAT period ends 2026-03-31.
fn period_of(version: u64, role: CartRole, reference: &str, received: Option<&str>) -> String {
    let periods = AeCartridge
        .statutory_calendar(version, &vat(), &configured("2026-03-31"), "2026-04-10")
        .expect("periods");
    let facts = PeriodFacts {
        event: PeriodEvent::Document,
        date: "2026-04-10".to_owned(),
        reference_date: reference.to_owned(),
        received_date: received.map(str::to_owned),
        role,
        periods,
    };
    AeCartridge
        .statutory_period_of(version, &vat(), &facts)
        .expect("a period")
        .period_code
}

/// A component of a Finalised period goes to the earliest later period that is not, keeping
/// its origin; input tax is placed by the day the bill was held.
fn ae_g16(version: u64) {
    let mut periods = AeCartridge
        .statutory_calendar(version, &vat(), &configured("2026-03-31"), "2026-04-10")
        .expect("periods");
    for period in &mut periods {
        if period.code == "2026-03" || period.code == "2026-06" {
            period.state = CartPeriodState::Finalised;
        }
    }
    for (role, reference, received, home, origin) in [
        (CartRole::Output, "2026-03-30", None, "2026-09", Some("2026-03")),
        (CartRole::Output, "2026-07-01", None, "2026-09", None),
        (CartRole::InputRecoverable, "2026-01-05", Some("2026-04-02"), "2026-09", Some("2026-06")),
        (CartRole::InputRecoverable, "2026-03-05", Some("2026-07-02"), "2026-09", None),
    ] {
        let facts = PeriodFacts {
            event: PeriodEvent::Document,
            date: "2026-07-10".to_owned(),
            reference_date: reference.to_owned(),
            received_date: received.map(str::to_owned),
            role,
            periods: periods.clone(),
        };
        let got = AeCartridge.statutory_period_of(version, &vat(), &facts).expect("a period");
        assert_eq!((got.period_code.as_str(), got.origin_code.as_deref()), (home, origin), "{reference}");
    }
}

/// A standard sale of 100 takes VAT of 5.
fn ae_g01(version: u64) {
    let components = compute(version, &facts(CartDocumentKind::SalesInvoice, &[(10_000, "ae.s.std")]));
    assert_eq!(components.len(), 1);
    let only = &components[0];
    assert_eq!((only.component.as_str(), only.role), ("out.std", CartRole::Output));
    assert_eq!(base_tax(only), (10_000, 500));
    assert_eq!(only.account_role.as_deref(), Some("output_tax"));
    assert_eq!(only.rule_version_ids, ["ae/1/ae.vat.rate.standard/V1"]);
}

/// An imported service of 1,000,000, fully recoverable: VAT of 50,000 is charged and
/// recovered on the same bill, so the amount owed stays 1,000,000.
fn ae_g03(version: u64) {
    let bill = facts(CartDocumentKind::PurchaseBill, &[(100_000_000, "ae.p.rcs")]);
    let components = compute(version, &bill);
    let shape: Vec<(CartRole, Option<&str>)> = components
        .iter()
        .map(|c| (c.role, c.account_role.as_deref()))
        .collect();
    assert_eq!(
        shape,
        [
            (CartRole::ReverseChargeOutput, Some("reverse_charge_output_tax")),
            (CartRole::ReverseChargeInput, Some("reverse_charge_input_tax")),
        ]
    );
    for component in &components {
        assert_eq!(component.component, "rc.srv");
        assert_eq!(base_tax(component), (100_000_000, 5_000_000));
    }
    // The supplier charges no tax, so a price entered as tax-inclusive is the same value.
    let mut inclusive = bill;
    inclusive.price_mode = CartPriceMode::Inclusive;
    for component in compute(version, &inclusive) {
        assert_eq!(base_tax(&component), (100_000_000, 5_000_000));
    }
}

/// Supply 2026-03-30, invoice 2026-04-02: the date of supply is 2026-03-30, in the quarter
/// ending 2026-03-31. A credit note takes its own date.
fn ae_g06(version: u64) {
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(10_000, "ae.s.std")]);
    sale.dates = dates("2026-04-02", Some("2026-04-02"), Some("2026-03-30"));
    let needs = AeCartridge.rule_needs(version, &sale).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2026-03-30");
    assert_eq!(period_of(version, CartRole::Output, "2026-03-30", None), "2026-03");
    sale.dates = dates("2026-04-02", Some("2026-04-02"), None);
    let needs = AeCartridge.rule_needs(version, &sale).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2026-04-02");
    let mut credit = facts(CartDocumentKind::SalesCreditNote, &[(10_000, "ae.s.std")]);
    credit.dates = dates("2026-05-05", Some("2026-05-04"), Some("2026-03-01"));
    let needs = AeCartridge.rule_needs(version, &credit).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2026-05-05");
}

/// An export of 10,000 and an exempt supply of 10,000 carry their base and no tax.
fn ae_g07(version: u64) {
    let components = compute(
        version,
        &facts(
            CartDocumentKind::SalesInvoice,
            &[(1_000_000, "ae.s.zero"), (1_000_000, "ae.s.ex")],
        ),
    );
    let shape: Vec<(&str, Option<&str>, (i64, i64))> = components
        .iter()
        .map(|c| (c.component.as_str(), c.account_role.as_deref(), base_tax(c)))
        .collect();
    assert_eq!(
        shape,
        [
            ("out.zero", Some("output_tax"), (1_000_000, 0)),
            ("out.ex", None, (1_000_000, 0)),
        ]
    );
}

/// Gross 105.00 and net 100.00 both take 5.00; net 0.10 at 5% is half a fils and rounds up.
fn ae_g08(version: u64) {
    let mut gross = facts(CartDocumentKind::SalesInvoice, &[(10_500, "ae.s.std")]);
    gross.price_mode = CartPriceMode::Inclusive;
    assert_eq!(base_tax(&compute(version, &gross)[0]), (10_000, 500));
    let net = facts(CartDocumentKind::SalesInvoice, &[(10_000, "ae.s.std")]);
    assert_eq!(base_tax(&compute(version, &net)[0]), (10_000, 500));
    let tie = facts(CartDocumentKind::SalesInvoice, &[(10, "ae.s.std")]);
    assert_eq!(base_tax(&compute(version, &tie)[0]), (10, 1));
}

/// A motor vehicle for personal use, net 80,000: VAT of 4,000 is not recovered and has no tax
/// account, so the host adds it to the line's own cost.
fn ae_g09(version: u64) {
    let components = compute(version, &facts(CartDocumentKind::PurchaseBill, &[(8_000_000, "ae.p.blk")]));
    assert_eq!(components.len(), 1);
    assert_eq!(components[0].role, CartRole::InputIrrecoverable);
    assert_eq!(base_tax(&components[0]), (8_000_000, 400_000));
    assert_eq!(components[0].account_role, None);
}

/// A bill of 10,000 received 2026-01-10: input tax of 500 is recovered on the bill, in the
/// quarter ending 2026-03-31, with no deferred component. The unpaid-bill flag is the
/// checklist's.
fn ae_g10(version: u64) {
    let components = compute(version, &facts(CartDocumentKind::PurchaseBill, &[(1_000_000, "ae.p.std")]));
    assert_eq!(components.len(), 1);
    let only = &components[0];
    assert_eq!((only.component.as_str(), only.role), ("in.std", CartRole::InputRecoverable));
    assert_eq!(base_tax(only), (1_000_000, 50_000));
    assert_eq!(only.account_role.as_deref(), Some("input_tax"));
    let period = period_of(version, CartRole::InputRecoverable, "2026-01-05", Some("2026-01-10"));
    assert_eq!(period, "2026-03");
}

/// Goods in a Designated Zone, conditions attested, have no component; a service supplied
/// there of 1,000 is standard rated: output tax 50.
fn ae_g11(version: u64) {
    let components = compute(
        version,
        &facts(
            CartDocumentKind::SalesInvoice,
            &[(100_000, "ae.s.dz"), (100_000, "ae.s.std")],
        ),
    );
    assert_eq!(components.len(), 1);
    assert_eq!(components[0].line, 1);
    assert_eq!(components[0].role, CartRole::Output);
    assert_eq!(base_tax(&components[0]), (100_000, 5_000));
}

/// Receipt 2026-03-28, supply 2026-04-03, invoice 2026-04-05: the module computes 2026-04-03
/// (it sees no payment); with the human's override to 2026-03-28 the component falls in the
/// quarter ending 2026-03-31.
fn ae_g18(version: u64) {
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(10_000, "ae.s.std")]);
    sale.dates = dates("2026-04-05", Some("2026-04-05"), Some("2026-04-03"));
    let needs = AeCartridge.rule_needs(version, &sale).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2026-04-03");
    assert_eq!(period_of(version, CartRole::Output, "2026-04-03", None), "2026-06");
    assert_eq!(period_of(version, CartRole::Output, "2026-03-28", None), "2026-03");
}

const CASES: &[GoldenCase] = &[
    GoldenCase {
        id: "AE-G01",
        source: "[01 §3.7 #40 p.13]; rate [01 §3.7 #27 Art.3]",
        introduced: 1,
        run: ae_g01,
    },
    GoldenCase {
        id: "AE-G03",
        source: "CONSTRUCTED from [01 §3.7 #40 p.23][01 §3.7 #28 Art.48(4)(b)]",
        introduced: 1,
        run: ae_g03,
    },
    GoldenCase {
        id: "AE-G06",
        source: "CONSTRUCTED from [01 §3.7 #27 Art.25]",
        introduced: 1,
        run: ae_g06,
    },
    GoldenCase {
        id: "AE-G07",
        source: "CONSTRUCTED from [01 §3.7 #27 Arts.45-46]",
        introduced: 1,
        run: ae_g07,
    },
    GoldenCase {
        id: "AE-G08",
        source: "CONSTRUCTED from [01 §3.7 #28 Art.61]",
        introduced: 1,
        run: ae_g08,
    },
    GoldenCase {
        id: "AE-G09",
        source: "CONSTRUCTED from [01 §3.7 #28 Art.53(1)(b)]",
        introduced: 1,
        run: ae_g09,
    },
    GoldenCase {
        id: "AE-G10",
        source: "CONSTRUCTED from [01 §3.7 #27 Art.55(1)][01 §3.7 #28 Art.54(2)]",
        introduced: 1,
        run: ae_g10,
    },
    GoldenCase {
        id: "AE-G11",
        source: "CONSTRUCTED from [01 §3.7 #27 Art.50][01 §3.7 #28 Art.51(6)]",
        introduced: 1,
        run: ae_g11,
    },
    GoldenCase {
        id: "AE-G16",
        source: "CONSTRUCTED from [01 §3.7 #23 Art.10(1)(b)]",
        introduced: 2,
        run: ae_g16,
    },
    GoldenCase {
        id: "AE-G18",
        source: "CONSTRUCTED from [01 §3.7 #27 Art.25]",
        introduced: 1,
        run: ae_g18,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_cartridge_api::TaxError;

    #[test]
    fn every_case_passes_on_every_released_module_version() {
        let results = run_all();
        let failed: Vec<&GoldenResult> = results.iter().filter(|r| !r.passed).collect();
        assert!(failed.is_empty(), "{failed:?}");
        let runs: usize = CASES.iter().map(|case| AeCartridge.module_versions().iter().filter(|v| **v >= case.introduced).count()).sum();
        assert_eq!(results.len(), runs);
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
        assert!(!source_is_cited("see the research"));
    }

    #[test]
    fn a_credit_note_is_negative_and_a_code_of_the_other_side_is_refused() {
        let credit = facts(CartDocumentKind::SalesCreditNote, &[(10_000, "ae.s.std")]);
        assert_eq!(base_tax(&compute(1, &credit)[0]), (-10_000, -500));
        let wrong = facts(CartDocumentKind::SalesInvoice, &[(10_000, "ae.p.std")]);
        assert_eq!(AeCartridge.rule_needs(1, &wrong), Err(TaxError::UnsupportedTreatment));
        let unknown = facts(CartDocumentKind::SalesInvoice, &[(10_000, "uk.s.std")]);
        assert_eq!(AeCartridge.rule_needs(1, &unknown), Err(TaxError::UnsupportedTreatment));
    }

    #[test]
    fn a_missing_rule_is_refused_and_a_line_with_no_component_asks_for_none() {
        let sale = facts(CartDocumentKind::SalesInvoice, &[(10_000, "ae.s.std")]);
        assert_eq!(
            AeCartridge.determine_tax(1, &sale, &[LineRules::default()]),
            Err(TaxError::RuleMissing("ae.vat.rate.standard".to_owned()))
        );
        // The zone rule is asked of the host, which fails closed when it is not in force...
        let zone = facts(CartDocumentKind::SalesInvoice, &[(10_000, "ae.s.dz")]);
        let needs = AeCartridge.rule_needs(1, &zone).expect("needs");
        assert_eq!(needs.lines[0].rule_ids, ["ae.vat.dz"]);
        // ...and a recomputation, which has no stored version to hand back, still decides.
        let treatment = AeCartridge.determine_tax(1, &zone, &[LineRules::default()]).expect("decides");
        assert!(treatment.lines[0].parts.is_empty());
    }

    #[test]
    fn quarters_run_from_the_first_period_end_and_none_without_it() {
        let periods = AeCartridge
            .statutory_calendar(1, &vat(), &configured("2026-03-31"), "2026-05-01")
            .expect("periods");
        let first: Vec<(&str, &str)> = periods
            .iter()
            .take(3)
            .map(|period| (period.start.as_str(), period.end.as_str()))
            .collect();
        assert_eq!(
            first,
            [("2026-01-01", "2026-03-31"), ("2026-04-01", "2026-06-30"), ("2026-07-01", "2026-09-30")]
        );
        assert_eq!(periods.last().expect("a last").end, "2027-12-31");
        // A first period ending in February steps to May, August, November.
        let feb = AeCartridge
            .statutory_calendar(1, &vat(), &configured("2024-02-29"), "2026-01-10")
            .expect("periods");
        assert_eq!(feb[0].end, "2025-02-28");
        assert!(feb.iter().any(|period| period.end == "2026-05-31"));
        assert_eq!(
            AeCartridge.statutory_calendar(1, &vat(), &ConfigurationValues::default(), "2026-05-01"),
            Err(TaxError::NoStatutoryPeriod)
        );
    }

    #[test]
    fn a_finalised_period_is_not_routed_by_version_1() {
        let mut periods = AeCartridge
            .statutory_calendar(1, &vat(), &configured("2026-03-31"), "2026-04-10")
            .expect("periods");
        periods[0].state = CartPeriodState::Finalised;
        let facts = PeriodFacts {
            event: PeriodEvent::Document,
            date: "2026-04-10".to_owned(),
            reference_date: "2026-03-30".to_owned(),
            received_date: None,
            role: CartRole::Output,
            periods,
        };
        assert_eq!(
            AeCartridge.statutory_period_of(1, &vat(), &facts),
            Err(TaxError::NoStatutoryPeriod)
        );
    }
}
