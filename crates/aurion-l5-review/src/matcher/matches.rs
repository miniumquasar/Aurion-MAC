//! Match proposals (S37): `propose_from_matches` turns the candidates `l2.matching.find_candidates`
//! offers for a statement line into a proposal of kind match, and `approve_match` confirms it for a
//! human.
//!
//! The rule is deterministic: a line gets a proposal only when exactly one ledger posting meets
//! the amount and the date criteria, so the proposal is never a guess between two. A proposal
//! holds the line and the posting and the criteria met, and nothing else: the amount is read from
//! both records when it is shown and again when it is approved, where `confirm_match_in` checks
//! it (D-65). Approval runs `confirm_match_in` in the unit of the approval and writes
//! `PROPOSAL_DECIDED` beside the `MATCH_MADE` that confirmation writes.

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::posting::{LayerTag, PostingRef, UnitHandle, with_unit};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::ids::StatementLineId;
use aurion_l2_subledger::matching::{
    self, Criterion, MatchInput, MatchWindow, StatementLineView, confirm_match_in,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use crate::proposal::{ProposalError, digest_of};

/// A stored match proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchProposal {
    /// Its id.
    pub id: i64,
    /// The statement line.
    pub line: StatementLineId,
    /// The ledger posting offered for it.
    pub posting: PostingRef,
    /// The criteria the posting meets.
    pub criteria: Vec<Criterion>,
    /// The date of the line.
    pub target_date: Date,
    /// Where it stands: `pending`, `approved`, `rejected` or `superseded`.
    pub state: String,
    /// The match an approval made.
    pub match_id: Option<i64>,
}

/// One stored row: id, line, document, posting index, criteria, date, state, match.
type Stored = (i64, i64, i64, i64, String, String, String, Option<i64>);

fn raw_document(posting: &PostingRef) -> Result<i64, LedgerError> {
    posting
        .document_id
        .to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)
}

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Stored> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
    ))
}

fn build(row: Stored) -> Result<MatchProposal, ProposalError> {
    let (id, line, document, index, criteria, date, state, match_id) = row;
    Ok(MatchProposal {
        id,
        line: line
            .to_string()
            .parse()
            .map_err(|_| LedgerError::ShapeInvalid)?,
        posting: PostingRef {
            document_id: document
                .to_string()
                .parse()
                .map_err(|_| LedgerError::ShapeInvalid)?,
            posting_index: u32::try_from(index).map_err(|_| LedgerError::ShapeInvalid)?,
        },
        criteria: serde_json::from_str(&criteria).map_err(|_| LedgerError::ShapeInvalid)?,
        target_date: date.parse().map_err(|_| LedgerError::ShapeInvalid)?,
        state,
        match_id,
    })
}

const COLUMNS: &str = "match_proposal_id, source_line_id, document_id, posting_index, criteria, \
                       target_date, state, match_id";

/// `l5.matcher.list_match_proposals`: every match proposal in the given state (all when `None`),
/// oldest first.
///
/// # Errors
/// A kernel error.
pub fn list_match_proposals(
    ledger: &(impl LedgerRead + ?Sized),
    state: Option<&str>,
) -> Result<Vec<MatchProposal>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(&format!(
        "SELECT {COLUMNS} FROM l5_match_proposal WHERE (?1 IS NULL OR state = ?1) \
         ORDER BY match_proposal_id"
    ))?;
    let rows = statement
        .query_map([state], read_row)?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(build).collect()
}

/// One match proposal by id.
///
/// # Errors
/// `NotFound` when there is none.
pub fn match_proposal(
    ledger: &(impl LedgerRead + ?Sized),
    id: i64,
) -> Result<MatchProposal, ProposalError> {
    let row = ledger
        .read_sql()
        .query_row(
            &format!("SELECT {COLUMNS} FROM l5_match_proposal WHERE match_proposal_id = ?1"),
            [id],
            read_row,
        )
        .optional()?
        .ok_or(ProposalError::NotFound)?;
    build(row)
}

/// The statement line of a match proposal, as the screen shows it.
///
/// # Errors
/// `NotFound` for an unknown line.
pub fn match_line(
    ledger: &(impl LedgerRead + ?Sized),
    proposal: &MatchProposal,
) -> Result<StatementLineView, ProposalError> {
    Ok(matching::statement_line(ledger, proposal.line)?)
}

fn supersede_in(
    unit: &mut UnitHandle<'_, '_>,
    line: StatementLineId,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    let ids: Vec<i64> = {
        let mut statement = unit.sql().prepare(
            "SELECT match_proposal_id FROM l5_match_proposal \
             WHERE source_line_id = ?1 AND state = 'pending' ORDER BY match_proposal_id",
        )?;
        statement
            .query_map([line.raw()], |row| row.get(0))?
            .collect::<Result<_, _>>()?
    };
    for id in ids {
        unit.sql().execute(
            "UPDATE l5_match_proposal SET state = 'superseded', decided_at = ?2 \
             WHERE match_proposal_id = ?1 AND state = 'pending'",
            params![id, utc.to_string()],
        )?;
        decided_audit(unit, id, "superseded", None, utc)?;
    }
    Ok(())
}

