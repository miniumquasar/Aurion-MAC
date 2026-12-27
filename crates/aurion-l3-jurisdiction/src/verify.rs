//! `l3.rate_tables.verify_pack`: the checks only L3 can make, after
//! `l0.updates.verify_pack_file` has checked the container, the signature and
//! the hashes (06 section 2.4).
//!
//! Order, so that one defect gives one code: the manifest fields
//! (`ManifestIncomplete`), the compiled cartridge and its module version
//! (`ManifestIncomplete`, `UnknownModuleVersion`), then every data file
//! against its content class and the rules against the cartridge's own check
//! (`ContentInvalid`). A refused pack is refused whole: nothing is returned,
//! nothing is written.

use std::collections::BTreeSet;

use aurion_cartridge_api::{
    Cartridge, CartridgeKind, ConfigKey, ConfigKind, ConfigurationSchema, ContentClass, DataFile,
    ObligationId, ResolvedRule, VerifiedPack,
};
use aurion_l0_platform::FilePath;
use aurion_l0_platform::updates::{VerifiedPackFile, verify_pack_file};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::content::{self, Facts, is_date};
use crate::error::PackError;

/// A pack that passed both layers: the checked contents and the verified file
/// that `l0.updates.install_pack` stores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedPack {
    pub pack: VerifiedPack,
    pub file: VerifiedPackFile,
}

/// `l3.rate_tables.verify_pack`: verifies the pack at `file` against the
/// `TrustedKeySet` compiled into this build and the compiled `cartridges`.
pub fn verify_pack(
    file: &FilePath,
    cartridges: &[&dyn Cartridge],
) -> Result<LoadedPack, PackError> {
    let verified = verify_pack_file(file).map_err(PackError::from)?;
    check_contents(verified, cartridges)
}

/// `verify_pack` against a given key set, for tests of this layer and of the
/// layers above (a build with `test-fixtures`).
#[cfg(any(test, feature = "test-fixtures"))]
pub fn verify_pack_with_keys(
    file: &FilePath,
    trusted: &aurion_l0_platform::crypto::TrustedKeySet,
    cartridges: &[&dyn Cartridge],
) -> Result<LoadedPack, PackError> {
    let verified = aurion_l0_platform::updates::verify_pack_file_with(file, trusted)
        .map_err(PackError::from)?;
    check_contents(verified, cartridges)
}

fn text_field<'a>(manifest: &'a Value, name: &str) -> Result<&'a str, PackError> {
    manifest
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or(PackError::ManifestIncomplete)
}

fn number_field(manifest: &Value, name: &str) -> Result<u64, PackError> {
    manifest
        .get(name)
        .and_then(Value::as_u64)
        .ok_or(PackError::ManifestIncomplete)
}

fn text_list(manifest: &Value, name: &str) -> Result<Vec<String>, PackError> {
    let list = manifest
        .get(name)
        .and_then(Value::as_array)
        .ok_or(PackError::ManifestIncomplete)?;
    list.iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or(PackError::ManifestIncomplete)
        })
        .collect()
}

/// `configuration_schema`: `{"keys": [{"key", "kind": "bool" | "text" |
/// "choice", "choices"?: [text], "default"}]}`.
fn schema_of(manifest: &Value) -> Result<ConfigurationSchema, PackError> {
    schema_from_value(
        manifest
            .get("configuration_schema")
            .ok_or(PackError::ManifestIncomplete)?,
    )
}

/// The `ConfigurationSchema` written as `schema`: the manifest's
/// `configuration_schema`, or the copy the vault stores.
pub fn schema_from_value(schema: &Value) -> Result<ConfigurationSchema, PackError> {
    let keys = schema
        .get("keys")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            PackError::ContentInvalid("`configuration_schema.keys` is not a list".to_owned())
        })?;
    let invalid = |why: &str| PackError::ContentInvalid(format!("configuration schema: {why}"));
    let mut declared = Vec::new();
    for item in keys {
        let key = item
            .get("key")
            .and_then(Value::as_str)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| invalid("a key has no name"))?;
        let default = item
            .get("default")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("a key has no default"))?;
        let kind = match item.get("kind").and_then(Value::as_str) {
            Some("bool") => ConfigKind::Bool,
            Some("text") => ConfigKind::Text,
            Some("choice") => {
                let choices: Vec<String> = item
                    .get("choices")
                    .and_then(Value::as_array)
                    .ok_or_else(|| invalid("a choice key has no choices"))?
                    .iter()
                    .filter_map(|choice| choice.as_str().map(str::to_owned))
                    .collect();
                if choices.is_empty() || !choices.iter().any(|choice| choice == default) {
                    return Err(invalid(
                        "the default of a choice key is not one of its choices",
                    ));
                }
                ConfigKind::Choice(choices)
            }
            _ => return Err(invalid("a key has an unknown kind")),
        };
        declared.push(ConfigKey {
            key: key.to_owned(),
            kind,
            default: default.to_owned(),
        });
    }
    Ok(ConfigurationSchema { keys: declared })
}

