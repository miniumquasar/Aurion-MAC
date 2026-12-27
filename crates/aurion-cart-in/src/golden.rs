//! The India golden cases (S31 onward): IN-G03, IN-G05 to IN-G15, IN-G23 and IN-G24 of
//! `06_CARTRIDGE_CONTRACT.md` as `docs/research/IN.md` corrects them, as far as the module
//! decides them. The parts the host decides (postings, the straddle refusal, the override,
//! numbering) are checked by the `aurion-cli script s31-in-*` scripts.
//!
//! Each case names its source (INV-C10): a section-4 reference of `01_RESEARCH.md`, or
//! CONSTRUCTED with the rule it derives from. Every expected value is worked by hand from
//! the rules, never produced by the code under test. A case panics when it fails.

use std::panic::{AssertUnwindSafe, catch_unwind};

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPeriod, CartPeriodState, CartPriceMode, CartRole, Cartridge, ComputedComponent,
    ConfigurationValues, LineRules, ObligationId, PeriodEvent, PeriodFacts, ResolvedRule,
    TaxError, TaxFacts, line_fact_key,
};
use aurion_money::{Money, currency};

use crate::{InCartridge, RULES};

/// One golden case.
#[derive(Clone, Copy)]
pub struct GoldenCase {
    /// The id, `IN-Gnn`.
    pub id: &'static str,
    /// Where the expected value comes from: a `[01 §4.7 …]` reference, or `CONSTRUCTED from`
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

/// Whether `source` names its origin in the shape INV-C10 requires: a `[01 §4.7 …]`
/// reference, either alone or after `CONSTRUCTED from`.
#[must_use]
pub fn source_is_cited(source: &str) -> bool {
    let reference = source.contains("[01 §4.7 #");
    let shaped = source.starts_with("[01 §4.7 #") || source.starts_with("CONSTRUCTED from ");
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
    let versions = InCartridge.module_versions().to_vec();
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
struct Doc {
    kind: CartDocumentKind,
    date: &'static str,
    issued: &'static str,
    supplied: Option<&'static str>,
    original: Option<&'static str>,
    code: &'static str,
    minor: i64,
    price: CartPriceMode,
    registered: bool,
    country: &'static str,
    facts: &'static [(&'static str, &'static str)],
    settings: &'static [(&'static str, &'static str)],
}

/// A sales invoice of 1,000.00 from a vault registered in Delhi to a registered buyer there.
const SALE: Doc = Doc {
    kind: CartDocumentKind::SalesInvoice,
    date: "2026-04-10",
    issued: "2026-04-10",
    supplied: None,
    original: None,
    code: "in.s.sch2",
    minor: 100_000,
    price: CartPriceMode::Exclusive,
    registered: true,
    country: "IN",
    facts: &[("in.recip_state", "07"), ("in.hsn", "8471")],
    settings: &[("in.reg_state", "07"), ("in.aato_band", "2025-26=le_5cr;2026-27=le_5cr")],
};

/// A bill of 1,000.00 from a supplier in the vault's State, seen in GSTR-2B.
const BILL: Doc = Doc {
    kind: CartDocumentKind::PurchaseBill,
    code: "in.p.intra.sch2",
    facts: &[("in.itc_2b", "yes")],
    ..SALE
};

fn facts(doc: &Doc) -> TaxFacts {
    let mut configuration: std::collections::BTreeMap<String, String> = doc
        .settings
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    for (category, value) in doc.facts {
        configuration.insert(line_fact_key(0, category), (*value).to_owned());
    }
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
            country: Some(doc.country.to_owned()),
            tax_identifier: doc.registered.then(|| "07AAAAA0000A1Z5".to_owned()),
            identifier_state: CartIdentifierState::Unchecked,
            kind: CartPartyKind::Business,
        },
        lines: vec![CartLine {
            amount: Money {
                minor: doc.minor,
                currency: currency("INR").expect("INR"),
            },
            tax_code: doc.code.to_owned(),
            original_reference_date: doc.original.map(str::to_owned),
        }],
        price_mode: doc.price,
        configuration: ConfigurationValues(configuration),
    }
}