fn decided_audit(
    unit: &mut UnitHandle<'_, '_>,
    id: i64,
    state: &str,
    match_id: Option<i64>,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("PROPOSAL_DECIDED")?,
        object_ref: format!("match_proposal:{id}"),
        payload_digest: digest_of(&json!({
            "match_proposal": id,
            "state": state,
            "match": match_id,
        })),
        utc,
    })?;
    Ok(())
}

/// `l5.matcher.propose_from_matches` inside a unit: a Pending match proposal for `line` when
/// exactly one posting meets the amount and the date. Returns its id, or `None` when the line is
/// matched already, has no candidate or has more than one. An older Pending proposal for the line
/// becomes Superseded.
///
/// # Errors
/// `NotFound` for an unknown line, or a kernel error.
pub fn propose_from_matches_in(
    unit: &mut UnitHandle<'_, '_>,
    line: StatementLineId,
    window: MatchWindow,
    utc: UtcTimestamp,
) -> Result<Option<i64>, ProposalError> {
    let view = matching::statement_line(&*unit, line)?;
    if view.matched {
        return Ok(None);
    }
    let mut candidates = matching::find_candidates(&*unit, line, window)?;
    if candidates.len() != 1 {
        return Ok(None);
    }
    let candidate = candidates.remove(0);
    supersede_in(unit, line, utc)?;
    let criteria =
        serde_json::to_string(&candidate.criteria).map_err(|_| LedgerError::ShapeInvalid)?;
    unit.sql().execute(
        "INSERT INTO l5_match_proposal \
         (source_line_id, document_id, posting_index, criteria, target_date, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            line.raw(),
            raw_document(&candidate.posting)?,
            i64::from(candidate.posting.posting_index),
            criteria,
            view.date.to_string(),
            utc.to_string()
        ],
    )?;
    let id = unit.sql().last_insert_rowid();
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("PROPOSAL_CREATED")?,
        object_ref: format!("match_proposal:{id}"),
        payload_digest: digest_of(&json!({
            "match_proposal": id,
            "line": line.raw(),
            "document": raw_document(&candidate.posting)?,
            "posting": candidate.posting.posting_index,
            "criteria": candidate.criteria,
        })),
        utc,
    })?;
    Ok(Some(id))
}

/// `l5.matcher.propose_from_matches`: [`propose_from_matches_in`] for each line, in one unit.
///
/// # Errors
/// As [`propose_from_matches_in`].
pub fn propose_from_matches(
    ledger: &mut LedgerConnection,
    executor: &HumanActor,
    lines: &[StatementLineId],
    window: MatchWindow,
    utc: UtcTimestamp,
) -> Result<Vec<i64>, ProposalError> {
    with_unit(ledger, executor, LayerTag::L5, |unit| {
        let mut made = Vec::new();
        for line in lines {
            if let Some(id) = propose_from_matches_in(unit, *line, window, utc)? {
                made.push(id);
            }
        }
        Ok(made)
    })
}

/// `l5.matcher.approve_match` inside a unit: confirms the match the proposal names for a human,
/// marks the proposal Approved and writes `PROPOSAL_DECIDED` beside the `MATCH_MADE` of the
/// confirmation. The amounts are checked again by `confirm_match_in`.
///
/// # Errors
/// `NotFound`, `ProposalNotPending`, and the errors of confirming a match (`AlreadyMatched`,
/// `AmountMismatch`).
pub fn approve_match_in(
    unit: &mut UnitHandle<'_, '_>,
    id: i64,
    utc: UtcTimestamp,
    actor: &HumanActor,
) -> Result<i64, ProposalError> {
    let proposal = match_proposal(&*unit, id)?;
    if proposal.state != "pending" {
        return Err(ProposalError::ProposalNotPending);
    }
    let input = MatchInput {
        lines: vec![proposal.line],
        postings: vec![proposal.posting],
    };
    let match_id = unit.with_layer(LayerTag::L2, |unit| confirm_match_in(unit, &input, utc))?;
    let match_raw: i64 = match_id
        .to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)?;
    unit.sql().execute(
        "UPDATE l5_match_proposal SET state = 'approved', decided_at = ?2, decided_by = ?3, \
         match_id = ?4 WHERE match_proposal_id = ?1 AND state = 'pending'",
        params![id, utc.to_string(), actor.user_id().to_string(), match_raw],
    )?;
    decided_audit(unit, id, "approved", Some(match_raw), utc)?;
    Ok(match_raw)
}

/// `l5.matcher.approve_match`: [`approve_match_in`] in a unit of its own.
///
/// # Errors
/// As [`approve_match_in`].
pub fn approve_match(
    ledger: &mut LedgerConnection,
    id: i64,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<i64, ProposalError> {
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        approve_match_in(unit, id, utc, actor)
    })
}

/// A match proposal on the channel: ids and amounts as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MatchProposalView {
    /// The proposal, decimal text.
    pub match_proposal_id: String,
    /// The statement line, decimal text.
    pub line_id: String,
    /// The date of the line.
    pub date: String,
    /// The amount of the line, signed text.
    pub amount: String,
    /// The currency of the line.
    pub currency: String,
    /// The description on the line.
    pub description: String,
    /// The document of the posting offered, decimal text.
    pub document_id: String,
    /// The place of the posting in its document.
    pub posting_index: u32,
    /// The criteria the posting meets.
    pub criteria: Vec<String>,
    /// `pending`, `approved`, `rejected` or `superseded`.
    pub state: String,
    /// The match an approval made, decimal text.
    pub match_id: Option<String>,
}
