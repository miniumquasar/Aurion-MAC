//! The Germany cartridge (S18): identity, module version, configuration schema, the
//! advance-return obligation with its calendar and deadline, and the data of its pack.
//!
//! Module version 1 (S19) decides VAT on invoices, bills and credit notes and assigns each
//! component to its advance-return period. Version 2 (S20) adds the draft of that return. The
//! crate does no input or output (INV-C09).
#![forbid(unsafe_code)]

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartDueDate, RECAP, CartPeriod, CartTaxCode, Cartridge, CartridgeKind,
    CartRole, CodeBoxes, ComputedComponent, ConfigIssue, ConfigKey, ConfigKind,
    ConfigurationSchema, ConfigurationValues, DraftFacts, LineRules, ObligationId, PeriodAssignment, PeriodFacts, ResolvedRule,
    ReturnComponent, RuleNeeds, TaxError, TaxFacts, TaxTreatment, TurnoverWatch,
    check_against_schema,
};

pub mod golden;
pub mod modules;
use modules::v1 as tax;
use modules::v1::calendar;
use modules::v2;
use modules::v3;

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "de";

/// The first module version: the return calendar (S18) and tax on documents (S19).
pub const MODULE_VERSION: u64 = tax::MODULE_VERSION;

/// Versions 2 and 3 share version 1's calendar and computation.
fn shared(module_version: u64) -> u64 {
    match module_version {
        v2::MODULE_VERSION | v3::MODULE_VERSION => MODULE_VERSION,
        other => other,
    }
}

/// `covers_from` of the pack: the 19% standard rate from 1 January 2007 [01 §7.7 #42 s.12(1)].
pub const COVERS_FROM: &str = "2007-01-01";

/// The dated rules (`rules` content class).
pub const RULES: &str = include_str!("../data/rules.json");

/// The VAT accounts of a German vault (`chart_template`), written for this product; each
/// carries the position of the statutory layouts it belongs to (HGB s.266, s.275).
pub const CHART: &str = include_str!("../data/chart.json");

/// The account-role map (`account_roles`).
pub const ROLES: &str = include_str!("../data/roles.json");

/// The default ledger policy (`ledger_policy`): a financial year of twelve months at most
/// [01 §7.7 #3 s.240(2)] (research DE-U25).
pub const POLICY: &str = include_str!("../data/policy.json");

/// The close-checklist items the cartridge declares (`checklist_rules`): the note on an
/// unallocated receipt [01 §7.7 #43 s.13(1) Nr.1(a) S.4].
pub const CHECKLIST: &str = include_str!("../data/checklist.json");

/// Changes with a later start that this pack holds no rule version for (`watch_list`).
pub const WATCH_LIST: &str = include_str!("../data/watch.json");

/// The advance-return obligation (Umsatzsteuer-Voranmeldung).
pub const USTVA: &str = "de.ustva";

/// The rule that holds the deadline of the advance return.
pub const USTVA_DUE: &str = "de.ustva.due";

/// The values of `de.ustva_frequency`.
pub const FREQUENCIES: [&str; 3] = ["monthly", "quarterly", "exempt"];

/// The Germany cartridge.
pub struct DeCartridge;

/// The one instance the app compiles in.
pub static DE: DeCartridge = DeCartridge;

/// The obligations the cartridge declares: the advance return, then the recapitulative
/// statement (module version 3; an earlier one gives it no period). The return comes first:
/// the draft is built for the first.
#[must_use]
pub fn obligations() -> Vec<ObligationId> {
    vec![ObligationId(USTVA.to_owned()), ObligationId(RECAP.to_owned())]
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

/// The configuration keys of the outline (06, Germany, Books, "Flags"). The return frequency
/// has no default: the law's tests on prior-year tax are the Owner's to attest, so the key
/// is text that `check_configuration` holds to its three values.
#[must_use]
pub fn configuration_schema() -> ConfigurationSchema {
    ConfigurationSchema {
        keys: vec![
            key("de.vat_regime", choice(&["regular", "kleinunternehmer"]), "regular"),
            key("de.ku_end_date", ConfigKind::Text, ""),
            key("de.taxation_basis", choice(&["agreed", "receipts"]), "agreed"),
            key("de.ustva_frequency", ConfigKind::Text, ""),
            key("de.standing_extension", ConfigKind::Bool, "false"),
            key("de.zm_goods_period", choice(&["monthly", "quarterly"]), "monthly"),
            key(v2::PREPAYMENT, ConfigKind::Text, ""),
            key(v3::VAT_ID, ConfigKind::Text, ""),
            key(v3::SERVICES_MONTHLY, ConfigKind::Bool, "false"),
        ],
    }
}

/// Whether `text` is a day of the calendar, written `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    days_from_date(text).is_some_and(|days| date_from_days(days) == text)
}

