//! E2 to E4: the practice registers. Each entry is a versioned vault setting, so every entry and
//! every change is insert-only with its own `POLICY_CHANGED` row.
//!
//! E2 (AC34) risks: naming an owner cannot close a risk; closing needs a control, test evidence,
//! a named decision and a dated scope, and an open critical risk holds the work it affects.
//! E3 (AC29) privacy incidents: the times, parties, controller and processor duties, impact,
//! decision, deadline and responsible person are recorded; AURION contacts no one.
//! E4 retention: a period and a legal hold per record class; a hold stops removal of that class.

use aurion_l1_ledger::Date;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::commands::CommandError;
use crate::permissions::{Session, vault_setting};

/// The key prefix of a risk.
pub const RISK: &str = "risk.";
/// The key prefix of an incident.
pub const INCIDENT: &str = "incident.";
/// The key prefix of a retention rule.
pub const RETENTION: &str = "retention.";
/// The record classes a retention rule may name.
pub const CLASSES: [&str; 4] = ["documents", "attachments", "audit_trail", "backups"];

/// A risk (AC34).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct Risk {
    pub title: String,
    /// low, medium, high or critical.
    pub impact: String,
    /// The work it affects, from the engagement's work list.
    pub affects: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub control: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence: Option<String>,
    /// Who decided, and what.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision: Option<String>,
    /// The last day the decision covers (ISO date).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scope_until: Option<String>,
    /// open or closed.
    pub state: String,
}

/// A privacy incident (AC29).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct Incident {
    /// When it was found, as the person records it.
    pub detected: String,
    pub parties: String,
    pub controller_duty: String,
    pub processor_duty: String,
    pub impact: String,
    /// Whether the disclosure was stopped or contained.
    pub contained: bool,
    pub decision: String,
    /// The deadline for the next duty (ISO date).
    pub deadline: String,
    /// The responsible person.
    pub responsible: String,
    /// A rehearsal with made-up data.
    pub synthetic: bool,
}

/// The retention rule of one record class (E4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct Retention {
    /// Whole years, 1 to 100, as text (the UI parses no numbers).
    pub keep_years: String,
    pub legal_hold: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hold_reason: Option<String>,
}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

fn filled(text: Option<&String>) -> bool {
    text.is_some_and(|text| !text.trim().is_empty())
}

fn date(text: &str) -> Option<Date> {
    text.parse().ok()
}

/// The check of a register setting: `None` when `key` names no register.
pub(crate) fn check(key: &str, value: &str) -> Option<Result<(), CommandError>> {
    let invalid = || Err(other("SettingInvalid"));
    let (prefix, name) = [RISK, INCIDENT, RETENTION]
        .into_iter()
        .find_map(|prefix| key.strip_prefix(prefix).map(|name| (prefix, name)))?;
    if name.is_empty() || name.len() > 40 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Some(invalid());
    }
    Some(match prefix {
        RISK => match serde_json::from_str::<Risk>(value) {
            Err(_) => invalid(),
            Ok(risk) => {
                let shaped = !risk.title.trim().is_empty()
                    && ["low", "medium", "high", "critical"].contains(&risk.impact.as_str())
                    && !risk.affects.is_empty()
                    && risk.affects.iter().all(|work| crate::engagement::WORK.contains(&work.as_str()))
                    && risk.scope_until.as_deref().is_none_or(|text| date(text).is_some())
                    && ["open", "closed"].contains(&risk.state.as_str());
                let evidenced = filled(risk.control.as_ref())
                    && filled(risk.evidence.as_ref())
                    && filled(risk.decision.as_ref())
                    && risk.scope_until.is_some();
                if !shaped {
                    invalid()
                } else if risk.state == "closed" && !evidenced {
                    Err(other("RiskCloseIncomplete"))
                } else {
                    Ok(())
                }
            }
        },
        INCIDENT => match serde_json::from_str::<Incident>(value) {
            Ok(incident)
                if [
                    &incident.detected,
                    &incident.parties,
                    &incident.controller_duty,
                    &incident.processor_duty,
                    &incident.impact,
                    &incident.decision,
                    &incident.responsible,
                ]
                .iter()
                .all(|text| !text.trim().is_empty())
                    && date(&incident.deadline).is_some() =>
            {
                Ok(())
            }
            _ => invalid(),
        },
        _ => match serde_json::from_str::<Retention>(value) {
            Ok(rule)
                if CLASSES.contains(&name)
                    && rule.keep_years.bytes().all(|b| b.is_ascii_digit())
                    && !rule.keep_years.starts_with('0')
                    && rule.keep_years.parse::<u32>().is_ok_and(|years| (1..=100).contains(&years))
                    && (!rule.legal_hold || filled(rule.hold_reason.as_ref())) =>
            {
                Ok(())
            }
            _ => invalid(),
        },
    })
}

