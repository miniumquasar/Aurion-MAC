//! The United Arab Emirates cartridge (S15): identity, module version, configuration
//! schema, obligations and the data of its pack. Mainland and free zone are modes of
//! one cartridge (`ae.mode`), not two products.
//!
//! S15 ships data only: the module decides no tax yet (S16), so every tax function
//! keeps the trait's refusal. The crate does no input or output (INV-C09).
#![forbid(unsafe_code)]

use aurion_cartridge_api::{
    Cartridge, CartridgeKind, ConfigIssue, ConfigKey, ConfigKind, ConfigurationSchema,
    ConfigurationValues, ObligationId, check_against_schema, tax::days_from_date,
};

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "ae";

/// The one module version of S15.
pub const MODULE_VERSION: u64 = 1;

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
        &[MODULE_VERSION]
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
    fn the_cartridge_declares_the_vat_obligation_and_decides_no_tax_yet() {
        assert_eq!(obligations(), [ObligationId("ae.vat".to_owned())]);
        assert_eq!(AE.module_versions(), &[1]);
        assert!(AE.tax_codes().is_empty());
    }

    #[test]
    fn no_rule_version_starts_before_covers_from() {
        for version in RULES.split("\"valid_from\": \"").skip(1) {
            let date = &version[..10];
            assert!(date >= COVERS_FROM, "{date}");
        }
        // AE-U16 is open: the unpaid window, error limit and disclosure deadline are not shipped.
        assert!(!RULES.contains("unpaid_window") && !RULES.contains("err.limit") && !RULES.contains("vd.days"));
    }
}
