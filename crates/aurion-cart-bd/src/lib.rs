//! The Bangladesh cartridge (S33): identity, module version, configuration schema with the
//! answers a vault is created on, the VAT return obligation with its calendar and due day,
//! the company return date, and the data of its pack.
//!
//! Module version 1 decides VAT on invoices, bills and credit notes and assigns each
//! component to its return period (S34). The crate does no input or output (INV-C09).
#![forbid(unsafe_code)]

pub mod golden;
pub mod modules;

use modules::v1 as tax;
use modules::v1::calendar;

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartDueDate, CartPeriod, CartTaxCode, Cartridge, CartridgeKind,
    ComputedComponent, ConfigIssue, ConfigKey, ConfigKind, ConfigurationSchema, ConfigurationValues,
    LineRules, ObligationId, PeriodAssignment, PeriodFacts, ResolvedRule, RuleNeeds, TaxError,
    TaxFacts, TaxTreatment, check_against_schema,
};

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "bd";

/// The one module version: the return calendar (S33) and tax on documents (S34).
pub const MODULE_VERSION: u64 = tax::MODULE_VERSION;

/// `covers_from` of the pack: the day the Value Added Tax and Supplementary Duty Act, 2012
/// came into force (S.R.O. No. 168-Law/2019/25-Mushak).
pub const COVERS_FROM: &str = "2019-07-01";

/// The dated rules (`rules` content class), typed from docs/research/BD.md.
pub const RULES: &str = include_str!("../data/rules.json");

/// The tax accounts of a Bangladesh vault (`chart_template`), written for this product: no
/// statutory chart exists.
pub const CHART: &str = include_str!("../data/chart.json");

/// The account-role map (`account_roles`): output tax and input tax.
pub const ROLES: &str = include_str!("../data/roles.json");

/// The default ledger policy with a financial year of fifteen months at most
/// (`ledger_policy`; 06, Bangladesh, Ledger policy: [01 §5.7 #9 s.183(4)]).
pub const POLICY: &str = include_str!("../data/policy.json");

/// The numbering scheme (`numbering`): numbers restart each financial year (VAT Rules
/// r.40(1)(c)(x)); the series per place of supply of clause (xi) is not built.
pub const NUMBERING: &str = include_str!("../data/numbering.json");

/// The line tracking categories (`tracking_categories`): what a person attests on a line.
pub const TRACKING: &str = include_str!("../data/tracking.json");

/// The close-checklist notes (`checklist_rules`).
pub const CHECKLIST: &str = include_str!("../data/checklist.json");

/// The VAT return obligation (Mushak-9.1).
pub const VAT: &str = "bd.vat";

/// The rule that holds the days a VAT return is due after its period.
pub const VAT_RETURN_DUE: &str = "bd.vat.return.due";

/// The rule that holds the company return date (display only).
pub const CT_RETURN_DUE: &str = "bd.ct.return.due";

/// The profiles the Owner chooses from. Only the first is served: registered manufacturers
/// and service providers, who file Mushak-9.1 (VAT Rules r.47(1) as substituted by S.R.O.
/// No. 125-Law/2026). Registered traders file Mushak-9.1.1 and enlisted persons Mushak-9.2.
pub const PROFILES: [&str; 3] = ["registered_91", "trader_911", "enlisted_92"];

/// The Bangladesh cartridge.
pub struct BdCartridge;

/// The one instance the app compiles in.
pub static BD: BdCartridge = BdCartridge;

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

/// The configuration keys of the outline (06, Bangladesh, Books). The first three are the
/// answers a vault is created on: `check_configuration` refuses a business this version
/// does not serve. The two yes-or-no answers have no default: each must be given.
#[must_use]
pub fn configuration_schema() -> ConfigurationSchema {
    ConfigurationSchema {
        keys: vec![
            key(
                "bd.vat_profile",
                ConfigKind::Choice(PROFILES.iter().map(|profile| (*profile).to_owned()).collect()),
                PROFILES[0],
            ),
            key("bd.withholding_entity", ConfigKind::Bool, ""),
            key("bd.bin_registered", ConfigKind::Bool, ""),
            key("bd.return_20_day_class", ConfigKind::Bool, "false"),
            key("bd.income_year_end", ConfigKind::Text, "06-30"),
        ],
    }
}

