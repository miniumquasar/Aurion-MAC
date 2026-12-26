//! The checks of S15 on the United Arab Emirates cartridge: a vault created with a signed
//! `ae` pack, driven only through `l4.commands.dispatch`. Every expected value is worked by
//! hand from 06_CARTRIDGE_CONTRACT.md (AE-G04, AE-G05 as corrected in docs/research/AE.md)
//! and the VAT law, never from the
//! program's output.

use aurion_cart_ae::{CHART, COVERS_FROM, ID, POLICY, ROLES, RULES, TRACKING, WATCH_LIST};
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
use aurion_l4_practice::commands::{ListRuleVersionsArgs, RuleInForceArgs, RuleVersionListView, RuleVersionSetView};
use aurion_l4_practice::permissions::VaultSettingChange;
use serde_json::{Value, json};

use crate::compose::FreshLedger;
use crate::period_checks::Lab;

/// The `ae` pack, version 1, signed with the public test key.
pub(crate) fn ae_pack_builder() -> PackBuilder {
    let keys: Vec<Value> = aurion_cart_ae::configuration_schema()
        .keys
        .iter()
        .map(|key| match &key.kind {
            aurion_cartridge_api::ConfigKind::Bool => {
                json!({"key": key.key, "kind": "bool", "default": key.default})
            }
            aurion_cartridge_api::ConfigKind::Text => {
                json!({"key": key.key, "kind": "text", "default": key.default})
            }
            aurion_cartridge_api::ConfigKind::Choice(choices) => {
                json!({"key": key.key, "kind": "choice", "choices": choices, "default": key.default})
            }
        })
        .collect();
    PackBuilder::new(ID, "national", 1)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!([aurion_cart_ae::VAT]))
        .field("configuration_schema", json!({ "keys": keys }))
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/tracking.json", "tracking_categories", TRACKING.as_bytes())
        .file("data/rules.json", "rules", RULES.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
}

/// A UAE vault: created with the `ae` pack pinned, the clock at `now`. `keep` holds the
/// pack folder, which must live as long as the vault.
pub(crate) fn ae_lab(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = ae_pack_builder().write(pack_dir.path(), "ae.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut lab = Lab::around(fresh)?;
    lab.at(now)?;
    Ok((lab, Box::new(pack_dir)))
}

/// One rule looked up on one date: `(version, payload)` or the refusal code.
fn in_force(lab: &mut Lab, rule: &str, date: &str) -> Value {
    let args = RuleInForceArgs {
        rule_ids: vec![rule.to_owned()],
        date: date.to_owned(),
    };
    match lab.send::<_, RuleVersionSetView>(CommandName::RuleInForce, &args) {
        Ok(set) => {
            let version = &set.versions[0];
            let payload: Value = serde_json::from_str(&version.payload).unwrap_or(Value::Null);
            json!({"version": version.version, "valid_from": version.valid_from, "payload": payload})
        }
        Err(_) => json!(lab.outcome(CommandName::RuleInForce, &args)),
    }
}

/// The steps of `s15-ae-dated-rules`, as `(step, result)`.
pub fn dated_rules() -> Result<Vec<(String, Value)>, String> {
    let (mut lab, _keep) = ae_lab("2030-02-10T09:00:00Z")?;
    let mut steps = Vec::new();
    let list: RuleVersionListView = lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs {
            rule_id: "ae.vat.rate.standard".to_owned(),
        },
    )?;
    let listed: Vec<Value> = list
        .versions
        .iter()
        .map(|version| json!({"version": version.version, "valid_from": version.valid_from, "source": version.source}))
        .collect();
    steps.push(("versions of ae.vat.rate.standard".to_owned(), Value::Array(listed)));
    // AE-G04.
    steps.push(("AE-G04 standard rate on 2017-12-31".to_owned(), in_force(&mut lab, "ae.vat.rate.standard", "2017-12-31")));
    steps.push(("AE-G04 standard rate on 2018-01-01".to_owned(), in_force(&mut lab, "ae.vat.rate.standard", "2018-01-01")));
    // AE-G05, corrected by the research session (docs/research/AE.md AE-U16(c)).
    for on in ["2026-03-31", "2026-04-01"] {
        steps.push((format!("AE-G05 ae.vat.vd.days on {on}"), in_force(&mut lab, "ae.vat.vd.days", on)));
    }
    // The cartridge settings, as the Owner.
    let setting = |key: &str, value: &str| SaveVaultSettingArgs {
        change: VaultSettingChange::CartridgeSetting {
            cartridge_id: ID.to_owned(),
            key: key.to_owned(),
            value: value.to_owned(),
        },
    };
    for (key, value) in [
        ("ae.mode", "free_zone"),
        ("ae.mode", "offshore"),
        ("ae.establishment_emirate", "sharjah"),
        ("ae.vat_first_period_end", "2030-03-31"),
        ("ae.vat_first_period_end", "2030-03-30"),
    ] {
        let result = lab.outcome(CommandName::SaveVaultSetting, &setting(key, value));
        steps.push((format!("Owner sets {key} = {value}"), json!(result)));
    }
    Ok(steps)
}
