//! L5 `signoff` (S36): the human decision on a proposal.
//!
//! `approve` posts the proposal's classification through `l2.documents.code_statement_line_in` in
//! one unit: the document commit, the proposal transition and, when the person edited the
//! classification, the learning record are written together or not at all (D-63, D-66). Only a
//! `HumanActor` can approve, and the provenance facts it stores say who decided and how. `reject`
//! posts nothing and needs a reason. A decision on a proposal that is not Pending is refused with
//! `ProposalNotPending`.

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::posting::{
    CurrentDate, Decision, IdempotencyKey, LayerTag, Origin, ProvenanceFacts, UnitHandle, with_unit,
};
use aurion_l1_ledger::{Blocker, LedgerConnection, LedgerError, UtcTimestamp};
use aurion_l2_subledger::documents::{
    CodingReceipt, LineCoding, TaxDeterminer, code_statement_line_in,
};
use rusqlite::params;
use serde_json::json;

mod batch;

pub use self::batch::{
    BatchApproved, BatchReversed, BlueSet, batch_approve, batch_approve_in, blue_set,
    digest_of_ids, reverse_batch, reverse_batch_in,
};

use crate::matcher::check_guardrail;
use crate::proposal::{
    Colour, ProposalError, ProposalId, ProposalState, Proposer, colour_of, digest_of, read_in,
};

/// What a person approves: the proposal, and the classification when they changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    /// The proposal.
    pub proposal_id: ProposalId,
    /// The classification the person typed instead; `None` approves the proposal as it is. A
    /// classification equal to the proposed one counts as unchanged.
    pub edit: Option<crate::proposal::ProposalPayload>,
    /// The vault settings the Blue guardrail reads.
    pub settings: crate::matcher::CoderSettings,
}

/// What an approval did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approved {
    /// The proposal.
    pub proposal_id: ProposalId,
    /// The state it is in now: Approved or ApprovedEdited.
    pub state: ProposalState,
    /// The posted document and the match row.
    pub coding: CodingReceipt,
    /// The colour of the document.
    pub colour: Colour,
}

/// The provenance facts of a document approved from a proposal (D-62). For a rule proposal the
/// guardrail result is recorded as it stands now; a model proposal records none.
fn facts_of(
    proposer: Proposer,
    id: ProposalId,
    decision: Decision,
    by: &HumanActor,
    guardrails_clear: Option<bool>,
    group_ref: Option<String>,
    utc: UtcTimestamp,
) -> ProvenanceFacts {
    ProvenanceFacts {
        origin: proposer.origin(),
        source_ref: Some(format!("proposal:{id}")),
        decision,
        approved_by: by.user_id(),
        approved_at: utc,
        group_ref,
        guardrails_clear,
    }
}

/// `l5.signoff.approve` inside a unit.
///
/// # Errors
/// `NotFound`, `ProposalNotPending`, and the errors of posting the coded line (`LineAlreadyMatched`,
/// a locked date, an inactive account, `ShapeInvalid` for a classification with no tax code).
#[allow(clippy::too_many_arguments)]
pub fn approve_in(
    unit: &mut UnitHandle<'_, '_>,
    input: &Approval,
    actor: &HumanActor,
    utc: UtcTimestamp,
    today: CurrentDate,
    determiner: &dyn TaxDeterminer,
) -> Result<Approved, ProposalError> {
    approve_member_in(unit, input, actor, utc, today, determiner, None)
}

