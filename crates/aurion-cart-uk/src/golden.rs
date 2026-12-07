//! The UK golden cases (S10 onward): UK-G01 to G06 and G14 to G18 of `06_CARTRIDGE_CONTRACT.md`.
//!
//! Each case names its source (INV-C10): a section-1 reference of `01_RESEARCH.md`, or
//! CONSTRUCTED with the rule it derives from. UK-G02, G04 and G05 rest on examples the
//! research has not checked (UK-U21); their expected values are the ones the research prints
//! and the arithmetic reproduces them, which is what is asserted here.
//!
//! The cases are data, not `#[test]` functions, so that the conformance kit can run them: each
//! runs through the cartridge's own version dispatch on the module version it is given, and
//! `conformance-uk` runs every case on every released module version from the one that
//! introduced it (cumulative conformance, D-82). A case panics when it fails; [`run_all`] turns
//! the panic into a result. The module does no input or output.

use std::panic::{AssertUnwindSafe, catch_unwind};

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPriceMode, Cartridge, ConfigurationValues, LineRules, ResolvedRule, TaxFacts,
};
use aurion_money::{Decimal, Money, RoundingMode, currency};

use crate::UkCartridge;

/// One golden case.
#[derive(Clone, Copy)]
pub struct GoldenCase {
    /// The id, `UK-Gnn`.
    pub id: &'static str,
    /// Where the expected value comes from: a `[01 §…]` reference, or `CONSTRUCTED` and the
    /// rule it derives from.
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

/// Whether `source` names its origin in the shape INV-C10 requires: a `[01 §1.…]` reference,
/// either alone or after `CONSTRUCTED from`.
#[must_use]
pub fn source_is_cited(source: &str) -> bool {
    let reference = source.contains("[01 §1.");
    let shaped = source.starts_with("[01 §1.") || source.starts_with("CONSTRUCTED from ");
    reference && shaped
}

/// Every case, in the order of the outline.
#[must_use]
pub fn cases() -> &'static [GoldenCase] {
    CASES
}

