//! The United Kingdom cartridge: identity, module version, configuration
//! schema, obligations and the data of its pack (S09).
//!
//! The crate does no input or output (INV-C09). The pack's data files are
//! compiled in as text; the pack itself is built and signed outside this
//! repository by the publisher, whose key never enters it.
#![forbid(unsafe_code)]

use aurion_cartridge_api::{
    CartPeriod, CartTaxCode, Cartridge, CartridgeKind, ComputedComponent, ConfigIssue, ConfigKey,
    ConfigKind, ConfigurationSchema, ConfigurationValues, LineRules, ObligationId,
    PeriodAssignment, PeriodFacts, ReturnFacts, ReturnLine, RuleNeeds, TaxError, TaxFacts,
    TaxTreatment, check_against_schema,
};

pub mod golden;
pub mod modules;
pub use modules::v1 as tax;

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "uk";

/// The one module version of S09. S10 extends the module, not this number's
/// meaning: a pack names the module version its data is written for.
pub const MODULE_VERSION: u64 = 1;

/// `covers_from` of the pack: no rule version starts before it.
pub const COVERS_FROM: &str = "2008-12-01";

/// The dated rate and regime rules (`rules` content class).
pub const RULES: &str = include_str!("../data/rules.json");

/// The dated layouts of the VAT return (`report_maps` content, S11): the nine boxes with
/// their selectors over stored tax components.
pub const RETURNS: &str = include_str!("../data/returns.json");

/// The VAT accounts of a UK vault (`chart_template` content class, S10): only the
/// accounts the account-role map names; every other account is the owner's own.
pub const CHART: &str = include_str!("../data/chart.json");

/// The account-role map (`account_roles` content class, S10): which VAT account
/// each tax component posts to.
pub const ROLES: &str = include_str!("../data/roles.json");

/// Announced changes that are not law yet (`watch_list` content class). They
/// alter no computed value.
pub const WATCH_LIST: &str = include_str!("../data/watch.json");

/// The United Kingdom cartridge.
pub struct UkCartridge;

/// The one instance the app compiles in.
pub static UK: UkCartridge = UkCartridge;

