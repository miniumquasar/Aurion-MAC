//! The wire forms of `post_elimination` (the group workspace) and of the second books. Lines are typed as in a manual
//! journal: an amount in debit or in credit.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::posting::IdempotencyKey;
use aurion_l4_practice::commands::SecondBookView;
use aurion_l4_practice::commands::args::{EnableSecondBookArgs, PostEliminationArgs};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::{CommandFailure, JournalLine, line_columns};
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

/// One remapped account of a second book: the statutory account and the one this book uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RemapLine {
    /// The statutory account id.
    pub from: String,
    /// The account id this book recognises the amount on instead.
    pub to: String,
}

/// The arguments of `enable_second_book`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct EnableSecondBookRequest {
    /// The book's name.
    pub name: String,
    /// How it recognises differently from the statutory book.
    pub remap: Vec<RemapLine>,
}

impl EnableSecondBookRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<EnableSecondBookArgs, CommandFailure> {
        Ok(EnableSecondBookArgs {
            name: self.name,
            remap: self
                .remap
                .into_iter()
                .map(|line| Ok((parse(&line.from)?, parse(&line.to)?)))
                .collect::<Result<_, CommandFailure>>()?,
        })
    }
}

/// One balance of a second book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SecondBookBalance {
    /// The account id, as text.
    pub account_id: String,
    /// The debit balance, or empty.
    pub debit: String,
    /// The credit balance, or empty.
    pub credit: String,
}

/// A second book, as the screens show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SecondBookRecord {
    /// Its id, as text.
    pub second_book_id: String,
    /// Its name.
    pub name: String,
    /// Its policy set, as stored.
    pub policy_set: String,
    /// Its balances, in account order.
    pub balances: Vec<SecondBookBalance>,
}

impl From<SecondBookView> for SecondBookRecord {
    fn from(view: SecondBookView) -> Self {
        SecondBookRecord {
            second_book_id: view.second_book_id.to_string(),
            name: view.name,
            policy_set: view.policy_set,
            balances: view
                .balances
                .into_iter()
                .map(|(account, amount)| {
                    let (debit, credit) = line_columns(&amount);
                    SecondBookBalance {
                        account_id: account.to_string(),
                        debit,
                        credit,
                    }
                })
                .collect(),
        }
    }
}