/// Whether `text` is a day of the calendar, written `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    days_from_date(text).is_some_and(|days| date_from_days(days) == text)
}

/// Whether `text` is the last day of a month, written `MM-DD`; February ends on the 28th.
fn is_month_end(text: &str) -> bool {
    const ENDS: [&str; 12] = [
        "01-31", "02-28", "03-31", "04-30", "05-31", "06-30", "07-31", "08-31", "09-30", "10-31", "11-30", "12-31",
    ];
    ENDS.contains(&text)
}

/// The company return date for the income year that ends on `year_end` (the rule part of
/// BD-G01), as `(the last day, the day two months before it)`: the 15th day of the ninth
/// month after the year ends, or the first 15 September after the year ends where that is
/// later (Income Tax Act, 2023, s.170(2)); a return filed two months before earns a rebate.
/// `payload` is the version of `bd.ct.return.due` in force on the day after the year end.
/// Display only: no holiday table is held, so the day is not moved (BD-U11).
#[must_use]
pub fn ct_return_due(year_end: &str, payload: &str) -> Option<(String, String)> {
    if !is_date(year_end) {
        return None;
    }
    let number = |key: &str| calendar::number(payload, key);
    let year: i64 = year_end.get(0..4)?.parse().ok()?;
    let month: i64 = year_end.get(5..7)?.parse().ok()?;
    let day = number("day")?;
    let written = |index: i64, day: i64| format!("{:04}-{:02}-{day:02}", index.div_euclid(12), index.rem_euclid(12) + 1);
    let after = year * 12 + month - 1 + number("month_after_year_end")?;
    // The floor: the first such day of September after the year end.
    let floor_month = number("not_before_month")? - 1;
    let floor_day = number("not_before_day")?;
    let same_year = written(year * 12 + floor_month, floor_day);
    let floor = if same_year.as_str() > year_end {
        (year * 12 + floor_month, floor_day)
    } else {
        ((year + 1) * 12 + floor_month, floor_day)
    };
    let (index, day) = if written(after, day) < written(floor.0, floor.1) { floor } else { (after, day) };
    Some((written(index, day), written(index - number("early_filing_months")?, day)))
}

