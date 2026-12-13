//! L4 `permissions` for the vault (S03): the creating Owner and the binding
//! of key slots to users (D-172), authentication from a key slot, the audit
//! rows of the vault lifecycle, and `save_vault_setting`.
//!
//! This module sits under `permissions/`, the one place that builds a
//! `HumanActor` (D-45).

use aurion_l0_platform::vault_container::VaultKeep;
use aurion_l1_ledger::audit::{
    self, ActorRef, AuditAction, AuditEventDraft, HumanActor, MasterDataReceipt, UserId,
};
use aurion_l1_ledger::chart;
use aurion_l1_ledger::{LedgerConnection, LedgerError, UtcTimestamp};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ts_rs::TS;

use super::{NEXT_SESSION, Session, actor_of, built_in_actor};
use crate::commands::CommandError;
use std::sync::atomic::Ordering;

/// The two setup questions of D-85. A yes is recorded and the vault is
/// created in single mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SetupAnswers {
    /// The books have more than one country.
    pub multi_country: bool,
    /// The books have more than one currency.
    pub multi_currency: bool,
}

/// A change to the vault settings (`l4.permissions.save_vault_setting`).
/// The later-feature, regime-set and egress variants arrive with their
/// slices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum VaultSettingChange {
    /// The two setup answers.
    SetupAnswers {
        /// The answers.
        answers: SetupAnswers,
    },
    /// A key-value setting of the closed key list (D-115).
    Setting {
        /// The key.
        key: String,
        /// The value in the key's stored form (D-179).
        value: String,
    },
    /// A configuration value of a pinned cartridge (S09), checked against the
    /// pack's schema by the cartridge before it is saved.
    CartridgeSetting {
        /// The cartridge the setting belongs to.
        cartridge_id: String,
        /// The key the pack's configuration schema declares.
        key: String,
        /// The value in its stored text form.
        value: String,
    },
    /// The vault's regime set for cloud redaction (S38); names from the closed list.
    RegimeSet {
        /// The regimes.
        regimes: Vec<String>,
    },
    /// The vault's cloud precondition record (S38).
    EgressPrecondition {
        /// The record.
        record: super::egress_settings::EgressPrecondition,
    },
    /// The switch of a later feature with its loopback port (S38); the one feature is
    /// `local_model`.
    LaterFeature {
        /// The feature.
        feature: String,
        /// Whether it is on for this vault.
        enabled: bool,
        /// The loopback port, needed when it is on.
        port: Option<u16>,
    },
}

/// The owner of the first user: the user id of the creating Owner.
const OWNER_USER_ID: &str = "1";

