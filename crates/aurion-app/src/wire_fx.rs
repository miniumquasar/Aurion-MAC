//! The wire forms of the multi-currency commands: `record_fx_rate` and `list_fx_rates`.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::fx::{FxRate, FxRateInput};
use aurion_l1_ledger::posting::IdempotencyKey;
use aurion_l4_practice::commands::args::{PostFxRealisationArgs, PostRevaluationArgs, RecordFxRateArgs};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::CommandFailure;
use crate::wire_bank::{by_name, parse};

/// The arguments of `record_fx_rate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RecordFxRateRequest {
    /// The currency, ISO 4217 alpha-3.
    pub currency: String,
    /// The date the rate is for, YYYY-MM-DD.
    pub date: String,
    /// "book" or "tax".
    pub purpose: String,
    /// Base-currency units per one unit of the currency, as decimal text.
    pub rate: String,
    /// Who published it.
    pub publisher: String,
}

impl RecordFxRateRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<RecordFxRateArgs, CommandFailure> {
        Ok(RecordFxRateArgs {
            rate: FxRateInput {
                currency: self.currency,
                date: parse::<Date>(&self.date)?,
                purpose: by_name(&self.purpose)?,
                rate: self.rate,
                publisher: self.publisher,
            },
        })
    }
}

/// One recorded exchange rate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FxRateRecord {
    /// The row id, as text.
    pub rate_id: String,
    /// The currency.
    pub currency: String,
    /// The date the rate is for.
    pub date: String,
    /// "book" or "tax".
    pub purpose: String,
    /// The rate as decimal text.
    pub rate: String,
    /// Who published it.
    pub publisher: String,
}

impl TryFrom<FxRate> for FxRateRecord {
    type Error = CommandFailure;

    fn try_from(rate: FxRate) -> Result<Self, CommandFailure> {
        Ok(FxRateRecord {
            rate_id: rate.rate_id.to_string(),
            currency: rate.currency,
            date: rate.date.to_string(),
            purpose: by_name(&rate.purpose)?,
            rate: rate.rate,
            publisher: rate.publisher,
        })
    }
}

/// The arguments of `post_fx_realisation`: ids as text, as the screens hold them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PostFxRealisationRequest {
    /// The invoice or bill.
    pub settled: String,
    /// The receipt or payment allocated to it.
    pub paying: String,
    /// The account for exchange gains and losses.
    pub difference_account: String,
    /// The key the UI made for this action.
    pub idempotency_key: String,
}

impl PostFxRealisationRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<PostFxRealisationArgs, CommandFailure> {
        Ok(PostFxRealisationArgs {
            settled: parse(&self.settled)?,
            paying: parse(&self.paying)?,
            difference_account: parse(&self.difference_account)?,
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| CommandFailure::shape_invalid())?,
        })
    }
}

/// The arguments of `post_revaluation`, as the screens hold them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PostRevaluationRequest {
    /// The period-end date, YYYY-MM-DD.
    pub date: String,
    /// The account for exchange gains and losses.
    pub difference_account: String,
    /// The key the UI made for this action.
    pub idempotency_key: String,
}

impl PostRevaluationRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<PostRevaluationArgs, CommandFailure> {
        Ok(PostRevaluationArgs {
            date: parse::<Date>(&self.date)?,
            difference_account: parse(&self.difference_account)?,
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| CommandFailure::shape_invalid())?,
        })
    }
}
