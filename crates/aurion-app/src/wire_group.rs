//! The wire form of `post_elimination` (the group workspace). Lines are typed as in a manual
//! journal: an amount in debit or in credit.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::posting::IdempotencyKey;
use aurion_l4_practice::commands::args::PostEliminationArgs;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::{CommandFailure, JournalLine};
use crate::wire_bank::parse;

/// The arguments of `post_elimination`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PostEliminationRequest {
    /// The date, `YYYY-MM-DD`.
    pub date: String,
    /// Why it is posted.
    pub narrative: String,
    /// The lines.
    pub lines: Vec<JournalLine>,
    /// The key the UI made for this form.
    pub idempotency_key: String,
}

impl PostEliminationRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<PostEliminationArgs, CommandFailure> {
        Ok(PostEliminationArgs {
            date: parse::<Date>(&self.date)?,
            narrative: self.narrative,
            lines: self.lines.into_iter().map(JournalLine::into_input).collect::<Result<_, _>>()?,
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| CommandFailure::shape_invalid())?,
        })
    }
}
