//! The Bangladesh golden cases (S34): BD-G06 to BD-G14 of `06_CARTRIDGE_CONTRACT.md` as
//! `docs/research/BD.md` corrects them, as far as the module decides them. The parts the
//! host decides (postings, the override, reproduction) are checked by the
//! `aurion-cli script s34-bd-*` scripts.
//!
//! Each case names its source (INV-C10): a section-5.7 reference of `01_RESEARCH.md`, or
//! CONSTRUCTED with the rule it derives from. Every expected value is worked by hand from
//! the rules, never produced by the code under test. A case panics when it fails.

use std::panic::{AssertUnwindSafe, catch_unwind};

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPriceMode, CartRole, Cartridge, ComputedComponent, ConfigurationValues, LineRules,
    ResolvedRule, TaxError, TaxFacts, line_fact_key,
};
use aurion_money::{Money, currency};

use crate::{BdCartridge, RULES};

/// One golden case.
#[derive(Clone, Copy)]
pub struct GoldenCase {
    /// The id, `BD-Gnn`.
    pub id: &'static str,
    /// Where the expected value comes from: a `[01 §5.7 …]` reference, or `CONSTRUCTED from`
    /// and the rule it derives from.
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

/// Whether `source` names its origin in the shape INV-C10 requires: a `[01 §5.7 …]`
/// reference, either alone or after `CONSTRUCTED from`.
#[must_use]
pub fn source_is_cited(source: &str) -> bool {
    let reference = source.contains("[01 §5.7 #");
    let shaped = source.starts_with("[01 §5.7 #") || source.starts_with("CONSTRUCTED from ");
    reference && shaped
}

/// Every case, in the order of the outline.
#[must_use]
pub fn cases() -> &'static [GoldenCase] {
    CASES
}

/// Runs every case on every released module version from the one that introduced it.
#[must_use]
pub fn run_all() -> Vec<GoldenResult> {
    let versions = BdCartridge.module_versions().to_vec();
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
                        .or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).to_owned()))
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

/// One document of one line, as the host would hand it over.
#[derive(Clone, Copy)]
struct Doc {
    kind: CartDocumentKind,
    date: &'static str,
    issued: &'static str,
    supplied: Option<&'static str>,
    code: &'static str,
    minor: i64,
    price: CartPriceMode,
    bin: bool,
    facts: &'static [(&'static str, &'static str)],
}

/// A sales invoice of 1,000.00 to a buyer with a BIN.
const SALE: Doc = Doc {
    kind: CartDocumentKind::SalesInvoice,
    date: "2026-10-10",
    issued: "2026-10-10",
    supplied: None,
    code: "bd.s.std",
    minor: 100_000,
    price: CartPriceMode::Exclusive,
    bin: true,
    facts: &[],
};

/// The attestations of a bill that takes credit.
const ATTESTED: &[(&str, &str)] = &[("bd.invoice_complete", "yes"), ("bd.purchase_book", "yes")];

/// A bill of 10,000.00 from a supplier with a BIN, its conditions attested.
const BILL: Doc = Doc {
    kind: CartDocumentKind::PurchaseBill,
    code: "bd.p.std",
    minor: 1_000_000,
    facts: ATTESTED,
    ..SALE
};

fn facts(doc: &Doc) -> TaxFacts {
    TaxFacts {
        kind: doc.kind,
        dates: CartDates {
            date: doc.date.to_owned(),
            document_date: Some(doc.issued.to_owned()),
            supply_date: doc.supplied.map(str::to_owned),
            received_date: None,
            due_date: None,
        },
        party: CartPartyFacts {
            country: Some("BD".to_owned()),
            tax_identifier: doc.bin.then(|| "000000000-0101".to_owned()),
            identifier_state: CartIdentifierState::Unchecked,
            kind: CartPartyKind::Business,
        },
        lines: vec![CartLine {
            amount: Money {
                minor: doc.minor,
                currency: currency("BDT").expect("BDT"),
            },
            tax_code: doc.code.to_owned(),
            original_reference_date: None,
        }],
        price_mode: doc.price,
        configuration: ConfigurationValues(
            doc.facts.iter().map(|(category, value)| (line_fact_key(0, category), (*value).to_owned())).collect(),
        ),
    }
}

/// The newest version of `rule` in the pack: the one in force on the dates of these cases.
fn rule(rule_id: &str) -> ResolvedRule {
    let start = RULES.find(&format!("\"rule_id\": \"{rule_id}\"")).unwrap_or_else(|| panic!("no rule {rule_id}"));
    let block = &RULES[start..start + RULES[start..].find("\n  ]}").expect("its end")];
    let from = block.rfind("\"payload\": ").expect("a payload") + 11;
    ResolvedRule {
        rule_id: rule_id.to_owned(),
        version_id: format!("bd/1/{rule_id}/V1"),
        payload: block[from..=from + block[from..].find('}').expect("its end")].to_owned(),
    }
}

