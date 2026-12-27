//! `l3.rate_tables`: the append-only rule-version store and the lookup by
//! date (06 section 4, D-76, D-77).
//!
//! A rule version is in force from its `valid_from` until a later one of the
//! same rule takes over; abolition is a tombstone. Nothing stored is edited.
//! The lookup takes the reference date as an argument and reads no clock.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::verify::LoadedPack;
use aurion_cartridge_api::ContentClass;

/// Why a store or a lookup failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateError {
    /// No version of the rule is in force on the date, or the version in
    /// force is a tombstone. No other version is substituted.
    NoRuleInForce { rule_id: String, date: String },
    /// The pack version is already stored with a different manifest.
    PackVersionConflict {
        cartridge_id: String,
        pack_version: u64,
    },
    /// The database refused.
    Store(String),
}

impl RateError {
    /// The code named in the blueprint, where it names one.
    pub fn code(&self) -> &'static str {
        match self {
            RateError::NoRuleInForce { .. } => "NoRuleInForce",
            RateError::PackVersionConflict { .. } => "PackVersionConflict",
            RateError::Store(_) => "Store",
        }
    }
}

fn store(error: rusqlite::Error) -> RateError {
    RateError::Store(error.to_string())
}

/// One rule version as stored, with the pack version it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleVersionRecord {
    pub cartridge_id: String,
    pub pack_version: u64,
    pub rule_id: String,
    pub version: u64,
    pub valid_from: String,
    pub payload: Value,
    pub source: String,
}

impl RuleVersionRecord {
    /// The version as a cartridge is given it: its stored id and its payload as JSON text.
    pub fn resolved(self) -> aurion_cartridge_api::ResolvedRule {
        aurion_cartridge_api::ResolvedRule {
            version_id: crate::tax_module::version_id(
                &self.cartridge_id,
                self.pack_version,
                &self.rule_id,
                self.version,
            ),
            rule_id: self.rule_id,
            payload: self.payload.to_string(),
        }
    }
}

/// The versions in force for a query, one per rule asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleVersionSet {
    pub date: String,
    pub versions: Vec<RuleVersionRecord>,
}

/// Copies the pack version and every rule version of `loaded` into the
/// vault's `l3_` tables. A pack version that is already stored with the same
/// manifest is left as it is; one stored with another manifest is refused.
/// Runs inside the caller's unit: `connection` is the unit's connection.
pub fn store_pack_versions(connection: &Connection, loaded: &LoadedPack) -> Result<(), RateError> {
    let pack = &loaded.pack;
    let stored: Option<String> = connection
        .query_row(
            "SELECT manifest_digest FROM l3_pack_version WHERE cartridge_id = ?1 AND pack_version = ?2",
            params![pack.cartridge_id, to_i64(pack.pack_version)],
            |row| row.get(0),
        )
        .optional()
        .map_err(store)?;
    if let Some(digest) = stored {
        return if digest == pack.manifest_digest {
            Ok(())
        } else {
            Err(RateError::PackVersionConflict {
                cartridge_id: pack.cartridge_id.clone(),
                pack_version: pack.pack_version,
            })
        };
    }
    let requires = Value::from(pack.requires.clone()).to_string();
    connection
        .execute(
            "INSERT INTO l3_pack_version
                 (cartridge_id, pack_version, kind, module_version, covers_from, manifest_digest, requires)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                pack.cartridge_id,
                to_i64(pack.pack_version),
                pack.kind.as_str(),
                to_i64(pack.module_version),
                pack.covers_from,
                pack.manifest_digest,
                requires,
            ],
        )
        .map_err(store)?;
    // The configuration schema stays with the rule versions, so a setting can
    // be checked against the pinned pack without the pack file (D-78).
    connection
        .execute(
            "INSERT INTO l3_pack_configuration (cartridge_id, pack_version, schema_json) VALUES (?1, ?2, ?3)",
            params![
                pack.cartridge_id,
                to_i64(pack.pack_version),
                schema_to_json(&pack.configuration_schema).to_string()
            ],
        )
        .map_err(store)?;
    // The account-role map stays with the rule versions too (S10), so tax can be
    // computed and recomputed without the pack file.
    if let Some(file) = pack
        .data
        .iter()
        .find(|file| file.class == ContentClass::AccountRoles)
    {
        connection
            .execute(
                "INSERT INTO l3_pack_roles (cartridge_id, pack_version, roles_json) VALUES (?1, ?2, ?3)",
                params![
                    pack.cartridge_id,
                    to_i64(pack.pack_version),
                    String::from_utf8_lossy(&file.bytes).into_owned()
                ],
            )
            .map_err(store)?;
    }
    for file in pack
        .data
        .iter()
        .filter(|file| file.class == ContentClass::Rules)
    {
        let value: Value = serde_json::from_slice(&file.bytes)
            .map_err(|error| RateError::Store(format!("{}: {error}", file.path)))?;
        let rules = value
            .get("rules")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for rule in rules {
            let rule_id = rule
                .get("rule_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            for version in rule
                .get("versions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let number = version.get("version").and_then(Value::as_u64).unwrap_or(0);
                let valid_from = version
                    .get("valid_from")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let source = version
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let tombstone = version.get("tombstone").and_then(Value::as_bool) == Some(true);
                let payload = (!tombstone)
                    .then(|| version.get("payload").map(Value::to_string))
                    .flatten();
                connection
                    .execute(
                        "INSERT INTO l3_rule_version
                             (cartridge_id, pack_version, rule_id, version, valid_from, tombstone, payload, source)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![
                            pack.cartridge_id,
                            to_i64(pack.pack_version),
                            rule_id,
                            to_i64(number),
                            valid_from,
                            i64::from(tombstone),
                            payload,
                            source,
                        ],
                    )
                    .map_err(store)?;
            }
        }
    }
    Ok(())
}

