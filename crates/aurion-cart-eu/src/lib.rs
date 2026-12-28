//! The EU VAT overlay cartridge (S24): identity, module version, configuration schema, the
//! Union floor on a pack's standard rates, the offline check of a tax identifier's prefix,
//! and the data of its pack.
//!
//! The overlay holds no books, chart or calendar and declares no obligation (06, "EU VAT
//! overlay"). Module version 1 (S25) finds the fact of each line; version 2 (S26) adds the
//! maps of the recapitulative-statement draft. The crate does no input or output (INV-C09).
#![forbid(unsafe_code)]

pub mod golden;
pub mod modules;
use modules::{v1, v2};

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDocumentKind, Cartridge, CartridgeKind, ConfigIssue, ConfigKey, ConfigKind,
    ConfigurationSchema, ConfigurationValues, LineRules, OverlayFact, PartyIdentifierCheck,
    PartyIdentifierFacts, ResolvedRule, RuleNeeds, TaxError, TaxFacts, check_against_schema,
};
use aurion_money::Decimal;

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "eu";

/// The first module version: the facts on documents (S25).
pub const MODULE_VERSION: u64 = v1::MODULE_VERSION;

/// Version 2 finds facts as version 1 does.
fn facts_version(module_version: u64) -> u64 {
    if module_version == v2::MODULE_VERSION { v1::MODULE_VERSION } else { module_version }
}

/// `covers_from` of the pack (06, "EU VAT overlay", Backdating).
pub const COVERS_FROM: &str = "2020-01-01";

/// The national cartridges the overlay loads with (D-83): the manifest `requires` list.
pub const REQUIRES: [&str; 2] = ["de", "fr"];

/// The dated rules (`rules` content class): the standard rate of each Member State, the
/// facts, the distance-sale threshold and the prefix list.
pub const RULES: &str = include_str!("../data/rules.json");

/// Changes this pack tells the reader about (`watch_list`).
pub const WATCH_LIST: &str = include_str!("../data/watch.json");

/// The rule that holds the prefixes of the Member States; no prefix is written in code.
pub const PREFIX_LIST: &str = "eu.vat.prefix_list";

/// The start of every standard-rate rule id; the state's prefix follows it.
pub const STANDARD_RATE: &str = "eu.vat.rate.standard.";

/// "The standard rate shall not be lower than 15 %" (Directive 2006/112/EC art. 97).
pub const RATE_FLOOR: &str = "0.15";

/// The first day of the distance-sale rules this pack holds and of the Union scheme
/// (`eu.fact.ds`, version 1).
pub const SCHEME_FROM: &str = "2021-07-01";

/// The EU VAT overlay.
pub struct EuCartridge;

/// The one instance the app compiles in.
pub static EU: EuCartridge = EuCartridge;

fn key(name: &str, kind: ConfigKind, default: &str) -> ConfigKey {
    ConfigKey {
        key: name.to_owned(),
        kind,
        default: default.to_owned(),
    }
}

/// The configuration keys of the outline (06, "EU VAT overlay", Configuration): the day the
/// entity registered for the Union scheme, and where its distance sales are taxed. The
/// outline's `eu.ds_taxation` "with `from` date" is two keys here, a choice and a day: a
/// pack key holds one value.
#[must_use]
pub fn configuration_schema() -> ConfigurationSchema {
    let taxation = ["origin", "destination"].map(str::to_owned).to_vec();
    ConfigurationSchema {
        keys: vec![
            key("eu.oss_union_from", ConfigKind::Text, ""),
            key("eu.ds_taxation", ConfigKind::Choice(taxation), "origin"),
            key("eu.ds_taxation_from", ConfigKind::Text, ""),
        ],
    }
}

/// Whether `text` is a day of the calendar, written `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    days_from_date(text).is_some_and(|days| date_from_days(days) == text)
}

/// The text of `"key": "text"` in a payload.
fn text_of<'a>(payload: &'a str, key: &str) -> Option<&'a str> {
    payload.split(&format!("\"{key}\"")).nth(1)?.split('"').nth(1)
}

/// The texts of `"key": ["a", "b"]` in a payload; empty when the key is absent.
fn list_of<'a>(payload: &'a str, key: &str) -> Vec<&'a str> {
    payload
        .split(&format!("\"{key}\""))
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .and_then(|list| list.split_once('['))
        .map(|(_, items)| items.split('"').skip(1).step_by(2).collect())
        .unwrap_or_default()
}