/// Approves one proposal inside a unit. In a batch (`batch` names it) the guardrail must be clear
/// and the document carries the batch as its `group_ref`; a member that is not clear refuses the
/// whole batch.
#[allow(clippy::too_many_arguments)]
pub(crate) fn approve_member_in(
    unit: &mut UnitHandle<'_, '_>,
    input: &Approval,
    actor: &HumanActor,
    utc: UtcTimestamp,
    today: CurrentDate,
    determiner: &dyn TaxDeterminer,
    batch: Option<i64>,
) -> Result<Approved, ProposalError> {
    let proposal = read_in(unit, input.proposal_id)?;
    if proposal.state != ProposalState::Pending {
        return Err(ProposalError::ProposalNotPending);
    }
    let edited = input
        .edit
        .as_ref()
        .filter(|payload| **payload != proposal.payload);
    let final_payload = edited.unwrap_or(&proposal.payload);
    let decision = if edited.is_some() {
        Decision::AcceptedEdited
    } else {
        Decision::AcceptedUnchanged
    };
    let guardrail = if proposal.proposer.origin() == Origin::Rule {
        Some(check_guardrail(&*unit, &proposal, &input.settings)?)
    } else {
        None
    };
    // A batch holds only unedited proposals whose guardrail is clear now: otherwise the whole
    // batch is refused and nothing stays (INV-L17).
    if let Some(batch) = batch
        && (edited.is_some() || guardrail.as_ref().is_none_or(|result| !result.clear))
    {
        return Err(ProposalError::Ledger(LedgerError::UnitRefused(vec![
            Blocker {
                object_ref: format!("proposal:{}", input.proposal_id),
                code: format!("NotBlue:batch:{batch}"),
            },
        ])));
    }
    let guardrails_clear = guardrail.map(|result| result.clear);
    let provenance = facts_of(
        proposal.proposer,
        input.proposal_id,
        decision,
        actor,
        guardrails_clear,
        batch.map(|id| format!("batch:{id}")),
        utc,
    );
    let coding = LineCoding {
        line: proposal.line,
        account_id: final_payload.account_id,
        tax_code_id: final_payload.tax_code_id,
        contact_id: final_payload.contact_id,
        narrative: final_payload.narrative.clone(),
        tracking: final_payload.tracking.clone(),
    };
    let key = IdempotencyKey::new(format!("proposal:{}", input.proposal_id))?;
    // The coded line is L2's own write, in this unit and under L2's own prefix.
    let receipt = unit.with_layer(LayerTag::L2, |unit| {
        code_statement_line_in(unit, &coding, &provenance, &key, utc, today, determiner)
    })?;
    let state = if edited.is_some() {
        ProposalState::ApprovedEdited
    } else {
        ProposalState::Approved
    };
    let final_text = serde_json::to_string(final_payload)
        .map_err(|_| aurion_l1_ledger::LedgerError::ShapeInvalid)?;
    unit.sql().execute(
        "UPDATE l5_proposal SET state = ?2, decided_at = ?3, decided_by = ?4, final_payload = ?5, document_id = ?6 \
         WHERE proposal_id = ?1 AND state = 'pending'",
        params![
            input.proposal_id.raw(),
            state.as_str(),
            utc.to_string(),
            actor.user_id().to_string(),
            edited.map(|_| final_text.clone()),
            receipt.commit.document_id.to_string().parse::<i64>().ok()
        ],
    )?;
    if edited.is_some() {
        let original = serde_json::to_string(&proposal.payload)
            .map_err(|_| aurion_l1_ledger::LedgerError::ShapeInvalid)?;
        unit.sql().execute(
            "INSERT INTO l5_learning_record (proposal_id, original_payload, final_payload, recorded_by, recorded_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                input.proposal_id.raw(),
                original,
                final_text,
                actor.user_id().to_string(),
                utc.to_string()
            ],
        )?;
    }
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("PROPOSAL_DECIDED")?,
        object_ref: format!("proposal:{}", input.proposal_id),
        payload_digest: digest_of(&json!({
            "proposal": input.proposal_id.raw(),
            "state": state.as_str(),
            "document": receipt.commit.document_id.to_string(),
        })),
        utc,
    })?;
    Ok(Approved {
        proposal_id: input.proposal_id,
        state,
        colour: colour_of(&provenance),
        coding: receipt,
    })
}

/// `l5.signoff.approve`: [`approve_in`] in a unit of its own.
///
/// # Errors
/// As [`approve_in`].
pub fn approve(
    ledger: &mut LedgerConnection,
    input: &Approval,
    actor: &HumanActor,
    utc: UtcTimestamp,
    today: CurrentDate,
    determiner: &dyn TaxDeterminer,
) -> Result<Approved, ProposalError> {
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        approve_in(unit, input, actor, utc, today, determiner)
    })
}

/// `l5.signoff.reject` inside a unit: the proposal becomes Rejected, `PROPOSAL_DECIDED`, and
/// nothing is posted.
///
/// # Errors
/// `ReasonRequired` for a blank reason, `NotFound`, `ProposalNotPending`.
pub fn reject_in(
    unit: &mut UnitHandle<'_, '_>,
    id: ProposalId,
    reason: &str,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(ProposalError::ReasonRequired);
    }
    let proposal = read_in(unit, id)?;
    if proposal.state != ProposalState::Pending {
        return Err(ProposalError::ProposalNotPending);
    }
    unit.sql().execute(
        "UPDATE l5_proposal SET state = 'rejected', decided_at = ?2, decided_by = ?3, reason = ?4 \
         WHERE proposal_id = ?1 AND state = 'pending'",
        params![
            id.raw(),
            utc.to_string(),
            actor.user_id().to_string(),
            reason
        ],
    )?;
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("PROPOSAL_DECIDED")?,
        object_ref: format!("proposal:{id}"),
        payload_digest: digest_of(
            &json!({"proposal": id.raw(), "state": "rejected", "reason": reason}),
        ),
        utc,
    })?;
    Ok(())
}

/// `l5.signoff.reject`: [`reject_in`] in a unit of its own.
///
/// # Errors
/// As [`reject_in`].
pub fn reject(
    ledger: &mut LedgerConnection,
    id: ProposalId,
    reason: &str,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        reject_in(unit, id, reason, actor, utc)
    })
}

#[cfg(test)]
pub(crate) mod tests;
