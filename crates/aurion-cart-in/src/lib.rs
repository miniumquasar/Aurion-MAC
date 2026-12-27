//! The India cartridge (S30): identity, module version, configuration schema, the GSTR-3B
//! obligation with its monthly calendar and due day, the length check of a classification
//! code, and the data of its pack.
//!
//! Module version 1 (S31) decides GST on invoices, bills and credit notes and assigns each
//! component to its GSTR-3B period. Module version 2 (S32) adds what the GSTR-3B draft needs
//! and carries its return map. The crate does no input or output (INV-C09).
#![forbid(unsafe_code)]

pub mod golden;
pub mod modules;
use modules::v1 as tax;
use modules::v2;
use modules::v1::calendar;

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartDueDate, CartPeriod, CartTaxCode, Cartridge, CartridgeKind,
    CartRole, ComputedComponent, ConfigIssue, ConfigKey, ConfigKind, ConfigurationSchema,
    ConfigurationValues, LineRules, ObligationId, PeriodAssignment, PeriodFacts, ResolvedRule,
    RuleNeeds, TaxError, TaxFacts, TaxTreatment, check_against_schema,
};

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "in";

/// The first module version: the return calendar (S30) and tax on documents (S31). Version 2
/// (S32) shares its calendar and its arithmetic.
pub const MODULE_VERSION: u64 = tax::MODULE_VERSION;

/// The version 1 behaviour a module version shares.
fn shared(module_version: u64) -> u64 {
    if module_version == v2::MODULE_VERSION { MODULE_VERSION } else { module_version }
}

/// `covers_from` of the pack: the day Notification 09/2025-Central Tax (Rate) and its
/// integrated, Union territory and Delhi twins came into force (research IN-U04).
pub const COVERS_FROM: &str = "2025-09-22";

/// The dated rules (`rules` content class), written by the generator kept with the plan of
/// S30 from the values of docs/research/IN.md.
pub const RULES: &str = include_str!("../data/rules.json");

/// The tax accounts of an Indian vault (`chart_template`), written for this product: no
/// statutory chart exists. Each tax head has an output, an input, a reverse-charge output
/// and a reverse-charge input account.
pub const CHART: &str = include_str!("../data/chart.json");

/// The account-role map (`account_roles`): one entry per role and component.
pub const ROLES: &str = include_str!("../data/roles.json");

/// The default ledger policy (`ledger_policy`): a financial year of twelve months at most.
pub const POLICY: &str = include_str!("../data/policy.json");

/// The numbering scheme (`numbering`): numbers restart each financial year under a year
/// prefix, so a number is unique for its financial year (CGST Rules r.46(b)).
pub const NUMBERING: &str = include_str!("../data/numbering.json");

/// The line tracking categories (`tracking_categories`); the State and Union territory
/// codes are the values of `in.recip_state`, `in.ship_to` and `in.pos`.
pub const TRACKING: &str = include_str!("../data/tracking.json");

/// Changes this pack tells the reader about (`watch_list`).
pub const WATCH_LIST: &str = include_str!("../data/watch.json");

/// The close-checklist items the cartridge declares (`checklist_rules`): a bill unpaid past
/// the days of `in.gst.unpaid_days`, and the note on a receipt with no invoice.
pub const CHECKLIST: &str = include_str!("../data/checklist.json");

/// The GSTR-3B return obligation.
pub const GSTR3B: &str = "in.gstr3b";

/// The rule that holds the due day of the GSTR-3B.
pub const GSTR3B_DUE: &str = "in.gst.3b.due";

/// The rule that holds the digits of a classification code per turnover band.
pub const HSN_DIGITS: &str = "in.hsn.digits";

/// The values `in.reg_state` takes: the codes this pack holds an intra-State rate for, Delhi
/// by its own State tax notification and the six Union territories (research IN-U02, owner
/// decision D2). A vault registered elsewhere fails closed until its State's rates ship.
pub const REG_STATES: [&str; 7] = ["04", "07", "26", "31", "35", "38", "97"];

