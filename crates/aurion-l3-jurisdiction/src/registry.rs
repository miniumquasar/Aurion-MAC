//! The cartridges compiled into the app (06 section 2.2: a pack's
//! `cartridge_id`, `kind` and `module_version` must match one of them).
//!
//! A release build compiles the real cartridges. A build with `test-fixtures`
//! adds the test cartridges TP and TP-overlay, whose module is test-only and
//! whose data is test data (07_INVARIANTS.md section 3).

use aurion_cartridge_api::Cartridge;

#[cfg(any(test, feature = "test-fixtures"))]
pub use self::test_cartridge::{TP_ID, TP_OVERLAY_ID};

/// Every cartridge compiled into this build.
pub fn compiled_cartridges() -> Vec<&'static dyn Cartridge> {
    #[allow(unused_mut)]
    let mut cartridges: Vec<&'static dyn Cartridge> = vec![&aurion_cart_uk::UK, &aurion_cart_ae::AE, &aurion_cart_de::DE, &aurion_cart_fr::FR, &aurion_cart_eu::EU, &aurion_cart_us::US, &aurion_cart_us_sales::TX, &aurion_cart_in::IN, &aurion_cart_bd::BD];
    #[cfg(any(test, feature = "test-fixtures"))]
    {
        cartridges.push(&test_cartridge::TP);
        cartridges.push(&test_cartridge::TP_OVERLAY);
    }
    cartridges
}

#[cfg(any(test, feature = "test-fixtures"))]
mod test_cartridge {
    use aurion_cartridge_api::{
        CartLevel, CartRole, CartTaxCode, Cartridge, CartridgeKind, ComputedComponent, ConfigIssue,
        ConfigurationSchema, ConfigurationValues, LineNeed, LineRules, LineTreatment, RoundingSpec,
        RuleNeeds, TaxError, TaxFacts, TaxTreatment, TreatmentPart, check_against_schema,
    };
    use aurion_money::{Decimal, RoundingMode};

    /// The id of the national test cartridge.
    pub const TP_ID: &str = "tp";
    /// The id of the test overlay.
    pub const TP_OVERLAY_ID: &str = "tp-overlay";

    /// A test cartridge: identity, one module version and the generic
    /// configuration check.
    pub struct TestCartridge {
        id: &'static str,
        kind: CartridgeKind,
    }

    pub static TP: TestCartridge = TestCartridge {
        id: TP_ID,
        kind: CartridgeKind::National,
    };

    pub static TP_OVERLAY: TestCartridge = TestCartridge {
        id: TP_OVERLAY_ID,
        kind: CartridgeKind::Overlay,
    };

    impl Cartridge for TestCartridge {
        fn id(&self) -> &str {
            self.id
        }

        fn kind(&self) -> CartridgeKind {
            self.kind
        }

        fn module_versions(&self) -> &[u64] {
            &[1]
        }

        fn check_configuration(
            &self,
            schema: &ConfigurationSchema,
            values: &ConfigurationValues,
        ) -> Vec<ConfigIssue> {
            check_against_schema(schema, values)
        }

        /// TP is the test module of 07 section 3: `TP-S` resolves `rate.standard` and
        /// `TP-R` resolves `rate.reduced`.
        fn tax_codes(&self) -> Vec<CartTaxCode> {
            if self.id != TP_ID {
                return Vec::new();
            }
            [("TP-S", "Test standard"), ("TP-R", "Test reduced")]
                .iter()
                .map(|(code, name)| CartTaxCode {
                    code: (*code).to_owned(),
                    name: (*name).to_owned(),
                    sales: true,
                })
                .collect()
        }

        /// The module takes a line's reference date from `supply_date` when present,
        /// else from `date`.
        fn rule_needs(&self, module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
            if self.id != TP_ID || module_version != 1 {
                return Err(TaxError::UnsupportedTreatment);
            }
            let date = facts
                .dates
                .supply_date
                .clone()
                .unwrap_or_else(|| facts.dates.date.clone());
            let mut lines = Vec::new();
            for line in &facts.lines {
                let rule = match line.tax_code.as_str() {
                    "TP-S" => "rate.standard",
                    "TP-R" => "rate.reduced",
                    _ => return Err(TaxError::UnsupportedTreatment),
                };
                lines.push(LineNeed {
                    reference_date: date.clone(),
                    rule_ids: vec![rule.to_owned()],
                });
            }
            Ok(RuleNeeds { lines })
        }

        fn determine_tax(
            &self,
            module_version: u64,
            facts: &TaxFacts,
            _rules: &[LineRules],
        ) -> Result<TaxTreatment, TaxError> {
            if self.id != TP_ID || module_version != 1 || !facts.kind.is_sales() {
                return Err(TaxError::UnsupportedTreatment);
            }
            let lines = facts
                .lines
                .iter()
                .map(|line| LineTreatment {
                    treatment: line.tax_code.clone(),
                    parts: vec![TreatmentPart {
                        component: "out".to_owned(),
                        role: CartRole::Output,
                        account_role: Some("output_tax".to_owned()),
                        percent: 100,
                    }],
                    rate_rule: None,
                    reverse_charge: false,
                })
                .collect();
            Ok(TaxTreatment {
                lines,
                rounding: RoundingSpec {
                    level: CartLevel::Line,
                    mode: RoundingMode::HalfUp,
                },
            })
        }

        fn compute_tax(
            &self,
            module_version: u64,
            treatment: &TaxTreatment,
            facts: &TaxFacts,
            rules: &[LineRules],
        ) -> Result<Vec<ComputedComponent>, TaxError> {
            if self.id != TP_ID || module_version != 1 {
                return Err(TaxError::UnsupportedTreatment);
            }
            let mut amounts = Vec::new();
            let mut rates = Vec::new();
            let mut texts = Vec::new();
            for (line, set) in facts.lines.iter().zip(rules) {
                let rule = set
                    .rules
                    .first()
                    .ok_or_else(|| TaxError::RuleMissing(line.tax_code.clone()))?;
                let text = rule
                    .payload
                    .split("\"rate\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').nth(1))
                    .ok_or_else(|| TaxError::RuleMissing(rule.rule_id.clone()))?;
                rates.push(
                    text.parse::<Decimal>()
                        .map_err(|_| TaxError::RuleMissing(rule.rule_id.clone()))?,
                );
                texts.push(text.to_owned());
                amounts.push(line.amount);
            }
            let taxes = aurion_cartridge_api::tax::tax_for_lines(
                &amounts,
                &rates,
                treatment.rounding,
                facts.price_mode,
            )?;
            let mut out = Vec::new();
            for (index, line) in facts.lines.iter().enumerate() {
                let base = match facts.price_mode {
                    aurion_cartridge_api::CartPriceMode::Exclusive => line.amount.minor,
                    aurion_cartridge_api::CartPriceMode::Inclusive => {
                        line.amount.minor - taxes[index].minor
                    }
                };
                out.push(ComputedComponent {
                    line: index,
                    component_id: 0,
                    role: CartRole::Output,
                    base: aurion_money::Money {
                        minor: base,
                        currency: line.amount.currency,
                    },
                    tax: taxes[index],
                    rate: texts[index].clone(),
                    rule_version_ids: rules[index]
                        .rules
                        .iter()
                        .map(|rule| rule.version_id.clone())
                        .collect(),
                    account_role: Some("output_tax".to_owned()),
                    component: "out".to_owned(),
                });
            }
            Ok(out)
        }
    }
}
