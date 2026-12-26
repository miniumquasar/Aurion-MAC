//! The vault settings that govern egress (S38): the regime set, the cloud precondition record and
//! the later-feature switch of the local model. They are versions of `l4_vault_setting_version`
//! (an `l4_` table in `ledger.db`) saved by the Owner through `save_vault_setting`, which writes
//! `POLICY_CHANGED`; this module holds their typed form and the checks of the text stored.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::Session;
use super::vault::vault_setting;
use crate::commands::CommandError;

/// The regimes of the closed list (05_ARCHITECTURE.md section 10).
pub const REGIMES: [&str; 8] = [
    "EU",
    "UK",
    "UAE_FEDERAL",
    "DIFC",
    "ADGM",
    "INDIA",
    "BANGLADESH",
    "US_TAX_PREPARER",
];

/// The regime that needs a signed consent.
pub const US_TAX_PREPARER: &str = "US_TAX_PREPARER";
/// The one later feature of Horizons 1 to 4 that has a switch.
pub const LOCAL_MODEL: &str = "local_model";
/// The overlay features of the gates the owner approved (section 10): a switch with no port,
/// off until the Owner turns it on.
pub const OVERLAY_FEATURES: [&str; 4] = ["multi_currency", "unified", "fx_revaluation", "multi_book"];

/// The overlay switches of a vault as the screens read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LaterFeatures {
    /// Multi-currency is on.
    pub multi_currency: bool,
    /// The group workspace (unified gate) is on.
    pub unified: bool,
    /// Period-end revaluation is on (provisional policy).
    pub revaluation: bool,
    /// Second books can be added (multi-country vaults only).
    pub multi_book: bool,
}

/// The signed consent of a US tax-preparer vault: it names the recipient and the purpose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UsConsent {
    /// Who signed it.
    pub signed_by: String,
    /// The date it was signed, `YYYY-MM-DD`.
    pub dated: String,
    /// The last day it is valid, `YYYY-MM-DD`.
    pub expires: String,
    /// The recipient it names.
    pub recipient: String,
    /// The purpose it names.
    pub purpose: String,
    /// Whether it covers the amount of a transaction.
    pub covers_amount: bool,
}

/// The cloud precondition record of a vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EgressPrecondition {
    /// The processor contract reference.
    pub processor_contract: String,
    /// The recipient the contract names.
    pub recipient: String,
    /// The transfer basis of each regime of the set.
    pub transfer_basis: BTreeMap<String, String>,
    /// The consent, for a US tax-preparer vault.
    pub consent: Option<UsConsent>,
}

/// The switch of the local model for a vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LocalModelSetting {
    /// Whether use of the local model is on for this vault.
    pub enabled: bool,
    /// The loopback port the Owner set.
    pub port: Option<u16>,
}

fn invalid() -> CommandError {
    CommandError::Other("SettingInvalid".to_owned())
}

fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// The stored text of a regime set: sorted, no duplicate, every name on the closed list.
pub(super) fn regime_set_text(regimes: &[String]) -> Result<String, CommandError> {
    let mut sorted: Vec<String> = regimes.to_vec();
    sorted.sort();
    sorted.dedup();
    if sorted.iter().any(|name| !REGIMES.contains(&name.as_str())) {
        return Err(invalid());
    }
    serde_json::to_string(&sorted).map_err(|_| invalid())
}

/// The stored text of a precondition record after its shape checks.
pub(super) fn precondition_text(record: &EgressPrecondition) -> Result<String, CommandError> {
    if record.processor_contract.trim().is_empty()
        || record.recipient.trim().is_empty()
        || record
            .transfer_basis
            .iter()
            .any(|(regime, basis)| !REGIMES.contains(&regime.as_str()) || basis.trim().is_empty())
    {
        return Err(invalid());
    }
    if let Some(consent) = &record.consent
        && (!is_date(&consent.dated)
            || !is_date(&consent.expires)
            || consent.signed_by.trim().is_empty()
            || consent.recipient.trim().is_empty()
            || consent.purpose.trim().is_empty())
    {
        return Err(invalid());
    }
    serde_json::to_string(record).map_err(|_| invalid())
}

/// The stored text of a later-feature switch.
pub(super) fn later_feature_text(
    feature: &str,
    enabled: bool,
    port: Option<u16>,
) -> Result<(String, String), CommandError> {
    let overlay = OVERLAY_FEATURES.contains(&feature);
    let local = feature == LOCAL_MODEL;
    if !(local || overlay) || (overlay && port.is_some()) || (local && enabled && port.is_none_or(|port| port == 0)) {
        return Err(invalid());
    }
    let setting = LocalModelSetting { enabled, port };
    Ok((
        format!("later_feature.{feature}"),
        serde_json::to_string(&setting).map_err(|_| invalid())?,
    ))
}

/// The vault's regime set; empty when none was saved.
///
/// # Errors
/// `StorageFailed` when the vault cannot be read; `SettingInvalid` when the stored text is not a
/// regime set (read as an error, never as an empty set that allows).
pub fn regime_set(session: &Session) -> Result<Vec<String>, CommandError> {
    match vault_setting(session, "regime_set")? {
        None => Ok(Vec::new()),
        Some(text) => serde_json::from_str(&text).map_err(|_| invalid()),
    }
}

/// The vault's cloud precondition record, when one was saved.
///
/// # Errors
/// As [`regime_set`].
pub fn egress_precondition(session: &Session) -> Result<Option<EgressPrecondition>, CommandError> {
    match vault_setting(session, "egress_precondition")? {
        None => Ok(None),
        Some(text) => serde_json::from_str(&text).map(Some).map_err(|_| invalid()),
    }
}

/// Whether the overlay feature `feature` is on for the vault; off when none was saved.
///
/// # Errors
/// As [`regime_set`].
pub fn later_feature_on(session: &Session, feature: &str) -> Result<bool, CommandError> {
    match vault_setting(session, &format!("later_feature.{feature}"))? {
        None => Ok(false),
        Some(text) => serde_json::from_str::<LocalModelSetting>(&text)
            .map(|setting| setting.enabled)
            .map_err(|_| invalid()),
    }
}

/// The vault's local-model switch; off when none was saved.
///
/// # Errors
/// As [`regime_set`].
pub fn local_model_setting(session: &Session) -> Result<LocalModelSetting, CommandError> {
    match vault_setting(session, "later_feature.local_model")? {
        None => Ok(LocalModelSetting {
            enabled: false,
            port: None,
        }),
        Some(text) => serde_json::from_str(&text).map_err(|_| invalid()),
    }
}