/// A stored rule version as read: cartridge, pack version, version, valid
/// from, tombstone flag, payload text and source.
type StoredRule = (String, i64, i64, String, i64, Option<String>, String);

fn to_i64(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

/// `l3.rate_tables.resolve_rule_versions(ByDate)`: for each rule id asked
/// for, the version with the greatest `valid_from` not after `date` (a tie
/// goes to the higher version) among the pack versions of the pin set
/// `pin_set_id`. A rule with no such version, or whose version in force is a
/// tombstone, is `NoRuleInForce`; nothing else is substituted. The date is
/// an argument: the lookup reads no clock.
pub fn resolve_rule_versions(
    connection: &Connection,
    pin_set_id: i64,
    rule_ids: &[&str],
    date: &str,
) -> Result<RuleVersionSet, RateError> {
    let mut versions = Vec::new();
    for rule_id in rule_ids {
        let row: Option<StoredRule> = connection
            .query_row(
                "SELECT r.cartridge_id, r.pack_version, r.version, r.valid_from, r.tombstone, r.payload, r.source
                   FROM l3_rule_version r
                   JOIN l3_pin_set_pack p
                     ON p.cartridge_id = r.cartridge_id AND p.pack_version = r.pack_version
                  WHERE p.pin_set_id = ?1 AND r.rule_id = ?2 AND r.valid_from <= ?3
                  ORDER BY r.valid_from DESC, r.version DESC
                  LIMIT 1",
                params![pin_set_id, rule_id, date],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                    ))
                },
            )
            .optional()
            .map_err(store)?;
        let none = || RateError::NoRuleInForce {
            rule_id: (*rule_id).to_owned(),
            date: date.to_owned(),
        };
        let (cartridge_id, pack_version, version, valid_from, tombstone, payload, source) =
            row.ok_or_else(none)?;
        if tombstone == 1 {
            return Err(none());
        }
        let payload: Value = serde_json::from_str(&payload.unwrap_or_default())
            .map_err(|error| RateError::Store(format!("a stored payload is not JSON: {error}")))?;
        versions.push(RuleVersionRecord {
            cartridge_id,
            pack_version: u64::try_from(pack_version).unwrap_or(0),
            rule_id: (*rule_id).to_owned(),
            version: u64::try_from(version).unwrap_or(0),
            valid_from,
            payload,
            source,
        });
    }
    Ok(RuleVersionSet {
        date: date.to_owned(),
        versions,
    })
}

