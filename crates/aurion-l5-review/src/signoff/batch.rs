//! `batch_approve` and `reverse_batch` (S37): one human act releases a set of Blue proposals and
//! one human act takes the whole batch back.
//!
//! A batch is all or nothing (INV-L17). It names the proposals and a digest of them; the digest
//! must be the one the person was shown (`SetChanged` otherwise). Every member is checked again
//! inside the unit: one that is not Pending, or whose guardrail is not clear, or that an earlier
//! member of the same batch makes unclear, refuses the whole batch with `UnitRefused` naming every
//! blocker found before anything was written. Each member writes its own `PROPOSAL_DECIDED` and
//! `DOCUMENT_POSTED`; the batch adds one `BATCH_APPROVED`.

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::posting::{
    CurrentDate, DocumentId, IdempotencyKey, LayerTag, Origin, UnitHandle, with_unit,
};
use aurion_l1_ledger::{Blocker, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::{TaxDeterminer, reverse_in};
use rusqlite::{OptionalExtension, params};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{Approval, Approved, approve_member_in};
use crate::matcher::{CoderSettings, check_guardrail};
use crate::proposal::{Proposal, ProposalError, ProposalId, ProposalState, digest_of, read_in};

/// The set of proposals a person is shown as releasable together, and its digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlueSet {
    /// The proposals, in id order.
    pub proposal_ids: Vec<ProposalId>,
    /// SHA-256 of the ids, lower-case hex.
    pub digest: String,
}

/// The digest of a set of proposal ids: of the ids in id order, whatever order they come in.
#[must_use]
pub fn digest_of_ids(ids: &[ProposalId]) -> String {
    let mut ids: Vec<i64> = ids.iter().map(|id| id.raw()).collect();
    ids.sort_unstable();
    let text = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `l5.signoff.blue_set`: the Pending rule proposals whose guardrail is clear now. Writes nothing.
///
/// # Errors
/// Kernel errors.
pub fn blue_set(
    ledger: &(impl LedgerRead + ?Sized),
    settings: &CoderSettings,
) -> Result<BlueSet, ProposalError> {
    let mut ids = Vec::new();
    for (proposal, _) in crate::proposal::list_queue(ledger)? {
        if proposal.proposer.origin() == Origin::Rule
            && check_guardrail(ledger, &proposal, settings)?.clear
        {
            ids.push(proposal.proposal_id);
        }
    }
    ids.sort();
    Ok(BlueSet {
        digest: digest_of_ids(&ids),
        proposal_ids: ids,
    })
}

/// What a batch approval did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchApproved {
    /// The batch.
    pub batch_id: i64,
    /// The digest of its members.
    pub digest: String,
    /// What each member did, in id order.
    pub members: Vec<Approved>,
}

/// `l5.signoff.batch_approve` inside a unit.
///
/// # Errors
/// `ShapeInvalid` for an empty set, `SetChanged` for a digest that is not the set's, `UnitRefused`
/// naming every member that cannot be released, and the errors of posting.
#[allow(clippy::too_many_arguments)]
pub fn batch_approve_in(
    unit: &mut UnitHandle<'_, '_>,
    ids: &[ProposalId],
    digest: &str,
    settings: &CoderSettings,
    actor: &HumanActor,
    utc: UtcTimestamp,
    today: CurrentDate,
    determiner: &dyn TaxDeterminer,
) -> Result<BatchApproved, ProposalError> {
    if ids.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if digest_of_ids(ids) != digest {
        return Err(ProposalError::SetChanged);
    }
    let mut ids = ids.to_vec();
    ids.sort();
    ids.dedup();
    // Every blocker is found before anything is written.
    let mut blockers = Vec::new();
    for id in &ids {
        let proposal: Proposal = match read_in(unit, *id) {
            Ok(proposal) => proposal,
            Err(_) => {
                blockers.push(Blocker {
                    object_ref: format!("proposal:{id}"),
                    code: "NotFound".to_owned(),
                });
                continue;
            }
        };
        if proposal.state != ProposalState::Pending {
            blockers.push(Blocker {
                object_ref: format!("proposal:{id}"),
                code: "ProposalNotPending".to_owned(),
            });
        } else if proposal.proposer.origin() != Origin::Rule
            || !check_guardrail(&*unit, &proposal, settings)?.clear
        {
            blockers.push(Blocker {
                object_ref: format!("proposal:{id}"),
                code: "GuardrailNotClear".to_owned(),
            });
        }
    }
    if !blockers.is_empty() {
        return Err(ProposalError::Ledger(LedgerError::UnitRefused(blockers)));
    }
    let stored_ids =
        serde_json::to_string(&ids.iter().map(ToString::to_string).collect::<Vec<_>>())
            .map_err(|_| LedgerError::ShapeInvalid)?;
    unit.sql().execute(
        "INSERT INTO l5_batch (digest, proposal_ids, approved_by, approved_at) VALUES (?1, ?2, ?3, ?4)",
        params![digest, stored_ids, actor.user_id().to_string(), utc.to_string()],
    )?;
    let batch_id = unit.sql().last_insert_rowid();
    let mut members = Vec::new();
    for id in &ids {
        members.push(approve_member_in(
            unit,
            &Approval {
                proposal_id: *id,
                edit: None,
                settings: settings.clone(),
            },
            actor,
            utc,
            today,
            determiner,
            Some(batch_id),
        )?);
    }
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("BATCH_APPROVED")?,
        object_ref: format!("batch:{batch_id}"),
        payload_digest: digest_of(&json!({"batch": batch_id, "digest": digest, "proposals": ids.iter().map(|id| id.raw()).collect::<Vec<_>>()})),
        utc,
    })?;
    Ok(BatchApproved {
        batch_id,
        digest: digest.to_owned(),
        members,
    })
}

