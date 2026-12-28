//! The golden cases of the overlay (S26): the facts of EU-G05 to G08 and G10 of
//! `06_CARTRIDGE_CONTRACT.md`, each run through the version dispatch on every released module
//! version (D-82). Each names its source (INV-C10). The module does no input or output.

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPriceMode, Cartridge, ConfigurationValues, ENTITY_STATE, ENTITY_VAT_IDENTIFIED,
    LineRules, OVERLAY_MOVEMENT, OVERLAY_SERVICE_RULE, OverlayFact, ResolvedRule, ServiceSide,
    TaxError, TaxFacts, line_fact_key,
};

use crate::EuCartridge;

/// One golden case: the entity is identified in DE; one line of a document of 2026-09-01.
#[derive(Clone, Copy)]
pub struct GoldenCase {
    pub id: &'static str,
    pub source: &'static str,
    /// A sales invoice, or else a purchase bill.
    sold: bool,
    /// The line fact: the movement of the goods or the place rule of the service.
    line: (&'static str, &'static str),
    country: &'static str,
    business: bool,
    /// The contact's identifier counts.
    identified: bool,
    /// The seller taxes distance sales at destination, registered for the scheme.
    destination: bool,
    expected: Result<OverlayFact, ()>,
}

/// The outcome of one case on one module version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoldenResult {
    pub id: &'static str,
    pub module_version: u64,
    pub passed: bool,
    /// What came out of a failed case; empty when it passed.
    pub detail: String,
}

/// Whether `source` names its origin in the shape INV-C10 requires.
#[must_use]
pub fn source_is_cited(source: &str) -> bool {
    source.starts_with("CONSTRUCTED from [01 §6.7")
}

const GOODS: (&str, &str) = (OVERLAY_MOVEMENT, "dispatch");
const SERVICE: (&str, &str) = (OVERLAY_SERVICE_RULE, "general");
const ART_138: &str = "CONSTRUCTED from [01 §6.7 #1 Art 138(1)]";
const ART_196: &str = "CONSTRUCTED from [01 §6.7 #1 Arts 44, 196]";
const SCOPE: &str = "CONSTRUCTED from [01 §6.7 #8 Arts 2, 6(2)] and the scope of 06";
const REFUSED: Result<OverlayFact, ()> = Err(());

/// A business of France with an identifier, sold goods; each case changes what differs.
const fn case(id: &'static str, source: &'static str, expected: Result<OverlayFact, ()>) -> GoldenCase {
    GoldenCase { id, source, sold: true, line: GOODS, country: "FR", business: true, identified: true, destination: false, expected }
}

/// The cases.
#[must_use]
pub fn cases() -> Vec<GoldenCase> {
    use OverlayFact::{B2bServiceReverseCharge, DistanceSaleOss, IcAcquisitionGoods, IcSupplyGoods};
    let supply = case("EU-G05", ART_138, Ok(IcSupplyGoods));
    let service = GoldenCase { line: SERVICE, ..case("EU-G07", ART_196, Ok(B2bServiceReverseCharge(ServiceSide::Sold))) };
    let distance = GoldenCase {
        business: false,
        identified: false,
        destination: true,
        ..case("EU-G08", "CONSTRUCTED from [01 §6.7 #1 Arts 33(a), 59c]", Ok(DistanceSaleOss))
    };
    vec![
        supply,
        GoldenCase { id: "EU-G05 unchecked identifier", identified: false, expected: REFUSED, ..supply },
        GoldenCase { id: "EU-G06", sold: false, line: (OVERLAY_MOVEMENT, "arrival"), country: "AT", expected: Ok(IcAcquisitionGoods), ..supply },
        service,
        GoldenCase { id: "EU-G07 special rule", line: (OVERLAY_SERVICE_RULE, "land"), expected: REFUSED, ..service },
        GoldenCase { id: "EU-G07 to a consumer", business: false, expected: REFUSED, ..service },
        GoldenCase { id: "EU-G07 bought", sold: false, expected: Ok(B2bServiceReverseCharge(ServiceSide::Bought)), ..service },
        distance,
        GoldenCase { id: "EU-G08 taxed in the origin state", destination: false, expected: Ok(OverlayFact::None), ..distance },
        GoldenCase { id: "EU-G10 chain", source: SCOPE, line: (OVERLAY_MOVEMENT, "chain"), expected: REFUSED, ..supply },
        GoldenCase { id: "EU-G10 XI", source: SCOPE, country: "XI", expected: REFUSED, ..supply },
        GoldenCase { id: "EU-G10 DE to DE", source: SCOPE, country: "DE", expected: Ok(OverlayFact::None), ..supply },
    ]
}

