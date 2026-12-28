//! The United Arab Emirates cartridge (S15): identity, module version, configuration
//! schema, obligations and the data of its pack. Mainland and free zone are modes of
//! one cartridge (`ae.mode`), not two products.
//!
//! Module version 1 (S16) decides VAT on invoices, bills and credit notes and assigns each
//! component to its quarterly VAT period. Module version 2 (S17) adds the VAT201 draft and
//! routes a component of a Finalised period. The crate does no input or output (INV-C09).
#![forbid(unsafe_code)]

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartPeriod, CartRole, CartTaxCode, RoutedWatch, Cartridge, CartridgeKind, ComputedComponent, ConfigIssue, ConfigKey,
    ConfigKind, ConfigurationSchema, ConfigurationValues, LineRules, ObligationId,
    PeriodAssignment, PeriodFacts, RuleNeeds, TaxError, TaxFacts, TaxTreatment,
    check_against_schema, tax::days_from_date,
};

pub mod golden;
pub mod modules;
use modules::v1 as tax;
use modules::v2;

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "ae";

/// The first module version: tax on documents (S16).
pub const MODULE_VERSION: u64 = tax::MODULE_VERSION;

/// Version 2 shares version 1's calendar and computation.
fn shared(module_version: u64) -> u64 {
    match module_version {
        v2::MODULE_VERSION => MODULE_VERSION,
        other => other,
    }
}

/// `covers_from` of the pack: VAT at 5% from 1 January 2018 [01 §3.7 #27 Art.3].
pub const COVERS_FROM: &str = "2018-01-01";

/// The dated rules (`rules` content class).
pub const RULES: &str = include_str!("../data/rules.json");

/// The VAT accounts of a UAE vault (`chart_template`).
pub const CHART: &str = include_str!("../data/chart.json");

/// The account-role map (`account_roles`).
pub const ROLES: &str = include_str!("../data/roles.json");

/// The default ledger policy (`ledger_policy`): 18 months at most, the first-year limit
/// of the companies law [01 §3.7 #50 Art.28(1)].
pub const POLICY: &str = include_str!("../data/policy.json");

/// The tracking categories (`tracking_categories`): the Emirate of a sales line and
/// the free-zone income class.
pub const TRACKING: &str = include_str!("../data/tracking.json");

/// The close-checklist items the cartridge declares (`checklist_rules`): a bill still open
/// after the unpaid window [01 §3.7 #28 Art.54(2)], an income line with no qualifying-income
/// class in free-zone mode [01 §3.7 #9 Arts.2(2)(a), 3, 5(2)], and the note on an unallocated
/// receipt [01 §3.7 #27 Art.25].
pub const CHECKLIST: &str = include_str!("../data/checklist.json");

/// Announced changes that are not law yet (`watch_list`): none.
pub const WATCH_LIST: &str = include_str!("../data/watch.json");

/// The VAT obligation (VAT201).
pub const VAT: &str = "ae.vat";

/// The seven Emirates, the values of `ae.emirate` and `ae.establishment_emirate`.
pub const EMIRATES: [&str; 7] = [
    "abu_dhabi",
    "dubai",
    "sharjah",
    "ajman",
    "umm_al_quwain",
    "ras_al_khaimah",
    "fujairah",
];

/// The United Arab Emirates cartridge.
pub struct AeCartridge;

/// The one instance the app compiles in.
pub static AE: AeCartridge = AeCartridge;

/// The obligations the cartridge declares: the VAT return.
#[must_use]
pub fn obligations() -> Vec<ObligationId> {
    vec![ObligationId(VAT.to_owned())]
}

fn key(name: &str, kind: ConfigKind, default: &str) -> ConfigKey {
    ConfigKey {
        key: name.to_owned(),
        kind,
        default: default.to_owned(),
    }
}

fn choice(values: &[&str]) -> ConfigKind {
    ConfigKind::Choice(values.iter().map(|value| (*value).to_owned()).collect())
}

/// The configuration keys of the outline (06, United Arab Emirates, Books).
#[must_use]
pub fn configuration_schema() -> ConfigurationSchema {
    ConfigurationSchema {
        keys: vec![
            key("ae.mode", choice(&["mainland", "free_zone"]), "mainland"),
            key("ae.designated_zone", ConfigKind::Bool, "false"),
            key("ae.vat_registered", ConfigKind::Bool, "true"),
            key("ae.vat_first_period_end", ConfigKind::Text, ""),
            key("ae.establishment_emirate", choice(&EMIRATES), "dubai"),
        ],
    }
}

/// Whether `date` (`YYYY-MM-DD`) is the last day of its month: the next day is the
/// first of the following month.
fn is_month_end(date: &str) -> bool {
    let (Some(day), Ok(year), Ok(month)) = (
        days_from_date(date),
        date.get(..4).unwrap_or("").parse::<u32>(),
        date.get(5..7).unwrap_or("").parse::<u32>(),
    ) else {
        return false;
    };
    let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    days_from_date(&format!("{next_year:04}-{next_month:02}-01")) == Some(day + 1)
}

