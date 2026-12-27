//! The France cartridge (S21): identity, module version, configuration schema, the CA3
//! obligation with its calendar and due day, and the data of its pack.
//!
//! S21 ships data and the calendar: the module decides no tax yet (S22), so every tax
//! function keeps the trait's refusal. The crate does no input or output (INV-C09).
#![forbid(unsafe_code)]

mod calendar;

use aurion_cartridge_api::{
    CartDueDate, CartPeriod, Cartridge, CartridgeKind, ConfigIssue, ConfigKey, ConfigKind,
    ConfigurationSchema, ConfigurationValues, ObligationId, ResolvedRule, TaxError,
    check_against_schema,
};

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "fr";

/// The one module version of S21.
pub const MODULE_VERSION: u64 = 1;

/// `covers_from` of the pack: the 20% and 10% rates from 1 January 2014 [01 §8.7 #31].
pub const COVERS_FROM: &str = "2014-01-01";

/// The dated rules (`rules` content class).
pub const RULES: &str = include_str!("../data/rules.json");

/// The VAT accounts of a French vault (`chart_template`): numbers and labels as the plan de
/// comptes of règlement ANC n° 2014-03 prints them, with its source line (research FR-U01,
/// FR-U02). The reverse-charge, deferred-VAT and rounding accounts are not in that plan and
/// wait for the Owner's numbers.
pub const CHART: &str = include_str!("../data/chart.json");

/// The account-role map (`account_roles`): the two roles the plan names an account for.
pub const ROLES: &str = include_str!("../data/roles.json");

/// The strict ledger policy (`ledger_policy`): no reopened year, no adjustment period, no
/// lock-date move back, no posting into a month once the next has ended, twelve months at
/// most and no long-year exception (06, France, Books; research FR-U18).
pub const POLICY: &str = include_str!("../data/policy.json");

/// The numbering scheme (`numbering`): one gapless sequence per journal, never restarted.
pub const NUMBERING: &str = include_str!("../data/numbering.json");

/// Changes this pack tells the reader about (`watch_list`).
pub const WATCH_LIST: &str = include_str!("../data/watch.json");

/// The CA3 return obligation.
pub const CA3: &str = "fr.ca3";

/// The rule that holds the due day of the CA3.
pub const CA3_DUE: &str = "fr.ca3.due";

/// The values of `fr.ca3_periodicity`.
pub const PERIODICITIES: [&str; 2] = ["monthly", "quarterly"];

/// The France cartridge.
pub struct FrCartridge;

/// The one instance the app compiles in.
pub static FR: FrCartridge = FrCartridge;

/// The obligations the cartridge declares: the CA3. The recapitulative statement joins it
/// in S25.
#[must_use]
pub fn obligations() -> Vec<ObligationId> {
    vec![ObligationId(CA3.to_owned())]
}

fn key(name: &str, kind: ConfigKind, default: &str) -> ConfigKey {
    ConfigKey {
        key: name.to_owned(),
        kind,
        default: default.to_owned(),
    }
}

/// The configuration keys of the outline (06, France, Books, "Mode, flags"). The periodicity
/// has no default: the law's tests change on 2027-01-01 and are the Owner's to attest, so
/// the key is text that `check_configuration` holds to its two values.
#[must_use]
pub fn configuration_schema() -> ConfigurationSchema {
    let regimes = ["normal", "franchise"].map(str::to_owned).to_vec();
    ConfigurationSchema {
        keys: vec![
            key("fr.regime", ConfigKind::Choice(regimes), "normal"),
            key("fr.debit_option", ConfigKind::Bool, "false"),
            key("fr.ca3_periodicity", ConfigKind::Text, ""),
        ],
    }
}

