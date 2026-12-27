//! The United States golden cases of documents (S28): US-G01 to US-G13, G16 and G17 of
//! `06_CARTRIDGE_CONTRACT.md`, as far as the module decides them. The parts the host decides
//! (postings, reference-date overrides, reproduction of a stored document) are checked by the
//! `aurion-cli script s28-us-*` scripts.
//!
//! Each case names its source (INV-C10): a section-2.7 reference of `01_RESEARCH.md`, or
//! CONSTRUCTED with the rule it derives from. The rates are written here: the cases are
//! worked at the rates the outline states, which for Ennis is not the current one. Every
//! expected value is worked by hand, never produced by the code under test.

use std::panic::{AssertUnwindSafe, catch_unwind};

use aurion_cartridge_api::tax::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPriceMode,
};
use aurion_cartridge_api::{
    Cartridge, ComputedComponent, ConfigurationValues, LineRules, ResolvedRule, TaxError, TaxFacts,
    line_fact_key,
};
use aurion_money::{Money, currency};

use crate::TX;

const AUSTIN: &str = "austin=2227016+3227999";
const NAVARRO: &str = "store=4175009";
const BANDERA: &str = "store=4010008";

/// The rates the cases are worked at, by rule id.
const RATES: [(&str, &str); 12] = [
    ("ustx.rate.state", "0.0625"),
    ("ustx.rate.local.2227016", "0.01"),
    ("ustx.rate.local.3227999", "0.01"),
    ("ustx.rate.local.4175009", "0.005"),
    ("ustx.rate.local.2070032", "0.015"),
    ("ustx.rate.local.2070014", "0.02"),
    ("ustx.rate.local.4010008", "0.005"),
    ("ustx.rate.local.2010017", "0.015"),
    ("ustx.rate.local.5000001", "0.015"),
    ("ustx.rate.local.5000002", "0.015"),
    ("ustx.rate.local.2000001", "0.015"),
    ("ustx.rate.single_local", "0.0175"),
];

/// A document of the cases: every line has the same place.
#[derive(Clone, Copy)]
struct Doc {
    lines: &'static [(&'static str, i64)],
    kind: CartDocumentKind,
    price: CartPriceMode,
    date: &'static str,
    /// The registration rows; empty for a vault with none.
    registered: &'static str,
    outlet: &'static str,
    dest: &'static str,
    attest: &'static str,
}

const SALE: Doc = Doc {
    lines: &[("ustx.s.origin", 25_000)],
    kind: CartDocumentKind::SalesInvoice,
    price: CartPriceMode::Exclusive,
    date: "2026-11-15",
    registered: "TX 2026-10-01 open monthly by_place austin=2227016+3227999 store=4175009 hill=4010008 big=2000001+5000001",
    outlet: "austin",
    dest: "",
    attest: "",
};

fn bill(lines: &'static [(&'static str, i64)]) -> Doc {
    Doc { lines, kind: CartDocumentKind::PurchaseBill, outlet: "", dest: "TX 2227016 3227999", ..SALE }
}

fn facts(doc: &Doc) -> TaxFacts {
    let mut configuration = ConfigurationValues::default();
    if !doc.registered.is_empty() {
        configuration.0.insert("us.sales.registrations".to_owned(), doc.registered.to_owned());
    }
    let currency = currency("USD").expect("USD is in the table");
    let lines = doc
        .lines
        .iter()
        .enumerate()
        .map(|(index, (code, minor))| {
            for (category, value) in [("us.sales.outlet", doc.outlet), ("us.sales.dest", doc.dest), ("us.sales.attest", doc.attest)] {
                if !value.is_empty() {
                    configuration.0.insert(line_fact_key(index, category), value.to_owned());
                }
            }
            CartLine {
                amount: Money { minor: *minor, currency },
                tax_code: (*code).to_owned(),
                original_reference_date: doc.kind.is_credit_note().then(|| "2026-11-02".to_owned()),
            }
        })
        .collect();
    TaxFacts {
        kind: doc.kind,
        dates: CartDates {
            date: doc.date.to_owned(),
            document_date: None,
            supply_date: None,
            received_date: None,
            due_date: None,
        },
        party: CartPartyFacts {
            country: Some("US".to_owned()),
            tax_identifier: None,
            identifier_state: CartIdentifierState::Unchecked,
            kind: CartPartyKind::Business,
        },
        lines,
        price_mode: doc.price,
        configuration,
    }
}