/// The turnover bands of `in.aato_band`: up to five crore rupees, and above.
pub const BANDS: [&str; 2] = ["le_5cr", "gt_5cr"];

/// The India cartridge.
pub struct InCartridge;

/// The one instance the app compiles in.
pub static IN: InCartridge = InCartridge;

/// The obligations the cartridge declares: the GSTR-3B.
#[must_use]
pub fn obligations() -> Vec<ObligationId> {
    vec![ObligationId(GSTR3B.to_owned())]
}

fn key(name: &str, kind: ConfigKind, default: &str) -> ConfigKey {
    ConfigKey {
        key: name.to_owned(),
        kind,
        default: default.to_owned(),
    }
}

/// The configuration keys of the outline (06, India, Books, "Cartridge configuration"). The
/// two keys kept per financial year are text, in the rows `per_year` reads.
#[must_use]
pub fn configuration_schema() -> ConfigurationSchema {
    ConfigurationSchema {
        keys: vec![
            key("in.reg_state", ConfigKind::Text, ""),
            key("in.gst.reg_from", ConfigKind::Text, ""),
            key("in.scheme", ConfigKind::Choice(vec!["regular".to_owned()]), "regular"),
            key("in.aato_band", ConfigKind::Text, ""),
            key("in.gst.annual_return_on", ConfigKind::Text, ""),
        ],
    }
}

/// Whether `text` is a day of the calendar, written `YYYY-MM-DD`.
pub(crate) fn is_date(text: &str) -> bool {
    days_from_date(text).is_some_and(|days| date_from_days(days) == text)
}

/// The rows of a key kept per financial year: `2025-26=value` rows parted by `;`, each year
/// once, as `(the year it starts in, value)`. The year is written as the law names it: the
/// year of its 1 April and the last two digits of the year of its 31 March. `None` when a
/// row is not of that form.
#[must_use]
pub fn per_year(text: &str) -> Option<Vec<(i64, &str)>> {
    let mut rows: Vec<(i64, &str)> = Vec::new();
    for row in text.split(';').map(str::trim).filter(|row| !row.is_empty()) {
        let (year, value) = row.split_once('=')?;
        // Bytes first: a setting is typed by a person and need not be ASCII.
        let bytes = year.as_bytes();
        if bytes.len() != 7 || bytes[4] != b'-' || !bytes[..4].iter().chain(&bytes[5..]).all(u8::is_ascii_digit) {
            return None;
        }
        let start: i64 = year[..4].parse().ok()?;
        let end: i64 = year[5..].parse().ok()?;
        if (start + 1) % 100 != end || value.is_empty() || rows.iter().any(|(seen, _)| *seen == start) {
            return None;
        }
        rows.push((start, value));
    }
    Some(rows)
}

/// The year the financial year of `date` starts in: it runs from 1 April to 31 March.
#[must_use]
pub fn financial_year(date: &str) -> Option<i64> {
    if !is_date(date) {
        return None;
    }
    let year: i64 = date.get(0..4)?.parse().ok()?;
    Some(if &date[5..7] >= "04" { year } else { year - 1 })
}

/// The turnover band the Owner attested for the financial year of `date`, if any.
#[must_use]
pub fn aato_band(configuration: &ConfigurationValues, date: &str) -> Option<String> {
    let year = financial_year(date)?;
    let rows = per_year(configuration.0.get("in.aato_band")?)?;
    rows.into_iter().find(|(start, _)| *start == year).map(|(_, band)| band.to_owned())
}