impl Cartridge for BdCartridge {
    fn id(&self) -> &str {
        ID
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::National
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION]
    }

    /// The generic schema check, plus the creation guard (a trader, an enlisted person, a
    /// withholding entity and a business without a BIN are refused; the two yes-or-no
    /// answers must be given) and the income year end, the last day of a month.
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        let mut issues = check_against_schema(schema, values);
        let set = |key: &str| values.0.get(key).map(String::as_str);
        let mut refuse = |key: &str, reason: &str| {
            issues.push(ConfigIssue {
                key: key.to_owned(),
                reason: reason.to_owned(),
            });
        };
        if matches!(set("bd.vat_profile"), Some("trader_911" | "enlisted_92")) {
            refuse(
                "bd.vat_profile",
                "this version serves registered manufacturers and service providers, who file Mushak-9.1; a \
                 registered trader (Mushak-9.1.1) and an enlisted person (Mushak-9.2) are not served",
            );
        }
        match set("bd.withholding_entity") {
            None => refuse("bd.withholding_entity", "answer whether the business is a withholding entity"),
            Some("true") => refuse(
                "bd.withholding_entity",
                "a withholding entity is not served by this version: a government entity, an approved NGO, a bank, \
                 an insurer or a similar financial institution, an educational institution of secondary level or \
                 above, any limited company, and any person with annual turnover above Tk 10 crore",
            ),
            Some(_) => {}
        }
        match set("bd.bin_registered") {
            None => refuse("bd.bin_registered", "answer whether the business is registered for VAT and holds a BIN"),
            Some("false") => refuse("bd.bin_registered", "this version serves a business registered for VAT only"),
            Some(_) => {}
        }
        if set("bd.income_year_end").is_some_and(|end| !is_month_end(end)) {
            refuse("bd.income_year_end", "the income year ends on the last day of a month, written MM-DD (02-28 for February)");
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
        tax::rule_needs(module_version, facts)
    }

    fn determine_tax(
        &self,
        module_version: u64,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<TaxTreatment, TaxError> {
        tax::determine_tax(module_version, facts, rules)
    }

    fn compute_tax(
        &self,
        module_version: u64,
        treatment: &TaxTreatment,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<Vec<ComputedComponent>, TaxError> {
        tax::compute_tax(module_version, treatment, facts, rules)
    }

    fn period_date(&self, module_version: u64, kind: CartDocumentKind, dates: &CartDates) -> Option<String> {
        tax::period_date(module_version, kind, dates)
    }

    fn statutory_period_of(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        facts: &PeriodFacts,
    ) -> Result<PeriodAssignment, TaxError> {
        tax::statutory_period_of(module_version, obligation, facts)
    }

    fn statutory_calendar(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        _configuration: &ConfigurationValues,
        date: &str,
    ) -> Result<Vec<CartPeriod>, TaxError> {
        calendar::periods(module_version, obligation, date)
    }

    fn deadline_needs(&self, module_version: u64, obligation: &ObligationId) -> Vec<String> {
        if module_version == MODULE_VERSION && obligation.0 == VAT {
            vec![VAT_RETURN_DUE.to_owned()]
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
        calendar::due_date(module_version, obligation, configuration, period, rules)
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

    /// The answers of a business this version serves.
    const SERVED: [(&str, &str); 3] = [
        ("bd.vat_profile", "registered_91"),
        ("bd.withholding_entity", "false"),
        ("bd.bin_registered", "true"),
    ];

    fn issues(pairs: &[(&str, &str)]) -> Vec<String> {
        BD.check_configuration(&configuration_schema(), &values(pairs))
            .into_iter()
            .map(|issue| issue.key)
            .collect()
    }

    #[test]
    fn the_five_keys_are_declared() {
        let schema = configuration_schema();
        let names: Vec<&str> = schema.keys.iter().map(|key| key.key.as_str()).collect();
        assert_eq!(
            names,
            ["bd.vat_profile", "bd.withholding_entity", "bd.bin_registered", "bd.return_20_day_class", "bd.income_year_end"]
        );
    }

    #[test]
    fn a_vault_needs_the_three_answers_and_only_a_served_business_passes() {
        assert_eq!(issues(&SERVED), Vec::<String>::new());
        // Nothing answered: the two yes-or-no answers are asked for; the profile has a default.
        assert_eq!(issues(&[]), ["bd.withholding_entity", "bd.bin_registered"]);
        assert_eq!(issues(&SERVED[1..]), Vec::<String>::new());
        // One answer changed at a time.
        for (key, value) in [
            ("bd.vat_profile", "trader_911"),
            ("bd.vat_profile", "enlisted_92"),
            ("bd.withholding_entity", "true"),
            ("bd.withholding_entity", "no"),
            ("bd.bin_registered", "false"),
        ] {
            let mut answers = SERVED.to_vec();
            answers.retain(|(name, _)| *name != key);
            answers.push((key, value));
            assert_eq!(issues(&answers), [key], "{key} = {value}");
        }
        // A value outside a key's kind is refused by the schema check.
        let mut answers = SERVED.to_vec();
        answers.push(("bd.return_20_day_class", "yes"));
        assert_eq!(issues(&answers), ["bd.return_20_day_class"]);
        answers.pop();
        answers.push(("bd.unknown", "x"));
        assert_eq!(issues(&answers), ["bd.unknown"]);
    }

    #[test]
    fn the_income_year_ends_on_the_last_day_of_a_month() {
        for (end, accepted) in [("06-30", true), ("12-31", true), ("02-28", true), ("02-29", false), ("06-31", false), ("30 June", false), ("6-30", false)] {
            let mut answers = SERVED.to_vec();
            answers.push(("bd.income_year_end", end));
            assert_eq!(issues(&answers).is_empty(), accepted, "{end}");
        }
    }

    #[test]
    fn the_company_return_is_due_in_the_ninth_month_or_on_the_next_15_september() {
        let payload = r#"{"day":15,"early_filing_months":2,"month_after_year_end":9,"not_before_day":15,"not_before_month":9}"#;
        let due = |year_end: &str| ct_return_due(year_end, payload);
        let days = |last: &str, early: &str| Some((last.to_owned(), early.to_owned()));
        // BD-G01: the ninth month after June 2026 is March 2027; 15 September 2026 is earlier.
        assert_eq!(due("2026-06-30"), days("2027-03-15", "2027-01-15"));
        // The ninth month after December 2026 is September 2027: the two days are the same.
        assert_eq!(due("2026-12-31"), days("2027-09-15", "2027-07-15"));
        // The ninth month after November 2026 is August 2027: 15 August is before 15
        // September 2027, so the floor applies.
        assert_eq!(due("2026-11-30"), days("2027-09-15", "2027-07-15"));
        // The ninth month after September 2026 is June 2027; the first 15 September after
        // 30 September 2026 is in 2027, which is later.
        assert_eq!(due("2026-09-30"), days("2027-09-15", "2027-07-15"));
        // The ninth month after January 2027 is October 2027: early filing by 15 August.
        assert_eq!(due("2027-01-31"), days("2027-10-15", "2027-08-15"));
        assert_eq!(due("2026-06-31"), None);
        assert_eq!(ct_return_due("2026-06-30", "{}"), None);
    }

    #[test]
    fn the_cartridge_declares_the_vat_return_and_its_tax_codes() {
        assert_eq!((BD.id(), BD.kind(), BD.module_versions()), (ID, CartridgeKind::National, &[1][..]));
        assert_eq!(BD.obligations(), vec![ObligationId(VAT.to_owned())]);
        let vat = ObligationId(VAT.to_owned());
        assert_eq!(BD.deadline_needs(MODULE_VERSION, &vat), [VAT_RETURN_DUE]);
        assert!(BD.deadline_needs(2, &vat).is_empty());
        // 6 sales codes and 8 purchase codes.
        let codes = BD.tax_codes();
        assert_eq!((codes.len(), codes.iter().filter(|code| code.sales).count()), (14, 6));
    }

    #[test]
    fn the_rules_are_those_of_the_research_and_none_starts_before_covers_from() {
        assert_eq!(RULES.matches("\"rule_id\"").count(), 16);
        let starts: Vec<&str> = RULES.split("\"valid_from\": \"").skip(1).map(|version| &version[..10]).collect();
        assert_eq!(starts.len(), 21);
        assert!(starts.iter().all(|date| *date >= COVERS_FROM), "{starts:?}");
        for (rule, payload) in [
            ("bd.vat.rate.standard", r#""payload": {"rate": "0.15"}"#),
            ("bd.vat.rate.zero", r#""payload": {"rate": "0.00"}"#),
            ("bd.vat.rate.reduced.5", r#""payload": {"rate": "0.05"}"#),
            ("bd.vat.rate.reduced.7_5", r#""payload": {"rate": "0.075"}"#),
            ("bd.vat.rate.reduced.10", r#""payload": {"rate": "0.10"}"#),
            ("bd.vat.tax_fraction", r#""payload": {"numerator": 15, "denominator": 115"#),
        ] {
            let body = RULES.split(&format!("\"rule_id\": \"{rule}\"")).nth(1).expect(rule);
            let version = body.split("]}").next().expect(rule);
            assert!(version.contains(payload), "{rule}: {version}");
        }
        // The window grew from two to four to six tax periods.
        let window = RULES.split("\"rule_id\": \"bd.vat.itc.window\"").nth(1).expect("the window");
        let lengths: Vec<&str> = window.split("\"tax_periods\": ").skip(1).take(3).map(|rest| &rest[..1]).collect();
        assert_eq!(lengths, ["2", "4", "6"]);
    }

    #[test]
    fn the_roles_name_accounts_of_the_chart_and_the_year_is_fifteen_months_at_most() {
        assert_eq!(CHART.matches("\"code\"").count(), 2);
        assert_eq!(ROLES.matches("\"role\"").count(), 2);
        for account in ROLES.split("\"account\": \"").skip(1).map(|rest| &rest[..4]) {
            assert!(CHART.contains(&format!("\"code\": \"{account}\"")), "{account}");
        }
        assert!(POLICY.contains("\"max_year_months\": 15"));
        assert!(POLICY.contains("\"long_year_exceptions\": []"));
    }
}
