//! The France cartridge (S21): identity, module version, configuration schema, the CA3
//! obligation with its calendar and due day, and the data of its pack.
//!
//! Module version 1 (S22) decides VAT on invoices, bills and credit notes and assigns each
//! component to its CA3 period. Version 2 (S23) adds the draft of that return. The crate does
//! no input or output (INV-C09).
#![forbid(unsafe_code)]

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartDueDate, CartRole, RECAP, CartPeriod, CartTaxCode, Cartridge, CartridgeKind,
    CodeBoxes, ComputedComponent, ConfigIssue, ConfigKey, ConfigKind, ConfigurationSchema,
    ConfigurationValues, DraftFacts, LineRules, ObligationId, PeriodAssignment, PeriodFacts,
    ResolvedRule, ReturnComponent, RuleNeeds, TaxError, TaxFacts, TaxTreatment,
    check_against_schema,
};

pub mod golden;
pub mod modules;
use modules::v1 as tax;
use modules::v1::calendar;
use modules::v2;
use modules::v3;

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "fr";

/// The first module version: the return calendar (S21) and tax on documents (S22).
pub const MODULE_VERSION: u64 = tax::MODULE_VERSION;

/// Versions 2 and 3 keep version 1's calendar and due day.
fn shared(module_version: u64) -> u64 {
    match module_version {
        v2::MODULE_VERSION | v3::MODULE_VERSION => MODULE_VERSION,
        other => other,
    }
}

/// `covers_from` of the pack: the 20% and 10% rates from 1 January 2014 [01 §8.7 #31].
pub const COVERS_FROM: &str = "2014-01-01";

/// The dated rules (`rules` content class).
pub const RULES: &str = include_str!("../data/rules.json");

/// The VAT accounts of a French vault (`chart_template`): numbers and labels as the plan de
/// comptes of règlement ANC n° 2014-03 prints them, with its source line (research FR-U01,
/// FR-U02). That plan names no account for tax the buyer owes or for tax that waits for a
/// payment: the four accounts marked `product` are subdivisions this product opens under
/// the plan's own accounts, with numbers that stand until the Owner decides (decision D2).
/// The rounding difference still has no account.
pub const CHART: &str = include_str!("../data/chart.json");

/// The account-role map (`account_roles`): output and input tax on the plan's accounts,
/// input tax on fixed assets on its own account, and the four subdivisions of the product.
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