/// The reference date and the components of the document, or the refusal.
fn run(version: u64, doc: &Doc) -> Result<(String, Vec<ComputedComponent>), TaxError> {
    let facts = facts(doc);
    let needs = BdCartridge.rule_needs(version, &facts)?;
    let rules = vec![LineRules {
        rules: needs.lines[0].rule_ids.iter().map(|id| rule(id)).collect(),
    }];
    let treatment = BdCartridge.determine_tax(version, &facts, &rules)?;
    let components = BdCartridge.compute_tax(version, &treatment, &facts, &rules)?;
    Ok((needs.lines[0].reference_date.clone(), components))
}

/// `component base tax` of each component.
fn shown(version: u64, doc: &Doc) -> Vec<String> {
    run(version, doc)
        .expect("accepted")
        .1
        .iter()
        .map(|c| format!("{} {} {}", c.component, c.base.minor, c.tax.minor))
        .collect()
}

fn refused(version: u64, doc: &Doc) -> bool {
    run(version, doc) == Err(TaxError::UnsupportedTreatment)
}

fn standard_both_modes(v: u64) {
    assert_eq!(shown(v, &SALE), ["out.std 100000 15000"]);
    let gross = Doc { minor: 115_000, price: CartPriceMode::Inclusive, ..SALE };
    assert_eq!(shown(v, &gross), ["out.std 100000 15000"]);
}

fn rounding(v: u64) {
    let gross = Doc { minor: 11_500, price: CartPriceMode::Inclusive, ..SALE };
    assert_eq!(shown(v, &gross), ["out.std 10000 1500"]);
    // Half a paisa goes up: 5% of 0.10 is 0.005.
    assert_eq!(shown(v, &Doc { code: "bd.s.red.5", minor: 10, ..SALE }), ["out.red.5 10 1"]);
    // INV-S01 over whole rounding cycles: the gross of an exclusive amount, entered as an
    // inclusive price, gives the same tax.
    for code in ["bd.s.std", "bd.s.red.5", "bd.s.red.7_5", "bd.s.red.10", "bd.s.zero", "bd.s.ex"] {
        for net in 1..=2_000 {
            let exclusive = Doc { minor: net, code, ..SALE };
            let tax = run(v, &exclusive).expect("accepted").1[0].tax.minor;
            let inclusive = Doc { minor: net + tax, price: CartPriceMode::Inclusive, ..exclusive };
            let back = &run(v, &inclusive).expect("accepted").1[0];
            assert_eq!((back.base.minor, back.tax.minor), (net, tax), "{code} {net}");
        }
    }
}

fn zero_and_exempt(v: u64) {
    let export = Doc { code: "bd.s.zero", minor: 1_000_000, ..SALE };
    assert_eq!(shown(v, &export), ["out.zero 1000000 0"]);
    assert_eq!(shown(v, &Doc { code: "bd.s.ex", ..export }), ["out.ex 1000000 0"]);
}

fn tax_point(v: u64) {
    let late = Doc { date: "2026-11-02", issued: "2026-11-02", supplied: Some("2026-10-30"), ..SALE };
    assert_eq!(run(v, &late).expect("accepted").0, "2026-10-30");
    // A supply after the invoice does not move the tax point.
    let early = Doc { supplied: Some("2026-11-05"), ..late };
    assert_eq!(run(v, &early).expect("accepted").0, "2026-11-02");
}

fn recoverable(v: u64) {
    let (_, components) = run(v, &BILL).expect("accepted");
    assert_eq!(shown(v, &BILL), ["in.std 1000000 150000"]);
    assert_eq!(components[0].role, CartRole::InputRecoverable);
    assert_eq!(shown(v, &Doc { code: "bd.p.red.7_5", ..BILL }), ["in.red.7_5 1000000 75000"]);
    // The window: the purchase period and six more (October to April).
    let booked = Doc { issued: "2026-10-05", date: "2027-04-30", ..BILL };
    assert_eq!(shown(v, &booked), ["in.std 1000000 150000"]);
    assert!(refused(v, &Doc { date: "2027-05-01", ..booked }));
    // Before the first return period there is nothing to claim it in.
    assert_eq!(run(v, &Doc { issued: "2026-06-30", ..BILL }), Err(TaxError::NoStatutoryPeriod));
}

fn missing_condition(v: u64) {
    let absent = Doc { facts: &[("bd.invoice_complete", "no"), ("bd.purchase_book", "yes")], ..BILL };
    assert!(refused(v, &absent));
    assert!(refused(v, &Doc { bin: false, ..BILL }));
    assert!(refused(v, &Doc { facts: &[("bd.invoice_complete", "yes")], ..BILL }));
    let blocked = Doc { code: "bd.p.blk", facts: &[], ..absent };
    let (_, components) = run(v, &blocked).expect("accepted");
    assert_eq!((components[0].role, components[0].tax.minor, &components[0].account_role), (CartRole::InputIrrecoverable, 150_000, &None));
}