/// The document's components, with the facts and rules they came from.
fn run(version: u64, doc: &Doc) -> Result<(TaxFacts, Vec<LineRules>, Vec<ComputedComponent>), TaxError> {
    let facts = facts(doc);
    let needs = TX.rule_needs(version, &facts)?;
    let rules: Vec<LineRules> = needs
        .lines
        .iter()
        .map(|need| LineRules {
            rules: need
                .rule_ids
                .iter()
                .filter_map(|id| {
                    let payload = if id == "ustx.cap.local" {
                        r#"{"cap":"0.02"}"#.to_owned()
                    } else {
                        let rate = RATES.iter().find(|entry| entry.0 == id)?.1;
                        format!(r#"{{"rate":"{rate}"}}"#)
                    };
                    Some(ResolvedRule { rule_id: id.clone(), version_id: format!("v:{id}"), payload })
                })
                .collect(),
        })
        .collect();
    let treatment = TX.determine_tax(version, &facts, &rules)?;
    let components = TX.compute_tax(version, &treatment, &facts, &rules)?;
    Ok((facts, rules, components))
}

/// `line name id base tax` of each component.
fn shown(version: u64, doc: &Doc) -> Vec<String> {
    let (_, _, components) = run(version, doc).expect("the document is accepted");
    components
        .iter()
        .map(|c| format!("{} {} {} {} {}", c.line, c.component, c.component_id, c.base.minor, c.tax.minor))
        .collect()
}

fn refused(version: u64, doc: &Doc) -> bool {
    run(version, doc).is_err()
}

fn origin(v: u64) {
    assert_eq!(
        shown(v, &SALE),
        ["0 st.sales 0 25000 1563", "0 lc.sales 2227016 25000 250", "0 lc.sales 3227999 25000 250"]
    );
}

fn inclusive(v: u64) {
    let sale = Doc { lines: &[("ustx.s.origin", 2_000)], price: CartPriceMode::Inclusive, attest: "tax_included", ..SALE };
    let (_, _, components) = run(v, &sale).expect("accepted");
    assert!(components.iter().all(|c| c.base.minor == 1_848));
    assert_eq!(components.iter().map(|c| c.tax.minor).sum::<i64>(), 152);
    assert!(refused(v, &Doc { attest: "", ..sale }), "no written statement");
}

fn delivery(v: u64) {
    let sale = Doc { lines: &[("ustx.s.origin", 50_000), ("ustx.s.delivery", 5_000)], ..SALE };
    assert_eq!(
        shown(v, &sale),
        [
            "0 st.sales 0 50000 3125",
            "0 lc.sales 2227016 50000 500",
            "0 lc.sales 3227999 50000 500",
            "1 st.sales 0 5000 313",
            "1 lc.sales 2227016 5000 50",
            "1 lc.sales 3227999 5000 50",
        ]
    );
    assert!(refused(v, &Doc { lines: &[("ustx.s.delivery", 5_000)], ..SALE }), "delivery of nothing");
    let mixed = Doc { lines: &[("ustx.s.origin", 100), ("ustx.s.cert", 100), ("ustx.s.delivery", 10)], attest: "certificate", ..SALE };
    assert!(refused(v, &mixed), "delivery of taxable and exempt items");
}

fn cent(v: u64) {
    let sale = Doc { lines: &[("ustx.s.origin", 29_999)], ..SALE };
    let (_, _, components) = run(v, &sale).expect("accepted");
    assert_eq!(components.iter().map(|c| c.tax.minor).sum::<i64>(), 2_475);
    let note = Doc { lines: &[("ustx.s.origin", 10_000)], kind: CartDocumentKind::SalesCreditNote, ..SALE };
    assert_eq!(
        shown(v, &note),
        ["0 st.sales 0 -10000 -625", "0 lc.sales 2227016 -10000 -100", "0 lc.sales 3227999 -10000 -100"]
    );
}

fn split_to_ennis(v: u64) {
    let sale = Doc { lines: &[("ustx.s.split", 10_000)], registered: "TX 2026-10-01 open monthly by_place store=4175009", outlet: "store", dest: "TX 2070032", ..SALE };
    assert_eq!(
        shown(v, &sale),
        ["0 st.sales 0 10000 625", "0 lc.use 2070032 10000 150", "0 lc.sales 4175009 10000 50"]
    );
    assert!(NAVARRO.ends_with("4175009"));
}

fn split_over_the_cap(v: u64) {
    let sale = Doc { lines: &[("ustx.s.split", 10_000)], outlet: "store", dest: "TX 2070014", ..SALE };
    assert_eq!(shown(v, &sale), ["0 st.sales 0 10000 625", "0 lc.sales 4175009 10000 50"]);
}

fn split_to_bandera(v: u64) {
    let sale = Doc { lines: &[("ustx.s.split", 10_000)], outlet: "hill", dest: "TX 2010017", ..SALE };
    assert_eq!(
        shown(v, &sale),
        ["0 st.sales 0 10000 625", "0 lc.use 2010017 10000 150", "0 lc.sales 4010008 10000 50"]
    );
    assert!(BANDERA.ends_with("4010008"));
}

fn shipped_into_texas(v: u64) {
    let sale = Doc { lines: &[("ustx.s.inbound", 10_000)], outlet: "", dest: "TX 2227016 3227999", ..SALE };
    assert_eq!(
        shown(v, &sale),
        ["0 st.use 0 10000 625", "0 lc.use 2227016 10000 100", "0 lc.use 3227999 10000 100"]
    );
    assert!(refused(v, &Doc { dest: "", ..sale }), "no destination");
    // Two special purpose districts and room for one: their dates would decide (D10).
    assert!(refused(v, &Doc { dest: "TX 5000001 5000002", ..sale }));
}

fn use_local(v: u64) {
    let doc = bill(&[("ustx.p.use_local", 20_000)]);
    assert_eq!(
        shown(v, &doc),
        [
            "0 st.sales 0 20000 1250",
            "0 lc.use.self 2227016 20000 200",
            "0 lc.use.self 3227999 20000 200",
            "0 lc.use.self 12227016 20000 200",
            "0 lc.use.self 13227999 20000 200",
        ]
    );
}

fn remote(v: u64) {
    let sale = Doc {
        lines: &[("ustx.s.remote", 10_000)],
        date: "2026-12-31",
        registered: "TX 2026-10-01 open quarterly single_local",
        outlet: "",
        ..SALE
    };
    assert_eq!(shown(v, &sale), ["0 st.use 0 10000 625", "0 lc.use.single 1777779 10000 175"]);
    assert!(refused(v, &Doc { registered: SALE.registered, ..sale }), "no election");
}

fn own_use(v: u64) {
    let doc = bill(&[("ustx.p.use", 100_000)]);
    let (_, _, components) = run(v, &doc).expect("accepted");
    let owed: Vec<i64> = components.iter().filter(|c| c.account_role.is_some()).map(|c| c.tax.minor).collect();
    assert_eq!(owed, [6_250, 1_000, 1_000]);
    assert_eq!(components.len(), 6);
}

fn charged(v: u64) {
    let doc = bill(&[("ustx.p.charged", 50_000)]);
    assert_eq!(
        shown(v, &doc),
        ["0 st.sales 0 50000 3125", "0 lc.sales 2227016 50000 500", "0 lc.sales 3227999 50000 500"]
    );
    for code in ["us.p.cert", "us.p.at_cost"] {
        let none = Doc { lines: if code == "us.p.cert" { &[("us.p.cert", 100)] } else { &[("us.p.at_cost", 100)] }, ..doc };
        assert_eq!(shown(v, &none), Vec::<String>::new(), "{code}");
    }
}

fn certificate(v: u64) {
    let sale = Doc { lines: &[("ustx.s.cert", 100_000)], attest: "certificate", ..SALE };
    assert_eq!(shown(v, &sale), ["0 st.exempt 0 100000 0"]);
    assert!(refused(v, &Doc { attest: "", ..sale }), "no certificate attested");
    let out = Doc { lines: &[("ustx.s.out", 100_000)], attest: "shipped_out", dest: "WA", ..SALE };
    assert_eq!(shown(v, &out), ["0 st.exempt 0 100000 0"]);
    assert!(refused(v, &Doc { dest: "TX 2227016", ..out }), "a Texas destination");
}

fn net_and_gross(v: u64) {
    let sale = Doc { lines: &[("ustx.s.origin", 1_848)], ..SALE };
    let (_, _, components) = run(v, &sale).expect("accepted");
    assert_eq!(components.iter().map(|c| c.tax.minor).sum::<i64>(), 152);
}

fn registration_starts(v: u64) {
    let sale = Doc { registered: "TX 2026-11-01 open monthly by_place austin=2227016+3227999", date: "2026-10-31", ..SALE };
    assert_eq!(shown(v, &sale), Vec::<String>::new());
    assert_eq!(shown(v, &Doc { date: "2026-11-01", ..sale }).len(), 3);
    // A state the pack has no rates of, registered: refused, never untaxed.
    let other = Doc { lines: &[("ustx.s.inbound", 100)], registered: "OK 2026-10-01 open monthly by_place", dest: "OK", ..SALE };
    assert!(refused(v, &other));
    assert!(refused(v, &Doc { outlet: "nowhere", ..SALE }), "no such outlet");
    assert!(refused(v, &Doc { outlet: "big", ..SALE }), "local sales taxes above 2 percent");
    assert!(AUSTIN.starts_with("austin="));
}

/// A posted document recomputes with no settings and no place to the same components.
fn recomputes(v: u64) {
    let split = Doc { lines: &[("ustx.s.split", 10_000), ("ustx.s.delivery", 999)], outlet: "hill", dest: "TX 2010017", ..SALE };
    let remote = Doc { lines: &[("ustx.s.remote", 10_000), ("ustx.s.delivery", 999)], registered: "TX 2026-10-01 open quarterly single_local", outlet: "", ..SALE };
    for doc in [SALE, split, remote, bill(&[("ustx.p.use_local", 20_000)]), bill(&[("ustx.p.charged", 777)])] {
        let (mut facts, rules, first) = run(v, &doc).expect("accepted");
        facts.configuration = ConfigurationValues::default();
        let treatment = TX.determine_tax(v, &facts, &rules).expect("determined");
        let again = TX.compute_tax(v, &treatment, &facts, &rules).expect("computed");
        let amounts = |components: &[ComputedComponent]| -> Vec<(usize, i64, i64, i64)> {
            components.iter().map(|c| (c.line, c.component_id, c.base.minor, c.tax.minor)).collect()
        };
        assert_eq!(amounts(&again), amounts(&first));
    }
}

/// One golden case.
#[derive(Clone, Copy)]
pub struct GoldenCase {
    /// The id, `US-Gnn`.
    pub id: &'static str,
    /// Where the expected value comes from.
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
}

/// Whether `source` names its origin in the shape INV-C10 requires: a `[01 §2.7 …]`
/// reference, either alone or after `CONSTRUCTED from`.
#[must_use]
pub fn source_is_cited(source: &str) -> bool {
    source.contains("[01 §2.7 #") && (source.starts_with("[01 §2.7 #") || source.starts_with("CONSTRUCTED from "))
}

/// Every case, in the order of the outline.
#[must_use]
pub fn cases() -> &'static [GoldenCase] {
    CASES
}

