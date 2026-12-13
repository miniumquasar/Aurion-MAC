//! `l3.rate_tables.check_cartridge_configuration`: the host function that
//! `l4.permissions.save_vault_setting` calls before it saves a cartridge
//! setting (06 section 7.7). It reads the pinned pack's configuration schema
//! from the vault and asks the compiled cartridge to check the value.

use aurion_cartridge_api::{Cartridge, ConfigurationValues};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use crate::verify::schema_from_value;

/// Why a cartridge setting is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// The vault has no pinned pack of this cartridge.
    CartridgeNotPinned,
    /// No compiled cartridge has this id.
    UnknownCartridge,
    /// The cartridge refuses the value; the text says why.
    ConfigurationInvalid(String),
    /// The change goes through a guided step of the cartridge; the text says which.
    GuidedChangeRequired(String),
    /// The vault could not be read.
    Store(String),
}

impl ConfigError {
    /// The code named in the blueprint, where it names one.
    pub fn code(&self) -> &'static str {
        match self {
            ConfigError::CartridgeNotPinned => "CartridgeNotPinned",
            ConfigError::UnknownCartridge => "UnknownCartridge",
            ConfigError::ConfigurationInvalid(_) => "ConfigurationInvalid",
            ConfigError::GuidedChangeRequired(_) => "GuidedChangeRequired",
            ConfigError::Store(_) => "Store",
        }
    }
}

/// Checks `value` for `key` of `cartridge_id` against the schema of the pack
/// the vault's current pin set holds, through the compiled cartridge. `current` holds the
/// values already saved for the cartridge: the cartridge sees them with the new value, so a
/// rule between two keys is checked (S10).
///
/// # Errors
/// `CartridgeNotPinned`, `UnknownCartridge` and `ConfigurationInvalid`.
pub fn check_cartridge_configuration(
    connection: &Connection,
    cartridges: &[&dyn Cartridge],
    cartridge_id: &str,
    current: &ConfigurationValues,
    key: &str,
    value: &str,
) -> Result<(), ConfigError> {
    let store = |error: rusqlite::Error| ConfigError::Store(error.to_string());
    let cartridge = cartridges
        .iter()
        .find(|cartridge| cartridge.id() == cartridge_id)
        .ok_or(ConfigError::UnknownCartridge)?;
    let schema_json: Option<String> = connection
        .query_row(
            "SELECT c.schema_json
               FROM l3_pack_configuration c
               JOIN l3_pin_set_pack p ON p.cartridge_id = c.cartridge_id AND p.pack_version = c.pack_version
              WHERE p.cartridge_id = ?1
                AND p.pin_set_id = (SELECT MAX(pin_set_id) FROM l3_pin_set)",
            [cartridge_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(store)?;
    let schema_json = schema_json.ok_or(ConfigError::CartridgeNotPinned)?;
    let parsed: Value = serde_json::from_str(&schema_json)
        .map_err(|error| ConfigError::Store(format!("a stored schema is not JSON: {error}")))?;
    let schema = schema_from_value(&parsed).map_err(|error| {
        ConfigError::Store(format!("a stored schema is invalid: {}", error.code()))
    })?;
    if let Some(why) = current
        .0
        .get(key)
        .and_then(|from| cartridge.guided_change(key, from, value))
    {
        return Err(ConfigError::GuidedChangeRequired(why));
    }
    let mut values = current.clone();
    values.0.insert(key.to_owned(), value.to_owned());
    let issues = cartridge.check_configuration(&schema, &values);
    if let Some(issue) = issues.first() {
        return Err(ConfigError::ConfigurationInvalid(format!(
            "{}: {}",
            issue.key, issue.reason
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin::pin_pack_set;
    use crate::registry::{TP_ID, compiled_cartridges};
    use crate::verify::verify_pack_with_keys;
    use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};
    use aurion_l1_ledger::audit::testing::test_actor;
    use aurion_l1_ledger::chart::{BookSpec, create_book};
    use aurion_l1_ledger::{LedgerConnection, MIGRATIONS};
    use serde_json::json;

    fn pinned_ledger() -> LedgerConnection {
        let connection = Connection::open_in_memory().expect("opens");
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .expect("fk");
        for migration in MIGRATIONS {
            connection
                .execute_batch(migration.sql)
                .expect("an L1 migration");
        }
        for (_, _, sql) in crate::MIGRATIONS {
            connection.execute_batch(sql).expect("an L3 migration");
        }
        let mut ledger = LedgerConnection::new(connection).expect("a ledger");
        aurion_l1_ledger::audit::register_actions(&mut ledger, &crate::audit_action_specs())
            .expect("registers");
        let actor = test_actor();
        let spec = BookSpec {
            entity_name: "Config".to_owned(),
            base_currency: aurion_money::currency("GBP").expect("GBP"),
        };
        let book = create_book(&mut ledger, &spec, &actor).expect("a book");
        let dir = tempfile::tempdir().expect("a directory");
        let file = PackBuilder::new(TP_ID, "national", 1)
            .field(
                "configuration_schema",
                json!({"keys": [
                    {"key": "cash", "kind": "bool", "default": "false"},
                    {"key": "period", "kind": "choice", "choices": ["monthly", "stagger_1"], "default": "monthly"}]}),
            )
            .write(dir.path(), "tp.aurpack");
        let loaded = verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
            .expect("valid");
        pin_pack_set(
            &mut ledger,
            book,
            &[loaded],
            &actor,
            "2030-01-02T09:00:00Z".parse().expect("a timestamp"),
        )
        .expect("pinned");
        ledger
    }

    fn check(ledger: &LedgerConnection, key: &str, value: &str) -> Result<(), ConfigError> {
        check_cartridge_configuration(
            ledger.sqlite(),
            &compiled_cartridges(),
            TP_ID,
            &ConfigurationValues::default(),
            key,
            value,
        )
    }

    #[test]
    fn a_value_the_pinned_schema_allows_is_accepted() {
        let ledger = pinned_ledger();
        assert_eq!(check(&ledger, "cash", "true"), Ok(()));
        assert_eq!(check(&ledger, "period", "stagger_1"), Ok(()));
    }

    #[test]
    fn a_value_outside_the_schema_is_configuration_invalid() {
        let ledger = pinned_ledger();
        for (key, value) in [("cash", "maybe"), ("period", "weekly"), ("undeclared", "x")] {
            let error = check(&ledger, key, value).expect_err("refused");
            assert_eq!(error.code(), "ConfigurationInvalid", "{key}={value}");
        }
    }

    #[test]
    fn an_unpinned_or_unknown_cartridge_is_refused() {
        let ledger = pinned_ledger();
        let overlay = check_cartridge_configuration(
            ledger.sqlite(),
            &compiled_cartridges(),
            crate::registry::TP_OVERLAY_ID,
            &ConfigurationValues::default(),
            "cash",
            "true",
        )
        .expect_err("not pinned");
        assert_eq!(overlay.code(), "CartridgeNotPinned");
        let unknown = check_cartridge_configuration(
            ledger.sqlite(),
            &compiled_cartridges(),
            "nowhere",
            &ConfigurationValues::default(),
            "cash",
            "true",
        )
        .expect_err("unknown");
        assert_eq!(unknown.code(), "UnknownCartridge");
    }
}
