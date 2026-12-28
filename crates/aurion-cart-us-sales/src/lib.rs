//! The US sales-tax adapter (S27): one engine for every state and one signed pack per state,
//! `us-sales-<state>`, with a module for a state only where data cannot express a rule (06,
//! "United States"). The first state is Texas, pack `us-sales-tx`.
//!
//! This file holds the identity, the declared return obligation, the check of a pack's rates
//! and the form of a destination key. The tax on documents is module version 1
//! (`modules/v1.rs`, S28); module version 2 (`modules/v2.rs`, S29) adds the draft of Form
//! 01-114. The crate does no input or output (INV-C09) and does not depend on the `us` crate.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use aurion_cartridge_api::{
    DraftFacts,
    CartDates, CartDocumentKind, CartDueDate, CartPeriod, CartRole, CartTaxCode, Cartridge,
    CartridgeKind, CodeBoxes, ComputedComponent, ConfigIssue, ConfigurationSchema,
    ConfigurationValues, LineRules, ObligationId, PeriodAssignment, PeriodFacts, ResolvedRule,
    ReturnComponent, RuleNeeds, TaxError, TaxFacts, TaxTreatment, check_against_schema,
};
use aurion_money::Decimal;

pub mod golden;
pub mod modules;
pub mod tx;

use modules::{v1, v2};

/// The first module version: tax on documents (S28). Version 2 (S29) shares its arithmetic.
pub const MODULE_VERSION: u64 = v1::MODULE_VERSION;

/// The version 1 behaviour a module version shares.
fn shared(module_version: u64) -> u64 {
    if module_version == v2::MODULE_VERSION { MODULE_VERSION } else { module_version }
}

/// The national cartridge the adapter loads with: the manifest `requires` list.
pub const REQUIRES: [&str; 1] = ["us"];

/// What the engine knows of a state: ids only. Every rate, date and name is in its pack.
pub struct State {
    /// The cartridge id, equal to the manifest `cartridge_id` of the state's pack.
    pub id: &'static str,
    /// The state's postal code: the first part of a destination key.
    pub code: &'static str,
    /// The return obligation the pack declares.
    pub obligation: &'static str,
    /// The rule that holds the state rate.
    pub state_rate: &'static str,
    /// The rule that holds the most the local taxes of one place add up to.
    pub local_cap: &'static str,
    /// The start of the rule id of a local authority's rate; its code follows.
    pub local_rate: &'static str,
}

impl State {
    /// The destination key of a place in the state (tracking category `us.sales.dest`): the
    /// state's code, then the codes of the place's local authorities in rising order, one
    /// space between. A place under no local authority is the state's code alone. Whether a
    /// code is an authority of the pinned pack is settled when its rate is looked up.
    ///
    /// # Errors
    /// A code that is not digits, or one given twice.
    pub fn destination_key(&self, authorities: &[&str]) -> Result<String, String> {
        let mut codes = authorities.to_vec();
        codes.sort_unstable();
        if let Some(code) = codes.iter().find(|code| !is_code(code)) {
            return Err(format!("the authority code {code:?} is not digits"));
        }
        if let Some(pair) = codes.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(format!("the authority code {} is given twice", pair[0]));
        }
        Ok(std::iter::once(self.code).chain(codes).collect::<Vec<_>>().join(" "))
    }

    /// The local authority codes of a destination key of this state; `None` when `key` is
    /// not one in the form `destination_key` writes.
    #[must_use]
    pub fn destination_authorities<'a>(&self, key: &'a str) -> Option<Vec<&'a str>> {
        let codes: Vec<&str> = key.strip_prefix(self.code)?.split(' ').skip(1).collect();
        (self.destination_key(&codes).ok()? == key).then_some(codes)
    }
}

fn is_code(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The text of `"key": "text"` in a payload.
fn text_of<'a>(payload: &'a str, key: &str) -> Option<&'a str> {
    payload.split(&format!("\"{key}\"")).nth(1)?.split('"').nth(1)
}

/// The number `key` holds in the payload of `rule`.
fn number_of(rule: &ResolvedRule, key: &str) -> Result<Decimal, String> {
    let text = text_of(&rule.payload, key).ok_or_else(|| format!("{} holds no {key}", rule.version_id))?;
    text.parse()
        .map_err(|_| format!("{}: the {key} {text} is not a number", rule.version_id))
}