/// Runs every case on every released module version from the one that introduced it, and returns
/// one result per run. The latest version therefore runs every case of every earlier one.
#[must_use]
pub fn run_all() -> Vec<GoldenResult> {
    let versions = UkCartridge.module_versions().to_vec();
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

fn gbp(minor: i64) -> Money {
    Money {
        minor,
        currency: currency("GBP").expect("GBP"),
    }
}

fn needs_of(version: u64, facts: &TaxFacts) -> aurion_cartridge_api::RuleNeeds {
    UkCartridge.rule_needs(version, facts).expect("needs")
}

/// The rule ids a code needs, so the case can hand back a version of each.
fn rules_of(version: u64, facts: &TaxFacts) -> Vec<LineRules> {
    let needs = needs_of(version, facts);
    needs
        .lines
        .iter()
        .map(|need| LineRules {
            rules: need
                .rule_ids
                .iter()
                .map(|id| {
                    let rate = match id.as_str() {
                        "uk.vat.rate.standard" => "0.20",
                        "uk.vat.rate.reduced" => "0.05",
                        "uk.vat.rate.zero" => "0.00",
                        "uk.vat.rate.children_family" => {
                            if need.reference_date.as_str() >= "2026-09-02" {
                                "0.20"
                            } else {
                                "0.05"
                            }
                        }
                        _ => "0",
                    };
                    ResolvedRule {
                        rule_id: id.clone(),
                        version_id: format!("uk/{version}/{id}/V1"),
                        payload: format!(r#"{{"rate":"{rate}","in_force":true}}"#),
                    }
                })
                .collect(),
        })
        .collect()
}

fn facts(
    kind: CartDocumentKind,
    mode: CartPriceMode,
    dates: (&str, Option<&str>, Option<&str>),
    lines: &[(i64, &str)],
    rounding: &str,
) -> TaxFacts {
    let mut configuration = ConfigurationValues::default();
    configuration
        .0
        .insert("vat.rounding".to_owned(), rounding.to_owned());
    TaxFacts {
        kind,
        dates: CartDates {
            date: dates.0.to_owned(),
            document_date: dates.1.map(str::to_owned),
            supply_date: dates.2.map(str::to_owned),
            received_date: None,
            due_date: None,
        },
        party: CartPartyFacts {
            country: None,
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
        price_mode: mode,
        configuration,
    }
}

/// `(base, tax)` of each line's first component.
fn lines_of(version: u64, facts: &TaxFacts) -> Vec<(i64, i64)> {
    let rules = rules_of(version, facts);
    let treatment = UkCartridge
        .determine_tax(version, facts, &rules)
        .expect("treatment");
    let components = UkCartridge
        .compute_tax(version, &treatment, facts, &rules)
        .expect("computes");
    (0..facts.lines.len())
        .map(|line| {
            let first = components
                .iter()
                .find(|component| component.line == line)
                .expect("a component");
            (first.base.minor, first.tax.minor)
        })
        .collect()
}

fn sale(mode: CartPriceMode, lines: &[(i64, &str)], rounding: &str) -> TaxFacts {
    facts(
        CartDocumentKind::SalesInvoice,
        mode,
        ("2030-08-01", None, None),
        lines,
        rounding,
    )
}

fn uk_g01(version: u64) {
    // A gross of 2.40 at the standard rate has VAT of 0.40.
    let inclusive = sale(CartPriceMode::Inclusive, &[(240, "uk.s.std")], "line");
    assert_eq!(lines_of(version, &inclusive), [(200, 40)]);
}

fn uk_g02(version: u64) {
    // The invoice of paragraph 16.7 totals 69.78 at both rounding ids: 6 x 25.20, 4 x 23.60,
    // 6 x 15.55 and delivery 10.00 at 20% (UK-U21: the example rows are unchecked; the
    // arithmetic is exact).
    let lines = [
        (15_120, "uk.s.std"),
        (9_440, "uk.s.std"),
        (9_330, "uk.s.std"),
        (1_000, "uk.s.std"),
    ];
    for rounding in ["line", "document_down"] {
        let result = lines_of(version, &sale(CartPriceMode::Exclusive, &lines, rounding));
        let taxes: Vec<i64> = result.iter().map(|(_, tax)| *tax).collect();
        assert_eq!(taxes, [3_024, 1_888, 1_866, 200], "{rounding}");
        assert_eq!(result.iter().map(|(base, _)| *base).sum::<i64>(), 34_890);
        assert_eq!(taxes.iter().sum::<i64>(), 6_978);
    }
}

fn uk_g03(version: u64) {
    // An unrounded line VAT of 86.76p is 87p: 433.80 at 20% is 86.76.
    let lines = sale(CartPriceMode::Exclusive, &[(43_380, "uk.s.std")], "line");
    assert_eq!(lines_of(version, &lines), [(43_380, 8_676)]);
    // 86.76p of tax on a net of 4.338: the tax is 0.8676 pounds = 86.76p, rounded to 87p.
    let tiny = sale(CartPriceMode::Exclusive, &[(434, "uk.s.std")], "line");
    assert_eq!(lines_of(version, &tiny)[0].1, 87, "86.8p rounds to 87p");
}

fn uk_g04(version: u64) {
    // An inclusive amount of 1.80 standard and 1.20 zero has VAT of 0.30 (UK-U21).
    let result = lines_of(
        version,
        &sale(
            CartPriceMode::Inclusive,
            &[(180, "uk.s.std"), (120, "uk.s.zero")],
            "line",
        ),
    );
    assert_eq!(result, [(150, 30), (120, 0)]);
}

fn uk_g05(version: u64) {
    // A rate change follows the tax point, not the posting date. The rate rules themselves are
    // data, so the case checks the tax point the module computes: goods removed 1 April, invoice
    // 10 April (9 days later, within 14 days): the invoice date is the tax point, so a rate that
    // rose on 5 April applies; an invoice on 1 April for goods removed 10 April moves the tax
    // point back to 1 April: the old rate.
    let needs = |document: &str, supply: &str| {
        let facts = facts(
            CartDocumentKind::SalesInvoice,
            CartPriceMode::Exclusive,
            ("2030-04-12", Some(document), Some(supply)),
            &[(10_000, "uk.s.std")],
            "line",
        );
        needs_of(version, &facts).lines[0].reference_date.clone()
    };
    assert_eq!(needs("2030-04-10", "2030-04-01"), "2030-04-10");
    assert_eq!(needs("2030-04-01", "2030-04-10"), "2030-04-01");
}

fn uk_g06(version: u64) {
    // Two lines of 0.08 are 0.04 per line and 0.03 at document round-down: 2 x 8p at 20%.
    let lines = [(8, "uk.s.std"), (8, "uk.s.std")];
    let per_line: i64 = lines_of(version, &sale(CartPriceMode::Exclusive, &lines, "line"))
        .iter()
        .map(|(_, tax)| *tax)
        .sum();
    assert_eq!(per_line, 4, "1.6p rounds to 2p on each line");
    let document: i64 = lines_of(
        version,
        &sale(CartPriceMode::Exclusive, &lines, "document_down"),
    )
    .iter()
    .map(|(_, tax)| *tax)
    .sum();
    assert_eq!(document, 3, "3.2p rounds down once");
    // A retailer cannot choose document round-down.
    let mut values = ConfigurationValues::default();
    values
        .0
        .insert("vat.retailer".to_owned(), "true".to_owned());
    values
        .0
        .insert("vat.rounding".to_owned(), "document_down".to_owned());
    let issues =
        Cartridge::check_configuration(&UkCartridge, &crate::configuration_schema(), &values);
    assert_eq!(issues.len(), 1);
}

fn uk_g14(version: u64) {
    // A domestic reverse-charge sale has no tax; the rule is in force from 2021-03-01.
    let result = lines_of(
        version,
        &sale(CartPriceMode::Exclusive, &[(10_000, "uk.s.drc")], "line"),
    );
    assert_eq!(result, [(10_000, 0)]);
}

fn uk_g15(version: u64) {
    // INV-S01(uk): for every net N, the gross of the exclusive invoice, taken as an inclusive
    // amount, gives the same tax and net.
    for code in ["uk.s.std", "uk.s.red", "uk.s.zero"] {
        for rounding in ["line", "document_down"] {
            for net in 1..=3_000_i64 {
                let exclusive = lines_of(
                    version,
                    &sale(
                        CartPriceMode::Exclusive,
                        &[(net, code), (net, code)],
                        rounding,
                    ),
                );
                let tax: i64 = exclusive.iter().map(|(_, tax)| *tax).sum();
                // The inclusive twin: each line carries its net plus its allocated tax.
                let grosses: Vec<(i64, &str)> = exclusive
                    .iter()
                    .map(|(base, tax)| (base + tax, code))
                    .collect();
                let inclusive =
                    lines_of(version, &sale(CartPriceMode::Inclusive, &grosses, rounding));
                let again: i64 = inclusive.iter().map(|(_, tax)| *tax).sum();
                assert_eq!(again, tax, "{code} {rounding} N={net}");
                assert_eq!(
                    inclusive.iter().map(|(base, _)| *base).sum::<i64>(),
                    2 * net,
                    "{code} {rounding} N={net}"
                );
            }
        }
    }
}

fn uk_g16(version: u64) {
    // Children and family supply 2026-08-28, VAT invoice 2026-09-05 (8 days, within 14): tax
    // point 2026-09-05, so the 20 percent rate in force from 2026-09-02 applies.
    let facts = facts(
        CartDocumentKind::SalesInvoice,
        CartPriceMode::Exclusive,
        ("2026-09-05", Some("2026-09-05"), Some("2026-08-28")),
        &[(10_000, "uk.s.cat.children")],
        "line",
    );
    let need = needs_of(version, &facts).lines[0].clone();
    assert_eq!(need.reference_date, "2026-09-05");
    assert_eq!(lines_of(version, &facts), [(10_000, 2_000)]);
}

fn uk_g17(_version: u64) {
    // The VAT fraction of each rate is rate over one plus rate: 1/21, 2/27, 1/9, 3/23, 7/47,
    // 1/6 at 5, 8, 12.5, 15, 17.5, 20 percent. The fraction is the kernel's arithmetic, not a
    // module's, so it does not vary with the module version.
    let fractions = [
        ("0.05", 1, 21),
        ("0.08", 2, 27),
        ("0.125", 1, 9),
        ("0.15", 3, 23),
        ("0.175", 7, 47),
        ("0.20", 1, 6),
    ];
    for (rate, numerator, denominator) in fractions {
        let rate: Decimal = rate.parse().expect("a rate");
        // A gross of exactly `denominator` x 100 pence carries `numerator` x 100 pence of VAT.
        let gross = i64::from(denominator) * 100;
        let tax = aurion_cartridge_api::tax::tax_of(
            gross,
            rate,
            RoundingMode::HalfUp,
            CartPriceMode::Inclusive,
        )
        .expect("tax");
        assert_eq!(tax, i64::from(numerator) * 100, "{rate}");
    }
}

fn uk_g18(version: u64) {
    // Half a penny of VAT rounds up at line level: 0.5p of VAT is 1p.
    let result = lines_of(
        version,
        &sale(CartPriceMode::Exclusive, &[(5, "uk.s.red")], "line"),
    );
    // 5p at 5 percent is 0.25p: under half a penny rounds down.
    assert_eq!(result[0].1, 0);
    let half = lines_of(
        version,
        &sale(CartPriceMode::Exclusive, &[(10, "uk.s.red")], "line"),
    );
    // 10p at 5 percent is exactly 0.5p: rounds up to 1p.
    assert_eq!(half[0].1, 1);
}

const CASES: &[GoldenCase] = &[
    GoldenCase {
        id: "UK-G01",
        source: "[01 §1.7 #93 para 7.3.1]; example [01 §1.7 #55 para 7.3.1]",
        introduced: 1,
        run: uk_g01,
    },
    GoldenCase {
        id: "UK-G02",
        source: "[01 §1.7 #55 para 16.7] (UK-U21: example rows unchecked)",
        introduced: 1,
        run: uk_g02,
    },
    GoldenCase {
        id: "UK-G03",
        source: "[01 §1.7 #93 para 17.5.1]; example [01 §1.7 #55 para 17.5.1]",
        introduced: 1,
        run: uk_g03,
    },
    GoldenCase {
        id: "UK-G04",
        source: "[01 §1.7 #84 para 3.3.2] (UK-U21)",
        introduced: 1,
        run: uk_g04,
    },
    GoldenCase {
        id: "UK-G05",
        source: "[01 §1.7 #55 paras 30.7.3, 30.7.4]",
        introduced: 1,
        run: uk_g05,
    },
    GoldenCase {
        id: "UK-G06",
        source: "CONSTRUCTED from [01 §1.7 #55 paras 17.5, 17.6]",
        introduced: 1,
        run: uk_g06,
    },
    GoldenCase {
        id: "UK-G14",
        source: "CONSTRUCTED from [01 §1.7 #64]",
        introduced: 1,
        run: uk_g14,
    },
    GoldenCase {
        id: "UK-G15",
        source: "CONSTRUCTED from D-56 and [01 §1.7 #55 paras 17.5, 17.6]",
        introduced: 1,
        run: uk_g15,
    },
    GoldenCase {
        id: "UK-G16",
        source: "CONSTRUCTED from [01 §1.7 #57] and [01 §1.7 #55 para 14.2.2(b)]",
        introduced: 1,
        run: uk_g16,
    },
    GoldenCase {
        id: "UK-G17",
        source: "[01 §1.7 #93 para 7.3.1]",
        introduced: 1,
        run: uk_g17,
    },
    GoldenCase {
        id: "UK-G18",
        source: "[01 §1.7 #107 VATREC12030]",
        introduced: 1,
        run: uk_g18,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_case_passes_on_every_released_module_version_from_its_introduction() {
        let results = run_all();
        let versions = UkCartridge.module_versions().len();
        assert_eq!(results.len(), CASES.len() * versions);
        let failed: Vec<_> = results.iter().filter(|r| !r.passed).collect();
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    fn the_latest_module_version_runs_every_case_of_every_earlier_one() {
        let latest = *UkCartridge
            .module_versions()
            .iter()
            .max()
            .expect("a version");
        let ran: Vec<&str> = run_all()
            .iter()
            .filter(|r| r.module_version == latest)
            .map(|r| r.id)
            .collect();
        let all: Vec<&str> = CASES.iter().map(|c| c.id).collect();
        assert_eq!(ran, all);
    }

    #[test]
    fn every_case_cites_a_research_source_and_the_ids_are_unique_and_in_order() {
        for case in CASES {
            assert!(source_is_cited(case.source), "{}: {}", case.id, case.source);
        }
        let mut ids: Vec<&str> = CASES.iter().map(|c| c.id).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "an id is repeated");
        ids.sort_by_key(|id| id[4..].parse::<u32>().unwrap_or(0));
        assert_eq!(
            ids,
            CASES.iter().map(|c| c.id).collect::<Vec<_>>(),
            "cases are listed in id order"
        );
    }

    #[test]
    fn the_source_shape_refuses_an_uncited_case() {
        assert!(!source_is_cited(""));
        assert!(!source_is_cited("CONSTRUCTED"));
        assert!(!source_is_cited("CONSTRUCTED from memory"));
        assert!(!source_is_cited("see the research"));
        assert!(source_is_cited("[01 §1.7 #93 para 7.3.1]"));
        assert!(source_is_cited("CONSTRUCTED from [01 §1.7 #64]"));
    }

    #[test]
    fn a_failing_case_is_reported_not_propagated() {
        fn bad(_: u64) {
            assert_eq!(1, 2, "deliberate");
        }
        let case = GoldenCase {
            id: "UK-X",
            source: "[01 §1.7 #1]",
            introduced: 1,
            run: bad,
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| (case.run)(1)));
        assert!(outcome.is_err());
    }
}