/// `l5.signoff.batch_approve`: [`batch_approve_in`] in a unit of its own.
///
/// # Errors
/// As [`batch_approve_in`].
#[allow(clippy::too_many_arguments)]
pub fn batch_approve(
    ledger: &mut LedgerConnection,
    ids: &[ProposalId],
    digest: &str,
    settings: &CoderSettings,
    actor: &HumanActor,
    utc: UtcTimestamp,
    today: CurrentDate,
    determiner: &dyn TaxDeterminer,
) -> Result<BatchApproved, ProposalError> {
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        batch_approve_in(unit, ids, digest, settings, actor, utc, today, determiner)
    })
}

/// What a batch reversal did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchReversed {
    /// The batch.
    pub batch_id: i64,
    /// The reversal documents, one per member, in member order.
    pub reversals: Vec<DocumentId>,
}

/// `l5.signoff.reverse_batch` inside a unit: every document of the batch is reversed, or none is
/// (`BATCH_REVERSED`). A document the kernel will not reverse (it has live allocations, or its
/// date is locked) refuses the whole reversal.
///
/// # Errors
/// `NotFound` for an unknown batch, `BatchAlreadyReversed`, and the errors of reversing.
pub fn reverse_batch_in(
    unit: &mut UnitHandle<'_, '_>,
    batch_id: i64,
    actor: &HumanActor,
    utc: UtcTimestamp,
    determiner: &dyn TaxDeterminer,
) -> Result<BatchReversed, ProposalError> {
    let stored: Option<String> = unit
        .sql()
        .query_row(
            "SELECT proposal_ids FROM l5_batch WHERE batch_id = ?1",
            [batch_id],
            |row| row.get(0),
        )
        .optional()?;
    let stored = stored.ok_or(ProposalError::NotFound)?;
    let already: Option<i64> = unit
        .sql()
        .query_row(
            "SELECT batch_id FROM l5_batch_reversal WHERE batch_id = ?1",
            [batch_id],
            |row| row.get(0),
        )
        .optional()?;
    if already.is_some() {
        return Err(ProposalError::BatchAlreadyReversed);
    }
    let ids: Vec<String> = serde_json::from_str(&stored).map_err(|_| LedgerError::ShapeInvalid)?;
    let mut reversals = Vec::new();
    for text in ids {
        let id: ProposalId = text.parse()?;
        let proposal = read_in(unit, id)?;
        let document: DocumentId = proposal
            .document_id
            .ok_or(LedgerError::ShapeInvalid)?
            .to_string()
            .parse()?;
        let key = IdempotencyKey::new(format!("batch-reverse:{batch_id}:{document}"))?;
        let receipt = unit.with_layer(LayerTag::L2, |unit| {
            reverse_in(unit, document, None, &key, utc, determiner)
        })?;
        reversals.push(receipt.document_id);
    }
    unit.sql().execute(
        "INSERT INTO l5_batch_reversal (batch_id, reversed_by, reversed_at) VALUES (?1, ?2, ?3)",
        params![batch_id, actor.user_id().to_string(), utc.to_string()],
    )?;
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("BATCH_REVERSED")?,
        object_ref: format!("batch:{batch_id}"),
        payload_digest: digest_of(&json!({"batch": batch_id, "reversals": reversals.iter().map(ToString::to_string).collect::<Vec<_>>()})),
        utc,
    })?;
    Ok(BatchReversed {
        batch_id,
        reversals,
    })
}

/// `l5.signoff.reverse_batch`: [`reverse_batch_in`] in a unit of its own.
///
/// # Errors
/// As [`reverse_batch_in`].
pub fn reverse_batch(
    ledger: &mut LedgerConnection,
    batch_id: i64,
    actor: &HumanActor,
    utc: UtcTimestamp,
    determiner: &dyn TaxDeterminer,
) -> Result<BatchReversed, ProposalError> {
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        reverse_batch_in(unit, batch_id, actor, utc, determiner)
    })
}