/// SHA-256 of the canonical JSON of `value`: `serde_json` keeps its keys
/// sorted and writes no whitespace.
pub(crate) fn digest_of(value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_default();
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The `Owner` actor of the creation act, which has no session yet.
pub(crate) fn creation_actor() -> Result<HumanActor, LedgerError> {
    built_in_actor("vault-creation")
}

/// Inserts the creating Owner and binds the passphrase slot and the
/// recovery slot to that user; the binding never changes (D-172).
pub(crate) fn bind_owner(
    ledger: &mut LedgerConnection,
    owner_name: &str,
    user_slot: u32,
    recovery_slot: u32,
) -> Result<UserId, CommandError> {
    if owner_name.trim().is_empty() {
        return Err(CommandError::Ledger(LedgerError::ShapeInvalid));
    }
    let user_id: UserId = OWNER_USER_ID.parse()?;
    ledger.write_unit::<(), CommandError>(|unit| {
        let sql = unit.sql();
        sql.execute(
            "INSERT INTO l4_user (user_id, name, role, state) VALUES (1, ?1, 'owner', 'active')",
            [owner_name],
        )
        .map_err(LedgerError::from)?;
        sql.execute(
            "INSERT INTO l4_user_version (user_id, version, name, role, state, audit_seq) \
             VALUES (1, 1, ?1, 'owner', 'active', NULL)",
            [owner_name],
        )
        .map_err(LedgerError::from)?;
        for (slot, kind) in [(user_slot, "user"), (recovery_slot, "recovery")] {
            sql.execute(
                "INSERT INTO l4_key_slot_binding (slot_id, user_id, kind) VALUES (?1, 1, ?2)",
                params![slot, kind],
            )
            .map_err(LedgerError::from)?;
        }
        Ok(())
    })?;
    Ok(user_id)
}

/// Writes the first setup-answers version through an internal path that
/// needs no session and writes no audit row of its own: `VAULT_CREATED`
/// covers it (D-151).
pub(crate) fn store_first_setup_answers(
    ledger: &mut LedgerConnection,
    answers: &SetupAnswers,
) -> Result<(), CommandError> {
    let value = serde_json::to_string(&json!({
        "multi_country": answers.multi_country,
        "multi_currency": answers.multi_currency,
    }))
    .map_err(|_| CommandError::ShapeInvalid)?;
    ledger.write_unit::<(), CommandError>(|unit| {
        unit.sql()
            .execute(
                "INSERT INTO l4_vault_setting_version (setting_key, version, value) VALUES ('setup_answers', 1, ?1)",
                [&value],
            )
            .map_err(LedgerError::from)?;
        Ok(())
    })
}

/// Appends a lifecycle audit row as `actor`, in its own transaction.
pub(crate) fn record_as(
    ledger: &mut LedgerConnection,
    actor: &ActorRef,
    action: &str,
    object_ref: String,
    payload: &Value,
    utc: UtcTimestamp,
) -> Result<(), CommandError> {
    let draft = AuditEventDraft {
        action: AuditAction::new(action)?,
        object_ref,
        payload_digest: digest_of(payload),
        utc,
    };
    audit::append(ledger, &draft, actor)?;
    Ok(())
}

/// Appends a lifecycle audit row as the session's user.
pub(crate) fn record(
    session: &mut Session,
    action: &str,
    object_ref: String,
    payload: &Value,
    utc: UtcTimestamp,
) -> Result<(), CommandError> {
    let (ledger, actor) = session.parts();
    let actor_ref = actor.actor_ref();
    record_as(ledger, &actor_ref, action, object_ref, payload, utc)
}

/// Authenticates from the key slot the vault was opened with: the slot is
/// bound to a user (`SlotNotBound` when not) and the user must be Active
/// (`UserDisabled`). A recovery slot authenticates as the user it is bound
/// to, with that user's current role (D-172).
pub(crate) fn authenticate_vault(
    ledger: LedgerConnection,
    keep: VaultKeep,
) -> Result<Session, CommandError> {
    let found = super::users::user_of_slot(ledger.sqlite(), keep.slot_id.0)?;
    let Some((user, role, state)) = found else {
        return Err(CommandError::Other("SlotNotBound".to_owned()));
    };
    if state != super::users::UserState::Active {
        return Err(CommandError::UserDisabled);
    }
    let book = chart::book(&ledger)?;
    let session_id = format!("session-{}", NEXT_SESSION.fetch_add(1, Ordering::Relaxed));
    let user_id: UserId = user.to_string().parse()?;
    let actor = actor_of(user_id, &session_id);
    Ok(Session {
        session_id,
        connection: ledger,
        user_id,
        role,
        actor,
        book_id: book.book_id,
        vault: Some(keep),
        last_close: super::CloseSnapshotRecord::NoRecord,
    })
}

/// Whether `value` is in the stored form of `key` (D-179).
fn setting_value_is_valid(key: &str, value: &str) -> Result<(), CommandError> {
    if let Some(checked) = crate::registers::check(key, value) {
        return checked;
    }
    let invalid = || CommandError::Other("SettingInvalid".to_owned());
    match key {
        "aged_buckets" => {
            let bounds: Option<Vec<u32>> = value
                .split(',')
                .map(|part| {
                    (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                        .then(|| part.parse().ok())
                        .flatten()
                })
                .collect();
            let bounds = bounds.ok_or_else(invalid)?;
            if bounds.first() != Some(&0) || bounds.windows(2).any(|w| w[0] >= w[1]) {
                return Err(invalid());
            }
            Ok(())
        }
        "match_window" => {
            if !value.is_empty()
                && value.bytes().all(|b| b.is_ascii_digit())
                && value.parse::<u32>().is_ok()
            {
                Ok(())
            } else {
                Err(invalid())
            }
        }
        "close.backup_max_age_days" => {
            let days = value.parse::<u32>().ok().filter(|days| (1..=3650).contains(days));
            if days.is_some() && !value.starts_with('0') && !value.starts_with('+') {
                Ok(())
            } else {
                Err(invalid())
            }
        }
        // AC24: letters, digits and spaces only; the country's own format is checked by the
        // person's filing product, not here.
        "engagement" => {
            if crate::engagement::valid(value) {
                Ok(())
            } else {
                Err(invalid())
            }
        }
        "vat_registration" => {
            let text = value.trim();
            if text.is_empty() || text.len() > 32 || !text.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ') {
                Err(invalid())
            } else {
                Ok(())
            }
        }
        "coder_narrative_key" | "coder_amount_band" => {
            if value.trim().is_empty() {
                Err(invalid())
            } else {
                Ok(())
            }
        }
        _ => Err(CommandError::Other("SettingUnknown".to_owned())),
    }
}

/// `l4.permissions.save_vault_setting`: inserts a version row and writes
/// `POLICY_CHANGED` with the before and after digests, in one transaction,
/// and returns the receipt. A key outside the closed list is refused with
/// `SettingUnknown` and text outside its stored form with `SettingInvalid`;
/// nothing is written then.
pub fn save_vault_setting(
    session: &mut Session,
    change: &VaultSettingChange,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, CommandError> {
    let (key, value) = match change {
        VaultSettingChange::SetupAnswers { answers } => (
            "setup_answers".to_owned(),
            serde_json::to_string(&json!({
                "multi_country": answers.multi_country,
                "multi_currency": answers.multi_currency,
            }))
            .map_err(|_| CommandError::ShapeInvalid)?,
        ),
        VaultSettingChange::Setting { key, value } => {
            setting_value_is_valid(key, value)?;
            (key.clone(), value.clone())
        }
        VaultSettingChange::RegimeSet { regimes } => (
            "regime_set".to_owned(),
            super::egress_settings::regime_set_text(regimes)?,
        ),
        VaultSettingChange::EgressPrecondition { record } => (
            "egress_precondition".to_owned(),
            super::egress_settings::precondition_text(record)?,
        ),
        VaultSettingChange::LaterFeature {
            feature,
            enabled,
            port,
        } => super::egress_settings::later_feature_text(feature, *enabled, *port)?,
        VaultSettingChange::CartridgeSetting {
            cartridge_id,
            key,
            value,
        } => {
            let current = crate::commands::cartridge_tax::configuration_of(
                session.connection().sqlite(),
                cartridge_id,
            )
            .map_err(|_| CommandError::Other("Store".to_owned()))?;
            aurion_l3_jurisdiction::config::check_cartridge_configuration(
                session.connection().sqlite(),
                &aurion_l3_jurisdiction::registry::compiled_cartridges(),
                cartridge_id,
                &current,
                key,
                value,
            )
            .map_err(|error| match &error {
                aurion_l3_jurisdiction::config::ConfigError::ConfigurationInvalid(why)
                | aurion_l3_jurisdiction::config::ConfigError::GuidedChangeRequired(why) => {
                    CommandError::Vault {
                        code: error.code().to_owned(),
                        detail: why.clone(),
                    }
                }
                other => CommandError::Other(other.code().to_owned()),
            })?;
            (format!("cartridge.{cartridge_id}.{key}"), value.clone())
        }
    };
    write_vault_setting(session, key, value, utc)
}

/// Writes one version row of a setting and its `POLICY_CHANGED` row in one transaction. It
/// checks nothing itself: `save_vault_setting` and the guided steps check first.
pub(crate) fn write_vault_setting(
    session: &mut Session,
    key: String,
    value: String,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, CommandError> {
    let (ledger, actor) = session.parts();
    let actor_ref: ActorRef = actor.actor_ref();
    let object_ref = format!("setting:{key}");
    ledger.write_unit::<MasterDataReceipt, CommandError>(|unit| {
        let sql = unit.sql();
        let before: Option<(i64, String)> = sql
            .query_row(
                "SELECT version, value FROM l4_vault_setting_version WHERE setting_key = ?1 ORDER BY version DESC LIMIT 1",
                [&key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(LedgerError::from)?;
        let version = before.as_ref().map_or(1, |(version, _)| version + 1);
        let record = |version: i64, value: &str| json!({"key": key, "version": version, "value": value});
        let before_digest = before.as_ref().map(|(version, value)| digest_of(&record(*version, value)));
        let after_digest = digest_of(&record(version, &value));
        sql.execute(
            "INSERT INTO l4_vault_setting_version (setting_key, version, value) VALUES (?1, ?2, ?3)",
            params![key, version, value],
        )
        .map_err(LedgerError::from)?;
        let payload = match &before_digest {
            Some(before) => json!({"before": before, "after": after_digest}),
            None => json!({"after": after_digest}),
        };
        let appended = unit.append_audit(
            &AuditEventDraft {
                action: AuditAction::new("POLICY_CHANGED")?,
                object_ref: object_ref.clone(),
                payload_digest: digest_of(&payload),
                utc,
            },
            &actor_ref,
        )?;
        Ok(MasterDataReceipt {
            object_ref: object_ref.clone(),
            version,
            before_digest,
            after_digest,
            audit_seq: appended.seq,
        })
    })
}

/// The current value of a vault setting in its stored form, or `None` when no
/// version of it has been saved (the PRODUCT default then applies).
///
/// Errors: `StorageFailed` when the vault cannot be read.
pub fn vault_setting(session: &Session, key: &str) -> Result<Option<String>, CommandError> {
    session
        .connection()
        .sqlite()
        .query_row(
            "SELECT value FROM l4_vault_setting_version WHERE setting_key = ?1 ORDER BY version DESC LIMIT 1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| CommandError::Ledger(LedgerError::from(error)))
}