fn check_contents(
    file: VerifiedPackFile,
    cartridges: &[&dyn Cartridge],
) -> Result<LoadedPack, PackError> {
    let manifest = &file.manifest;
    let cartridge_id = text_field(manifest, "cartridge_id")?;
    let kind =
        CartridgeKind::parse(text_field(manifest, "kind")?).ok_or(PackError::ManifestIncomplete)?;
    let pack_version = number_field(manifest, "pack_version")?;
    let module_version = number_field(manifest, "module_version")?;
    let covers_from = text_field(manifest, "covers_from")?;
    if !is_date(covers_from) {
        return Err(PackError::ManifestIncomplete);
    }
    let obligations: Vec<ObligationId> = text_list(manifest, "obligations")?
        .into_iter()
        .map(ObligationId)
        .collect();
    let requires = if kind == CartridgeKind::National {
        if manifest.get("requires").is_some() {
            text_list(manifest, "requires")?
        } else {
            Vec::new()
        }
    } else {
        text_list(manifest, "requires")?
    };
    let listed = manifest
        .get("files")
        .and_then(Value::as_array)
        .ok_or(PackError::ManifestIncomplete)?;
    if listed.len() != file.members.len() {
        return Err(PackError::ManifestIncomplete);
    }

    let Some(cartridge) = cartridges
        .iter()
        .find(|cartridge| cartridge.id() == cartridge_id && cartridge.kind() == kind)
    else {
        return Err(PackError::ManifestIncomplete);
    };
    if !cartridge.module_versions().contains(&module_version) {
        return Err(PackError::UnknownModuleVersion);
    }
    let configuration_schema = schema_of(manifest)?;

    let invalid = |path: &str, why: String| PackError::ContentInvalid(format!("{path}: {why}"));
    let mut data = Vec::new();
    let mut facts = Facts::default();
    let mut classes = BTreeSet::new();
    for (item, member) in listed.iter().zip(&file.members) {
        let class_text = item
            .get("content_class")
            .and_then(Value::as_str)
            .ok_or(PackError::ManifestIncomplete)?;
        let class = ContentClass::parse(class_text).ok_or_else(|| {
            invalid(
                &member.path,
                format!("the content class {class_text} is unknown"),
            )
        })?;
        if !classes.insert(class.as_str()) {
            return Err(invalid(
                &member.path,
                "a second file of the same content class".to_owned(),
            ));
        }
        let bytes = member.bytes.as_slice();
        let checked = match class {
            ContentClass::Rules => content::check_rules(bytes),
            ContentClass::ChartTemplate => content::check_chart(bytes).map(|codes| {
                facts.chart_codes = Some(codes);
            }),
            ContentClass::AccountRoles => content::check_account_roles(bytes).map(|accounts| {
                facts.role_accounts = accounts;
            }),
            ContentClass::ReportMaps => content::check_report_maps(bytes),
            ContentClass::LedgerPolicy => content::check_ledger_policy(bytes),
            ContentClass::ClosePlan => content::check_close_plan(bytes).map(|accounts| {
                facts.close_accounts = accounts;
            }),
            ContentClass::Numbering => content::check_numbering(bytes),
            ContentClass::ChecklistRules => content::check_checklist_rules(bytes),
            ContentClass::TrackingCategories => content::check_tracking_categories(bytes),
            ContentClass::WatchList => content::check_watch_list(bytes),
        };
        checked.map_err(|why| invalid(&member.path, why))?;
        data.push(DataFile {
            path: member.path.clone(),
            class,
            bytes: member.bytes.clone(),
        });
    }
    content::check_facts(&facts).map_err(PackError::ContentInvalid)?;
    cartridge
        .check_pack_rules(module_version, &rules_of(cartridge_id, pack_version, &data))
        .map_err(PackError::ContentInvalid)?;

    let manifest_digest: String = Sha256::digest(&file.manifest_bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let pack = VerifiedPack {
        cartridge_id: cartridge_id.to_owned(),
        kind,
        pack_version,
        module_version,
        covers_from: covers_from.to_owned(),
        requires,
        obligations,
        configuration_schema,
        manifest_digest,
        data,
    };
    Ok(LoadedPack { pack, file })
}

/// Every rule version of the pack's rule files that is not a tombstone, as a cartridge reads
/// one: the files have passed `check_rules`.
fn rules_of(cartridge_id: &str, pack_version: u64, data: &[DataFile]) -> Vec<ResolvedRule> {
    let mut found = Vec::new();
    for file in data.iter().filter(|file| file.class == ContentClass::Rules) {
        let value: Value = serde_json::from_slice(&file.bytes).unwrap_or(Value::Null);
        for rule in value.get("rules").and_then(Value::as_array).into_iter().flatten() {
            let rule_id = rule.get("rule_id").and_then(Value::as_str).unwrap_or_default();
            for version in rule.get("versions").and_then(Value::as_array).into_iter().flatten() {
                let Some(payload) = version.get("payload") else {
                    continue;
                };
                let number = version.get("version").and_then(Value::as_u64).unwrap_or(0);
                found.push(ResolvedRule {
                    rule_id: rule_id.to_owned(),
                    version_id: crate::tax_module::version_id(cartridge_id, pack_version, rule_id, number),
                    payload: payload.to_string(),
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{TP_ID, TP_OVERLAY_ID, compiled_cartridges};
    use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};
    use serde_json::json;

    const CHART: &[u8] = br#"{"accounts":[
        {"code":"1100","name":"Receivables","type":"asset"},
        {"code":"2200","name":"Output tax","type":"liability"},
        {"code":"3000","name":"Retained earnings","type":"equity"}]}"#;
    const ROLES: &[u8] = br#"{"entries":[{"role":"output_tax","account":"2200"}]}"#;
    const RULES: &[u8] = br#"{"rules":[{"rule_id":"rate.standard","versions":[
        {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP-1"},
        {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP-1"}]}]}"#;
    const POLICY: &[u8] = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
        "lock_move_back_allowed":true,"back_posting_limit":"none","max_year_months":12,
        "long_year_exceptions":[]}"#;

    fn tp_pack() -> PackBuilder {
        PackBuilder::new(TP_ID, "national", 1)
            .field(
                "configuration_schema",
                json!({"keys":[{"key":"cash","kind":"bool","default":"false"}]}),
            )
            .file("data/chart.json", "chart_template", CHART)
            .file("data/roles.json", "account_roles", ROLES)
            .file("data/rules.json", "rules", RULES)
            .file("data/policy.json", "ledger_policy", POLICY)
    }

    fn verify(builder: &PackBuilder) -> Result<LoadedPack, PackError> {
        let dir = tempfile::tempdir().expect("a directory");
        let file = builder.write(dir.path(), "tp-1.aurpack");
        verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
    }

    fn code_of(builder: &PackBuilder) -> &'static str {
        verify(builder).expect_err("a refusal").code()
    }

    #[test]
    fn the_valid_tp_pack_loads() {
        let loaded = verify(&tp_pack()).expect("a valid pack");
        let pack = loaded.pack;
        assert_eq!(pack.cartridge_id, "tp");
        assert_eq!(pack.kind, CartridgeKind::National);
        assert_eq!((pack.pack_version, pack.module_version), (1, 1));
        assert_eq!(pack.covers_from, "2030-01-01");
        assert_eq!(pack.configuration_schema.keys.len(), 1);
        assert_eq!(pack.data.len(), 4);
        assert_eq!(loaded.file.signer_key_id, "aurion-test-1");
    }

    #[test]
    fn layer_zero_refusals_pass_through_unchanged() {
        let mut other_key = tp_pack();
        other_key.secret = [9; 32];
        assert_eq!(code_of(&other_key), "SignatureInvalid");
        assert_eq!(
            code_of(&tp_pack().field("format_version", json!(2))),
            "FormatNewer"
        );
    }

    #[test]
    fn variant_i_an_unknown_module_version_is_refused() {
        assert_eq!(
            code_of(&tp_pack().field("module_version", json!(9))),
            "UnknownModuleVersion"
        );
    }

    #[test]
    fn variant_j_a_data_file_that_does_not_parse_is_content_invalid() {
        let bad = tp_pack().file("data/extra.json", "numbering", b"not json");
        assert_eq!(code_of(&bad), "ContentInvalid");
        let unknown_class = tp_pack().file("data/extra.json", "mystery", b"{}");
        assert_eq!(code_of(&unknown_class), "ContentInvalid");
    }

    #[test]
    fn variant_k_a_role_map_naming_an_absent_account_is_content_invalid() {
        let mut builder = tp_pack();
        builder.files[1].2 = br#"{"entries":[{"role":"output_tax","account":"9999"}]}"#.to_vec();
        let error = verify(&builder).expect_err("a refusal");
        assert_eq!(error.code(), "ContentInvalid");
        assert!(format!("{error:?}").contains("9999"), "{error:?}");
    }

    #[test]
    fn variant_l_a_cycle_among_report_lines_is_content_invalid() {
        let cycle = br#"{"maps":[{"return_id":"r","valid_from":"2030-01-01","boxes":[
            {"id":"1","selector":"a","refs":["2"]},{"id":"2","selector":"b","refs":["1"]}]}]}"#;
        assert_eq!(
            code_of(&tp_pack().file("data/maps.json", "report_maps", cycle)),
            "ContentInvalid"
        );
    }

    #[test]
    fn variant_m_a_tracking_category_without_a_kind_is_content_invalid() {
        let none = br#"{"categories":[{"category_id":"c","values":["a"]}]}"#;
        assert_eq!(
            code_of(&tp_pack().file("data/tracking.json", "tracking_categories", none)),
            "ContentInvalid"
        );
    }

    #[test]
    fn a_checklist_kind_outside_the_closed_list_is_content_invalid() {
        let odd = br#"{"items":[{"item_id":"i","kind":"Invented","label_key":"k"}]}"#;
        assert_eq!(
            code_of(&tp_pack().file("data/checklist.json", "checklist_rules", odd)),
            "ContentInvalid"
        );
    }

    #[test]
    fn a_missing_manifest_field_an_unknown_cartridge_or_a_wrong_kind_is_manifest_incomplete() {
        let mut no_covers = tp_pack();
        no_covers
            .manifest
            .as_object_mut()
            .expect("an object")
            .remove("covers_from");
        assert_eq!(code_of(&no_covers), "ManifestIncomplete");
        let mut no_schema = tp_pack();
        no_schema
            .manifest
            .as_object_mut()
            .expect("an object")
            .remove("configuration_schema");
        assert_eq!(code_of(&no_schema), "ManifestIncomplete");
        assert_eq!(
            code_of(&tp_pack().field("cartridge_id", json!("nowhere"))),
            "ManifestIncomplete"
        );
        assert_eq!(
            code_of(&tp_pack().field("kind", json!("overlay"))),
            "ManifestIncomplete"
        );
    }

    #[test]
    fn an_overlay_names_the_national_cartridges_it_loads_with() {
        let overlay = PackBuilder::new(TP_OVERLAY_ID, "overlay", 1);
        assert_eq!(code_of(&overlay), "ManifestIncomplete");
        let with_requires = overlay.field("requires", json!([TP_ID]));
        let loaded = verify(&with_requires).expect("a valid overlay");
        assert_eq!(loaded.pack.requires, vec!["tp".to_owned()]);
    }

    #[test]
    fn the_public_entry_refuses_a_test_signed_pack_without_the_test_keys_feature() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = tp_pack().write(dir.path(), "tp-1.aurpack");
        let result = verify_pack(&file, &compiled_cartridges());
        let trusted = aurion_l0_platform::crypto::TrustedKeySet::compiled().key_ids();
        if trusted.contains(&"aurion-test-1") {
            assert!(result.is_ok(), "{result:?}");
        } else {
            assert_eq!(result, Err(PackError::SignatureInvalid));
        }
    }
}
