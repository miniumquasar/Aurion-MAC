//! The golden tests of module version 1 (S10), UK-G01 to G06, G14 to G18 of
//! `06_CARTRIDGE_CONTRACT.md`. Each cites its source in `01_RESEARCH.md` section 1.7 or is
//! marked CONSTRUCTED with the rule it derives from. UK-G02, G04 and G05 rest on examples
//! the research has not checked (UK-U21); their expected values are the ones the research
//! prints and the arithmetic reproduces them, which is what is asserted here.

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPriceMode, ConfigurationValues, LineRules, ResolvedRule, TaxFacts,
};
use aurion_money::{Decimal, Money, RoundingMode, currency};

use crate::tax::{compute_tax, determine_tax, rule_needs};

fn gbp(minor: i64) -> Money {
    Money {
        minor,
        currency: currency("GBP").expect("GBP"),
    }
}

/// The rule ids a code needs, so the test can hand back a version of each.
fn rules_of(facts: &TaxFacts) -> Vec<LineRules> {
    let needs = rule_needs(1, facts).expect("needs");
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
                        version_id: format!("uk/1/{id}/V1"),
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
fn lines_of(facts: &TaxFacts) -> Vec<(i64, i64)> {
    let rules = rules_of(facts);
    let treatment = determine_tax(1, facts, &rules).expect("treatment");
    let components = compute_tax(1, &treatment, facts, &rules).expect("computes");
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

#[test]
fn uk_g01_a_gross_of_2_40_at_the_standard_rate_has_vat_of_0_40() {
    // [01 §1.7 #93 para 7.3.1]; example [01 §1.7 #55 para 7.3.1].
    let inclusive = sale(CartPriceMode::Inclusive, &[(240, "uk.s.std")], "line");
    assert_eq!(lines_of(&inclusive), [(200, 40)]);
}

#[test]
fn uk_g02_the_invoice_of_paragraph_16_7_totals_69_78_at_both_rounding_ids() {
    // [01 §1.7 #55 para 16.7]: 6 x 25.20, 4 x 23.60, 6 x 15.55 and delivery 10.00 at 20%
    // (UK-U21: the example rows are unchecked; the arithmetic is exact).
    let lines = [
        (15_120, "uk.s.std"),
        (9_440, "uk.s.std"),
        (9_330, "uk.s.std"),
        (1_000, "uk.s.std"),
    ];
    for rounding in ["line", "document_down"] {
        let result = lines_of(&sale(CartPriceMode::Exclusive, &lines, rounding));
        let taxes: Vec<i64> = result.iter().map(|(_, tax)| *tax).collect();
        assert_eq!(taxes, [3_024, 1_888, 1_866, 200], "{rounding}");
        assert_eq!(result.iter().map(|(base, _)| *base).sum::<i64>(), 34_890);
        assert_eq!(taxes.iter().sum::<i64>(), 6_978);
    }
}

#[test]
fn uk_g03_an_unrounded_line_vat_of_86_76p_is_87p() {
    // [01 §1.7 #93 para 17.5.1]; example [01 §1.7 #55 para 17.5.1]: 433.80 at 20% is 86.76.
    let lines = sale(CartPriceMode::Exclusive, &[(43_380, "uk.s.std")], "line");
    assert_eq!(lines_of(&lines), [(43_380, 8_676)]);
    // 86.76p of tax on a net of 4.338: the tax is 0.8676 pounds = 86.76p, rounded to 87p.
    let tiny = sale(CartPriceMode::Exclusive, &[(434, "uk.s.std")], "line");
    assert_eq!(lines_of(&tiny)[0].1, 87, "86.8p rounds to 87p");
}

#[test]
fn uk_g04_an_inclusive_amount_of_1_80_standard_and_1_20_zero_has_vat_of_0_30() {
    // [01 §1.7 #84 para 3.3.2] (UK-U21).
    let result = lines_of(&sale(
        CartPriceMode::Inclusive,
        &[(180, "uk.s.std"), (120, "uk.s.zero")],
        "line",
    ));
    assert_eq!(result, [(150, 30), (120, 0)]);
}

#[test]
fn uk_g05_a_rate_change_follows_the_tax_point_not_the_posting_date() {
    // [01 §1.7 #55 paras 30.7.3, 30.7.4]; the rate rules themselves are data, so the test
    // checks the tax point the module computes: goods removed 1 April, invoice 10 April (9
    // days later, within 14 days): the invoice date is the tax point, so a rate that rose
    // on 5 April applies; an invoice on 1 April for goods removed 10 April moves the tax
    // point back to 1 April: the old rate.
    let needs = |document: &str, supply: &str| {
        let facts = facts(
            CartDocumentKind::SalesInvoice,
            CartPriceMode::Exclusive,
            ("2030-04-12", Some(document), Some(supply)),
            &[(10_000, "uk.s.std")],
            "line",
        );
        rule_needs(1, &facts).expect("needs").lines[0]
            .reference_date
            .clone()
    };
    assert_eq!(needs("2030-04-10", "2030-04-01"), "2030-04-10");
    assert_eq!(needs("2030-04-01", "2030-04-10"), "2030-04-01");
}

#[test]
fn uk_g06_constructed_two_lines_of_0_08_are_0_04_per_line_and_0_03_at_document_round_down() {
    // CONSTRUCTED from [01 §1.7 #55 paras 17.5, 17.6]: 2 x 8p at 20%.
    let lines = [(8, "uk.s.std"), (8, "uk.s.std")];
    let per_line: i64 = lines_of(&sale(CartPriceMode::Exclusive, &lines, "line"))
        .iter()
        .map(|(_, tax)| *tax)
        .sum();
    assert_eq!(per_line, 4, "1.6p rounds to 2p on each line");
    let document: i64 = lines_of(&sale(CartPriceMode::Exclusive, &lines, "document_down"))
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
    let issues = aurion_cartridge_api::Cartridge::check_configuration(
        &crate::UkCartridge,
        &crate::configuration_schema(),
        &values,
    );
    assert_eq!(issues.len(), 1);
}

#[test]
fn uk_g14_constructed_a_domestic_reverse_charge_sale_has_no_tax() {
    // CONSTRUCTED from [01 §1.7 #64]; the rule is in force from 2021-03-01.
    let result = lines_of(&sale(
        CartPriceMode::Exclusive,
        &[(10_000, "uk.s.drc")],
        "line",
    ));
    assert_eq!(result, [(10_000, 0)]);
}

#[test]
fn uk_g16_constructed_a_vat_invoice_issued_after_the_supply_sets_the_tax_point_and_the_rate() {
    // CONSTRUCTED from [01 §1.7 #57] and [01 §1.7 #55 para 14.2.2(b)]: children and family
    // supply 2026-08-28, VAT invoice 2026-09-05 (8 days, within 14): tax point 2026-09-05,
    // so the 20 percent rate in force from 2026-09-02 applies.
    let facts = facts(
        CartDocumentKind::SalesInvoice,
        CartPriceMode::Exclusive,
        ("2026-09-05", Some("2026-09-05"), Some("2026-08-28")),
        &[(10_000, "uk.s.cat.children")],
        "line",
    );
    let need = &rule_needs(1, &facts).expect("needs").lines[0];
    assert_eq!(need.reference_date, "2026-09-05");
    assert_eq!(lines_of(&facts), [(10_000, 2_000)]);
}

#[test]
fn uk_g17_the_vat_fraction_of_each_rate_is_rate_over_one_plus_rate() {
    // [01 §1.7 #93 para 7.3.1]: 1/21, 2/27, 1/9, 3/23, 7/47, 1/6 at 5, 8, 12.5, 15, 17.5, 20 percent.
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

#[test]
fn uk_g18_half_a_penny_of_vat_rounds_up_at_line_level() {
    // [01 §1.7 #107 VATREC12030]: 0.5p of VAT is 1p. A net of 2.5p at 20 percent.
    let result = lines_of(&sale(CartPriceMode::Exclusive, &[(5, "uk.s.red")], "line"));
    // 5p at 5 percent is 0.25p: under half a penny rounds down.
    assert_eq!(result[0].1, 0);
    let half = lines_of(&sale(CartPriceMode::Exclusive, &[(10, "uk.s.red")], "line"));
    // 10p at 5 percent is exactly 0.5p: rounds up to 1p.
    assert_eq!(half[0].1, 1);
}

#[test]
fn uk_g15_constructed_inclusive_equals_exclusive_for_every_code_and_both_rounding_ids() {
    // INV-S01(uk), CONSTRUCTED from section "Rounding and minor units" (D-56): for every
    // net N, the gross of the exclusive invoice, taken as an inclusive amount, gives the
    // same tax and net.
    for code in ["uk.s.std", "uk.s.red", "uk.s.zero"] {
        for rounding in ["line", "document_down"] {
            for net in 1..=3_000_i64 {
                let exclusive = lines_of(&sale(
                    CartPriceMode::Exclusive,
                    &[(net, code), (net, code)],
                    rounding,
                ));
                let tax: i64 = exclusive.iter().map(|(_, tax)| *tax).sum();
                // The inclusive twin: each line carries its net plus its allocated tax.
                let grosses: Vec<(i64, &str)> = exclusive
                    .iter()
                    .map(|(base, tax)| (base + tax, code))
                    .collect();
                let inclusive = lines_of(&sale(CartPriceMode::Inclusive, &grosses, rounding));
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