impl Cartridge for EuCartridge {
    fn id(&self) -> &str {
        ID
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::Overlay
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION, v2::MODULE_VERSION]
    }

    /// The generic schema check, plus the two days and the rule between the two keys of the
    /// distance-sale choice: destination taxation has a first day.
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        let mut issues = check_against_schema(schema, values);
        let set = |key: &str| values.0.get(key).map(String::as_str).filter(|value| !value.is_empty());
        for key in ["eu.oss_union_from", "eu.ds_taxation_from"] {
            if set(key).is_some_and(|day| !is_date(day) || day < SCHEME_FROM) {
                issues.push(ConfigIssue {
                    key: key.to_owned(),
                    reason: format!("the day is written YYYY-MM-DD and is not before {SCHEME_FROM}"),
                });
            }
        }
        if set("eu.ds_taxation") == Some("destination") && set("eu.ds_taxation_from").is_none() {
            issues.push(ConfigIssue {
                key: "eu.ds_taxation".to_owned(),
                reason: "destination taxation has a first day: set eu.ds_taxation_from first".to_owned(),
            });
        }
        issues
    }

    /// The Union floor: a pack whose standard rate of any state is under 15 % is refused.
    fn check_pack_rules(&self, _module_version: u64, rules: &[ResolvedRule]) -> Result<(), String> {
        let floor: Decimal = RATE_FLOOR.parse().map_err(|_| "the floor is not a number".to_owned())?;
        for rule in rules.iter().filter(|rule| rule.rule_id.starts_with(STANDARD_RATE)) {
            let text = text_of(&rule.payload, "rate").ok_or_else(|| format!("{} holds no rate", rule.version_id))?;
            let rate: Decimal = text
                .parse()
                .map_err(|_| format!("{}: the rate {text} is not a number", rule.version_id))?;
            if rate < floor {
                return Err(format!(
                    "{}: the standard rate {text} is lower than 15 % (Directive 2006/112/EC art. 97)",
                    rule.version_id
                ));
            }
        }
        Ok(())
    }

    fn rule_needs(&self, module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
        v1::rule_needs(facts_version(module_version), facts)
    }

    fn determine_overlay_fact(
        &self,
        module_version: u64,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<Vec<OverlayFact>, TaxError> {
        v1::determine_overlay_fact(facts_version(module_version), facts, rules)
    }

    fn stored_fact(&self, module_version: u64, rule_version_ids: &[String], kind: CartDocumentKind) -> OverlayFact {
        if facts_version(module_version) == v1::MODULE_VERSION {
            v1::stored_fact(rule_version_ids, kind)
        } else {
            OverlayFact::None
        }
    }

    fn report_map(&self, module_version: u64) -> Option<&'static str> {
        (module_version == v2::MODULE_VERSION).then_some(v2::RETURNS)
    }

    fn identifier_needs(&self, _module_version: u64) -> Vec<String> {
        vec![PREFIX_LIST.to_owned()]
    }

    /// The v1 rule of the outline: the first two characters are a prefix of the pack's list
    /// and something follows them. The structure a state gives the rest is not checked
    /// (EU-U01), and the contact's country is not compared: `SyntaxValid` says no more than
    /// that. Spaces around the identifier and inside the part after the prefix are ignored.
    fn check_party_identifier(
        &self,
        _module_version: u64,
        facts: &PartyIdentifierFacts,
        rules: &[ResolvedRule],
    ) -> PartyIdentifierCheck {
        let refused = |reason: String| PartyIdentifierCheck::Refused(reason);
        let Some(list) = rules.iter().find(|rule| rule.rule_id == PREFIX_LIST) else {
            return refused("the pack holds no prefix list".to_owned());
        };
        let identifier = facts.tax_identifier.as_deref().map(str::trim).unwrap_or_default();
        if identifier.is_empty() {
            return refused("the contact has no tax identifier".to_owned());
        }
        let Some((prefix, body)) = identifier.split_at_checked(2) else {
            return refused("the identifier is shorter than a prefix".to_owned());
        };
        if list_of(&list.payload, "not_supported").contains(&prefix) {
            return refused(format!("the prefix {prefix} is not supported by this pack"));
        }
        if !list_of(&list.payload, "prefixes").contains(&prefix) {
            return refused(format!("{prefix} is not the prefix of a Member State"));
        }
        if body.chars().all(char::is_whitespace) {
            return refused(format!("nothing follows the prefix {prefix}"));
        }
        PartyIdentifierCheck::SyntaxValid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(rule_id: &str, payload: &str) -> ResolvedRule {
        ResolvedRule {
            rule_id: rule_id.to_owned(),
            version_id: format!("eu/1/{rule_id}/V1"),
            payload: payload.to_owned(),
        }
    }

    /// The prefix list as the host hands it over: the stored payload, written compactly.
    fn prefixes() -> Vec<ResolvedRule> {
        vec![rule(PREFIX_LIST, r#"{"not_supported":["XI"],"prefixes":["DE","EL","FR"]}"#)]
    }

    fn check(identifier: Option<&str>) -> PartyIdentifierCheck {
        let facts = PartyIdentifierFacts {
            country: None,
            tax_identifier: identifier.map(str::to_owned),
        };
        EU.check_party_identifier(MODULE_VERSION, &facts, &prefixes())
    }

    fn reason(identifier: Option<&str>) -> String {
        match check(identifier) {
            PartyIdentifierCheck::Refused(reason) => reason,
            PartyIdentifierCheck::SyntaxValid => "SyntaxValid".to_owned(),
        }
    }

    /// The refusals of EU-G07 and G10 at the overlay: what it does not decide it refuses.
    #[test]
    fn chains_call_off_stock_northern_ireland_and_unnamed_services_are_refused() {
        use aurion_cartridge_api::{
            CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
            CartPriceMode, ENTITY_STATE, ENTITY_VAT_IDENTIFIED, LineRules, OVERLAY_MOVEMENT,
            OVERLAY_SERVICE_RULE, TaxError, TaxFacts, line_fact_key,
        };
        let found = |key: &str, value: &str, country: &str, identified: &str| {
            let mut configuration = ConfigurationValues::default();
            configuration.0.insert(line_fact_key(0, key), value.to_owned());
            configuration.0.insert(ENTITY_STATE.to_owned(), "DE".to_owned());
            configuration.0.insert(ENTITY_VAT_IDENTIFIED.to_owned(), identified.to_owned());
            let facts = TaxFacts {
                kind: CartDocumentKind::SalesInvoice,
                dates: CartDates {
                    date: "2026-03-05".to_owned(),
                    document_date: None,
                    supply_date: None,
                    received_date: None,
                    due_date: None,
                },
                party: CartPartyFacts {
                    country: Some(country.to_owned()),
                    tax_identifier: Some(format!("{country}123456789")),
                    identifier_state: CartIdentifierState::SyntaxValid,
                    kind: CartPartyKind::Business,
                },
                lines: vec![CartLine {
                    amount: aurion_money::Money {
                        minor: 100,
                        currency: aurion_money::currency("EUR").expect("EUR"),
                    },
                    tax_code: "x".to_owned(),
                    original_reference_date: None,
                }],
                price_mode: CartPriceMode::Exclusive,
                configuration,
            };
            let mut rules = prefixes();
            rules.push(rule("eu.fact.ics", "{}"));
            rules.push(rule("eu.fact.srv", "{}"));
            EU.determine_overlay_fact(MODULE_VERSION, &facts, &[LineRules { rules }]).map(|facts| facts[0])
        };
        let refused = Err(TaxError::UnsupportedTreatment);
        assert_eq!(found(OVERLAY_MOVEMENT, "dispatch", "FR", "true"), Ok(OverlayFact::IcSupplyGoods));
        assert_eq!(found(OVERLAY_MOVEMENT, "dispatch", "FR", "false"), refused);
        assert_eq!(found(OVERLAY_MOVEMENT, "dispatch", "DE", "true"), Ok(OverlayFact::None));
        for movement in ["chain", "call_off"] {
            assert_eq!(found(OVERLAY_MOVEMENT, movement, "FR", "true"), refused, "{movement}");
        }
        assert_eq!(found(OVERLAY_MOVEMENT, "dispatch", "XI", "true"), refused);
        assert_eq!(found(OVERLAY_SERVICE_RULE, "land", "FR", "true"), refused);
        assert_eq!(found(OVERLAY_SERVICE_RULE, "land", "DE", "true"), Ok(OverlayFact::None));
    }

    #[test]
    fn the_identity_is_that_of_an_overlay_with_no_obligation() {
        assert_eq!(EU.id(), "eu");
        assert_eq!(EU.kind(), CartridgeKind::Overlay);
        assert_eq!(EU.module_versions(), [1, 2]);
        assert!(EU.obligations().is_empty());
        assert!(EU.tax_codes().is_empty());
    }

    #[test]
    fn the_pack_data_holds_one_rate_rule_per_member_state_and_the_prefix_list() {
        assert_eq!(RULES.matches("\"rule_id\": \"eu.vat.rate.standard.").count(), 27);
        // Seven states changed their rate in the covered years: eleven later versions.
        assert_eq!(RULES.matches("[research EU-U12] Taxes in Europe Database").count(), 11);
        for id in ["eu.fact.ics", "eu.fact.ica", "eu.fact.srv", "eu.fact.ds", "eu.ds.threshold", PREFIX_LIST] {
            assert_eq!(RULES.matches(&format!("\"rule_id\": \"{id}\"")).count(), 1, "{id}");
        }
        let shipped = RULES.split(PREFIX_LIST).nth(1).expect("the prefix list");
        assert_eq!(list_of(shipped, "prefixes").len(), 27);
        assert_eq!(list_of(shipped, "not_supported"), ["XI"]);
        assert!(list_of(shipped, "prefixes").contains(&"EL"));
        assert!(!list_of(shipped, "prefixes").contains(&"GR"));
        assert_eq!(WATCH_LIST.matches("\"date\"").count(), 3);
    }

    /// EU-G04: the prefix decides; the list is the pack's, not the code's.
    #[test]
    fn a_tax_identifier_is_checked_against_the_prefix_list_of_the_pack() {
        for accepted in ["EL123456789", "FR12345678901", "DE123456789", " DE 123 456 789 "] {
            assert_eq!(check(Some(accepted)), PartyIdentifierCheck::SyntaxValid, "{accepted}");
        }
        assert_eq!(reason(Some("XI123456789")), "the prefix XI is not supported by this pack");
        assert_eq!(reason(Some("US123456789")), "US is not the prefix of a Member State");
        assert_eq!(reason(Some("GR123456789")), "GR is not the prefix of a Member State");
        assert_eq!(reason(Some("de123456789")), "de is not the prefix of a Member State");
        assert_eq!(reason(Some("EL")), "nothing follows the prefix EL");
        assert_eq!(reason(Some("EL   ")), "nothing follows the prefix EL");
        assert_eq!(reason(Some("E")), "the identifier is shorter than a prefix");
        assert_eq!(reason(Some("  ")), "the contact has no tax identifier");
        assert_eq!(reason(None), "the contact has no tax identifier");
        // A prefix that is not on a character boundary is no prefix.
        assert_eq!(reason(Some("É1234")), "É is not the prefix of a Member State");
        let none = EU.check_party_identifier(
            MODULE_VERSION,
            &PartyIdentifierFacts { country: None, tax_identifier: Some("DE1".to_owned()) },
            &[],
        );
        assert_eq!(none, PartyIdentifierCheck::Refused("the pack holds no prefix list".to_owned()));
    }

    /// EU-G03, first case: 14.9 % is under the floor of art. 97; 15 % is not.
    #[test]
    fn a_standard_rate_under_fifteen_percent_refuses_the_pack() {
        let rate = |text: &str| rule("eu.vat.rate.standard.AT", &format!("{{\"rate\":\"{text}\"}}"));
        assert_eq!(EU.check_pack_rules(1, &[rate("0.15"), rate("0.255"), rate("0.27")]), Ok(()));
        assert_eq!(
            EU.check_pack_rules(1, &[rate("0.20"), rate("0.149")]),
            Err("eu/1/eu.vat.rate.standard.AT/V1: the standard rate 0.149 is lower than 15 % \
                 (Directive 2006/112/EC art. 97)"
                .to_owned())
        );
        assert!(EU.check_pack_rules(1, &[rate("")]).is_err());
        assert!(EU.check_pack_rules(1, &[rule("eu.vat.rate.standard.AT", "{}")]).is_err());
        // The floor is on the standard rates alone.
        assert_eq!(EU.check_pack_rules(1, &[rule("eu.ds.threshold", r#"{"amount":"0.01"}"#)]), Ok(()));
    }

    #[test]
    fn the_settings_are_days_of_the_scheme_and_destination_needs_its_first_day() {
        let schema = configuration_schema();
        let issues = |pairs: &[(&str, &str)]| -> Vec<String> {
            let values = pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect();
            EU.check_configuration(&schema, &ConfigurationValues(values))
                .into_iter()
                .map(|issue| issue.key)
                .collect()
        };
        assert!(issues(&[]).is_empty());
        assert!(issues(&[("eu.oss_union_from", "2021-07-01"), ("eu.ds_taxation", "origin")]).is_empty());
        assert!(issues(&[("eu.oss_union_from", "")]).is_empty());
        assert_eq!(issues(&[("eu.oss_union_from", "2021-06-30")]), ["eu.oss_union_from"]);
        assert_eq!(issues(&[("eu.oss_union_from", "2023-02-30")]), ["eu.oss_union_from"]);
        assert_eq!(issues(&[("eu.ds_taxation", "both")]), ["eu.ds_taxation"]);
        assert_eq!(issues(&[("eu.ds_taxation", "destination")]), ["eu.ds_taxation"]);
        assert_eq!(issues(&[("eu.ds_taxation_from", "soon")]), ["eu.ds_taxation_from"]);
        assert!(issues(&[("eu.ds_taxation", "destination"), ("eu.ds_taxation_from", "2026-01-01")]).is_empty());
        assert_eq!(issues(&[("eu.unknown", "x")]), ["eu.unknown"]);
    }
}