/// Whether the classification code of an invoice line has the digits `in.hsn.digits` asks of
/// the turnover band (the rule part of IN-G03): digits only, and at least the band's number.
/// Up to five crore the code may be left out on an invoice to an unregistered person.
/// `payload` is the rule version in force; `Err` says why the code is refused.
///
/// shortcut: the notification gives one number per band, read here as the fewest digits
/// (a longer code names the same goods more closely); upgrade if the Owner wants the exact
/// length.
pub fn check_hsn(code: &str, band: &str, recipient_registered: bool, payload: &str) -> Result<(), String> {
    let wanted = calendar::number(payload, band)
        .filter(|_| BANDS.contains(&band))
        .ok_or_else(|| format!("the rule holds no number of digits for the band {band}"))?;
    if code.is_empty() {
        let optional = payload
            .split(&format!("\"{band}_optional_to_unregistered\""))
            .nth(1)
            .is_some_and(|rest| rest.trim_start_matches([':', ' ']).starts_with("true"));
        return if optional && !recipient_registered {
            Ok(())
        } else {
            Err(format!("a classification code of at least {wanted} digits is required"))
        };
    }
    if !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("a classification code is digits only".to_owned());
    }
    if i64::try_from(code.len()).unwrap_or(0) < wanted {
        return Err(format!("the classification code has {} digits; at least {wanted} are required", code.len()));
    }
    Ok(())
}

