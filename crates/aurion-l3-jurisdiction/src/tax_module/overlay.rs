//! The overlay cartridge pinned beside the national one (S25): the host asks it first for
//! the fact of each line, with its own rules and settings, and hands the facts to the
//! national module as line facts. A recomputation reads them back from the rule versions
//! the components stored.

use aurion_cartridge_api::{
    CartDocumentKind, Cartridge, ConfigurationValues, LineRules, OVERLAY_FACT, OverlayFact,
    ResolvedRule, TaxFacts, line_fact_key,
};
use aurion_l2_subledger::documents::DeterminerError;

use super::{StoredVersion, error_of, resolve_in};

#[derive(Clone)]
pub(super) struct Overlay {
    pub cartridge: &'static dyn Cartridge,
    pub id: String,
    pub pack_version: u64,
    pub module_version: u64,
    pub versions: Vec<StoredVersion>,
    /// The overlay's own settings, filled when the determiner is built.
    pub configuration: ConfigurationValues,
}

impl Overlay {
    pub fn resolve(&self, rule_id: &str, date: &str) -> Option<ResolvedRule> {
        resolve_in(&self.versions, &self.id, self.pack_version, rule_id, date)
    }

    /// The fact of each line, with the rule versions that decided it. A rule with no
    /// version in force is left out: the module refuses when it needs it.
    pub fn ask(
        &self,
        facts: &TaxFacts,
        inputs: ConfigurationValues,
    ) -> Result<Vec<(OverlayFact, Vec<ResolvedRule>)>, DeterminerError> {
        let mut asked = facts.clone();
        asked.configuration.0.extend(self.configuration.0.clone());
        asked.configuration.0.extend(inputs.0);
        let needs = self.cartridge.rule_needs(self.module_version, &asked).map_err(error_of)?;
        let rules: Vec<LineRules> = needs
            .lines
            .iter()
            .map(|need| LineRules {
                rules: need.rule_ids.iter().filter_map(|id| self.resolve(id, &need.reference_date)).collect(),
            })
            .collect();
        let found = self
            .cartridge
            .determine_overlay_fact(self.module_version, &asked, &rules)
            .map_err(error_of)?;
        Ok(found
            .into_iter()
            .zip(rules)
            .map(|(fact, own)| (fact, if fact == OverlayFact::None { Vec::new() } else { own.rules }))
            .collect())
    }

    /// The line facts of a posted document, from the overlay module version `module` that
    /// found them and the rule versions each line's components stored.
    pub fn stored_facts<'a>(
        &self,
        module: u64,
        kind: CartDocumentKind,
        lines: impl Iterator<Item = Vec<&'a String>>,
    ) -> ConfigurationValues {
        let mut values = ConfigurationValues::default();
        for (index, ids) in lines.enumerate() {
            let ids: Vec<String> = ids.into_iter().cloned().collect();
            let fact = self.cartridge.stored_fact(module, &ids, kind);
            values.0.insert(line_fact_key(index, OVERLAY_FACT), fact.as_str().to_owned());
        }
        values
    }
}