/// The obligations the cartridge declares: the VAT return.
#[must_use]
pub fn obligations() -> Vec<ObligationId> {
    vec![ObligationId("uk.vat_return".to_owned())]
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

/// The configuration keys a UK pack declares (06 section 7.7, United Kingdom
/// flags): registration, scheme, stagger group, rounding and retailer.
#[must_use]
pub fn configuration_schema() -> ConfigurationSchema {
    ConfigurationSchema {
        keys: vec![
            key("vat.registered", ConfigKind::Bool, "true"),
            key("vat.scheme", choice(&["standard", "cash"]), "standard"),
            key(
                "vat.period",
                choice(&["stagger_1", "stagger_2", "stagger_3", "monthly"]),
                "stagger_1",
            ),
            key("vat.rounding", choice(&["line", "document_down"]), "line"),
            key("vat.retailer", ConfigKind::Bool, "false"),
        ],
    }
}

impl Cartridge for UkCartridge {
    fn id(&self) -> &str {
        ID
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::National
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION, modules::v2::MODULE_VERSION, modules::v3::MODULE_VERSION]
    }

    /// The generic schema check, plus the guard of 06: a retailer may not
    /// choose `document_down` rounding (`vat.retailer` with `vat.rounding`).
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        let mut issues = check_against_schema(schema, values);
        let get = |name: &str| values.0.get(name).map(String::as_str);
        if get("vat.retailer") == Some("true") && get("vat.rounding") == Some("document_down") {
            issues.push(ConfigIssue {
                key: "vat.rounding".to_owned(),
                reason: "a retailer cannot use document round-down".to_owned(),
            });
        }
        issues
    }

    fn guided_change(&self, key: &str, from: &str, to: &str) -> Option<String> {
        (key == "vat.scheme" && from == "cash" && to != "cash").then(|| {
            "leaving the cash accounting scheme goes through the guided exit at the end of a VAT \
             period, which brings all outstanding VAT into that return (HMRC VAT Notice 731, \
             section 6)"
                .to_owned()
        })
    }

    fn tax_codes(&self) -> Vec<CartTaxCode> {
        tax::tax_codes()
    }

    fn rule_needs(&self, module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
        let module_version = modules::v3::rules_of(module_version);
        match module_version {
            modules::v2::MODULE_VERSION => modules::v2::rule_needs(module_version, facts),
            _ => tax::rule_needs(module_version, facts),
        }
    }

    fn determine_tax(
        &self,
        module_version: u64,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<TaxTreatment, TaxError> {
        let module_version = modules::v3::rules_of(module_version);
        match module_version {
            modules::v2::MODULE_VERSION => modules::v2::determine_tax(module_version, facts, rules),
            _ => tax::determine_tax(module_version, facts, rules),
        }
    }

    fn compute_tax(
        &self,
        module_version: u64,
        treatment: &TaxTreatment,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<Vec<ComputedComponent>, TaxError> {
        let module_version = modules::v3::rules_of(module_version);
        match module_version {
            modules::v2::MODULE_VERSION => {
                modules::v2::compute_tax(module_version, treatment, facts, rules)
            }
            _ => tax::compute_tax(module_version, treatment, facts, rules),
        }
    }

    fn obligations(&self) -> Vec<ObligationId> {
        obligations()
    }

    fn component_name(&self, module_version: u64, tax_code: &str) -> Option<String> {
        modules::v2::component_name(modules::v3::rules_of(module_version), tax_code)
    }

    fn report_map(&self, module_version: u64) -> Option<&'static str> {
        match module_version {
            modules::v2::MODULE_VERSION => Some(RETURNS),
            modules::v3::MODULE_VERSION => Some(modules::v3::RETURNS),
            _ => None,
        }
    }

    fn statutory_calendar(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        configuration: &ConfigurationValues,
        date: &str,
    ) -> Result<Vec<CartPeriod>, TaxError> {
        modules::v2::calendar(modules::v3::rules_of(module_version), obligation, configuration, date)
    }

    fn statutory_period_of(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        facts: &PeriodFacts,
    ) -> Result<PeriodAssignment, TaxError> {
        modules::v2::statutory_period_of(modules::v3::rules_of(module_version), obligation, facts)
    }

    fn return_lines(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        facts: &ReturnFacts,
    ) -> Result<Vec<ReturnLine>, TaxError> {
        modules::v2::return_lines(modules::v3::rules_of(module_version), obligation, facts)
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
    fn the_five_keys_are_declared_with_their_defaults() {
        let schema = configuration_schema();
        let names: Vec<&str> = schema.keys.iter().map(|key| key.key.as_str()).collect();
        assert_eq!(
            names,
            [
                "vat.registered",
                "vat.scheme",
                "vat.period",
                "vat.rounding",
                "vat.retailer"
            ]
        );
        assert!(check_against_schema(&schema, &values(&[])).is_empty());
    }

    #[test]
    fn a_value_outside_a_key_is_refused_and_a_known_one_is_accepted() {
        let schema = configuration_schema();
        let cartridge = UkCartridge;
        assert!(
            cartridge
                .check_configuration(&schema, &values(&[("vat.period", "stagger_2")]))
                .is_empty()
        );
        for (key, value) in [
            ("vat.period", "weekly"),
            ("vat.scheme", "flat"),
            ("vat.nothing", "x"),
        ] {
            let issues = cartridge.check_configuration(&schema, &values(&[(key, value)]));
            assert_eq!(issues.len(), 1, "{key}={value}");
        }
    }

    #[test]
    fn a_retailer_cannot_choose_document_round_down() {
        let schema = configuration_schema();
        let issues = UkCartridge.check_configuration(
            &schema,
            &values(&[("vat.retailer", "true"), ("vat.rounding", "document_down")]),
        );
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].key, "vat.rounding");
    }

    #[test]
    fn the_cartridge_declares_the_vat_return() {
        assert_eq!(obligations(), [ObligationId("uk.vat_return".to_owned())]);
        assert_eq!(UkCartridge.module_versions(), &[1, 2, 3]);
    }

    #[test]
    fn no_rule_version_starts_before_covers_from_or_on_an_open_date() {
        // Dates are plain text of the form YYYY-MM-DD, so text order is date order.
        for version in RULES.split("\"valid_from\": \"").skip(1) {
            let date = &version[..10];
            assert!(date >= COVERS_FROM, "{date}");
        }
        // UK-U19 is open: the reduced domestic electricity rate before 2026-10-01 is not shipped.
        assert!(!RULES.contains("uk.err.") && !RULES.contains("car_lease_block"));
    }
}