/// The manifest form of a schema: `{"keys": [{"key", "kind", "choices"?, "default"}]}`.
fn schema_to_json(schema: &aurion_cartridge_api::ConfigurationSchema) -> Value {
    use aurion_cartridge_api::ConfigKind;
    let keys: Vec<Value> = schema
        .keys
        .iter()
        .map(|key| match &key.kind {
            ConfigKind::Bool => {
                serde_json::json!({"key": key.key, "kind": "bool", "default": key.default})
            }
            ConfigKind::Text => {
                serde_json::json!({"key": key.key, "kind": "text", "default": key.default})
            }
            ConfigKind::Choice(choices) => serde_json::json!(
                {"key": key.key, "kind": "choice", "choices": choices, "default": key.default}
            ),
        })
        .collect();
    serde_json::json!({ "keys": keys })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{TP_ID, compiled_cartridges};
    use crate::verify::verify_pack_with_keys;
    use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};

    const CHART: &[u8] =
        br#"{"accounts":[{"code":"2200","name":"Output tax","type":"liability"}]}"#;
    /// TP pack 1: rate.standard V1 20 percent from 2030-01-01 and V2 5 percent
    /// from 2030-07-01; rate.reduced V1 5 percent from 2030-01-01 and a
    /// tombstone from 2030-10-01 (07_INVARIANTS.md section 3).
    const RULES_1: &[u8] = br#"{"rules":[
        {"rule_id":"rate.standard","versions":[
          {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
          {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"}]},
        {"rule_id":"rate.reduced","versions":[
          {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.05"},"source":"TP"},
          {"version":2,"valid_from":"2030-10-01","tombstone":true,"source":"TP"}]}]}"#;
    /// TP pack 2 adds V3 for rate.standard, 5 percent from 2030-04-01.
    const RULES_2: &[u8] = br#"{"rules":[
        {"rule_id":"rate.standard","versions":[
          {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
          {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"},
          {"version":3,"valid_from":"2030-04-01","payload":{"rate":"0.05"},"source":"TP"}]}]}"#;

    fn pack(version: u64, rules: &[u8]) -> LoadedPack {
        let dir = tempfile::tempdir().expect("a directory");
        let file = PackBuilder::new(TP_ID, "national", version)
            .file("data/chart.json", "chart_template", CHART)
            .file("data/rules.json", "rules", rules)
            .write(dir.path(), "tp.aurpack");
        verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges()).expect("valid")
    }

    fn database() -> Connection {
        let connection = Connection::open_in_memory().expect("a database");
        connection
            .execute_batch(include_str!("../migrations/0012_l3_s09.sql"))
            .expect("the migration applies");
        connection
            .execute_batch(include_str!("../migrations/0014_l3_s09_config.sql"))
            .expect("the migration applies");
        connection
    }

    fn pin(connection: &Connection, pin_set_id: i64, packs: &[(&str, u64)]) {
        connection
            .execute(
                "INSERT INTO l3_pin_set (pin_set_id) VALUES (?1)",
                [pin_set_id],
            )
            .expect("a pin set");
        for (cartridge, version) in packs {
            connection
                .execute(
                    "INSERT INTO l3_pin_set_pack (pin_set_id, cartridge_id, pack_version) VALUES (?1, ?2, ?3)",
                    params![pin_set_id, cartridge, to_i64(*version)],
                )
                .expect("a pinned pack");
        }
    }

    fn rate(set: &RuleVersionSet) -> (String, u64) {
        (
            set.versions[0].payload["rate"]
                .as_str()
                .unwrap_or("")
                .to_owned(),
            set.versions[0].version,
        )
    }

    #[test]
    fn backdate_uses_the_old_rule_version() {
        let connection = database();
        store_pack_versions(&connection, &pack(1, RULES_1)).expect("stored");
        pin(&connection, 1, &[(TP_ID, 1)]);
        let before = resolve_rule_versions(&connection, 1, &["rate.standard"], "2030-06-30")
            .expect("in force");
        let after = resolve_rule_versions(&connection, 1, &["rate.standard"], "2030-07-01")
            .expect("in force");
        assert_eq!(rate(&before), ("0.20".to_owned(), 1));
        assert_eq!(rate(&after), ("0.05".to_owned(), 2));
        assert_eq!(before.versions[0].valid_from, "2030-01-01");
    }

    #[test]
    fn no_rule_in_force_fails_closed_before_the_first_version_and_after_a_tombstone() {
        let connection = database();
        store_pack_versions(&connection, &pack(1, RULES_1)).expect("stored");
        pin(&connection, 1, &[(TP_ID, 1)]);
        for date in ["2029-12-31", "2030-10-01", "2031-06-01"] {
            let error =
                resolve_rule_versions(&connection, 1, &["rate.reduced"], date).expect_err("none");
            assert_eq!(error.code(), "NoRuleInForce", "{date}");
        }
        let unknown = resolve_rule_versions(&connection, 1, &["rate.nowhere"], "2030-06-01");
        assert_eq!(unknown.expect_err("none").code(), "NoRuleInForce");
        let still = resolve_rule_versions(&connection, 1, &["rate.reduced"], "2030-09-30")
            .expect("in force");
        assert_eq!(rate(&still), ("0.05".to_owned(), 1));
    }

    #[test]
    fn a_backdated_version_with_an_earlier_date_wins_from_its_own_date() {
        let connection = database();
        store_pack_versions(&connection, &pack(2, RULES_2)).expect("stored");
        pin(&connection, 1, &[(TP_ID, 2)]);
        let may = resolve_rule_versions(&connection, 1, &["rate.standard"], "2030-05-10")
            .expect("in force");
        assert_eq!(rate(&may), ("0.05".to_owned(), 3));
        let march = resolve_rule_versions(&connection, 1, &["rate.standard"], "2030-03-31")
            .expect("in force");
        assert_eq!(rate(&march), ("0.20".to_owned(), 1));
    }

    #[test]
    fn a_pin_set_sees_only_its_own_pack_version_and_old_copies_survive() {
        let connection = database();
        store_pack_versions(&connection, &pack(1, RULES_1)).expect("stored 1");
        store_pack_versions(&connection, &pack(2, RULES_2)).expect("stored 2");
        pin(&connection, 1, &[(TP_ID, 1)]);
        pin(&connection, 2, &[(TP_ID, 2)]);
        let old = resolve_rule_versions(&connection, 1, &["rate.standard"], "2030-05-10")
            .expect("in force");
        let new = resolve_rule_versions(&connection, 2, &["rate.standard"], "2030-05-10")
            .expect("in force");
        assert_eq!(rate(&old), ("0.20".to_owned(), 1));
        assert_eq!(rate(&new), ("0.05".to_owned(), 3));
        assert_eq!(
            (old.versions[0].pack_version, new.versions[0].pack_version),
            (1, 2)
        );
    }

    #[test]
    fn storing_the_same_pack_twice_is_a_no_op_and_another_manifest_is_refused() {
        let connection = database();
        let first = pack(1, RULES_1);
        store_pack_versions(&connection, &first).expect("stored");
        store_pack_versions(&connection, &first).expect("a repeat changes nothing");
        let rows: i64 = connection
            .query_row("SELECT COUNT(*) FROM l3_rule_version", [], |row| row.get(0))
            .expect("a count");
        assert_eq!(rows, 4);
        let other = pack(1, RULES_2);
        let error = store_pack_versions(&connection, &other).expect_err("a conflict");
        assert_eq!(error.code(), "PackVersionConflict");
    }

    #[test]
    fn a_stored_rule_version_cannot_be_edited_or_deleted() {
        let connection = database();
        store_pack_versions(&connection, &pack(1, RULES_1)).expect("stored");
        let update = connection.execute("UPDATE l3_rule_version SET valid_from = '2000-01-01'", []);
        assert!(update.unwrap_err().to_string().contains("insert-only"));
        let delete = connection.execute("DELETE FROM l3_rule_version", []);
        assert!(delete.unwrap_err().to_string().contains("insert-only"));
        let delete_pack = connection.execute("DELETE FROM l3_pack_version", []);
        assert!(delete_pack.unwrap_err().to_string().contains("insert-only"));
    }
}