/// The adapter of one state.
pub struct UsSalesCartridge(pub &'static State);

/// The Texas adapter the app compiles in.
pub static TX: UsSalesCartridge = UsSalesCartridge(&tx::STATE);

impl Cartridge for UsSalesCartridge {
    fn id(&self) -> &str {
        self.0.id
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::Adapter
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION, v2::MODULE_VERSION]
    }

    /// A state pack declares no setting: a registration is a setting of the `us` pack.
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        check_against_schema(schema, values)
    }

    /// A pack is refused unless it holds a state rate and a local cap, every local rule is
    /// named by a code of digits, and every local rate is above nothing and within the cap:
    /// no authority alone may tax above what all of them together may.
    fn check_pack_rules(&self, _module_version: u64, rules: &[ResolvedRule]) -> Result<(), String> {
        let state = self.0;
        let named = |id: &'static str| rules.iter().filter(move |rule| rule.rule_id == id);
        if named(state.state_rate).next().is_none() {
            return Err(format!("the pack holds no {}", state.state_rate));
        }
        for rule in named(state.state_rate) {
            if number_of(rule, "rate")? <= Decimal::ZERO {
                return Err(format!("{}: the state rate is not above nothing", rule.version_id));
            }
        }
        let mut cap: Option<Decimal> = None;
        for rule in named(state.local_cap) {
            cap = cap.max(Some(number_of(rule, "cap")?));
        }
        let cap = cap.ok_or_else(|| format!("the pack holds no {}", state.local_cap))?;
        for rule in rules {
            let Some(code) = rule.rule_id.strip_prefix(state.local_rate) else {
                continue;
            };
            if !is_code(code) {
                return Err(format!("{}: the authority code is not digits", rule.version_id));
            }
            let rate = number_of(rule, "rate")?;
            if rate <= Decimal::ZERO || rate > cap {
                return Err(format!(
                    "{}: the local rate {rate} is not above nothing and within the cap {cap}",
                    rule.version_id
                ));
            }
        }
        Ok(())
    }

    fn obligations(&self) -> Vec<ObligationId> {
        vec![ObligationId(self.0.obligation.to_owned())]
    }

    fn tax_codes(&self) -> Vec<CartTaxCode> {
        v1::tax_codes()
    }

    fn rule_needs(&self, module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
        v1::rule_needs(self.0, shared(module_version), facts)
    }

    fn determine_tax(
        &self,
        module_version: u64,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<TaxTreatment, TaxError> {
        v1::determine_tax(self.0, shared(module_version), facts, rules)
    }

    fn compute_tax(
        &self,
        module_version: u64,
        treatment: &TaxTreatment,
        facts: &TaxFacts,
        rules: &[LineRules],
    ) -> Result<Vec<ComputedComponent>, TaxError> {
        v1::compute_tax(self.0, shared(module_version), treatment, facts, rules)
    }

    fn period_date(&self, module_version: u64, kind: CartDocumentKind, dates: &CartDates) -> Option<String> {
        v1::period_date(shared(module_version), kind, &dates.date)
    }

    fn period_applies(&self, module_version: u64, _obligation: &ObligationId, configuration: &ConfigurationValues) -> bool {
        v1::period_applies(self.0, shared(module_version), configuration)
    }

    fn statutory_calendar(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        configuration: &ConfigurationValues,
        date: &str,
    ) -> Result<Vec<CartPeriod>, TaxError> {
        v1::calendar(self.0, shared(module_version), obligation, configuration, date)
    }

    fn statutory_period_of(
        &self,
        module_version: u64,
        obligation: &ObligationId,
        facts: &PeriodFacts,
    ) -> Result<PeriodAssignment, TaxError> {
        if module_version == v2::MODULE_VERSION {
            v2::statutory_period_of(self.0, obligation, facts)
        } else {
            v1::statutory_period_of(self.0, module_version, obligation, facts)
        }
    }

    fn deadline_needs(&self, module_version: u64, _obligation: &ObligationId) -> Vec<String> {
        if module_version == v2::MODULE_VERSION { vec![tx::DUE.to_owned()] } else { Vec::new() }
    }

    fn due_date(
        &self,
        module_version: u64,
        _obligation: &ObligationId,
        _configuration: &ConfigurationValues,
        period: &CartPeriod,
        rules: &[ResolvedRule],
    ) -> Option<CartDueDate> {
        (module_version == v2::MODULE_VERSION).then(|| v2::due_date(period, rules)).flatten()
    }

    // Version 1 names no stored component, so it has no return map.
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
        (module_version == v2::MODULE_VERSION)
            .then(|| v2::component_name(self.0, tax_code, role, rule_version_ids))
            .flatten()
    }

    fn code_boxes(
        &self,
        module_version: u64,
        box_id: &str,
        unit_minor: i64,
        earlier: &BTreeMap<String, i64>,
        components: &[ReturnComponent],
        _draft: &DraftFacts<'_>,
    ) -> Result<CodeBoxes, TaxError> {
        if module_version != v2::MODULE_VERSION {
            return Err(TaxError::UnsupportedTreatment);
        }
        v2::code_boxes(box_id, unit_minor, earlier, components)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(rule_id: &str, payload: &str) -> ResolvedRule {
        ResolvedRule {
            rule_id: rule_id.to_owned(),
            version_id: format!("us-sales-tx/1/{rule_id}/V1"),
            payload: payload.to_owned(),
        }
    }

    /// A pack as the host hands it over: the stored payloads, written compactly.
    fn pack(local: &[(&str, &str)]) -> Vec<ResolvedRule> {
        let mut rules = vec![
            rule(tx::RATE_STATE, r#"{"rate":"0.0625"}"#),
            rule(tx::CAP_LOCAL, r#"{"cap":"0.02","combined_maximum":"0.0825"}"#),
        ];
        for (code, rate) in local {
            let payload = format!(r#"{{"kind":"city","name":"A place","rate":"{rate}"}}"#);
            rules.push(rule(&format!("{}{code}", tx::RATE_LOCAL), &payload));
        }
        rules
    }

    #[test]
    fn the_identity_is_that_of_an_adapter_with_one_return_obligation() {
        assert_eq!(TX.id(), "us-sales-tx");
        assert_eq!(TX.kind(), CartridgeKind::Adapter);
        assert_eq!(TX.module_versions(), [1, 2]);
        assert_eq!(TX.obligations(), [ObligationId("ustx.return".to_owned())]);
        assert_eq!(TX.tax_codes().len(), 12);
        assert_eq!(REQUIRES, ["us"]);
    }

    #[test]
    fn a_pack_is_held_to_its_own_cap() {
        let check = |rules: &[ResolvedRule]| TX.check_pack_rules(MODULE_VERSION, rules);
        assert_eq!(check(&pack(&[("2109064", "0.015"), ("4109000", "0.02")])), Ok(()));
        let above = check(&pack(&[("2109064", "0.02125")])).expect_err("above the cap");
        assert!(above.contains("0.02125") && above.contains("ustx.rate.local.2109064"), "{above}");
        assert!(check(&pack(&[("2109064", "0")])).is_err());
        assert!(check(&pack(&[("2109064", "1,5")])).expect_err("no number").contains("not a number"));
        assert!(check(&pack(&[("Abbott", "0.015")])).expect_err("a name").contains("not digits"));
        let no_cap: Vec<ResolvedRule> = pack(&[]).into_iter().filter(|rule| rule.rule_id != tx::CAP_LOCAL).collect();
        assert_eq!(check(&no_cap), Err("the pack holds no ustx.cap.local".to_owned()));
        let no_state: Vec<ResolvedRule> = pack(&[]).into_iter().filter(|rule| rule.rule_id != tx::RATE_STATE).collect();
        assert_eq!(check(&no_state), Err("the pack holds no ustx.rate.state".to_owned()));
    }

    #[test]
    fn a_destination_key_is_the_state_and_its_authority_codes_in_rising_order() {
        let state = &tx::STATE;
        assert_eq!(state.destination_key(&["4221005", "2221012"]), Ok("TX 2221012 4221005".to_owned()));
        assert_eq!(state.destination_key(&[]), Ok("TX".to_owned()));
        assert!(state.destination_key(&["2221012", "2221012"]).is_err());
        assert!(state.destination_key(&["Abilene"]).is_err());
        assert_eq!(state.destination_authorities("TX 2221012 4221005"), Some(vec!["2221012", "4221005"]));
        assert_eq!(state.destination_authorities("TX"), Some(Vec::new()));
        for not_a_key in ["TX 4221005 2221012", "TX  2221012", "TX 2221012 ", "OK 2221012", "TX2221012", "tx 2221012", ""] {
            assert_eq!(state.destination_authorities(not_a_key), None, "{not_a_key:?}");
        }
    }
}
