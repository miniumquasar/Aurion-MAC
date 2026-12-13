//! E1 (AC27): the engagement record and the two-person rule. Tax-return work is held until the
//! vault records the client's authority, the permitted work and a conflict check. Under a
//! two-person policy a statutory period is finalised only by the named reviewer, who did not move
//! it to Prepared, or under an approved alternative the engagement records; a small team without
//! one stays blocked. The record is the versioned vault setting `engagement`, so each change keeps
//! its own `POLICY_CHANGED` row.

use aurion_l1_ledger::LedgerRead;
use aurion_l1_ledger::period::StatutoryPeriodId;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::commands::CommandError;
use crate::permissions::{Session, vault_setting};

/// The vault setting that holds the engagement.
pub const KEY: &str = "engagement";
/// The work an engagement may permit.
pub const WORK: [&str; 3] = ["bookkeeping", "tax_returns", "year_end"];

/// An engagement (AC27).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct Engagement {
    /// Who at the client authorised the work, and how.
    pub client_authority: String,
    /// The work permitted: `bookkeeping`, `tax_returns` or `year_end`.
    pub permitted_work: Vec<String>,
    /// The conflict check: `none`, `unresolved` or `resolved`.
    pub conflict: String,
    /// How a resolved conflict was disposed of, and by whom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub conflict_disposition: Option<String>,
    /// Whether the person who finalises must be a second person.
    pub two_person: bool,
    /// The named reviewer (a user's name), required under `two_person`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reviewer: Option<String>,
    /// A small team's approved alternative to a second person, with who approved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub alternative: Option<String>,
}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

fn filled(text: Option<&String>) -> bool {
    text.is_some_and(|text| !text.trim().is_empty())
}

/// Whether `value` is an engagement in its stored form.
pub(crate) fn valid(value: &str) -> bool {
    let Ok(engagement) = serde_json::from_str::<Engagement>(value) else {
        return false;
    };
    let conflict_ok = match engagement.conflict.as_str() {
        "none" | "unresolved" => true,
        "resolved" => filled(engagement.conflict_disposition.as_ref()),
        _ => false,
    };
    !engagement.client_authority.trim().is_empty()
        && !engagement.permitted_work.is_empty()
        && engagement.permitted_work.iter().all(|work| WORK.contains(&work.as_str()))
        && conflict_ok
        && (!engagement.two_person || filled(engagement.reviewer.as_ref()))
}

/// The engagement, when `work` may go ahead under it. Held with `EngagementMissing`,
/// `OutsideEngagement` or `ConflictUnresolved`.
pub(crate) fn hold(session: &Session, work: &str) -> Result<Engagement, CommandError> {
    let text = vault_setting(session, KEY)?.ok_or_else(|| other("EngagementMissing"))?;
    let engagement: Engagement = serde_json::from_str(&text).map_err(|_| other("EngagementMissing"))?;
    if !engagement.permitted_work.iter().any(|permitted| permitted == work) {
        return Err(other("OutsideEngagement"));
    }
    if engagement.conflict == "unresolved" {
        return Err(other("ConflictUnresolved"));
    }
    Ok(engagement)
}

/// Finalising a statutory period: held as tax-return work and, under `two_person` without an
/// approved alternative, refused with `IndependentReviewerRequired` unless the person is the
/// named reviewer and did not move the period to Prepared.
pub(crate) fn hold_finalise(session: &Session, period_id: StatutoryPeriodId) -> Result<(), CommandError> {
    let engagement = hold(session, "tax_returns")?;
    if !engagement.two_person || filled(engagement.alternative.as_ref()) {
        return Ok(());
    }
    let refused = || other("IndependentReviewerRequired");
    let sql = session.connection().read_sql();
    let me = session.user_id().to_string();
    let name: Option<String> = sql
        .query_row("SELECT name FROM l4_user WHERE user_id = ?1", [&me], |row| row.get(0))
        .optional()
        .map_err(|_| refused())?;
    let preparer: Option<String> = sql
        .query_row(
            "SELECT e.actor FROM l1_statutory_period_state s JOIN l1_audit_event e ON e.seq = s.audit_seq \
             WHERE s.statutory_period_id = ?1 AND s.state = 'prepared' ORDER BY s.audit_seq DESC LIMIT 1",
            [period_id.to_string()],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| refused())?;
    let prepared_by_me = preparer
        .and_then(|actor| serde_json::from_str::<serde_json::Value>(&actor).ok())
        .is_some_and(|actor| actor["user_id"].as_str() == Some(me.as_str()));
    if name.as_ref() != engagement.reviewer.as_ref() || prepared_by_me {
        return Err(refused());
    }
    Ok(())
}