fn bank_channel(v: u64) {
    let at = Doc { minor: 10_000_000, ..BILL };
    assert_eq!(shown(v, &at), ["in.std 10000000 1500000"]);
    let above = Doc { minor: 10_000_001, ..BILL };
    assert!(refused(v, &above));
    // Measured without VAT: the same limit on a price with tax.
    let gross = Doc { minor: 11_500_000, price: CartPriceMode::Inclusive, ..BILL };
    assert_eq!(shown(v, &gross), ["in.std 10000000 1500000"]);
    assert!(refused(v, &Doc { minor: 11_500_001, ..gross }));
    for (answer, accepted) in [("yes", true), ("same_owner", true), ("no", false)] {
        let facts: &[(&str, &str)] = match answer {
            "yes" => &[("bd.invoice_complete", "yes"), ("bd.purchase_book", "yes"), ("bd.bank_paid", "yes")],
            "same_owner" => &[("bd.invoice_complete", "yes"), ("bd.purchase_book", "yes"), ("bd.bank_paid", "same_owner")],
            _ => &[("bd.invoice_complete", "yes"), ("bd.purchase_book", "yes"), ("bd.bank_paid", "no")],
        };
        assert_eq!(run(v, &Doc { facts, ..above }).is_ok(), accepted, "{answer}");
    }
}

fn no_credit(v: u64) {
    let bill = Doc { code: "bd.p.nc", facts: &[], ..BILL };
    assert_eq!(shown(v, &bill), ["in.nc 1000000 150000"]);
    assert_eq!(run(v, &bill).expect("accepted").1[0].role, CartRole::InputIrrecoverable);
}

fn credit_note_recipient(v: u64) {
    // 15% of 33,333.33 is 5,000.00; of 33,333.40 it is 5,000.01.
    let note = Doc { kind: CartDocumentKind::SalesCreditNote, minor: 3_333_333, bin: false, ..SALE };
    assert_eq!(shown(v, &note), ["out.std -3333333 -500000"]);
    let above = Doc { minor: 3_333_340, ..note };
    assert!(refused(v, &above));
    assert!(run(v, &Doc { bin: true, ..above }).is_ok());
    assert!(run(v, &Doc { facts: &[("bd.no_bin", "yes")], ..above }).is_ok());
    // An invoice above Tk 25,000 of supply value asks the same.
    let invoice = Doc { minor: 2_500_000, bin: false, ..SALE };
    assert!(run(v, &invoice).is_ok());
    let larger = Doc { minor: 2_500_001, ..invoice };
    assert!(refused(v, &larger));
    assert!(run(v, &Doc { facts: &[("bd.no_bin", "yes")], ..larger }).is_ok());
}

static CASES: &[GoldenCase] = &[
    GoldenCase { id: "BD-G06", source: "CONSTRUCTED from [01 §5.7 #19] s.15(3), s.2(29)", introduced: 1, run: standard_both_modes },
    GoldenCase { id: "BD-G07", source: "CONSTRUCTED from [01 §5.7 #19] s.2(29) and decision D1 (paisa, half up)", introduced: 1, run: rounding },
    GoldenCase { id: "BD-G08", source: "CONSTRUCTED from [01 §5.7 #19] s.21(1), s.26", introduced: 1, run: zero_and_exempt },
    GoldenCase { id: "BD-G09", source: "CONSTRUCTED from [01 §5.7 #19] s.33(1)", introduced: 1, run: tax_point },
    GoldenCase { id: "BD-G10", source: "CONSTRUCTED from [01 §5.7 #19] s.46(1)(ga)", introduced: 1, run: recoverable },
    GoldenCase { id: "BD-G11", source: "CONSTRUCTED from [01 §5.7 #19] s.46(1)(cha)", introduced: 1, run: missing_condition },
    GoldenCase { id: "BD-G12", source: "CONSTRUCTED from [01 §5.7 #19] s.46(1)(ka), s.32(1)", introduced: 1, run: bank_channel },
    GoldenCase { id: "BD-G13", source: "CONSTRUCTED from [01 §5.7 #19] s.46(1)(tha), (jha)", introduced: 1, run: no_credit },
    GoldenCase { id: "BD-G14", source: "CONSTRUCTED from [01 §5.7 #19] s.52(1)(cha) and [01 §5.7 #22] r.40(1)(c)(iv)", introduced: 1, run: credit_note_recipient },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_golden_case_passes_and_cites_its_source() {
        let failed: Vec<GoldenResult> = run_all().into_iter().filter(|result| !result.passed).collect();
        assert!(failed.is_empty(), "{failed:?}");
        assert!(cases().iter().all(|case| source_is_cited(case.source)));
    }
}
