//! L5 `proposal` (S36): classification proposals for uncoded statement lines, their states and
//! the provenance colour of a posted document.
//!
//! A proposal holds a classification only: the account, the tax code, the contact, the words and
//! the tracking values of a statement line. It has no amount, confidence, score, probability or
//! reference date (D-65): the amount is read from the source record and the tax is computed by
//! the kernel when the proposal is approved. Nothing here posts; `signoff` posts, and only for a
//! human.

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{AccountId, TrackingValueId};
use aurion_l1_ledger::posting::{
    Decision, LayerTag, Origin, ProvenanceFacts, UnitHandle, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::DocumentError;
use aurion_l2_subledger::ids::{ContactId, StatementLineId, TaxCodeId};
use aurion_l2_subledger::matching;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

/// A proposal: decimal text from 1 upward on the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProposalId(i64);

impl ProposalId {
    /// The id as the integer that is stored.
    #[must_use]
    pub fn raw(self) -> i64 {
        self.0
    }

    /// The id of a stored row.
    #[must_use]
    pub fn from_row(raw: i64) -> Self {
        ProposalId(raw)
    }
}

impl std::fmt::Display for ProposalId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl std::str::FromStr for ProposalId {
    type Err = LedgerError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        match text.parse::<i64>() {
            Ok(value) if digits && value >= 1 && !text.starts_with('0') => Ok(ProposalId(value)),
            _ => Err(LedgerError::ShapeInvalid),
        }
    }
}

impl Serialize for ProposalId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ProposalId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <String as Deserialize>::deserialize(deserializer)?;
        text.parse()
            .map_err(|_| serde::de::Error::custom("an id is decimal text from 1 upward"))
    }
}

/// Who made a proposal. A proposer is not a user: it can create a proposal and nothing else, and
/// there is no conversion from it to a `HumanActor` (INV-L13, INV-R06).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proposer {
    /// A deterministic rule (S36 fixture, S37 coder).
    Rule,
    /// A local model (S39).
    Model,
}

impl Proposer {
    fn as_str(self) -> &'static str {
        match self {
            Proposer::Rule => "rule",
            Proposer::Model => "model",
        }
    }

    fn from_stored(text: &str) -> Result<Self, LedgerError> {
        match text {
            "rule" => Ok(Proposer::Rule),
            "model" => Ok(Proposer::Model),
            _ => Err(LedgerError::ShapeInvalid),
        }
    }

    /// The origin a document approved from this proposer's proposal carries (D-62).
    #[must_use]
    pub fn origin(self) -> Origin {
        match self {
            Proposer::Rule => Origin::Rule,
            Proposer::Model => Origin::Model,
        }
    }
}

/// The classification a proposal carries: what a person would type to code the line, and nothing
/// else. `deny_unknown_fields` is the schema test of D-65: an amount, a confidence, a score, a
/// probability or a reference-date override is not a field, so a payload carrying one is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalPayload {
    /// The account the other side of the bank posting is booked to.
    pub account_id: AccountId,
    /// The tax code; the statement amount is the gross.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax_code_id: Option<TaxCodeId>,
    /// The contact, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<ContactId>,
    /// The narrative of the document.
    #[serde(default)]
    pub narrative: String,
    /// The tracking values on the line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracking: Vec<TrackingValueId>,
}

/// Where a proposal stands. Pending moves once to one of the others and never back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    /// Waiting for a human.
    Pending,
    /// A human approved it as it was.
    Approved,
    /// A human approved it after editing it.
    ApprovedEdited,
    /// A human rejected it, with a reason.
    Rejected,
    /// A newer proposal replaced it, or a human posted the source record directly.
    Superseded,
    /// Its target date became locked, or the vault's pin set changed, before a decision.
    Expired,
}

impl ProposalState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ProposalState::Pending => "pending",
            ProposalState::Approved => "approved",
            ProposalState::ApprovedEdited => "approved_edited",
            ProposalState::Rejected => "rejected",
            ProposalState::Superseded => "superseded",
            ProposalState::Expired => "expired",
        }
    }

    pub(crate) fn from_stored(text: &str) -> Result<Self, LedgerError> {
        Ok(match text {
            "pending" => ProposalState::Pending,
            "approved" => ProposalState::Approved,
            "approved_edited" => ProposalState::ApprovedEdited,
            "rejected" => ProposalState::Rejected,
            "superseded" => ProposalState::Superseded,
            "expired" => ProposalState::Expired,
            _ => return Err(LedgerError::ShapeInvalid),
        })
    }
}

/// The colour of a posted document: a pure function of its provenance facts, never stored (D-62).
/// Blue and Gold have no constructor before S37 and later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Colour {
    /// A human wrote it.
    Purple,
    /// A human accepted a proposal after editing it.
    Amber,
    /// A human accepted a proposal as it was.
    Green,
}