/// The newest version of every setting under `prefix`: (name, version, value).
fn newest(session: &Session, prefix: &str) -> Result<Vec<(String, i64, String)>, CommandError> {
    let sql = session.connection().sqlite();
    let mut statement = sql
        .prepare(
            "SELECT setting_key, version, value FROM l4_vault_setting_version v \
             WHERE substr(setting_key, 1, length(?1)) = ?1 \
             AND version = (SELECT MAX(version) FROM l4_vault_setting_version w WHERE w.setting_key = v.setting_key) \
             ORDER BY setting_key",
        )
        .map_err(|error| CommandError::Ledger(error.into()))?;
    let rows = statement
        .query_map([prefix], |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?)))
        .map_err(|error| CommandError::Ledger(error.into()))?;
    rows.map(|row| {
        row.map(|(key, version, value)| (key[prefix.len()..].to_owned(), version, value))
            .map_err(|error| CommandError::Ledger(error.into()))
    })
    .collect()
}

/// AC34: `RiskUnresolved` while a critical risk that affects `work` is open, or closed by a
/// decision whose scope ended before `today`.
pub(crate) fn hold_risks(session: &Session, work: &str, today: Date) -> Result<(), CommandError> {
    for (_, _, value) in newest(session, RISK)? {
        let Ok(risk) = serde_json::from_str::<Risk>(&value) else { continue };
        let covered = risk.state == "closed" && risk.scope_until.as_deref().and_then(date).is_some_and(|until| until >= today);
        if risk.impact == "critical" && risk.affects.iter().any(|affected| affected == work) && !covered {
            return Err(other("RiskUnresolved"));
        }
    }
    Ok(())
}

/// E4: `LegalHold` while the retention rule of `class` holds it.
pub(crate) fn hold_removal(session: &Session, class: &str) -> Result<(), CommandError> {
    let held = vault_setting(session, &format!("{RETENTION}{class}"))?
        .and_then(|value| serde_json::from_str::<Retention>(&value).ok())
        .is_some_and(|rule| rule.legal_hold);
    if held { Err(other("LegalHold")) } else { Ok(()) }
}

/// A risk at its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RiskEntry {
    pub name: String,
    #[ts(type = "number")]
    pub version: i64,
    pub risk: Risk,
}

/// An incident at its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct IncidentEntry {
    pub name: String,
    #[ts(type = "number")]
    pub version: i64,
    pub incident: Incident,
}

/// A retention rule at its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RetentionEntry {
    pub class: String,
    #[ts(type = "number")]
    pub version: i64,
    pub rule: Retention,
}

/// The three registers, newest version of each entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RegistersView {
    pub risks: Vec<RiskEntry>,
    pub incidents: Vec<IncidentEntry>,
    pub retention: Vec<RetentionEntry>,
}

fn parsed<T: serde::de::DeserializeOwned>(session: &Session, prefix: &str) -> Result<Vec<(String, i64, T)>, CommandError> {
    Ok(newest(session, prefix)?
        .into_iter()
        .filter_map(|(name, version, value)| serde_json::from_str(&value).ok().map(|entry| (name, version, entry)))
        .collect())
}

/// The registers of `session`'s vault. Reads only.
pub fn registers(session: &Session) -> Result<RegistersView, CommandError> {
    Ok(RegistersView {
        risks: parsed(session, RISK)?.into_iter().map(|(name, version, risk)| RiskEntry { name, version, risk }).collect(),
        incidents: parsed(session, INCIDENT)?
            .into_iter()
            .map(|(name, version, incident)| IncidentEntry { name, version, incident })
            .collect(),
        retention: parsed(session, RETENTION)?
            .into_iter()
            .map(|(class, version, rule)| RetentionEntry { class, version, rule })
            .collect(),
    })
}