impl Cartridge for DeCartridge {
    fn id(&self) -> &str {
        ID
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::National
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION, v2::MODULE_VERSION, v3::MODULE_VERSION]
    }

    /// The generic schema check, plus the two text keys: the return frequency is one of its
    /// three values, and the end of the kleinunternehmer regime is a day on or after
    /// `covers_from`.
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        let mut issues = check_against_schema(schema, values);
        let set = |key: &str| values.0.get(key).map(String::as_str).filter(|value| !value.is_empty());
        if set("de.ustva_frequency").is_some_and(|value| !FREQUENCIES.contains(&value)) {
            issues.push(ConfigIssue {
                key: "de.ustva_frequency".to_owned(),
                reason: "the advance return is monthly, quarterly or exempt".to_owned(),
            });
        }
        if set("de.ku_end_date").is_some_and(|end| !is_date(end) || end < COVERS_FROM) {
            issues.push(ConfigIssue {
                key: "de.ku_end_date".to_owned(),
                reason: "the end of the kleinunternehmer regime is a day (YYYY-MM-DD) on or after \
                         2007-01-01"
                    .to_owned(),
            });
        }
        if set(v2::PREPAYMENT).is_some_and(|value| v2::prepayment(value, 100).is_none()) {
            issues.push(ConfigIssue {
                key: v2::PREPAYMENT.to_owned(),
                reason: "written as the year, a space and the amount, such as 2026 1100.00".to_owned(),
            });
        }
        if set(v3::VAT_ID).is_some_and(|value| !value.starts_with("DE") || value.len() < 3) {
            issues.push(ConfigIssue {
                key: v3::VAT_ID.to_owned(),
                reason: "a German VAT identification number starts with DE".to_owned(),
            });
        }
        issues
    }

    fn obligations(&self) -> Vec<ObligationId> {
        obligations()
    }

    fn tax_codes(&self) -> Vec<CartTaxCode> {
        v3::tax_codes()
    }

    fn rule_needs(&self, module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
        match module_version {
            v3::MODULE_VERSION => v3::rule_needs(module_version, facts),
            v2::MODULE_VERSION => v2::rule_needs(module_version, facts),
            _ => tax::rule_needs(module_version, facts),
        }
    }

    fn determine_tax(
        &self,
        module_version: u64,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<TaxTreatment, TaxError> {
        match module_version {
            v3::MODULE_VERSION => v3::determine_tax(module_version, facts, rules),
            _ => tax::determine_tax(shared(module_version), facts, rules),
        }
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
        if module_version == v3::MODULE_VERSION {
            return v3::component_name(tax_code, CartRole::Output, &[]);
        }
        tax::component_name(shared(module_version), tax_code)
    }

    fn stored_component_name(
        &self,
        module_version: u64,
        tax_code: &str,
        role: CartRole,
        rule_version_ids: &[String],
    ) -> Option<String> {
        match module_version {
            v3::MODULE_VERSION => v3::component_name(tax_code, role, rule_version_ids),
            v2::MODULE_VERSION => v2::component_name(tax_code, role, rule_version_ids),
            _ => tax::component_name(module_version, tax_code),
        }
    }

    fn report_map(&self, module_version: u64) -> Option<&'static str> {
        match module_version {
            v2::MODULE_VERSION => Some(v2::RETURNS),
            v3::MODULE_VERSION => Some(v3::RETURNS),
            _ => None,
        }
    }

    fn code_boxes(
        &self,
        module_version: u64,
        _box_id: &str,
        unit_minor: i64,
        _earlier: &std::collections::BTreeMap<String, i64>,
        components: &[ReturnComponent],
        draft: &DraftFacts<'_>,
    ) -> Result<CodeBoxes, TaxError> {
        match module_version {
            v3::MODULE_VERSION => v3::code_boxes(module_version, unit_minor, components, draft),
            _ => v2::code_boxes(module_version, unit_minor, components, draft),
        }
    }

    /// A business released from the advance return (`exempt`) has no period of it.
    fn period_applies(
        &self,
        _module_version: u64,
        obligation: &ObligationId,
        configuration: &ConfigurationValues,
    ) -> bool {
        let frequency = configuration.0.get("de.ustva_frequency").map(String::as_str);
        obligation.0 != USTVA || frequency != Some("exempt")
    }

    fn turnover_watch(&self, module_version: u64, configuration: &ConfigurationValues) -> Option<TurnoverWatch> {
        let small = configuration.0.get("de.vat_regime").map(String::as_str) == Some("kleinunternehmer");
        (shared(module_version) == MODULE_VERSION && small).then(|| TurnoverWatch {
            item_id: "de.ku_crossing".to_owned(),
            component: "out.ku".to_owned(),
            rule_id: "de.vat.ku.limits".to_owned(),
            limit_key: "current_year".to_owned(),
            note: "small-business turnover of the calendar year (UStG s.19(1)); the supply that \
                   crosses the limit is already taxable: set de.ku_end_date to its date"
                .to_owned(),
        })
    }

    fn period_date(
        &self,
        module_version: u64,
        kind: CartDocumentKind,
        dates: &CartDates,
    ) -> Option<String> {
        tax::period_date(shared(module_version), kind, dates)
    }

    fn statutory_period_of(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        facts: &PeriodFacts,
    ) -> Result<PeriodAssignment, TaxError> {
        match module_version {
            v3::MODULE_VERSION => v3::statutory_period_of(module_version, obligation, facts),
            v2::MODULE_VERSION => v2::statutory_period_of(module_version, obligation, facts),
            _ => tax::statutory_period_of(module_version, obligation, facts),
        }
    }

    fn statutory_calendar(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        configuration: &ConfigurationValues,
        date: &str,
    ) -> Result<Vec<CartPeriod>, TaxError> {
        if module_version == v3::MODULE_VERSION && obligation.0 == RECAP {
            return v3::recap_periods(configuration, date);
        }
        calendar::periods(shared(module_version), obligation, configuration, date)
    }

    fn deadline_needs(&self, module_version: u64, obligation: &ObligationId) -> Vec<String> {
        if module_version == v3::MODULE_VERSION && obligation.0 == RECAP {
            return vec!["de.zm.due".to_owned()];
        }
        if shared(module_version) == MODULE_VERSION && obligation.0 == USTVA {
            vec![USTVA_DUE.to_owned()]
        } else {
            Vec::new()
        }
    }

    fn due_date(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        configuration: &ConfigurationValues,
        period: &CartPeriod,
        rules: &[ResolvedRule],
    ) -> Option<CartDueDate> {
        if module_version == v3::MODULE_VERSION && obligation.0 == RECAP {
            return v3::recap_due_date(period, rules);
        }
        calendar::due_date(shared(module_version), obligation, configuration, period, rules)
    }

    fn overlay_inputs(&self, module_version: u64, facts: &TaxFacts) -> Option<ConfigurationValues> {
        (module_version == v3::MODULE_VERSION).then(|| v3::overlay_inputs(facts))
    }

    fn recap_date(&self, module_version: u64, facts: &TaxFacts, line: usize, reference: &str) -> Option<String> {
        (module_version == v3::MODULE_VERSION)
            .then(|| v3::recap_date(facts, line, reference))
            .flatten()
    }

    fn recap_goods_limit(&self, module_version: u64, configuration: &ConfigurationValues) -> Option<i64> {
        (module_version == v3::MODULE_VERSION)
            .then(|| v3::recap_goods_limit(configuration))
            .flatten()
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
    fn the_nine_keys_are_declared_and_their_defaults_pass() {
        let schema = configuration_schema();
        let names: Vec<&str> = schema.keys.iter().map(|key| key.key.as_str()).collect();
        assert_eq!(
            names,
            [
                "de.vat_regime",
                "de.ku_end_date",
                "de.taxation_basis",
                "de.ustva_frequency",
                "de.standing_extension",
                "de.zm_goods_period",
                "de.special_prepayment",
                "de.vat_id",
                "de.zm_services_monthly"
            ]
        );
        assert!(DE.check_configuration(&schema, &values(&[])).is_empty());
    }

    #[test]
    fn a_value_outside_a_key_is_refused() {
        let schema = configuration_schema();
        for (key, value) in [
            ("de.vat_regime", "kleinunternehmer"),
            ("de.taxation_basis", "receipts"),
            ("de.ustva_frequency", "monthly"),
            ("de.ustva_frequency", "exempt"),
            ("de.standing_extension", "true"),
            ("de.zm_goods_period", "quarterly"),
            ("de.ku_end_date", "2028-02-29"),
            ("de.special_prepayment", "2026 1100.00"),
            ("de.special_prepayment", "2026 1100"),
        ] {
            assert!(DE.check_configuration(&schema, &values(&[(key, value)])).is_empty(), "{key}={value}");
        }
        for (key, value) in [
            ("de.vat_regime", "small"),
            ("de.taxation_basis", "cash"),
            ("de.ustva_frequency", "yearly"),
            ("de.standing_extension", "yes"),
            ("de.zm_goods_period", "yearly"),
            ("de.ku_end_date", "2027-02-29"),
            ("de.ku_end_date", "2006-12-31"),
            ("de.ku_end_date", "soon"),
            ("de.special_prepayment", "1100.00"),
            ("de.special_prepayment", "2026 -5.00"),
            ("de.special_prepayment", "2026 1.005"),
            ("de.unknown", "1"),
        ] {
            let issues = DE.check_configuration(&schema, &values(&[(key, value)]));
            assert_eq!(issues.len(), 1, "{key}={value}");
        }
    }

    #[test]
    fn the_cartridge_declares_the_advance_return_and_its_tax_codes() {
        assert_eq!(obligations(), [ObligationId("de.ustva".to_owned()), ObligationId("recap".to_owned())]);
        assert_eq!(DE.module_versions(), &[1, 2, 3]);
        let codes = DE.tax_codes();
        assert_eq!(codes.len(), 23);
        assert_eq!(codes.iter().filter(|code| code.sales).count(), 11);
        for code in &codes {
            assert!(DE.component_name(3, &code.code).is_some(), "{}", code.code);
        }
        // A vault released from the return has no period of it; any other setting has.
        let ustva = ObligationId(USTVA.to_owned());
        assert!(!DE.period_applies(1, &ustva, &values(&[("de.ustva_frequency", "exempt")])));
        assert!(DE.period_applies(1, &ustva, &values(&[("de.ustva_frequency", "monthly")])));
        assert!(DE.period_applies(1, &ustva, &values(&[])));
        assert_eq!(DE.deadline_needs(1, &ObligationId(USTVA.to_owned())), ["de.ustva.due"]);
        assert!(DE.deadline_needs(1, &ObligationId("recap".to_owned())).is_empty());
        assert_eq!(DE.deadline_needs(3, &ObligationId("recap".to_owned())), ["de.zm.due"]);
    }

    #[test]
    fn no_rule_version_starts_before_covers_from() {
        for version in RULES.split("\"valid_from\": \"").skip(1) {
            let date = &version[..10];
            assert!(is_date(date) && date >= COVERS_FROM, "{date}");
        }
        // The versions the research left open are not shipped: the receipts limit before
        // 2020, the frequency limits before 2025 and the kleinunternehmer limits before 2020.
        assert!(!RULES.contains("500000") && !RULES.contains("7500") && !RULES.contains("17500"));
    }

    #[test]
    fn the_chart_is_this_products_own_and_every_account_names_its_layout_position() {
        assert_eq!(CHART.matches("\"code\"").count(), 7);
        assert_eq!(CHART.matches("\"position\": \"HGB ").count(), 7);
        for role in ROLES.split("\"account\": \"").skip(1) {
            assert!(CHART.contains(&format!("\"code\": \"{}\"", &role[..4])), "{}", &role[..4]);
        }
        assert!(POLICY.contains("\"max_year_months\": 12"));
    }
}