/// `l5.proposal.colour_of`: the colour of a document from its stored provenance facts.
#[must_use]
pub fn colour_of(facts: &ProvenanceFacts) -> Colour {
    match facts.decision {
        Decision::Authored => Colour::Purple,
        Decision::AcceptedEdited => Colour::Amber,
        Decision::AcceptedUnchanged => Colour::Green,
    }
}

/// The errors of the proposal commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProposalError {
    /// A kernel error.
    Ledger(LedgerError),
    /// A document error (posting the coded line, reading the source line).
    Document(DocumentError),
    /// The proposal is not Pending: it was decided, replaced or expired.
    ProposalNotPending,
    /// A rejection needs a reason.
    ReasonRequired,
    /// The source line is already matched, so there is nothing to classify.
    LineAlreadyMatched,
    /// The proposal does not exist.
    NotFound,
}

impl ProposalError {
    /// The error code on the channel.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            ProposalError::Ledger(error) => error.code().to_owned(),
            ProposalError::Document(error) => error.code().to_owned(),
            ProposalError::ProposalNotPending => "ProposalNotPending".to_owned(),
            ProposalError::ReasonRequired => "ReasonRequired".to_owned(),
            ProposalError::LineAlreadyMatched => "LineAlreadyMatched".to_owned(),
            ProposalError::NotFound => "NotFound".to_owned(),
        }
    }
}

impl From<LedgerError> for ProposalError {
    fn from(error: LedgerError) -> Self {
        ProposalError::Ledger(error)
    }
}

impl From<DocumentError> for ProposalError {
    fn from(error: DocumentError) -> Self {
        ProposalError::Document(error)
    }
}

impl From<rusqlite::Error> for ProposalError {
    fn from(error: rusqlite::Error) -> Self {
        ProposalError::Ledger(error.into())
    }
}

/// The input of `create_proposal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProposal {
    /// Who proposes.
    pub proposer: Proposer,
    /// The uncoded statement line.
    pub line: StatementLineId,
    /// The classification.
    pub payload: ProposalPayload,
    /// The pin set in force when it was made; it expires if the pin set changes.
    pub pin_set_id: Option<i64>,
}

/// A stored proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// Its id.
    pub proposal_id: ProposalId,
    /// Who made it.
    pub proposer: Proposer,
    /// The source statement line.
    pub line: StatementLineId,
    /// The date it would post on (the line's date); a locked date expires it.
    pub target_date: Date,
    /// The pin set when it was made.
    pub pin_set_id: Option<i64>,
    /// The classification as proposed.
    pub payload: ProposalPayload,
    /// Where it stands.
    pub state: ProposalState,
    /// The classification as approved, when it was approved after an edit.
    pub final_payload: Option<ProposalPayload>,
    /// Why it was rejected.
    pub reason: Option<String>,
    /// The document an approval posted.
    pub document_id: Option<i64>,
}

/// SHA-256 of the canonical JSON of `value`.
pub(crate) fn digest_of(value: &serde_json::Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_default();
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn stamp(utc: UtcTimestamp) -> String {
    utc.to_string()
}

/// `l5.proposal.create_proposal` inside a unit: a Pending proposal for an unmatched statement
/// line, `PROPOSAL_CREATED`. An older Pending proposal for the same line becomes Superseded.
///
/// # Errors
/// `NotFound` for an unknown line, `LineAlreadyMatched`, `ShapeInvalid` for a line with no
/// amount to code, and kernel errors.
pub fn create_proposal_in(
    unit: &mut UnitHandle<'_, '_>,
    input: &NewProposal,
    utc: UtcTimestamp,
) -> Result<ProposalId, ProposalError> {
    let line = matching::statement_line(&*unit, input.line)?;
    if line.matched {
        return Err(ProposalError::LineAlreadyMatched);
    }
    let payload = serde_json::to_string(&input.payload).map_err(|_| LedgerError::ShapeInvalid)?;
    supersede_pending_in(unit, input.line, utc, None)?;
    unit.sql().execute(
        "INSERT INTO l5_proposal (kind, proposer, source_line_id, target_date, pin_set_id, payload, created_at) \
         VALUES ('classification', ?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            input.proposer.as_str(),
            input.line.raw(),
            line.date.to_string(),
            input.pin_set_id,
            payload,
            stamp(utc)
        ],
    )?;
    let id = ProposalId(unit.sql().last_insert_rowid());
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("PROPOSAL_CREATED")?,
        object_ref: format!("proposal:{id}"),
        payload_digest: digest_of(&json!({
            "proposal": id.raw(),
            "proposer": input.proposer.as_str(),
            "line": input.line.raw(),
            "payload": &input.payload,
        })),
        utc,
    })?;
    Ok(id)
}