/// The obligations the cartridge declares: the CA3, then the recapitulative statement
/// (module version 3; an earlier one gives it no period). The return comes first: the draft
/// is built for the first.
#[must_use]
pub fn obligations() -> Vec<ObligationId> {
    vec![ObligationId(CA3.to_owned()), ObligationId(RECAP.to_owned())]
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
            key(v2::CREDIT, ConfigKind::Text, ""),
            key(v3::VAT_ID, ConfigKind::Text, ""),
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
        &[MODULE_VERSION, v2::MODULE_VERSION, v3::MODULE_VERSION]
    }

    /// The generic schema check, plus the two text keys: the periodicity is one of its two
    /// values, and the carried credit is a month and an amount.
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
        let carried = values.0.get(v2::CREDIT).filter(|value| !value.is_empty());
        if carried.is_some_and(|value| v2::credit(value).is_none()) {
            issues.push(ConfigIssue {
                key: v2::CREDIT.to_owned(),
                reason: "written as a month, a space and whole euros, such as 2026-04 150".to_owned(),
            });
        }
        let vat_id = values.0.get(v3::VAT_ID).filter(|value| !value.is_empty());
        if vat_id.is_some_and(|value| !value.starts_with("FR") || value.len() < 3) {
            issues.push(ConfigIssue {
                key: v3::VAT_ID.to_owned(),
                reason: "a French VAT identification number starts with FR".to_owned(),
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
            v2::MODULE_VERSION => v2::determine_tax(module_version, facts, rules),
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
        match module_version {
            v2::MODULE_VERSION => v2::compute_tax(module_version, treatment, facts, rules),
            v3::MODULE_VERSION => tax::compute_tax(MODULE_VERSION, treatment, facts, rules),
            _ => tax::compute_tax(module_version, treatment, facts, rules),
        }
    }

    fn component_name(&self, module_version: u64, tax_code: &str) -> Option<String> {
        match module_version {
            v3::MODULE_VERSION => v3::component_name(tax_code, &[]),
            v2::MODULE_VERSION => v2::component_name(tax_code),
            _ => tax::component_name(module_version, tax_code),
        }
    }

    fn stored_component_name(
        &self,
        module_version: u64,
        tax_code: &str,
        _role: CartRole,
        rule_version_ids: &[String],
    ) -> Option<String> {
        match module_version {
            v3::MODULE_VERSION => v3::component_name(tax_code, rule_version_ids),
            _ => self.component_name(module_version, tax_code),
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
            return v3::recap_periods(date);
        }
        calendar::periods(shared(module_version), obligation, configuration, date)
    }

    fn deadline_needs(&self, module_version: u64, obligation: &ObligationId) -> Vec<String> {
        let rule = v3::deadline_rule(obligation)
            .filter(|_| shared(module_version) == MODULE_VERSION)
            .filter(|_| module_version == v3::MODULE_VERSION || obligation.0 == CA3);
        rule.map(str::to_owned).into_iter().collect()
    }

    fn due_date(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        _configuration: &ConfigurationValues,
        period: &CartPeriod,
        rules: &[ResolvedRule],
    ) -> Option<CartDueDate> {
        if module_version == v3::MODULE_VERSION && obligation.0 == RECAP {
            return v3::recap_due_date(period, rules);
        }
        calendar::due_date(shared(module_version), obligation, period, rules)
    }

    fn overlay_inputs(&self, module_version: u64, facts: &TaxFacts) -> Option<ConfigurationValues> {
        (module_version == v3::MODULE_VERSION).then(|| v3::overlay_inputs(facts))
    }

    fn recap_date(&self, module_version: u64, facts: &TaxFacts, line: usize, reference: &str) -> Option<String> {
        (module_version == v3::MODULE_VERSION)
            .then(|| v3::recap_date(facts, line, reference))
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
    fn the_five_keys_are_declared_and_their_defaults_pass() {
        let schema = configuration_schema();
        let names: Vec<&str> = schema.keys.iter().map(|key| key.key.as_str()).collect();
        assert_eq!(names, ["fr.regime", "fr.debit_option", "fr.ca3_periodicity", "fr.ca3_credit_brought_forward", "fr.vat_id"]);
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
            ("fr.ca3_credit_brought_forward", "2026-04 150"),
        ] {
            assert!(FR.check_configuration(&schema, &values(&[(key, value)])).is_empty(), "{key}={value}");
        }
        for (key, value) in [
            ("fr.regime", "simplified"),
            ("fr.debit_option", "yes"),
            ("fr.ca3_periodicity", "yearly"),
            ("fr.ca3_credit_brought_forward", "2026-13 150"),
            ("fr.ca3_credit_brought_forward", "2026-04 150.50"),
            ("fr.ca3_credit_brought_forward", "150"),
            ("fr.unknown", "1"),
        ] {
            let issues = FR.check_configuration(&schema, &values(&[(key, value)]));
            assert_eq!(issues.len(), 1, "{key}={value}");
        }
    }

    #[test]
    fn the_cartridge_declares_the_ca3_and_its_codes_name_their_components() {
        assert_eq!(obligations(), [ObligationId("fr.ca3".to_owned()), ObligationId("recap".to_owned())]);
        assert_eq!(FR.module_versions(), &[1, 2, 3]);
        let codes = FR.tax_codes();
        assert_eq!(codes.len(), 52);
        assert_eq!(codes.iter().filter(|code| code.sales).count(), 15);
        assert_eq!(FR.component_name(1, "fr.p.immo.5_5").as_deref(), Some("in.immo.5_5"));
        assert_eq!(FR.component_name(1, "fr.p.diesel").as_deref(), Some("in.20"));
        assert_eq!(FR.component_name(2, "fr.p.rc.neg.10").as_deref(), Some("rc.neg.10"));
        assert_eq!(FR.component_name(1, "fr.p.rc.neg.10"), None);
        assert_eq!(FR.component_name(4, "fr.s.goods.20"), None);
        assert_eq!(FR.deadline_needs(1, &ObligationId(CA3.to_owned())), ["fr.ca3.due"]);
        assert!(FR.deadline_needs(1, &ObligationId("recap".to_owned())).is_empty());
        assert_eq!(FR.deadline_needs(3, &ObligationId("recap".to_owned())), ["fr.recap.due"]);
    }

    /// The days of the customs calendar, reference months January to December (EU-U04).
    #[test]
    fn the_recap_due_day_is_the_one_of_the_customs_calendar() {
        const OFFICIAL: [(u32, [u32; 12]); 5] = [
            (2023, [11, 11, 13, 13, 12, 12, 11, 12, 12, 14, 12, 12]),
            (2024, [12, 12, 12, 15, 12, 11, 12, 12, 11, 14, 12, 13]),
            (2025, [12, 12, 11, 14, 13, 11, 12, 11, 11, 14, 11, 13]),
            (2026, [12, 12, 13, 15, 11, 11, 12, 11, 12, 13, 11, 13]),
            (2027, [11, 11, 12, 15, 11, 12, 12, 11, 12, 13, 11, 13]),
        ];
        let rules = vec![ResolvedRule {
            rule_id: "fr.recap.due".to_owned(),
            version_id: "fr/1/fr.recap.due/V1".to_owned(),
            payload: r#"{"working_day_of_next_month":10}"#.to_owned(),
        }];
        for (year, days) in OFFICIAL {
            let months = v3::recap_periods(&format!("{year}-06-15")).expect("periods");
            for (month, day) in (1..=12_u32).zip(days) {
                let code = format!("{year}-{month:02}");
                let period = months.iter().find(|period| period.code == code).expect("a month");
                let (of, next) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
                let due = v3::recap_due_date(period, &rules).map(|due| due.date);
                assert_eq!(due, Some(format!("{of}-{next:02}-{day:02}")), "{code}");
            }
        }
    }

    #[test]
    fn no_rule_version_starts_before_covers_from() {
        let starts: Vec<&str> = RULES.split("\"valid_from\": \"").skip(1).map(|version| &version[..10]).collect();
        assert_eq!(starts.len(), 19);
        assert!(starts.iter().all(|date| *date >= COVERS_FROM), "{starts:?}");
        // What the research left open is not shipped: the rates before 2014 and the
        // franchise ceilings before 2025.
        assert!(!RULES.contains("0.196") && !RULES.contains("0.07\"") && !RULES.contains("91900"));
    }

    #[test]
    fn the_chart_is_the_published_plan_with_its_source_and_the_policy_is_strict() {
        assert!(CHART.contains("Autorité des normes comptables") && CHART.contains("Licence Ouverte 2.0"));
        assert_eq!(CHART.matches("\"code\"").count(), 14);
        // What the plan does not print is marked as the product's own.
        assert_eq!(CHART.matches("\"origin\": \"product\"").count(), 5);
        assert_eq!(CHART.matches("subdivision ouverte par le produit").count(), 5);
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