fn run(case: &GoldenCase, module_version: u64) -> Result<OverlayFact, TaxError> {
    let mut configuration = ConfigurationValues::default();
    let mut set = |key: String, value: &str| configuration.0.insert(key, value.to_owned());
    set(line_fact_key(0, case.line.0), case.line.1);
    set(ENTITY_STATE.to_owned(), "DE");
    set(ENTITY_VAT_IDENTIFIED.to_owned(), "true");
    if case.destination {
        set("eu.oss_union_from".to_owned(), "2021-07-01");
        set("eu.ds_taxation".to_owned(), "destination");
        set("eu.ds_taxation_from".to_owned(), "2026-01-01");
    }
    let facts = TaxFacts {
        kind: if case.sold { CartDocumentKind::SalesInvoice } else { CartDocumentKind::PurchaseBill },
        dates: CartDates {
            date: "2026-09-01".to_owned(),
            document_date: None,
            supply_date: None,
            received_date: None,
            due_date: None,
        },
        party: CartPartyFacts {
            country: Some(case.country.to_owned()),
            tax_identifier: case.identified.then(|| format!("{}123456789", case.country)),
            identifier_state: if case.identified { CartIdentifierState::SyntaxValid } else { CartIdentifierState::Unchecked },
            kind: if case.business { CartPartyKind::Business } else { CartPartyKind::Consumer },
        },
        lines: vec![CartLine {
            amount: aurion_money::Money {
                minor: 100,
                currency: aurion_money::currency("EUR").map_err(|_| TaxError::UnsupportedTreatment)?,
            },
            tax_code: "x".to_owned(),
            original_reference_date: None,
        }],
        price_mode: CartPriceMode::Exclusive,
        configuration,
    };
    // Every rule the case may need, as the host would hand it over.
    let rules = ["eu.fact.ics", "eu.fact.ica", "eu.fact.srv", "eu.fact.ds", "eu.vat.rate.standard.FR"]
        .into_iter()
        .map(|id| (id, "{}"))
        .chain([(crate::PREFIX_LIST, r#"{"not_supported":["XI"],"prefixes":["AT","DE","FR"]}"#)])
        .map(|(id, payload)| ResolvedRule {
            rule_id: id.to_owned(),
            version_id: format!("eu/1/{id}/V1"),
            payload: payload.to_owned(),
        })
        .collect();
    let found = EuCartridge.determine_overlay_fact(module_version, &facts, &[LineRules { rules }])?;
    found.first().copied().ok_or(TaxError::UnsupportedTreatment)
}

/// Every case on every released module version it holds for.
#[must_use]
pub fn run_all() -> Vec<GoldenResult> {
    let mut results = Vec::new();
    for &module_version in EuCartridge.module_versions() {
        for case in cases() {
            let came = run(&case, module_version);
            let passed = match case.expected {
                Ok(fact) => came == Ok(fact),
                Err(()) => came == Err(TaxError::UnsupportedTreatment),
            };
            let detail = if passed { String::new() } else { format!("{came:?}") };
            results.push(GoldenResult { id: case.id, module_version, passed, detail });
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_case_passes_on_every_module_version_and_cites_a_source() {
        let results = run_all();
        assert_eq!(results.len(), 2 * cases().len());
        let failed: Vec<_> = results.iter().filter(|result| !result.passed).collect();
        assert!(failed.is_empty(), "{failed:?}");
        assert!(cases().iter().all(|case| source_is_cited(case.source)));
    }
}