/// The first version of `rule` in the pack: every rule these cases read has one version.
fn rule(rule_id: &str) -> ResolvedRule {
    let start = RULES.find(&format!("\"rule_id\": \"{rule_id}\"")).unwrap_or_else(|| panic!("no rule {rule_id}"));
    let from = start + RULES[start..].find("\"payload\": ").expect("a payload") + 11;
    ResolvedRule {
        rule_id: rule_id.to_owned(),
        version_id: format!("in/1/{rule_id}/V1"),
        payload: RULES[from..=from + RULES[from..].find('}').expect("its end")].to_owned(),
    }
}

/// The reference date and the components of the document, or the refusal.
fn run(version: u64, doc: &Doc) -> Result<(String, Vec<ComputedComponent>), TaxError> {
    let facts = facts(doc);
    let needs = InCartridge.rule_needs(version, &facts)?;
    let rules = vec![LineRules {
        rules: needs.lines[0].rule_ids.iter().map(|id| rule(id)).collect(),
    }];
    let treatment = InCartridge.determine_tax(version, &facts, &rules)?;
    let components = InCartridge.compute_tax(version, &treatment, &facts, &rules)?;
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

fn intra_goods(v: u64) {
    assert_eq!(shown(v, &SALE), ["cgst 100000 9000", "sgst 100000 9000"]);
    // In a Union territory the State half is Union territory tax.
    let chandigarh = Doc {
        settings: &[("in.reg_state", "04"), ("in.aato_band", "2026-27=le_5cr")],
        facts: &[("in.recip_state", "04"), ("in.hsn", "8471")],
        ..SALE
    };
    assert_eq!(shown(v, &chandigarh), ["cgst 100000 9000", "utgst 100000 9000"]);
}

fn ship_to(v: u64) {
    let shipped = Doc {
        facts: &[("in.recip_state", "07"), ("in.ship_to", "04"), ("in.hsn", "8471")],
        ..SALE
    };
    assert_eq!(shown(v, &shipped), ["igst 100000 18000"]);
    let btst = Doc {
        facts: &[("in.recip_state", "07"), ("in.ship_to", "04"), ("in.btst", "yes"), ("in.hsn", "8471")],
        ..SALE
    };
    assert_eq!(shown(v, &btst), ["cgst 100000 9000", "sgst 100000 9000"]);
    // An unregistered buyer: the address on record, else the supplier's State; no ship-to.
    let consumer = Doc { registered: false, ..shipped };
    assert_eq!(shown(v, &consumer), ["cgst 100000 9000", "sgst 100000 9000"]);
    let unknown = Doc {
        registered: false,
        facts: &[("in.ship_to", "04"), ("in.hsn", "8471")],
        ..SALE
    };
    assert_eq!(shown(v, &unknown), ["cgst 100000 9000", "sgst 100000 9000"]);
    // Inter-State to an unregistered buyer: `igst.ur`, with the place entered on the line.
    let away = Doc {
        registered: false,
        facts: &[("in.recip_state", "04"), ("in.pos", "04"), ("in.hsn", "8471")],
        ..SALE
    };
    assert_eq!(shown(v, &away), ["igst.ur 100000 18000"]);
    let unplaced = Doc { facts: &[("in.recip_state", "04"), ("in.hsn", "8471")], ..away };
    assert!(refused(v, &unplaced));
}

fn service_place(v: u64) {
    let service = Doc { code: "in.s.srv.18", facts: &[("in.recip_state", "04"), ("in.hsn", "9983")], ..SALE };
    assert_eq!(shown(v, &service), ["igst 100000 18000"]);
    // A registered recipient whose State is not entered is refused.
    assert!(refused(v, &Doc { facts: &[("in.hsn", "9983")], ..service }));
}

fn entered_place(v: u64) {
    let derived = Doc {
        facts: &[("in.recip_state", "07"), ("in.pos", "04"), ("in.pos_src", "derived"), ("in.hsn", "8471")],
        ..SALE
    };
    assert!(refused(v, &derived));
    let human = Doc {
        facts: &[("in.recip_state", "07"), ("in.pos", "04"), ("in.pos_src", "human"), ("in.hsn", "8471")],
        ..SALE
    };
    assert_eq!(shown(v, &human), ["igst 100000 18000"]);
}

fn imported_service(v: u64) {
    let bill = Doc {
        code: "in.p.rc.imp.srv.18",
        minor: 10_000_000,
        country: "US",
        registered: false,
        facts: &[],
        ..BILL
    };
    let (_, components) = run(v, &bill).expect("accepted");
    let sides: Vec<(CartRole, i64, i64)> = components.iter().map(|c| (c.role, c.base.minor, c.tax.minor)).collect();
    assert_eq!(
        sides,
        [(CartRole::ReverseChargeOutput, 10_000_000, 1_800_000), (CartRole::ReverseChargeInput, 10_000_000, 1_800_000)]
    );
    // Reverse charge of a price entered inclusive: the supplier's price holds no tax.
    assert_eq!(
        shown(v, &Doc { price: CartPriceMode::Inclusive, ..bill }),
        ["igst.rc 10000000 1800000", "igst.rc 10000000 1800000"]
    );
    assert!(refused(v, &Doc { country: "IN", ..bill }));
}

fn blocked_credit(v: u64) {
    let car = Doc { code: "in.p.blk.intra.sch2", facts: &[], ..BILL };
    let (_, components) = run(v, &car).expect("accepted");
    for component in &components {
        assert_eq!(component.role, CartRole::InputIrrecoverable);
        assert_eq!(component.account_role, None);
        assert_eq!(component.tax.minor, 9_000);
    }
    assert_eq!(components.len(), 2);
    // Recoverable input tax needs the GSTR-2B attestation.
    assert!(refused(v, &Doc { facts: &[], ..BILL }));
    assert_eq!(shown(v, &BILL), ["cgst.in 100000 9000", "sgst.in 100000 9000"]);
}

fn inclusive(v: u64) {
    let gross = Doc { minor: 118_000, price: CartPriceMode::Inclusive, ..SALE };
    assert_eq!(shown(v, &gross), ["cgst 100000 9000", "sgst 100000 9000"]);
    // INV-S01 over a whole rounding cycle of every rate: the gross of an exclusive amount,
    // entered as an inclusive price, gives the same tax. 800 minor units is one cycle of the
    // finest half rate (0.125%).
    for code in ["in.s.sch1", "in.s.sch2", "in.s.sch3", "in.s.sch4", "in.s.sch5", "in.s.sch6", "in.s.srv.5", "in.s.srv.18"] {
        for facts in [SALE.facts, &[("in.recip_state", "04"), ("in.hsn", "8471")]] {
            for net in 1..=1_600 {
                let exclusive = Doc { minor: net, code, facts, ..SALE };
                let (_, components) = run(v, &exclusive).expect("accepted");
                let taxes: Vec<i64> = components.iter().map(|c| c.tax.minor).collect();
                let inclusive = Doc { minor: net + taxes.iter().sum::<i64>(), price: CartPriceMode::Inclusive, ..exclusive };
                let back: Vec<i64> = run(v, &inclusive).expect("accepted").1.iter().map(|c| c.tax.minor).collect();
                assert_eq!(back, taxes, "{code} {net}");
            }
        }
    }
}

const NOTE: Doc = Doc {
    kind: CartDocumentKind::SalesCreditNote,
    original: Some("2026-03-10"),
    registered: false,
    facts: &[("in.recip_state", "07")],
    ..SALE
};

fn note_cutoff(v: u64) {
    assert!(refused(v, &Doc { date: "2026-12-01", issued: "2026-12-01", ..NOTE }));
    assert!(run(v, &Doc { date: "2026-11-30", issued: "2026-11-30", ..NOTE }).is_ok());
    let furnished = Doc {
        date: "2026-11-01",
        issued: "2026-11-01",
        settings: &[("in.reg_state", "07"), ("in.gst.annual_return_on", "2025-26=2026-10-15")],
        ..NOTE
    };
    assert!(refused(v, &furnished));
    // A note that names no invoice is refused.
    assert!(refused(v, &Doc { original: None, date: "2026-05-01", issued: "2026-05-01", ..NOTE }));
}

fn note_reversal(v: u64) {
    let note = Doc {
        date: "2025-10-01",
        issued: "2025-10-01",
        original: Some("2025-09-25"),
        registered: true,
        facts: &[("in.recip_state", "07"), ("in.cn_rev", "no")],
        ..NOTE
    };
    assert!(refused(v, &note));
    let reversed = Doc { facts: &[("in.recip_state", "07"), ("in.cn_rev", "yes")], ..note };
    assert_eq!(shown(v, &reversed), ["cgst -100000 -9000", "sgst -100000 -9000"]);
    // The day before the proviso asks for nothing.
    assert!(run(v, &Doc { date: "2025-09-30", issued: "2025-09-30", ..note }).is_ok());
}

fn bill_cutoff(v: u64) {
    let old = Doc { issued: "2026-03-10", date: "2026-12-01", ..BILL };
    assert!(refused(v, &old));
    let furnished: &[(&str, &str)] = &[("in.reg_state", "07"), ("in.gst.annual_return_on", "2025-26=2026-10-15")];
    assert!(refused(v, &Doc { date: "2026-11-01", settings: furnished, ..old }));
    assert!(run(v, &Doc { date: "2026-10-14", settings: furnished, ..old }).is_ok());
    // Blocked credit takes none, so no cut-off applies to it.
    assert!(run(v, &Doc { code: "in.p.blk.intra.sch2", ..old }).is_ok());
}

fn reference_dates(v: u64) {
    let date = |doc: &Doc| run(v, doc).expect("accepted").0;
    // Goods: the earlier of the invoice and the supply (IN-G15).
    let goods = Doc { supplied: Some("2026-04-05"), ..SALE };
    assert_eq!(date(&goods), "2026-04-05");
    // A service invoiced within thirty days takes the invoice's date, later the day of supply.
    let service = Doc { code: "in.s.srv.18", supplied: Some("2026-03-11"), ..SALE };
    assert_eq!(date(&service), "2026-04-10");
    assert_eq!(date(&Doc { supplied: Some("2026-03-10"), ..service }), "2026-03-10");
}

fn hsn_line(v: u64) {
    let large: &[(&str, &str)] = &[("in.reg_state", "07"), ("in.aato_band", "2026-27=gt_5cr")];
    assert!(refused(v, &Doc { settings: large, ..SALE }));
    assert!(run(v, &SALE).is_ok());
    // No band attested for the year.
    assert!(refused(v, &Doc { settings: &[("in.reg_state", "07")], ..SALE }));
}

fn to_the_paisa(v: u64) {
    assert_eq!(shown(v, &Doc { minor: 100_600, ..SALE }), ["cgst 100600 9054", "sgst 100600 9054"]);
    assert_eq!(shown(v, &Doc { minor: 100_500, ..SALE }), ["cgst 100500 9045", "sgst 100500 9045"]);
}

fn untaxed_sales(v: u64) {
    assert_eq!(shown(v, &Doc { code: "in.s.nil", minor: 70_000, ..SALE }), ["nil 70000 0"]);
    assert_eq!(shown(v, &Doc { code: "in.s.ex", minor: 30_000, ..SALE }), ["ex 30000 0"]);
}

fn unregistered_marker(v: u64) {
    let away = Doc {
        registered: false,
        facts: &[("in.recip_state", "04"), ("in.pos", "04"), ("in.hsn", "8471")],
        ..SALE
    };
    let (_, components) = run(v, &away).expect("accepted");
    assert_eq!(components[0].rule_version_ids, ["in/1/in.igst.sch2/V1", "in/1/in.gstr3b.ur/V1"]);
    let (_, components) = run(v, &Doc { registered: true, ..away }).expect("accepted");
    assert_eq!(components[0].rule_version_ids, ["in/1/in.igst.sch2/V1"]);
}

fn months(v: u64) {
    let month = |code: &str, start: &str, end: &str, state| CartPeriod {
        code: code.to_owned(),
        start: start.to_owned(),
        end: end.to_owned(),
        state,
    };
    let facts = |role, event| PeriodFacts {
        event,
        date: "2026-04-05".to_owned(),
        reference_date: "2026-03-28".to_owned(),
        received_date: None,
        role,
        periods: vec![
            month("2026-03", "2026-03-01", "2026-03-31", CartPeriodState::Open),
            month("2026-04", "2026-04-01", "2026-04-30", CartPeriodState::Finalised),
        ],
    };
    let of = |role, event| {
        InCartridge
            .statutory_period_of(v, &ObligationId(crate::GSTR3B.to_owned()), &facts(role, event))
            .map(|assignment| assignment.period_code)
    };
    // IN-G24: a sale follows its time of supply; a purchase and a reversal their own date.
    assert_eq!(of(CartRole::Output, PeriodEvent::Document).as_deref(), Ok("2026-03"));
    assert_eq!(of(CartRole::InputRecoverable, PeriodEvent::Document), Err(TaxError::NoStatutoryPeriod));
    assert_eq!(of(CartRole::ReverseChargeInput, PeriodEvent::Document), Err(TaxError::NoStatutoryPeriod));
    assert_eq!(of(CartRole::Output, PeriodEvent::Reversal), Err(TaxError::NoStatutoryPeriod));
}

static CASES: &[GoldenCase] = &[
    GoldenCase { id: "IN-G03", source: "[01 §4.7 #68] Table", introduced: 1, run: hsn_line },
    GoldenCase { id: "IN-G05", source: "CONSTRUCTED from [01 §4.7 #27] s.9(1) and [01 §4.7 #66]", introduced: 1, run: intra_goods },
    GoldenCase { id: "IN-G06", source: "CONSTRUCTED from [01 §4.7 #43] s.10(1)(a), (b), (ca)", introduced: 1, run: ship_to },
    GoldenCase { id: "IN-G07", source: "CONSTRUCTED from [01 §4.7 #44] s.12(2)(a)", introduced: 1, run: service_place },
    GoldenCase { id: "IN-G08", source: "CONSTRUCTED from [01 §4.7 #43] s.10(1)", introduced: 1, run: entered_place },
    GoldenCase { id: "IN-G09", source: "CONSTRUCTED from [01 §4.7 #42] s.7(4) and IN-N1 (band 18)", introduced: 1, run: imported_service },
    GoldenCase { id: "IN-G10", source: "CONSTRUCTED from [01 §4.7 #33] s.17(5)(a)", introduced: 1, run: blocked_credit },
    GoldenCase { id: "IN-G11", source: "CONSTRUCTED from [01 §4.7 #66] and rule 35", introduced: 1, run: inclusive },
    GoldenCase { id: "IN-G12", source: "CONSTRUCTED from [01 §4.7 #36] s.34(2)", introduced: 1, run: note_cutoff },
    GoldenCase { id: "IN-G13", source: "CONSTRUCTED from [01 §4.7 #36] s.34(2) proviso (i)", introduced: 1, run: note_reversal },
    GoldenCase { id: "IN-G14", source: "CONSTRUCTED from [01 §4.7 #32] s.16(4)", introduced: 1, run: bill_cutoff },
    GoldenCase { id: "IN-G15", source: "CONSTRUCTED from [01 §4.7 #28] s.12(2), s.13(2)", introduced: 1, run: reference_dates },
    GoldenCase { id: "IN-G23", source: "CONSTRUCTED from [01 §4.7 #66] and decision D3 (paise per component)", introduced: 1, run: to_the_paisa },
    GoldenCase { id: "IN-G17", source: "CONSTRUCTED from [01 §4.7 #66] rows 3.1(c)", introduced: 2, run: untaxed_sales },
    GoldenCase { id: "IN-G25", source: "CONSTRUCTED from [01 §4.7 #66] p.6, Table 3.2", introduced: 2, run: unregistered_marker },
    GoldenCase { id: "IN-G24", source: "CONSTRUCTED from [01 §4.7 #28] s.13(2) and IGST month assignment", introduced: 1, run: months },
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