/// `l5.proposal.create_proposal`: [`create_proposal_in`] in a unit of its own. The `executor` is
/// the human whose act runs the unit; the proposer is recorded on the proposal.
///
/// # Errors
/// As [`create_proposal_in`].
pub fn create_proposal(
    ledger: &mut LedgerConnection,
    executor: &HumanActor,
    input: &NewProposal,
    utc: UtcTimestamp,
) -> Result<ProposalId, ProposalError> {
    with_unit(ledger, executor, LayerTag::L5, |unit| {
        create_proposal_in(unit, input, utc)
    })
}

/// Moves every Pending proposal of `line` (except `keep`) to Superseded, writing
/// `PROPOSAL_DECIDED` for each. Returns how many moved.
pub(crate) fn supersede_pending_in(
    unit: &mut UnitHandle<'_, '_>,
    line: StatementLineId,
    utc: UtcTimestamp,
    keep: Option<ProposalId>,
) -> Result<usize, ProposalError> {
    let ids: Vec<i64> = {
        let mut statement = unit.sql().prepare(
            "SELECT proposal_id FROM l5_proposal WHERE source_line_id = ?1 AND state = 'pending' ORDER BY proposal_id",
        )?;
        statement
            .query_map([line.raw()], |row| row.get(0))?
            .collect::<Result<_, _>>()?
    };
    let mut moved = 0;
    for id in ids {
        if keep.is_some_and(|kept| kept.raw() == id) {
            continue;
        }
        close_without_decision_in(unit, ProposalId(id), ProposalState::Superseded, utc)?;
        moved += 1;
    }
    Ok(moved)
}

/// Moves a Pending proposal to Superseded or Expired and writes `PROPOSAL_DECIDED`.
pub(crate) fn close_without_decision_in(
    unit: &mut UnitHandle<'_, '_>,
    id: ProposalId,
    state: ProposalState,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    let changed = unit.sql().execute(
        "UPDATE l5_proposal SET state = ?2, decided_at = ?3 WHERE proposal_id = ?1 AND state = 'pending'",
        params![id.raw(), state.as_str(), stamp(utc)],
    )?;
    if changed == 1 {
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new("PROPOSAL_DECIDED")?,
            object_ref: format!("proposal:{id}"),
            payload_digest: digest_of(&json!({"proposal": id.raw(), "state": state.as_str()})),
            utc,
        })?;
    }
    Ok(())
}

fn read_proposal(
    connection: &rusqlite::Connection,
    id: i64,
) -> Result<Option<Proposal>, ProposalError> {
    let row = connection
        .query_row(
            "SELECT proposer, source_line_id, target_date, pin_set_id, payload, state, final_payload, reason, document_id \
             FROM l5_proposal WHERE proposal_id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<i64>>(8)?,
                ))
            },
        )
        .optional()?;
    let Some((proposer, line, date, pin, payload, state, final_payload, reason, document)) = row
    else {
        return Ok(None);
    };
    let payload: ProposalPayload =
        serde_json::from_str(&payload).map_err(|_| LedgerError::ShapeInvalid)?;
    let final_payload = final_payload
        .map(|text: String| serde_json::from_str::<ProposalPayload>(&text))
        .transpose()
        .map_err(|_| LedgerError::ShapeInvalid)?;
    Ok(Some(Proposal {
        proposal_id: ProposalId(id),
        proposer: Proposer::from_stored(&proposer)?,
        line: StatementLineId::from_row(line),
        target_date: date.parse().map_err(|_| LedgerError::ShapeInvalid)?,
        pin_set_id: pin,
        payload,
        state: ProposalState::from_stored(&state)?,
        final_payload,
        reason,
        document_id: document,
    }))
}

/// `l5.proposal.view_proposal`: one proposal with its source line. Writes nothing.
///
/// # Errors
/// `NotFound` for an unknown proposal.
pub fn view_proposal(
    ledger: &(impl LedgerRead + ?Sized),
    id: ProposalId,
) -> Result<(Proposal, matching::StatementLineView), ProposalError> {
    let proposal = read_proposal(ledger.read_sql(), id.raw())?.ok_or(ProposalError::NotFound)?;
    let line = matching::statement_line(ledger, proposal.line)?;
    Ok((proposal, line))
}

pub(crate) fn read_in(
    unit: &UnitHandle<'_, '_>,
    id: ProposalId,
) -> Result<Proposal, ProposalError> {
    read_proposal(unit.read_sql(), id.raw())?.ok_or(ProposalError::NotFound)
}

/// `l5.proposal.list_queue`: the Pending proposals in date and id order, each with its source
/// line. Writes nothing.
///
/// # Errors
/// Kernel errors.
pub fn list_queue(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<(Proposal, matching::StatementLineView)>, ProposalError> {
    let ids: Vec<i64> = {
        let mut statement = ledger.read_sql().prepare(
            "SELECT proposal_id FROM l5_proposal WHERE state = 'pending' ORDER BY target_date, proposal_id",
        )?;
        statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?
    };
    ids.into_iter()
        .map(|id| view_proposal(ledger, ProposalId(id)))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;