/// Runs every case on every released module version from the one that introduced it.
#[must_use]
pub fn run_all() -> Vec<GoldenResult> {
    let mut results = Vec::new();
    for case in CASES {
        for &version in TX.module_versions().iter().filter(|v| **v >= case.introduced) {
            let passed = catch_unwind(AssertUnwindSafe(|| (case.run)(version))).is_ok();
            results.push(GoldenResult { id: case.id, module_version: version, passed });
        }
    }
    results
}

macro_rules! case {
    ($id:literal, $source:literal, $run:ident) => {
        GoldenCase { id: $id, source: $source, introduced: 1, run: $run }
    };
}

static CASES: &[GoldenCase] = &[
    case!("US-G01", "[01 §2.7 #53]", origin),
    case!("US-G02", "CONSTRUCTED from [01 §2.7 #53]", inclusive),
    case!("US-G03", "[01 §2.7 #53]", delivery),
    case!("US-G04", "[01 §2.7 #54]", cent),
    case!("US-G05", "[01 §2.7 #46] at the outline's fixture rate for Ennis", split_to_ennis),
    case!("US-G06", "[01 §2.7 #46]", split_over_the_cap),
    case!("US-G07", "[01 §2.7 #46]", split_to_bandera),
    case!("US-G08", "[01 §2.7 #46]", shipped_into_texas),
    case!("US-G09", "[01 §2.7 #56]", use_local),
    case!("US-G10", "CONSTRUCTED from [01 §2.7 #45]", remote),
    case!("US-G11", "CONSTRUCTED from [01 §2.7 #56][01 §2.7 #53]", own_use),
    case!("US-G12", "CONSTRUCTED from [01 §2.7 #49]", charged),
    case!("US-G13", "CONSTRUCTED from [01 §2.7 #48][01 §2.7 #49]", certificate),
    case!("US-G16", "CONSTRUCTED from [01 §2.7 #53]", net_and_gross),
    case!("US-G17", "CONSTRUCTED from [01 §2.7 #49] and the registration rows", registration_starts),
    case!("US-R01", "CONSTRUCTED from [01 §2.7 #53] and 06 section 5 (a posted document recomputes)", recomputes),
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
