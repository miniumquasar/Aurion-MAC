//! `l1.posting.commit_reversing`: a document and its reversal on a later date in one unit,
//! for a period-end adjustment that must not outlive its period (a Revaluation).

use super::{CommitReceipt, CommitRequest, IdempotencyKey, ReversalRequest, commit_in, commit_reversal_in};
use crate::audit::HumanActor;
use crate::{Date, LedgerConnection, LedgerError, UtcTimestamp};

/// Commits `request` and, in the same unit, its reversal dated `reversal_date`. The reversal's
/// key is `key` with `/reversal` appended, so a repeated call replays both receipts.
///
/// Errors: those of `commit` and `commit_reversal`; `ShapeInvalid` when `reversal_date` is not
/// after the document's date. Nothing is written on an error.
pub fn commit_reversing(
    ledger: &mut LedgerConnection,
    request: CommitRequest,
    reversal_date: Date,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<(CommitReceipt, CommitReceipt), LedgerError> {
    if reversal_date <= request.intent.intent().header.dates.date {
        return Err(LedgerError::ShapeInvalid);
    }
    let reversal_key = IdempotencyKey::new(format!("{}/reversal", key.as_str()))?;
    ledger.unit(|unit| {
        let posted = commit_in(unit, &request.intent, &request.provenance, actor, key, utc)?;
        let reversal = ReversalRequest {
            document_id: posted.document_id,
            date: Some(reversal_date),
            provenance: request.provenance.clone(),
        };
        let reversed = commit_reversal_in(unit, &reversal, actor, &reversal_key, utc)?;
        Ok((posted, reversed))
    })
}