impl Cartridge for FrCartridge {
    fn id(&self) -> &str {
        ID
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::National
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION]
    }

    /// The generic schema check, plus the text key: the periodicity is one of its two values.
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        let mut issues = check_against_schema(schema, values);
        let periodicity = values.0.get("fr.ca3_periodicity").map(String::as_str);
        if periodicity.is_some_and(|value| !value.is_empty() && !PERIODICITIES.contains(&value)) {
            issues.push(ConfigIssue {
                key: "fr.ca3_periodicity".to_owned(),
                reason: "the CA3 is monthly or quarterly".to_owned(),
            });
        }
        issues
    }

    fn obligations(&self) -> Vec<ObligationId> {
        obligations()
    }

    fn statutory_calendar(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        configuration: &ConfigurationValues,
        date: &str,
    ) -> Result<Vec<CartPeriod>, TaxError> {
        calendar::periods(module_version, obligation, configuration, date)
    }

    fn deadline_needs(&self, module_version: u64, obligation: &ObligationId) -> Vec<String> {
        if module_version == MODULE_VERSION && obligation.0 == CA3 {
            vec![CA3_DUE.to_owned()]
        } else {
            Vec::new()
        }
    }

    fn due_date(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        _configuration: &ConfigurationValues,
        period: &CartPeriod,
        rules: &[ResolvedRule],
    ) -> Option<CartDueDate> {
        calendar::due_date(module_version, obligation, period, rules)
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
    fn the_three_keys_are_declared_and_their_defaults_pass() {
        let schema = configuration_schema();
        let names: Vec<&str> = schema.keys.iter().map(|key| key.key.as_str()).collect();
        assert_eq!(names, ["fr.regime", "fr.debit_option", "fr.ca3_periodicity"]);
        assert!(FR.check_configuration(&schema, &values(&[])).is_empty());
    }

    #[test]
    fn a_value_outside_a_key_is_refused() {
        let schema = configuration_schema();
        for (key, value) in [
            ("fr.regime", "franchise"),
            ("fr.debit_option", "true"),
            ("fr.ca3_periodicity", "monthly"),
            ("fr.ca3_periodicity", "quarterly"),
        ] {
            assert!(FR.check_configuration(&schema, &values(&[(key, value)])).is_empty(), "{key}={value}");
        }
        for (key, value) in [
            ("fr.regime", "simplified"),
            ("fr.debit_option", "yes"),
            ("fr.ca3_periodicity", "yearly"),
            ("fr.unknown", "1"),
        ] {
            let issues = FR.check_configuration(&schema, &values(&[(key, value)]));
            assert_eq!(issues.len(), 1, "{key}={value}");
        }
    }

    #[test]
    fn the_cartridge_declares_the_ca3_and_decides_no_tax_yet() {
        assert_eq!(obligations(), [ObligationId("fr.ca3".to_owned())]);
        assert_eq!(FR.module_versions(), &[1]);
        assert!(FR.tax_codes().is_empty());
        assert_eq!(FR.deadline_needs(1, &ObligationId(CA3.to_owned())), ["fr.ca3.due"]);
        assert!(FR.deadline_needs(1, &ObligationId("recap".to_owned())).is_empty());
    }

    #[test]
    fn no_rule_version_starts_before_covers_from() {
        let starts: Vec<&str> = RULES.split("\"valid_from\": \"").skip(1).map(|version| &version[..10]).collect();
        assert_eq!(starts.len(), 18);
        assert!(starts.iter().all(|date| *date >= COVERS_FROM), "{starts:?}");
        // What the research left open is not shipped: the rates before 2014 and the
        // franchise ceilings before 2025.
        assert!(!RULES.contains("0.196") && !RULES.contains("0.07\"") && !RULES.contains("91900"));
    }

    #[test]
    fn the_chart_is_the_published_plan_with_its_source_and_the_policy_is_strict() {
        assert!(CHART.contains("Autorité des normes comptables") && CHART.contains("Licence Ouverte 2.0"));
        assert_eq!(CHART.matches("\"code\"").count(), 9);
        for role in ROLES.split("\"account\": \"").skip(1) {
            let code = role.split('"').next().unwrap_or_default();
            assert!(CHART.contains(&format!("\"code\": \"{code}\"")), "{code}");
        }
        for refused in ["\"year_reopen_allowed\": false", "\"adjustment_period_allowed\": false", "\"lock_move_back_allowed\": false"] {
            assert!(POLICY.contains(refused), "{refused}");
        }
        assert!(POLICY.contains("refused_after_following_period_ends"));
        assert!(POLICY.contains("\"max_year_months\": 12") && POLICY.contains("\"long_year_exceptions\": []"));
        assert!(NUMBERING.contains("continuous"));
    }
}