impl Cartridge for AeCartridge {
    fn id(&self) -> &str {
        ID
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::National
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION, v2::MODULE_VERSION]
    }

    /// The generic schema check, plus: the first VAT period end, when set, is a real
    /// month-end date on or after `covers_from` (periods are generated from it).
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        let mut issues = check_against_schema(schema, values);
        let end = values.0.get("ae.vat_first_period_end").filter(|end| !end.is_empty());
        if end.is_some_and(|end| !is_month_end(end) || end.as_str() < COVERS_FROM) {
            issues.push(ConfigIssue {
                key: "ae.vat_first_period_end".to_owned(),
                reason: "the first VAT period must end on the last day of a month, on or after \
                         2018-01-01"
                    .to_owned(),
            });
        }
        issues
    }

    fn obligations(&self) -> Vec<ObligationId> {
        obligations()
    }

    fn tax_codes(&self) -> Vec<CartTaxCode> {
        tax::tax_codes()
    }

    fn rule_needs(&self, module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
        tax::rule_needs(shared(module_version), facts)
    }

    fn determine_tax(
        &self,
        module_version: u64,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<TaxTreatment, TaxError> {
        tax::determine_tax(shared(module_version), facts, rules)
    }

    fn compute_tax(
        &self,
        module_version: u64,
        treatment: &TaxTreatment,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<Vec<ComputedComponent>, TaxError> {
        tax::compute_tax(shared(module_version), treatment, facts, rules)
    }

    fn component_name(&self, module_version: u64, tax_code: &str) -> Option<String> {
        tax::component_name(shared(module_version), tax_code)
    }

    fn statutory_calendar(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        configuration: &ConfigurationValues,
        date: &str,
    ) -> Result<Vec<CartPeriod>, TaxError> {
        tax::calendar(shared(module_version), obligation, configuration, date)
    }

    fn statutory_period_of(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        facts: &PeriodFacts,
    ) -> Result<PeriodAssignment, TaxError> {
        match module_version {
            v2::MODULE_VERSION => v2::statutory_period_of(module_version, obligation, facts),
            _ => tax::statutory_period_of(module_version, obligation, facts),
        }
    }

    fn report_map(&self, module_version: u64) -> Option<&'static str> {
        (module_version == v2::MODULE_VERSION).then_some(v2::RETURNS)
    }

    fn routed_from(
        &self,
        module_version: u64,
        kind: CartDocumentKind,
        role: CartRole,
        dates: &CartDates,
        reference_override: Option<&str>,
    ) -> Option<String> {
        (module_version == v2::MODULE_VERSION)
            .then(|| v2::routed_from(kind, role, dates, reference_override))
    }

    fn routed_watch(&self, module_version: u64) -> Option<RoutedWatch> {
        (module_version == v2::MODULE_VERSION).then(v2::routed_watch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> ConfigurationValues {
        ConfigurationValues(
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        )
    }

    #[test]
    fn the_five_keys_are_declared_and_their_defaults_pass() {
        let schema = configuration_schema();
        let names: Vec<&str> = schema.keys.iter().map(|key| key.key.as_str()).collect();
        assert_eq!(
            names,
            [
                "ae.mode",
                "ae.designated_zone",
                "ae.vat_registered",
                "ae.vat_first_period_end",
                "ae.establishment_emirate"
            ]
        );
        assert!(AE.check_configuration(&schema, &values(&[])).is_empty());
    }

    #[test]
    fn a_value_outside_a_key_is_refused() {
        let schema = configuration_schema();
        assert!(
            AE.check_configuration(&schema, &values(&[("ae.mode", "free_zone")]))
                .is_empty()
        );
        for (key, value) in [
            ("ae.mode", "offshore"),
            ("ae.establishment_emirate", "muscat"),
            ("ae.vat_first_period_end", "2026-02-27"),
            ("ae.vat_first_period_end", "2017-12-31"),
            ("ae.vat_first_period_end", "2026-13-31"),
        ] {
            let issues = AE.check_configuration(&schema, &values(&[(key, value)]));
            assert_eq!(issues.len(), 1, "{key}={value}");
        }
    }

    #[test]
    fn month_ends_are_recognised_across_february_and_december() {
        assert!(is_month_end("2024-02-29"));
        assert!(!is_month_end("2024-02-28"));
        assert!(is_month_end("2026-02-28"));
        assert!(is_month_end("2026-12-31"));
        assert!(is_month_end("2026-03-31"));
        assert!(!is_month_end("2026-04-31"));
    }

    #[test]
    fn the_cartridge_declares_the_vat_obligation_and_its_thirteen_codes() {
        assert_eq!(obligations(), [ObligationId("ae.vat".to_owned())]);
        assert_eq!(AE.module_versions(), &[1, 2]);
        assert_eq!(AE.tax_codes().len(), 13);
    }

    #[test]
    fn the_checklist_window_is_the_unpaid_window_rule_and_names_a_declared_category() {
        // One fact in two places: the window of `ae.vat.unpaid_window` and of the checklist item.
        assert!(RULES.contains(r#""payload": {"months": 6, "from": "agreed_payment_date"}"#));
        assert!(CHECKLIST.contains(r#""parameters": {"months": 6}"#));
        assert!(CHECKLIST.contains(r#""category": "ae.qfzp_class""#));
        assert!(TRACKING.contains(r#""ae.qfzp_class""#));
    }

    #[test]
    fn no_rule_version_starts_before_covers_from() {
        for version in RULES.split("\"valid_from\": \"").skip(1) {
            let date = &version[..10];
            assert!(date >= COVERS_FROM, "{date}");
        }
        // AE-U16 closed by the research session: the three rules are shipped.
        assert!(RULES.contains("unpaid_window") && RULES.contains("err.limit") && RULES.contains("vd.days"));
    }
}