impl Cartridge for InCartridge {
    fn id(&self) -> &str {
        ID
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::National
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION, v2::MODULE_VERSION]
    }

    /// The generic schema check (a scheme other than `regular` is refused there), plus the
    /// four text keys: the State of registration is one this pack holds a rate for, the
    /// start of the registration is a day, and the two keys kept per financial year are
    /// rows of `per_year` with a band, or with a day after that year's 31 March.
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        let mut issues = check_against_schema(schema, values);
        let set = |key: &str| values.0.get(key).map(String::as_str).filter(|value| !value.is_empty());
        let mut refuse = |key: &str, reason: &str| {
            issues.push(ConfigIssue {
                key: key.to_owned(),
                reason: reason.to_owned(),
            });
        };
        if set("in.reg_state").is_some_and(|code| !REG_STATES.contains(&code)) {
            refuse(
                "in.reg_state",
                "this pack holds intra-State rates for Delhi (07) and the Union territories 04, 26, 31, 35, 38 and \
                 97 only",
            );
        }
        if set("in.gst.reg_from").is_some_and(|day| !is_date(day)) {
            refuse("in.gst.reg_from", "the start of the registration is a day (YYYY-MM-DD)");
        }
        if set("in.aato_band")
            .is_some_and(|text| !per_year(text).is_some_and(|rows| rows.iter().all(|(_, band)| BANDS.contains(band))))
        {
            refuse("in.aato_band", "one row per financial year, parted by `;`: 2025-26=le_5cr or 2025-26=gt_5cr");
        }
        // The annual return of a year is furnished after the year has ended.
        let after_year_end = |(start, day): &(i64, &str)| is_date(day) && *day > format!("{:04}-03-31", start + 1).as_str();
        if set("in.gst.annual_return_on").is_some_and(|text| !per_year(text).is_some_and(|rows| rows.iter().all(after_year_end))) {
            refuse(
                "in.gst.annual_return_on",
                "one row per financial year, parted by `;`: 2025-26=YYYY-MM-DD, a day after that year's 31 March",
            );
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
        match module_version {
            v2::MODULE_VERSION => v2::rule_needs(module_version, facts),
            _ => tax::rule_needs(module_version, facts),
        }
    }

    fn refuses_straddle(&self, module_version: u64) -> bool {
        shared(module_version) == MODULE_VERSION
    }

    fn determine_tax(
        &self,
        module_version: u64,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<TaxTreatment, TaxError> {
        match module_version {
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
            _ => tax::compute_tax(module_version, treatment, facts, rules),
        }
    }

    fn period_date(&self, module_version: u64, kind: CartDocumentKind, dates: &CartDates) -> Option<String> {
        tax::period_date(shared(module_version), kind, dates)
    }

    fn statutory_period_of(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        facts: &PeriodFacts,
    ) -> Result<PeriodAssignment, TaxError> {
        tax::statutory_period_of(shared(module_version), obligation, facts)
    }

    fn statutory_calendar(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        configuration: &ConfigurationValues,
        date: &str,
    ) -> Result<Vec<CartPeriod>, TaxError> {
        calendar::periods(shared(module_version), obligation, configuration, date)
    }

    fn deadline_needs(&self, module_version: u64, obligation: &ObligationId) -> Vec<String> {
        if shared(module_version) == MODULE_VERSION && obligation.0 == GSTR3B {
            vec![GSTR3B_DUE.to_owned()]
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
        calendar::due_date(shared(module_version), obligation, period, rules)
    }

    // Version 1 stores no component for a nil-rated or exempt sale, so it has no return map.
    fn report_map(&self, module_version: u64) -> Option<&'static str> {
        (module_version == v2::MODULE_VERSION).then_some(v2::RETURNS)
    }

    fn stored_component_name(
        &self,
        module_version: u64,
        tax_code: &str,
        role: CartRole,
        rule_version_ids: &[String],
    ) -> Option<String> {
        v2::component_name(tax_code, role, rule_version_ids).filter(|_| module_version == v2::MODULE_VERSION)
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
            ["in.reg_state", "in.gst.reg_from", "in.scheme", "in.aato_band", "in.gst.annual_return_on"]
        );
        assert!(IN.check_configuration(&schema, &values(&[])).is_empty());
    }

    #[test]
    fn a_value_outside_a_key_is_refused() {
        let schema = configuration_schema();
        for (key, value) in [
            ("in.reg_state", "07"),
            ("in.reg_state", "97"),
            ("in.gst.reg_from", "2017-07-01"),
            ("in.scheme", "regular"),
            ("in.aato_band", "2025-26=le_5cr"),
            ("in.aato_band", "2025-26=le_5cr; 2026-27=gt_5cr"),
            ("in.gst.annual_return_on", "2025-26=2026-04-01"),
            ("in.gst.annual_return_on", "1999-00=2000-12-31;2025-26=2026-12-15"),
        ] {
            assert!(IN.check_configuration(&schema, &values(&[(key, value)])).is_empty(), "{key}={value}");
        }
        for (key, value) in [
            // Maharashtra: its State tax notification was not read. 25, 28 and 99 are not codes
            // of the pack at all.
            ("in.reg_state", "27"),
            ("in.reg_state", "25"),
            ("in.reg_state", "7"),
            ("in.gst.reg_from", "2026-02-30"),
            ("in.gst.reg_from", "July 2017"),
            ("in.scheme", "composition"),
            ("in.aato_band", "le_5cr"),
            ("in.aato_band", "2025-26=5cr"),
            ("in.aato_band", "2025-27=le_5cr"),
            ("in.aato_band", "2025=le_5cr"),
            ("in.aato_band", "20\u{e9}5-2=le_5cr"),
            ("in.aato_band", "2025-26=le_5cr;2025-26=gt_5cr"),
            ("in.gst.annual_return_on", "2025-26=2026-03-31"),
            ("in.gst.annual_return_on", "2025-26=soon"),
            ("in.framework", "ind_as"),
        ] {
            let issues = IN.check_configuration(&schema, &values(&[(key, value)]));
            assert_eq!(issues.len(), 1, "{key}={value}");
        }
    }

    #[test]
    fn the_financial_year_runs_from_april_and_the_band_is_read_for_it() {
        assert_eq!(financial_year("2026-03-31"), Some(2025));
        assert_eq!(financial_year("2026-04-01"), Some(2026));
        assert_eq!(financial_year("2026-13-01"), None);
        let configuration = values(&[("in.aato_band", "2025-26=le_5cr;2026-27=gt_5cr")]);
        assert_eq!(aato_band(&configuration, "2026-03-31").as_deref(), Some("le_5cr"));
        assert_eq!(aato_band(&configuration, "2026-04-01").as_deref(), Some("gt_5cr"));
        assert_eq!(aato_band(&configuration, "2027-04-01"), None);
        assert_eq!(aato_band(&values(&[]), "2026-04-01"), None);
    }

    /// The payload of `in.hsn.digits` as the pack ships it.
    fn hsn_rule() -> &'static str {
        let start = RULES.find("\"in.hsn.digits\"").expect("the rule");
        let payload = &RULES[start..];
        let from = payload.find("\"payload\": ").expect("a payload") + 11;
        &payload[from..from + payload[from..].find('}').expect("its end") + 1]
    }

    #[test]
    fn a_classification_code_has_the_digits_of_its_band() {
        let rule = hsn_rule();
        // IN-G03: above five crore four digits are refused; up to five crore they pass.
        assert!(check_hsn("1234", "gt_5cr", true, rule).is_err());
        assert_eq!(check_hsn("1234", "le_5cr", true, rule), Ok(()));
        assert_eq!(check_hsn("123456", "gt_5cr", true, rule), Ok(()));
        assert_eq!(check_hsn("12345678", "le_5cr", false, rule), Ok(()));
        assert!(check_hsn("12", "le_5cr", true, rule).is_err());
        assert!(check_hsn("12A4", "le_5cr", true, rule).is_err());
        // No code: only up to five crore, and only to an unregistered person.
        assert_eq!(check_hsn("", "le_5cr", false, rule), Ok(()));
        assert!(check_hsn("", "le_5cr", true, rule).is_err());
        assert!(check_hsn("", "gt_5cr", false, rule).is_err());
        // A band the rule does not hold, and a payload without the rule.
        assert!(check_hsn("1234", "le_5cr_optional_to_unregistered", true, rule).is_err());
        assert!(check_hsn("1234", "le_5cr", true, "{}").is_err());
    }

    #[test]
    fn the_cartridge_declares_the_gstr3b_and_its_tax_codes() {
        assert_eq!(obligations(), [ObligationId("in.gstr3b".to_owned())]);
        assert_eq!(IN.module_versions(), &[1, 2]);
        let codes = IN.tax_codes();
        // 9 sales bands and 3 untaxed sales; 6 purchase families of 9 bands, 2 imports, 1 untaxed.
        assert_eq!(codes.len(), 9 + 3 + 6 * 9 + 2 + 1);
        assert_eq!(codes.iter().filter(|code| code.sales).count(), 12);
        assert_eq!(IN.deadline_needs(1, &ObligationId(GSTR3B.to_owned())), ["in.gst.3b.due"]);
        assert!(IN.deadline_needs(1, &ObligationId("in.gstr1".to_owned())).is_empty());
    }

    /// The rate of the first version of `rule` in the pack.
    fn rate(rule: &str) -> &'static str {
        let start = RULES.find(&format!("\"{rule}\"")).unwrap_or_else(|| panic!("no rule {rule}"));
        let from = start + RULES[start..].find("\"rate\": \"").expect("a rate") + 9;
        &RULES[from..from + RULES[from..].find('"').expect("its end")]
    }

    #[test]
    fn the_rates_are_those_of_the_four_notifications() {
        let central = ["0.025", "0.09", "0.20", "0.015", "0.00125", "0.0075", "0.14"];
        let integrated = ["0.05", "0.18", "0.40", "0.03", "0.0025", "0.015", "0.28"];
        for schedule in 1..=7 {
            for head in ["in.cgst", "in.utgst", "in.sgst.07"] {
                assert_eq!(rate(&format!("{head}.sch{schedule}")), central[schedule - 1], "{head} {schedule}");
            }
            assert_eq!(rate(&format!("in.igst.sch{schedule}")), integrated[schedule - 1], "integrated {schedule}");
        }
        assert_eq!([rate("in.gst.band.5"), rate("in.gst.band.18"), rate("in.gst.band.40")], ["0.05", "0.18", "0.40"]);
        // Schedule VII ends on 2026-01-31 for central, Union territory and integrated tax; the
        // Delhi end is not evidenced, so the pack ships none. No other State has a rate.
        assert_eq!(RULES.matches("\"tombstone\": true").count(), 3);
        assert_eq!(RULES.matches("\"valid_from\": \"2026-02-01\", \"tombstone\": true").count(), 3);
        assert_eq!(RULES.matches("\"rule_id\": \"in.sgst.").count(), 7);
        for (band, central, whole) in [("5", "0.025", "0.05"), ("18", "0.09", "0.18")] {
            for head in ["cgst", "utgst", "sgst.07"] {
                assert_eq!(rate(&format!("in.srv.{head}.{band}")), central, "{head} {band}");
            }
            assert_eq!(rate(&format!("in.srv.igst.{band}")), whole);
        }
        assert_eq!(RULES.matches("\"rule_id\"").count(), 52);
        assert_eq!(RULES.matches("\"valid_from\"").count(), 58);
        // Not shipped: a fixed day for the GSTR-2B. The GSTR-3B map is module version 2's.
        assert!(!RULES.contains("in.gst.2b.day") && !RULES.contains("\"in.gstr3b\""));
    }

    #[test]
    fn no_rule_version_starts_before_covers_from() {
        // An earlier first day of the law stays in the source note (06, Backdating), so a date
        // before 2025-09-22 resolves to nothing (INV-C08).
        let starts: Vec<&str> = RULES.split("\"valid_from\": \"").skip(1).map(|version| &version[..10]).collect();
        assert!(starts.iter().all(|date| *date >= COVERS_FROM), "{starts:?}");
        assert_eq!(starts.iter().filter(|date| **date == COVERS_FROM).count(), 50);
    }

    #[test]
    fn the_state_codes_are_the_thirty_seven_of_the_list_and_six_carry_union_territory_tax() {
        let codes: Vec<&str> = RULES.split("{\"code\": \"").skip(1).map(|row| &row[..2]).collect();
        assert_eq!(codes.len(), 37);
        assert!(!codes.contains(&"25") && !codes.contains(&"28") && !codes.contains(&"99"));
        let union: Vec<&str> = RULES
            .split("{\"code\": \"")
            .skip(1)
            .filter(|row| row.split('}').next().is_some_and(|row| row.contains("\"tax\": \"utgst\"")))
            .map(|row| &row[..2])
            .collect();
        assert_eq!(union, ["04", "26", "31", "35", "38", "97"]);
        // The three State categories hold the same codes; every code of `in.reg_state` is one.
        for category in ["in.recip_state", "in.ship_to", "in.pos"] {
            let row = TRACKING.lines().find(|line| line.contains(&format!("\"{category}\""))).expect("the category");
            let values: Vec<&str> = row.split("\"values\": [").nth(1).expect("values").split('"').skip(1).step_by(2).collect();
            assert_eq!(values, codes, "{category}");
        }
        assert!(REG_STATES.iter().all(|code| codes.contains(code)));
    }

    #[test]
    fn every_role_names_an_account_of_the_chart_and_the_policy_is_the_default() {
        assert_eq!(CHART.matches("\"code\"").count(), 17);
        assert_eq!(ROLES.matches("\"role\"").count(), 21);
        for role in ROLES.split("\"account\": \"").skip(1) {
            let code = role.split('"').next().unwrap_or_default();
            assert!(CHART.contains(&format!("\"code\": \"{code}\"")), "{code}");
        }
        for allowed in ["\"year_reopen_allowed\": true", "\"adjustment_period_allowed\": true", "\"lock_move_back_allowed\": true"] {
            assert!(POLICY.contains(allowed), "{allowed}");
        }
        assert!(POLICY.contains("\"back_posting_limit\": \"none\"") && POLICY.contains("\"max_year_months\": 12"));
        assert!(NUMBERING.contains("per_fiscal_year"));
        assert_eq!(WATCH_LIST.matches("\"date\"").count(), 6);
    }
}
