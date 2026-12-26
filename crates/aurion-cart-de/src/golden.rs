//! The Germany golden cases (S19 onward): DE-G01 to G05, G08 to G10, G12, G14, G16 and G18
//! of `06_CARTRIDGE_CONTRACT.md`, as far as the module decides them. The parts the host
//! decides (postings, the releases of the receipts basis, the stored contact, the crossing
//! figure) are checked by `aurion-cli script s19-de-treatments` and `s19-de-recompute`.
//!
//! Each case names its source (INV-C10): a section-7 reference of `01_RESEARCH.md`, or
//! CONSTRUCTED with the rule it derives from. Every expected value is worked by hand in the
//! outline's table and in `docs/research/DE.md` ("Golden tests: hand-worked figures"), never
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

use crate::DeCartridge;

/// One golden case.
#[derive(Clone, Copy)]
pub struct GoldenCase {
    /// The id, `DE-Gnn`.
    pub id: &'static str,
    /// Where the expected value comes from: a `[01 §7.…]` reference, or `CONSTRUCTED from` and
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

/// Whether `source` names its origin in the shape INV-C10 requires: a `[01 §7.…]` reference,
/// either alone or after `CONSTRUCTED from`.
#[must_use]
pub fn source_is_cited(source: &str) -> bool {
    let reference = source.contains("[01 §7.");
    let shaped = source.starts_with("[01 §7.") || source.starts_with("CONSTRUCTED from ");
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
    let versions = DeCartridge.module_versions().to_vec();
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
            country: Some("DE".to_owned()),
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
/// date: standard 19%, and 16% from 2020-07-01 to 2020-12-31 [01 §7.7 #42 s.12(1)]
/// [01 §7.7 #58 s.28(1)]; reduced 7% [01 §7.7 #42 s.12(2)]; the minimum of EUR 5,000
/// [01 §7.7 #44 s.13b(2) Nr.10].
fn rules_of(version: u64, facts: &TaxFacts) -> Vec<LineRules> {
    let needs = DeCartridge.rule_needs(version, facts).expect("needs");
    needs
        .lines
        .iter()
        .map(|need| {
            let lowered = ("2020-07-01"..="2020-12-31").contains(&need.reference_date.as_str());
            LineRules {
                rules: need
                    .rule_ids
                    .iter()
                    .map(|id| ResolvedRule {
                        rule_id: id.clone(),
                        version_id: format!("de/1/{id}/V1"),
                        payload: match id.as_str() {
                            "de.vat.rate.standard" if lowered => r#"{"rate": "0.16"}"#,
                            "de.vat.rate.standard" => r#"{"rate": "0.19"}"#,
                            "de.vat.rate.reduced" | "de.vat.rate.catering" => r#"{"rate": "0.07"}"#,
                            "de.vat.rc13b.min" => r#"{"min_net": "5000.00"}"#,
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
    let treatment = DeCartridge
        .determine_tax(version, facts, &rules)
        .expect("a treatment");
    DeCartridge
        .compute_tax(version, &treatment, facts, &rules)
        .expect("components")
}

fn base_tax(component: &ComputedComponent) -> (i64, i64) {
    (component.base.minor, component.tax.minor)
}

fn totals(components: &[ComputedComponent]) -> (i64, i64) {
    components
        .iter()
        .fold((0, 0), |(base, tax), c| (base + c.base.minor, tax + c.tax.minor))
}

fn ustva() -> ObligationId {
    ObligationId(crate::USTVA.to_owned())
}

/// The monthly period a component falls in.
fn period_of(
    version: u64,
    role: CartRole,
    date: &str,
    reference: &str,
    received: Option<&str>,
) -> Result<String, TaxError> {
    let monthly = settings(&[("de.ustva_frequency", "monthly")]);
    let periods = DeCartridge
        .statutory_calendar(version, &ustva(), &monthly, reference)
        .expect("periods");
    let facts = PeriodFacts {
        event: PeriodEvent::Document,
        date: date.to_owned(),
        reference_date: reference.to_owned(),
        received_date: received.map(str::to_owned),
        role,
        periods,
    };
    DeCartridge
        .statutory_period_of(version, &ustva(), &facts)
        .map(|assignment| assignment.period_code)
}

/// Net 800,000.00 at the standard rate: tax 152,000.00, gross 952,000.00.
fn de_g01(version: u64) {
    let components = compute(version, &facts(CartDocumentKind::SalesInvoice, &[(80_000_000, "de.s.19")]));
    assert_eq!(components.len(), 1);
    let only = &components[0];
    assert_eq!((only.component.as_str(), only.role), ("out.19", CartRole::Output));
    assert_eq!(base_tax(only), (80_000_000, 15_200_000));
    assert_eq!(only.account_role.as_deref(), Some("output_tax"));
    assert_eq!(only.rule_version_ids, ["de/1/de.vat.rate.standard/V1"]);
    assert_eq!(only.base.minor + only.tax.minor, 95_200_000);
}

/// Three lines of gross 238,000.00 each: net 600,000.00, tax 114,000.00, gross 714,000.00,
/// equal to three lines of net 200,000.00 (INV-S01).
fn de_g02(version: u64) {
    let mut gross = facts(CartDocumentKind::SalesInvoice, &[(23_800_000, "de.s.19"); 3]);
    gross.price_mode = CartPriceMode::Inclusive;
    let inclusive = compute(version, &gross);
    assert_eq!(totals(&inclusive), (60_000_000, 11_400_000));
    let exclusive = compute(version, &facts(CartDocumentKind::SalesInvoice, &[(20_000_000, "de.s.19"); 3]));
    assert_eq!(totals(&exclusive), (60_000_000, 11_400_000));
    let each = |components: &[ComputedComponent]| components.iter().map(base_tax).collect::<Vec<_>>();
    assert_eq!(each(&inclusive), each(&exclusive));
    assert_eq!(each(&inclusive), [(20_000_000, 3_800_000); 3]);
}

/// Net 6,500,000.00: tax 1,235,000.00, gross 7,735,000.00. Lines of net 2,000,000.00 and
/// three of 1,000,000.00: tax 950,000.00, gross 5,950,000.00.
fn de_g03(version: u64) {
    let whole = compute(version, &facts(CartDocumentKind::SalesInvoice, &[(650_000_000, "de.s.19")]));
    assert_eq!(totals(&whole), (650_000_000, 123_500_000));
    let parts = compute(
        version,
        &facts(
            CartDocumentKind::SalesInvoice,
            &[
                (200_000_000, "de.s.19"),
                (100_000_000, "de.s.19"),
                (100_000_000, "de.s.19"),
                (100_000_000, "de.s.19"),
            ],
        ),
    );
    assert_eq!(totals(&parts), (500_000_000, 95_000_000));
    assert_eq!(base_tax(&parts[0]), (200_000_000, 38_000_000));
}

/// A small business charges no tax; from `de.ku_end_date`, the day of the supply that
/// crossed the limit, the order of 40,000.00 takes the standard rate: tax 7,600.00. The
/// crossing figure itself is the host's.
fn de_g04(version: u64) {
    let small = settings(&[("de.vat_regime", "kleinunternehmer")]);
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(4_000_000, "de.s.ku")]);
    sale.dates = dates("2026-09-10", Some("2026-09-10"), Some("2026-09-10"));
    sale.configuration = small.clone();
    let components = compute(version, &sale);
    assert_eq!(components.len(), 1);
    assert_eq!((components[0].component.as_str(), components[0].account_role.as_deref()), ("out.ku", None));
    assert_eq!(base_tax(&components[0]), (4_000_000, 0));
    // A taxed code is refused while the scheme applies...
    sale.lines[0].tax_code = "de.s.19".to_owned();
    assert_eq!(DeCartridge.rule_needs(version, &sale), Err(TaxError::UnsupportedTreatment));
    // ...and from the end date it is the only kind that passes.
    sale.configuration = settings(&[("de.vat_regime", "kleinunternehmer"), ("de.ku_end_date", "2026-09-10")]);
    assert_eq!(base_tax(&compute(version, &sale)[0]), (4_000_000, 760_000));
    sale.lines[0].tax_code = "de.s.ku".to_owned();
    assert_eq!(DeCartridge.rule_needs(version, &sale), Err(TaxError::UnsupportedTreatment));
    // The day before the end date is still under the scheme.
    sale.dates = dates("2026-09-09", Some("2026-09-09"), Some("2026-09-09"));
    assert_eq!(base_tax(&compute(version, &sale)[0]), (4_000_000, 0));
    // A vault under the regular regime never takes the code.
    sale.configuration = ConfigurationValues::default();
    assert_eq!(DeCartridge.rule_needs(version, &sale), Err(TaxError::UnsupportedTreatment));
}

/// A supply of 2020-09-15 asks for the standard rate of that day, 16%: net 100.00 takes
/// 16.00. That the stored version and the contact's name of the time are reproduced in
/// 2026 is the host's (`s19-de-recompute`).
fn de_g05(version: u64) {
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(10_000, "de.s.19")]);
    sale.dates = dates("2020-09-15", Some("2020-09-15"), Some("2020-09-15"));
    let needs = DeCartridge.rule_needs(version, &sale).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2020-09-15");
    let components = compute(version, &sale);
    assert_eq!(base_tax(&components[0]), (10_000, 1_600));
    assert_eq!(components[0].rate, "0.16");
}

/// Net 0.13 and 0.35 at 19% take 0.02 and 0.07; net 0.50 at 7% takes 0.04 (0.035, half up).
fn de_g08(version: u64) {
    let one = |minor: i64, code: &str| {
        base_tax(&compute(version, &facts(CartDocumentKind::SalesInvoice, &[(minor, code)]))[0]).1
    };
    assert_eq!(one(13, "de.s.19"), 2);
    assert_eq!(one(35, "de.s.19"), 7);
    assert_eq!(one(50, "de.s.7"), 4);
    // On one invoice the tax is taken on each component's total: 0.48 at 19% is 0.0912.
    let together = compute(
        version,
        &facts(
            CartDocumentKind::SalesInvoice,
            &[(13, "de.s.19"), (35, "de.s.19"), (50, "de.s.7")],
        ),
    );
    let taxes: Vec<i64> = together.iter().map(|c| c.tax.minor).collect();
    assert_eq!((taxes[0] + taxes[1], taxes[2]), (9, 4));
}

/// A supply of 2026-03-15 under s.13b(2): with an invoice of 2026-03-20 the tax arises on
/// 2026-03-20; with none, on the last day of the following month, 2026-04-30.
fn de_g09(version: u64) {
    let mut bill = facts(CartDocumentKind::PurchaseBill, &[(100_000, "de.p.rc.nx")]);
    bill.dates = dates("2026-03-22", Some("2026-03-20"), Some("2026-03-15"));
    let needs = DeCartridge.rule_needs(version, &bill).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2026-03-20");
    // No invoice by the end of April: the bill is entered in May without an invoice date.
    bill.dates = dates("2026-05-06", None, Some("2026-03-15"));
    let needs = DeCartridge.rule_needs(version, &bill).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2026-04-30");
    // An invoice issued after that day does not move it.
    bill.dates = dates("2026-05-06", Some("2026-05-05"), Some("2026-03-15"));
    let needs = DeCartridge.rule_needs(version, &bill).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2026-04-30");
    // A supply in December reaches into the next year; one in January 2028 meets a leap day.
    bill.dates = dates("2027-03-01", None, Some("2026-12-10"));
    let needs = DeCartridge.rule_needs(version, &bill).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2027-01-31");
    bill.dates = dates("2028-04-01", None, Some("2028-01-20"));
    let needs = DeCartridge.rule_needs(version, &bill).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2028-02-29");
}

/// A bill for goods of s.13b(2) Nr.10 that is the whole transaction: net 4,999.99 is under
/// the minimum, so the supplier charged the tax (`de.p.19`, input tax 950.00); net 5,000.00
/// meets it, so the recipient owes 950.00 and recovers 950.00, and owes the supplier
/// 5,000.00.
fn de_g10(version: u64) {
    let under = facts(CartDocumentKind::PurchaseBill, &[(499_999, "de.p.rc.n10")]);
    let rules = rules_of(version, &under);
    let treatment = DeCartridge.determine_tax(version, &under, &rules).expect("decides");
    assert_eq!(treatment.lines[0].treatment, "de.p.19");
    let components = compute(version, &under);
    assert_eq!(components.len(), 1);
    assert_eq!((components[0].component.as_str(), components[0].role), ("in.19", CartRole::InputRecoverable));
    assert_eq!(base_tax(&components[0]), (499_999, 95_000));

    let at = facts(CartDocumentKind::PurchaseBill, &[(500_000, "de.p.rc.n10")]);
    let rules = rules_of(version, &at);
    let treatment = DeCartridge.determine_tax(version, &at, &rules).expect("decides");
    assert_eq!(treatment.lines[0].treatment, "de.p.rc.nx");
    assert!(treatment.lines[0].reverse_charge);
    let components = compute(version, &at);
    let roles: Vec<CartRole> = components.iter().map(|c| c.role).collect();
    assert_eq!(roles, [CartRole::ReverseChargeOutput, CartRole::ReverseChargeInput]);
    for component in &components {
        assert_eq!(component.component, "rc.nx");
        assert_eq!(base_tax(component), (500_000, 95_000));
    }
    // Two lines of the code count together: 3,000.00 and 2,000.00 meet the minimum.
    let split = facts(
        CartDocumentKind::PurchaseBill,
        &[(300_000, "de.p.rc.n10"), (200_000, "de.p.rc.n10")],
    );
    assert_eq!(compute(version, &split).len(), 4);
}

/// Receipts basis: net 1,000.00 at the standard rate defers output tax of 190.00 to the
/// deferred account. The releases of 76.00 and 114.00 are the host's.
fn de_g12(version: u64) {
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(100_000, "de.s.19")]);
    sale.configuration = settings(&[("de.taxation_basis", "receipts")]);
    let components = compute(version, &sale);
    assert_eq!(components.len(), 1);
    let only = &components[0];
    assert_eq!((only.component.as_str(), only.role), ("out.19", CartRole::DeferredOutput));
    assert_eq!(only.account_role.as_deref(), Some("deferred_output_tax"));
    assert_eq!(base_tax(only), (100_000, 19_000));
    // Input tax is not deferred (research DE-U08), and money received at the bank is paid.
    let mut bill = facts(CartDocumentKind::PurchaseBill, &[(100_000, "de.p.19")]);
    bill.configuration = sale.configuration.clone();
    assert_eq!(compute(version, &bill)[0].role, CartRole::InputRecoverable);
    let mut receipt = facts(CartDocumentKind::BankReceive, &[(100_000, "de.s.19")]);
    receipt.configuration = sale.configuration.clone();
    assert_eq!(compute(version, &receipt)[0].role, CartRole::Output);
}

/// An exempt supply with input tax deduction, net 1,000.00: base 1,000.00, no tax, no
/// account.
fn de_g14(version: u64) {
    let mut sale = facts(CartDocumentKind::SalesInvoice, &[(100_000, "de.s.ex43")]);
    sale.dates = dates("2026-03-05", None, None);
    let needs = DeCartridge.rule_needs(version, &sale).expect("needs");
    assert!(needs.lines[0].rule_ids.is_empty());
    let components = compute(version, &sale);
    assert_eq!(components.len(), 1);
    let only = &components[0];
    assert_eq!((only.component.as_str(), only.role), ("out.ex43", CartRole::Output));
    assert_eq!((base_tax(only), only.account_role.as_deref()), ((100_000, 0), None));
}

/// A bill of net 100.00 whose tax is not deductible: 19.00 has no tax account, so the host
/// adds it to the line's own account and 119.00 is owed.
fn de_g16(version: u64) {
    let mut bill = facts(CartDocumentKind::PurchaseBill, &[(10_000, "de.p.irr")]);
    bill.dates = dates("2026-03-09", None, None);
    let components = compute(version, &bill);
    assert_eq!(components.len(), 1);
    let only = &components[0];
    assert_eq!((only.component.as_str(), only.role), ("in.irr", CartRole::InputIrrecoverable));
    assert_eq!((base_tax(only), only.account_role.as_deref()), ((10_000, 1_900), None));
}

/// Credit notes of net 100.00 dated 2026-05-05: the sales one reduces `out.19` by base
/// 100.00 and tax 19.00, the purchase one reduces `in.19` by 19.00, both in May 2026. The
/// rate is the original supply's: against an invoice of 2020-09-15 the tax is 16.00.
fn de_g18(version: u64) {
    let mut sales = facts(CartDocumentKind::SalesCreditNote, &[(10_000, "de.s.19")]);
    sales.dates = dates("2026-05-05", Some("2026-05-05"), None);
    sales.lines[0].original_reference_date = Some("2026-03-02".to_owned());
    let needs = DeCartridge.rule_needs(version, &sales).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2026-03-02");
    let components = compute(version, &sales);
    assert_eq!((components[0].component.as_str(), base_tax(&components[0])), ("out.19", (-10_000, -1_900)));
    let own = DeCartridge.period_date(version, sales.kind, &sales.dates);
    assert_eq!(own.as_deref(), Some("2026-05-05"));
    assert_eq!(period_of(version, CartRole::Output, "2026-05-05", "2026-05-05", None).as_deref(), Ok("2026-05"));

    let mut purchase = facts(CartDocumentKind::PurchaseCreditNote, &[(10_000, "de.p.19")]);
    purchase.dates = dates("2026-05-05", Some("2026-05-05"), None);
    purchase.lines[0].original_reference_date = Some("2026-03-02".to_owned());
    let components = compute(version, &purchase);
    assert_eq!((components[0].component.as_str(), base_tax(&components[0])), ("in.19", (-10_000, -1_900)));
    assert_eq!(
        period_of(version, CartRole::InputRecoverable, "2026-05-05", "2026-05-05", None).as_deref(),
        Ok("2026-05")
    );

    sales.lines[0].original_reference_date = Some("2020-09-15".to_owned());
    let needs = DeCartridge.rule_needs(version, &sales).expect("needs");
    assert_eq!(needs.lines[0].reference_date, "2020-09-15");
    assert_eq!(base_tax(&compute(version, &sales)[0]), (-10_000, -1_600));
    // An invoice has no date of its own for the period: its reference date decides.
    assert_eq!(DeCartridge.period_date(version, CartDocumentKind::SalesInvoice, &sales.dates), None);
}

const CASES: &[GoldenCase] = &[
    GoldenCase {
        id: "DE-G01",
        source: "[01 §7.7 #68 UStAE 14.8(8) Nr.1 Beispiel 1]; rate [01 §7.7 #42 s.12(1)]",
        introduced: 1,
        run: de_g01,
    },
    GoldenCase {
        id: "DE-G02",
        source: "[01 §7.7 #68 UStAE 14.8(8) Nr.1 Beispiel 1]; rate [01 §7.7 #42 s.12(1)]",
        introduced: 1,
        run: de_g02,
    },
    GoldenCase {
        id: "DE-G03",
        source: "[01 §7.7 #68 UStAE 14.8(8) Nr.2 Beispiel]; rate [01 §7.7 #42 s.12(1)]",
        introduced: 1,
        run: de_g03,
    },
    GoldenCase {
        id: "DE-G04",
        source: "[01 §7.7 #68 UStAE 19.1(2) Beispiel]; rate [01 §7.7 #42 s.12(1)]",
        introduced: 1,
        run: de_g04,
    },
    GoldenCase {
        id: "DE-G05",
        source: "[01 §7.7 #62 Rz.59 Beispiel 4]; rate [01 §7.7 #58 s.28(1)]",
        introduced: 1,
        run: de_g05,
    },
    GoldenCase {
        id: "DE-G08",
        source: "CONSTRUCTED from [01 §7.7 #68 UStAE 14.5(20) S.3]",
        introduced: 1,
        run: de_g08,
    },
    GoldenCase {
        id: "DE-G09",
        source: "CONSTRUCTED from [01 §7.7 #44 s.13b(2)]",
        introduced: 1,
        run: de_g09,
    },
    GoldenCase {
        id: "DE-G10",
        source: "CONSTRUCTED from [01 §7.7 #44 s.13b(2) Nr.10]",
        introduced: 1,
        run: de_g10,
    },
    GoldenCase {
        id: "DE-G12",
        source: "CONSTRUCTED from [01 §7.7 #54 s.20 S.1 Nr.1]",
        introduced: 1,
        run: de_g12,
    },
    GoldenCase {
        id: "DE-G14",
        source: "CONSTRUCTED from [01 §7.7 #69 Rn.4]",
        introduced: 1,
        run: de_g14,
    },
    GoldenCase {
        id: "DE-G16",
        source: "CONSTRUCTED from [01 §7.7 #48 s.15(1) S.2][01 §7.7 #42 s.12(1)]",
        introduced: 1,
        run: de_g16,
    },
    GoldenCase {
        id: "DE-G18",
        source: "CONSTRUCTED from [01 §7.7 #42 s.12(1)][01 §7.7 #52 s.17(1)]",
        introduced: 1,
        run: de_g18,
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
        assert_eq!(results.len(), CASES.len() * DeCartridge.module_versions().len());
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
        assert!(!source_is_cited("[01 §3.7 #27 Art.3]"));
    }

    #[test]
    fn a_code_of_the_other_side_or_of_another_cartridge_is_refused() {
        let wrong = facts(CartDocumentKind::SalesInvoice, &[(10_000, "de.p.19")]);
        assert_eq!(DeCartridge.rule_needs(1, &wrong), Err(TaxError::UnsupportedTreatment));
        let unknown = facts(CartDocumentKind::SalesInvoice, &[(10_000, "uk.s.std")]);
        assert_eq!(DeCartridge.rule_needs(1, &unknown), Err(TaxError::UnsupportedTreatment));
        let sale = facts(CartDocumentKind::SalesInvoice, &[(10_000, "de.s.19")]);
        assert_eq!(DeCartridge.rule_needs(2, &sale), Err(TaxError::UnsupportedTreatment));
        assert_eq!(
            DeCartridge.determine_tax(1, &sale, &[LineRules::default()]),
            Err(TaxError::RuleMissing("de.vat.rate.standard".to_owned()))
        );
    }

    #[test]
    fn gas_and_heat_need_their_own_rule_and_take_the_reduced_rate() {
        let sale = facts(CartDocumentKind::SalesInvoice, &[(10_000, "de.s.7gh")]);
        let needs = DeCartridge.rule_needs(1, &sale).expect("needs");
        assert_eq!(needs.lines[0].rule_ids, ["de.vat.rate.reduced", "de.vat.rate.gasheat"]);
        let components = compute(1, &sale);
        assert_eq!((components[0].component.as_str(), base_tax(&components[0])), ("out.7", (10_000, 700)));
        assert_eq!(components[0].rule_version_ids.len(), 2);
        let mut rules = rules_of(1, &sale);
        rules[0].rules.pop();
        assert_eq!(
            DeCartridge.determine_tax(1, &sale, &rules),
            Err(TaxError::RuleMissing("de.vat.rate.gasheat".to_owned()))
        );
    }

    #[test]
    fn a_small_business_recovers_no_input_tax_and_still_owes_the_recipients_tax() {
        let small = settings(&[("de.vat_regime", "kleinunternehmer")]);
        let mut bill = facts(CartDocumentKind::PurchaseBill, &[(10_000, "de.p.19"), (10_000, "de.p.rc.nx")]);
        bill.configuration = small;
        let components = compute(1, &bill);
        let shape: Vec<(&str, CartRole, Option<&str>, i64)> = components
            .iter()
            .map(|c| (c.component.as_str(), c.role, c.account_role.as_deref(), c.tax.minor))
            .collect();
        assert_eq!(
            shape,
            [
                ("in.19", CartRole::InputIrrecoverable, None, 1_900),
                ("rc.nx", CartRole::ReverseChargeOutput, Some("reverse_charge_output_tax"), 1_900),
                ("rc.irr", CartRole::ReverseChargeInput, None, 1_900),
            ]
        );
    }

    #[test]
    fn the_minimum_is_measured_without_tax_and_a_price_in_between_is_refused() {
        let decide = |minor: i64| {
            let mut bill = facts(CartDocumentKind::PurchaseBill, &[(minor, "de.p.rc.n10")]);
            bill.price_mode = CartPriceMode::Inclusive;
            let rules = rules_of(1, &bill);
            DeCartridge
                .determine_tax(1, &bill, &rules)
                .map(|treatment| treatment.lines[0].treatment.clone())
        };
        // 5,950.00 with tax is 5,000.00 without: the recipient owes the tax.
        assert_eq!(decide(595_000).as_deref(), Ok("de.p.rc.nx"));
        // 4,999.99 is under the minimum whether or not it holds tax.
        assert_eq!(decide(499_999).as_deref(), Ok("de.p.19"));
        // 5,500.00 meets it only if it holds no tax: the human names the treatment.
        assert_eq!(decide(550_000), Err(TaxError::UnsupportedTreatment));
        // A credit note follows the bill it corrects, which the human names.
        let credit = facts(CartDocumentKind::PurchaseCreditNote, &[(500_000, "de.p.rc.n10")]);
        assert_eq!(DeCartridge.rule_needs(1, &credit), Err(TaxError::UnsupportedTreatment));
    }

    #[test]
    fn a_reverse_charge_price_holds_no_tax_in_either_price_mode() {
        let mut bill = facts(CartDocumentKind::PurchaseBill, &[(100_000, "de.p.rc.n3"), (11_900, "de.p.19")]);
        bill.price_mode = CartPriceMode::Inclusive;
        let components = compute(1, &bill);
        assert_eq!(base_tax(&components[0]), (100_000, 19_000));
        assert_eq!(base_tax(&components[1]), (100_000, 19_000));
        assert_eq!(base_tax(&components[2]), (10_000, 1_900));
    }

    #[test]
    fn import_vat_is_the_amount_on_the_customs_notice_in_both_price_modes() {
        // Customs assessed 950.00 on a notice of 2026-03-12, entered on 2026-03-16.
        let mut bill = facts(CartDocumentKind::PurchaseBill, &[(95_000, "de.p.imp")]);
        bill.dates = dates("2026-03-16", Some("2026-03-12"), None);
        let needs = DeCartridge.rule_needs(1, &bill).expect("needs");
        assert_eq!(needs.lines[0].reference_date, "2026-03-12");
        assert_eq!(needs.lines[0].rule_ids, ["de.vat.import"]);
        for mode in [CartPriceMode::Exclusive, CartPriceMode::Inclusive] {
            bill.price_mode = mode;
            let components = compute(1, &bill);
            assert_eq!(components.len(), 1);
            let only = &components[0];
            assert_eq!((only.component.as_str(), only.role), ("in.imp", CartRole::InputRecoverable));
            assert_eq!((base_tax(only), only.account_role.as_deref()), ((0, 95_000), Some("input_tax")));
        }
        // Without the rule in force the line is refused; a small business recovers nothing.
        assert_eq!(
            DeCartridge.determine_tax(1, &bill, &[LineRules::default()]),
            Err(TaxError::RuleMissing("de.vat.import".to_owned()))
        );
        bill.configuration = settings(&[("de.vat_regime", "kleinunternehmer")]);
        let components = compute(1, &bill);
        assert_eq!((components[0].role, components[0].account_role.as_deref()), (CartRole::InputIrrecoverable, None));
        assert_eq!(base_tax(&components[0]), (0, 95_000));
    }

    #[test]
    fn input_tax_waits_for_the_bill_and_a_finalised_period_refuses() {
        // Supplied in March, bill held in April: April.
        assert_eq!(
            period_of(1, CartRole::InputRecoverable, "2026-04-03", "2026-03-28", Some("2026-04-02")).as_deref(),
            Ok("2026-04")
        );
        // Bill held before the supply: the month of the supply.
        assert_eq!(
            period_of(1, CartRole::InputRecoverable, "2026-03-20", "2026-04-02", Some("2026-03-20")).as_deref(),
            Ok("2026-04")
        );
        // Output tax follows the supply alone.
        assert_eq!(
            period_of(1, CartRole::Output, "2026-04-03", "2026-03-28", Some("2026-04-02")).as_deref(),
            Ok("2026-03")
        );
        // So does the tax the recipient owes: issued 20 March, held 2 April, still March.
        assert_eq!(
            period_of(1, CartRole::ReverseChargeInput, "2026-04-03", "2026-03-20", Some("2026-04-02")).as_deref(),
            Ok("2026-03")
        );
        let monthly = settings(&[("de.ustva_frequency", "monthly")]);
        let mut periods = DeCartridge
            .statutory_calendar(1, &ustva(), &monthly, "2026-03-28")
            .expect("periods");
        for period in &mut periods {
            period.state = CartPeriodState::Finalised;
        }
        let facts = PeriodFacts {
            event: PeriodEvent::Document,
            date: "2026-03-28".to_owned(),
            reference_date: "2026-03-28".to_owned(),
            received_date: None,
            role: CartRole::Output,
            periods,
        };
        assert_eq!(
            DeCartridge.statutory_period_of(1, &ustva(), &facts),
            Err(TaxError::NoStatutoryPeriod)
        );
    }

    #[test]
    fn a_vault_with_no_return_takes_no_period_and_an_unset_frequency_refuses() {
        let facts = |periods| PeriodFacts {
            event: PeriodEvent::Document,
            date: "2026-03-28".to_owned(),
            reference_date: "2026-03-28".to_owned(),
            received_date: None,
            role: CartRole::Output,
            periods,
        };
        // No frequency chosen: the calendar is empty and the document is refused.
        assert_eq!(
            DeCartridge.statutory_period_of(1, &ustva(), &facts(Vec::new())),
            Err(TaxError::NoStatutoryPeriod)
        );
        assert_eq!(
            DeCartridge.statutory_period_of(1, &ObligationId("recap".to_owned()), &facts(Vec::new())),
            Err(TaxError::UnsupportedTreatment)
        );
    }
}
