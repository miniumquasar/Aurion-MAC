//! `l2.documents.code_statement_line` (S07, D-59): one statement line becomes a
//! BankSpend or a BankReceive, tax-inclusive, and its match row is written in
//! the same unit.

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::{AccountId, TrackingValueId};
use aurion_l1_ledger::posting::{
    CommitReceipt, CurrentDate, DocumentDates, DocumentType, IdempotencyKey, LayerTag,
    ProvenanceFacts, UnitHandle, receipt_for_key, with_unit,
};
use aurion_l1_ledger::{LedgerConnection, LedgerError, UtcTimestamp};
use aurion_money::Money;
use serde::{Deserialize, Serialize};

use super::determiner::TaxDeterminer;
use super::invoice::{
    DocumentDraftInput, DraftLine, money_text, post_in, save_draft_in,
};
use super::tax::PriceMode;
use crate::DocumentError;
use crate::ids::{ContactId, MatchId, StatementLineId, TaxCodeId};
use crate::matching::{MatchInput, bank_items, confirm_match_in, line_facts};

/// What a person types to code a statement line: the other side of the bank
/// posting, the tax code and the words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineCoding {
    /// The statement line.
    pub line: StatementLineId,
    /// The account the spend or receipt is booked to.
    pub account_id: AccountId,
    /// The tax code; the statement amount is the gross, tax is extracted from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax_code_id: Option<TaxCodeId>,
    /// The contact, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<ContactId>,
    /// The narrative of the document.
    #[serde(default)]
    pub narrative: String,
    /// The tracking values on the line, at most one per category (S12); each must name an
    /// Active value of an Active category (`ShapeInvalid` otherwise).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracking: Vec<TrackingValueId>,
}

/// What coding returns: the posted document and the match row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodingReceipt {
    /// The posted BankSpend or BankReceive.
    pub commit: CommitReceipt,
    /// The match that links it to the line.
    pub match_id: MatchId,
}

/// `l2.documents.code_statement_line` inside the caller's unit: posts a
/// BankSpend (money out) or BankReceive (money in) of the statement amount as
/// the gross, and writes the match row that links its bank posting to the line.
/// A repeated key returns the first receipt.
///
/// Errors: `NotFound` for an unknown line; `LineAlreadyMatched`; `ShapeInvalid`
/// for a zero amount or no tax code; the errors of `post`.
#[allow(clippy::too_many_arguments)]
pub fn code_statement_line_in(
    unit: &mut UnitHandle<'_, '_>,
    coding: &LineCoding,
    provenance: &ProvenanceFacts,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    current_date: CurrentDate,
    determiner: &dyn TaxDeterminer,
) -> Result<CodingReceipt, DocumentError> {
    if let Some(commit) = receipt_for_key(unit, key)? {
        let match_id: i64 = unit.sql().query_row(
            "SELECT MAX(match_id) FROM l2_match_line WHERE line_id = ?1",
            [coding.line.raw()],
            |row| row.get(0),
        )?;
        return Ok(CodingReceipt {
            commit,
            match_id: MatchId::from_row(match_id),
        });
    }
    let facts = line_facts(unit, coding.line)?;
    if facts.matched {
        return Err(DocumentError::LineAlreadyMatched);
    }
    if facts.amount_minor == 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if coding.tax_code_id.is_none() {
        return Err(DocumentError::TaxCodeRequired);
    }
    let base = aurion_l1_ledger::chart::book(unit)?.base_currency;
    let gross = Money {
        minor: facts.amount_minor.checked_abs().ok_or(LedgerError::ShapeInvalid)?,
        currency: base,
    };
    let document_type = if facts.amount_minor < 0 {
        DocumentType::BankSpend
    } else {
        DocumentType::BankReceive
    };
    let draft = save_draft_in(
        unit,
        &DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type,
            contact_id: coding.contact_id,
            bank_account: Some(facts.bank),
            to_bank_account: None,
            dates: DocumentDates::on(facts.date),
            price_mode: PriceMode::Inclusive,
            narrative: coding.narrative.clone(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                account_id: coding.account_id,
                description: facts.description.clone(),
                amount: money_text(gross),
                tax_code_id: coding.tax_code_id,
                tracking: coding.tracking.clone(),
                quantity: None,
            }],
        },
    )?;
    let commit = post_in(unit, draft, provenance, key, utc, current_date, determiner)?;
    unit.step_done()?;
    let item = bank_items(unit, facts.bank)?
        .into_iter()
        .find(|item| item.reference.document_id == commit.document_id)
        .ok_or(LedgerError::ShapeInvalid)?;
    let match_id = confirm_match_in(
        unit,
        &MatchInput {
            lines: vec![coding.line],
            postings: vec![item.reference],
        },
        utc,
    )?;
    unit.step_done()?;
    Ok(CodingReceipt { commit, match_id })
}

/// `l2.documents.code_statement_line`: [`code_statement_line_in`] in a unit of
/// its own.
#[allow(clippy::too_many_arguments)]
pub fn code_statement_line(
    ledger: &mut LedgerConnection,
    coding: &LineCoding,
    provenance: &ProvenanceFacts,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    current_date: CurrentDate,
    determiner: &dyn TaxDeterminer,
) -> Result<CodingReceipt, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        code_statement_line_in(unit, coding, provenance, key, utc, current_date, determiner)
    })
}
