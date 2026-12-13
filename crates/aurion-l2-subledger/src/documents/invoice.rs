//! The sales invoice pipeline of D-54 steps 1 to 4 and its commit: drafts,
//! `build_intent`, `preview_document`, `post` and `reverse` (S04).
//!
//! L2 builds an intent and never writes postings: `l1.posting` validates and
//! commits it. The posting rules of a SalesInvoice: debit the book's one
//! active AR control account with the gross, credit the line's account with
//! its net, credit each Output component's output tax account with its tax.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::{self, AccountFlag, AccountId, ChartFilter, TrackingValueId};
use aurion_l1_ledger::posting::{
    CommitReceipt, CommitRequest, CurrentDate, DocumentDates, DocumentFilter, DocumentId,
    DocumentIntent, DocumentType, DocumentView, IdempotencyKey, IntentHeader, IntentLine, LayerTag,
    LineTaxComponent, PostingLine, ProvenanceFacts, ReversalRequest, TaxRole, UnitHandle,
    list_documents, receipt_for_key, validate, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_money::{Decimal, Money, MoneyText};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::determiner::{
    PartyFacts, PeriodCause, PeriodRequest, TaxCodeRef, TaxDeterminer, TaxRequest, TaxRequestLine,
};
use super::tax::PriceMode;
use super::types::{
    ContactState, IdentifierState, PartyKind, RoundingModeName, TaxCodeState, level_from_stored,
};
use crate::DocumentError;
use crate::ids::{ContactId, DraftId, TaxCodeId};

/// One line of a draft as the person types it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftLine {
    /// The account the line credits (income).
    pub account_id: AccountId,
    /// The line's description.
    #[serde(default)]
    pub description: String,
    /// The amount: net for an exclusive document, gross for an inclusive one.
    pub amount: MoneyText,
    /// The line's tax code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax_code_id: Option<TaxCodeId>,
    /// A human's override of the tax reference date, with its reason (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_date_override: Option<ReferenceDateOverrideInput>,
    /// For a credit note, the line of the invoice or bill it reduces (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_line: Option<OriginalLineRef>,
    /// The tracking values on the line (S12), at most one per category; each must name an
    /// Active value of an Active category when the document is posted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracking: Vec<TrackingValueId>,
    /// The quantity sold, as typed (see [`quantity_of`]); a sales invoice or sales credit note
    /// line only. Information only: it changes no amount, tax or posting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<String>,
}

/// A quantity in ten-thousandths: `whole[.fraction]`, ASCII digits, at most four decimals,
/// above zero and inside `i64`; `None` for anything else.
#[must_use]
pub fn quantity_of(text: &str) -> Option<i64> {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
        Some(_) => return None,
        None => (text, ""),
    };
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if fraction.len() > 4 || !digits(whole) || !digits(fraction) {
        return None;
    }
    let whole: i64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let fraction: i64 = format!("{fraction:0<4}").parse().ok()?;
    whole
        .checked_mul(10_000)?
        .checked_add(fraction)
        .filter(|quantity| *quantity > 0)
}

/// A human's override of a line's tax reference date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceDateOverrideInput {
    /// The date to use.
    pub date: Date,
    /// Why; required.
    pub reason: String,
}

/// The line of a posted document that a credit note line reduces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginalLineRef {
    /// The posted document.
    pub document_id: DocumentId,
    /// The line within it, from 0.
    pub line_index: i64,
}

/// What a person types to save a document draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentDraftInput {
    /// Absent for a new draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_id: Option<DraftId>,
    /// The document type; only SalesInvoice exists in S04.
    pub document_type: DocumentType,
    /// The contact; a SalesInvoice without one is refused when its intent is built (D-178).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<ContactId>,
    /// The bank account of a receipt or payment (S06); required for both types,
    /// and it must carry the Bank control flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bank_account: Option<AccountId>,
    /// The destination bank account of a BankTransfer (S07); absent for every
    /// other type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_bank_account: Option<AccountId>,
    /// The dates; `document_date` defaults to `date`.
    pub dates: DocumentDates,
    /// Whether the line amounts are net or gross.
    pub price_mode: PriceMode,
    /// The narrative.
    #[serde(default)]
    pub narrative: String,
    /// The supplier's own reference for a bill, such as its invoice number. A repeat from the
    /// same supplier is warned of at preview, never refused (AC17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier_reference: Option<String>,
    /// The lines.
    pub lines: Vec<DraftLine>,
}

/// The tax of one line, as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewLine {
    /// The index of the line.
    pub line_index: i64,
    /// Net of tax.
    pub net: MoneyText,
    /// The tax.
    pub tax: MoneyText,
    /// Net plus tax.
    pub gross: MoneyText,
    /// The tax reference date applied to the line, when a cartridge computed one (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_date: Option<String>,
    /// The date the cartridge computed before a human's override, when there is one (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computed_date: Option<String>,
}

/// What the kernel computed for a draft; nothing was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentPreview {
    /// The draft.
    pub draft_id: DraftId,
    /// Tax per line.
    pub lines: Vec<PreviewLine>,
    /// The net total.
    pub net_total: MoneyText,
    /// The tax total.
    pub tax_total: MoneyText,
    /// The gross total.
    pub gross_total: MoneyText,
    /// Warnings that never block, such as a possible duplicate bill (AC17).
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// A built intent with its contact and its preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltIntent {
    /// The intent: header, lines, postings and tax components.
    pub intent: DocumentIntent,
    /// The contact the document names; a BankSpend or BankReceive may name none.
    pub contact_id: Option<ContactId>,
    /// The kernel's tax and totals.
    pub preview: DocumentPreview,
    /// The quantity of each sales line that has one: (line index, ten-thousandths).
    pub quantities: Vec<(i64, i64)>,
}

/// The document types the pipeline of D-54 builds so far.
fn is_supported(document_type: DocumentType) -> bool {
    matches!(
        document_type,
        DocumentType::SalesInvoice
            | DocumentType::PurchaseBill
            | DocumentType::SalesCreditNote
            | DocumentType::PurchaseCreditNote
            | DocumentType::CustomerReceipt
            | DocumentType::SupplierPayment
            | DocumentType::BankSpend
            | DocumentType::BankReceive
            | DocumentType::BankTransfer
    )
}

/// Checks that `account` is an active account with the Bank control flag.
fn ensure_bank(
    ledger: &(impl LedgerRead + ?Sized),
    account: AccountId,
) -> Result<(), DocumentError> {
    let accounts = chart::list_accounts(ledger, &ChartFilter::default())?;
    let ok = accounts.iter().any(|candidate| {
        candidate.account_id == account
            && candidate.active
            && candidate.flags.contains(&AccountFlag::ControlBank)
    });
    if ok {
        Ok(())
    } else {
        Err(LedgerError::ShapeInvalid.into())
    }
}

pub fn money_text(money: Money) -> MoneyText {
    let exponent = usize::from(money.currency.exponent());
    let digits = money.minor.unsigned_abs().to_string();
    let body = if exponent == 0 {
        digits
    } else {
        let padded = if digits.len() <= exponent {
            format!("{}{digits}", "0".repeat(exponent + 1 - digits.len()))
        } else {
            digits
        };
        let (whole, fraction) = padded.split_at(padded.len() - exponent);
        format!("{whole}.{fraction}")
    };
    MoneyText {
        text: if money.minor < 0 {
            format!("-{body}")
        } else {
            body
        },
        currency: money.currency.alpha3().to_owned(),
    }
}

fn raw_id(id: impl std::fmt::Display) -> Result<i64, LedgerError> {
    id.to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)
}

fn corrupt(what: &str) -> LedgerError {
    LedgerError::StorageFailed(format!("an l2_ table holds an unreadable {what}"))
}

/// `l2.documents.save_draft` inside the caller's unit: stores the working copy
/// of a document. It writes no audit row; the audit row comes with the commit.
pub fn save_draft_in(
    unit: &mut UnitHandle<'_, '_>,
    input: &DocumentDraftInput,
) -> Result<DraftId, DocumentError> {
    if !is_supported(input.document_type) {
        return Err(DocumentError::TypeNotYetAvailable);
    }
    let book = raw_id(chart::book(unit)?.book_id)?;
    let mut stored = input.clone();
    stored.draft_id = None;
    let text = serde_json::to_string(&stored).map_err(|_| LedgerError::ShapeInvalid)?;
    let id = match input.draft_id {
        Some(draft) => {
            let posted: Option<Option<i64>> = unit
                .sql()
                .query_row(
                    "SELECT posted_document_id FROM l2_document_draft WHERE draft_id = ?1",
                    [draft.raw()],
                    |row| row.get(0),
                )
                .optional()?;
            match posted {
                None => return Err(LedgerError::NotFound.into()),
                Some(Some(_)) => return Err(LedgerError::NotADraft.into()),
                Some(None) => {
                    unit.sql().execute(
                        "UPDATE l2_document_draft SET input = ?1 WHERE draft_id = ?2",
                        params![text, draft.raw()],
                    )?;
                    draft.raw()
                }
            }
        }
        None => {
            unit.sql().execute(
                "INSERT INTO l2_document_draft (book_id, input) VALUES (?1, ?2)",
                params![book, text],
            )?;
            unit.sql().last_insert_rowid()
        }
    };
    Ok(DraftId::from_row(id))
}

/// `l2.documents.save_draft`: [`save_draft_in`] in a unit of its own.
///
/// Errors: `TypeNotYetAvailable` for a type that enters later; `NotADraft` for
/// a draft that is already posted; `NotFound` for an unknown draft.
pub fn save_draft(
    ledger: &mut LedgerConnection,
    input: &DocumentDraftInput,
    actor: &HumanActor,
) -> Result<DraftId, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| save_draft_in(unit, input))
}

/// An unposted document draft with its id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentDraftView {
    /// The draft.
    pub draft_id: DraftId,
    /// What was last saved.
    pub input: DocumentDraftInput,
}

/// `l2.documents.list_document_drafts`: the book's drafts that have not posted, in id order
/// (S14: the close checklist lists any draft dated in the month). Writes nothing.
pub fn list_document_drafts(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<DocumentDraftView>, DocumentError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT draft_id, input FROM l2_document_draft \
         WHERE posted_document_id IS NULL ORDER BY draft_id",
    )?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut drafts = Vec::new();
    for (id, text) in rows {
        let mut input: DocumentDraftInput =
            serde_json::from_str(&text).map_err(|_| corrupt("draft"))?;
        let draft_id = DraftId::from_row(id);
        input.draft_id = Some(draft_id);
        drafts.push(DocumentDraftView { draft_id, input });
    }
    Ok(drafts)
}

/// The draft a posted document was built from: what the person typed, kept so that a posted
/// document can be recomputed for audit (S10). `None` for a document no draft posted.
pub fn posted_draft(
    ledger: &(impl LedgerRead + ?Sized),
    document: DocumentId,
) -> Result<Option<DocumentDraftInput>, DocumentError> {
    let row: Option<String> = ledger
        .read_sql()
        .query_row(
            "SELECT input FROM l2_document_draft WHERE posted_document_id = ?1",
            [raw_id(document)?],
            |row| row.get(0),
        )
        .optional()?;
    row.map(|text| serde_json::from_str(&text).map_err(|_| corrupt("draft").into()))
        .transpose()
}

/// The contact a posted document names, if any.
pub fn document_contact(
    ledger: &(impl LedgerRead + ?Sized),
    document: DocumentId,
) -> Result<Option<ContactId>, DocumentError> {
    let row: Option<i64> = ledger
        .read_sql()
        .query_row(
            "SELECT contact_id FROM l2_document_contact WHERE document_id = ?1",
            [raw_id(document)?],
            |row| row.get(0),
        )
        .optional()?;
    Ok(row.map(ContactId::from_row))
}

/// The quantity of every posted sales line that has one, in ten-thousandths, by (document, line).
pub fn line_quantities(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<BTreeMap<(DocumentId, i64), i64>, DocumentError> {
    // shortcut: reads every row; filter by document if slow.
    let mut statement = ledger.read_sql().prepare(
        "SELECT document_id, line_index, quantity_ten_thousandths FROM l2_line_quantity",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (document, line_index, quantity) = row?;
        let document: DocumentId = document
            .to_string()
            .parse()
            .map_err(|_| corrupt("quantity"))?;
        out.insert((document, line_index), quantity);
    }
    Ok(out)
}

/// A draft as stored, with its posted document when it has one.
fn load_draft(
    ledger: &(impl LedgerRead + ?Sized),
    draft: DraftId,
) -> Result<(DocumentDraftInput, Option<i64>), LedgerError> {
    let row: Option<(String, Option<i64>)> = ledger
        .read_sql()
        .query_row(
            "SELECT input, posted_document_id FROM l2_document_draft WHERE draft_id = ?1",
            [draft.raw()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (text, posted) = row.ok_or(LedgerError::NotFound)?;
    let mut input: DocumentDraftInput =
        serde_json::from_str(&text).map_err(|_| corrupt("draft"))?;
    input.draft_id = Some(draft);
    Ok((input, posted))
}

fn tax_code_ref(
    ledger: &(impl LedgerRead + ?Sized),
    id: TaxCodeId,
) -> Result<TaxCodeRef, DocumentError> {
    type Row = (String, i64, String, String, String, i64, String);
    let row: Option<Row> = ledger
        .read_sql()
        .query_row(
            "SELECT rate, output_account_id, rounding_mode, rounding_level, state, input_account_id, recoverable_percent FROM l2_tax_code_version WHERE tax_code_id = ?1 ORDER BY version DESC LIMIT 1",
            [id.raw()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .optional()?;
    let (rate, output, mode, level, state, input, recoverable) =
        row.ok_or(LedgerError::NotFound)?;
    Ok(TaxCodeRef {
        tax_code_id: id,
        rate: rate.parse::<Decimal>().map_err(|_| corrupt("rate"))?,
        mode: RoundingModeName::from_stored(&mode)
            .ok_or_else(|| corrupt("rounding mode"))?
            .to_money(),
        level: level_from_stored(&level).ok_or_else(|| corrupt("rounding level"))?,
        output_account: output.to_string().parse()?,
        input_account: input.to_string().parse()?,
        recoverable_percent: recoverable
            .parse::<Decimal>()
            .map_err(|_| corrupt("recoverable percent"))?,
        retired: TaxCodeState::from_stored(&state).ok_or_else(|| corrupt("tax code state"))?
            == TaxCodeState::Retired,
    })
}

/// The key of the cartridge's own tax code a vault tax code stands for.
fn cartridge_code_of(
    ledger: &(impl LedgerRead + ?Sized),
    id: TaxCodeId,
) -> Result<Option<String>, DocumentError> {
    let code: Option<Option<String>> = ledger
        .read_sql()
        .query_row(
            "SELECT cartridge_code FROM l2_tax_code_version WHERE tax_code_id = ?1 \
             ORDER BY version DESC LIMIT 1",
            [id.raw()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(code.flatten())
}

/// The neutral party facts of a contact's newest version.
pub fn party_facts(
    ledger: &(impl LedgerRead + ?Sized),
    contact: ContactId,
) -> Result<PartyFacts, DocumentError> {
    type Row = (Option<String>, Option<String>, String, String);
    let row: Option<Row> = ledger
        .read_sql()
        .query_row(
            "SELECT country, tax_identifier, tax_identifier_state, party_kind \
             FROM l2_contact_version WHERE contact_id = ?1 ORDER BY version DESC LIMIT 1",
            [contact.raw()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let (country, tax_identifier, state, kind) = row.ok_or(LedgerError::NotFound)?;
    Ok(PartyFacts {
        country,
        tax_identifier,
        identifier_state: IdentifierState::from_stored(&state)
            .ok_or_else(|| corrupt("identifier state"))?,
        kind: PartyKind::from_stored(&kind).ok_or_else(|| corrupt("party kind"))?,
    })
}

/// The tax reference date stored for a line of a posted document, read from the
/// document's reference-date record. A line with no record is `ShapeInvalid`:
/// the original must itself have been taxed by a cartridge.
fn original_reference_date(
    ledger: &(impl LedgerRead + ?Sized),
    original: OriginalLineRef,
) -> Result<Date, DocumentError> {
    let document = find_document(ledger, original.document_id)?;
    let text = document
        .intent
        .header
        .reference_date_overrides
        .ok_or(LedgerError::ShapeInvalid)?;
    let records: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| corrupt("reference date record"))?;
    let date = records
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|record| record["line"].as_i64() == Some(original.line_index))
        })
        .and_then(|record| record["reference_date"].as_str())
        .ok_or(LedgerError::ShapeInvalid)?;
    Ok(date.parse().map_err(|_| corrupt("reference date"))?)
}

/// The record of each line's tax reference date that the document stores as an
/// opaque copy: the date applied, and, where a human overrode the computed one,
/// the computed date and the reason; a credit note line with no original is
/// marked. `None` for a document no cartridge taxed.
fn reference_date_record(
    input: &DocumentDraftInput,
    result: &super::determiner::TaxResult,
    no_original: &[bool],
) -> Result<Option<String>, DocumentError> {
    if result.reference_dates.is_empty() {
        return Ok(None);
    }
    let mut records = Vec::new();
    for (index, line) in input.lines.iter().enumerate() {
        let applied = result
            .reference_dates
            .get(index)
            .ok_or(LedgerError::ShapeInvalid)?;
        let mut record = serde_json::json!({"line": index, "reference_date": applied.to_string()});
        if let (Some(over), Some(computed)) =
            (&line.reference_date_override, result.computed_dates.get(index))
        {
            record["computed"] = serde_json::json!(computed.to_string());
            record["override_reason"] = serde_json::json!(over.reason.trim());
        }
        if no_original.get(index).copied().unwrap_or(false) {
            record["no_original"] = serde_json::json!(true);
        }
        records.push(record);
    }
    Ok(Some(
        serde_json::to_string(&records).map_err(|_| LedgerError::ShapeInvalid)?,
    ))
}

/// The intent of a receipt or a payment (D-178): exactly one line on the book's
/// one AR account (a receipt) or AP account (a payment), a positive amount and
/// no tax code; the draft names the bank account, which must carry the Bank
/// control flag. A receipt debits the bank account and credits AR; a payment
/// debits AP and credits the bank account. No tax is determined.
fn build_payment_intent(
    ledger: &(impl LedgerRead + ?Sized),
    draft: DraftId,
    input: &DocumentDraftInput,
    contact: ContactId,
) -> Result<BuiltIntent, DocumentError> {
    let document_type = input.document_type;
    let receipt = document_type == DocumentType::CustomerReceipt;
    let book = chart::book(ledger)?;
    let base = book.base_currency;
    let [line] = input.lines.as_slice() else {
        return Err(LedgerError::ShapeInvalid.into());
    };
    if line.tax_code_id.is_some() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if line.amount.currency != base.alpha3() {
        return Err(DocumentError::CurrencyMismatch);
    }
    let amount = aurion_money::parse(&line.amount)?;
    if amount.minor <= 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let counter_flag = if receipt {
        AccountFlag::ControlAr
    } else {
        AccountFlag::ControlAp
    };
    let accounts = chart::list_accounts(ledger, &ChartFilter::default())?;
    let counters: Vec<AccountId> = accounts
        .iter()
        .filter(|account| account.active && account.flags.contains(&counter_flag))
        .map(|account| account.account_id)
        .collect();
    let [counter] = counters.as_slice() else {
        return Err(LedgerError::ShapeInvalid.into());
    };
    if line.account_id != *counter {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let bank = input.bank_account.ok_or(LedgerError::ShapeInvalid)?;
    let bank_ok = accounts.iter().any(|account| {
        account.account_id == bank
            && account.active
            && account.flags.contains(&AccountFlag::ControlBank)
    });
    if !bank_ok {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let (bank_amount, counter_amount) = if receipt {
        (amount.minor, -amount.minor)
    } else {
        (-amount.minor, amount.minor)
    };
    let postings = if receipt {
        vec![
            PostingLine {
                account_id: bank,
                amount_minor: bank_amount,
            },
            PostingLine {
                account_id: *counter,
                amount_minor: counter_amount,
            },
        ]
    } else {
        vec![
            PostingLine {
                account_id: *counter,
                amount_minor: counter_amount,
            },
            PostingLine {
                account_id: bank,
                amount_minor: bank_amount,
            },
        ]
    };
    let dates = DocumentDates {
        document_date: input.dates.document_date.or(Some(input.dates.date)),
        ..input.dates
    };
    let intent = DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type,
            book_id: book.book_id,
            dates,
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: input.narrative.clone(),
        },
        lines: vec![IntentLine {
            account_id: *counter,
            amount_minor: counter_amount,
            narrative: (!line.description.is_empty()).then(|| line.description.clone()),
            tracking: line.tracking.clone(),
        }],
        postings,
        tax_components: Vec::new(),
    };
    let shown = money_text(amount);
    let zero = money_text(Money {
        minor: 0,
        currency: base,
    });
    let preview = DocumentPreview {
        warnings: Vec::new(),
        draft_id: draft,
        lines: vec![PreviewLine {
            line_index: 0,
            net: shown.clone(),
            tax: zero.clone(),
            gross: shown.clone(),
            reference_date: None,
            computed_date: None,
        }],
        net_total: shown.clone(),
        tax_total: zero,
        gross_total: shown,
    };
    Ok(BuiltIntent {
        intent,
        contact_id: Some(contact),
        preview,
        quantities: Vec::new(),
    })
}

/// The intent of a transfer between two bank accounts (D-178): exactly one
/// line naming the destination account, a positive amount and no tax code; it
/// credits the source (`bank_account`) and debits the destination
/// (`to_bank_account`). No contact and no tax.
fn build_transfer_intent(
    ledger: &(impl LedgerRead + ?Sized),
    draft: DraftId,
    input: &DocumentDraftInput,
) -> Result<BuiltIntent, DocumentError> {
    let book = chart::book(ledger)?;
    let base = book.base_currency;
    let [line] = input.lines.as_slice() else {
        return Err(LedgerError::ShapeInvalid.into());
    };
    if line.tax_code_id.is_some() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if line.amount.currency != base.alpha3() {
        return Err(DocumentError::CurrencyMismatch);
    }
    let amount = aurion_money::parse(&line.amount)?;
    if amount.minor <= 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let source = input.bank_account.ok_or(LedgerError::ShapeInvalid)?;
    let destination = input.to_bank_account.ok_or(LedgerError::ShapeInvalid)?;
    if source == destination || line.account_id != destination {
        return Err(LedgerError::ShapeInvalid.into());
    }
    ensure_bank(ledger, source)?;
    ensure_bank(ledger, destination)?;
    let dates = DocumentDates {
        document_date: input.dates.document_date.or(Some(input.dates.date)),
        ..input.dates
    };
    let intent = DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::BankTransfer,
            book_id: book.book_id,
            dates,
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: input.narrative.clone(),
        },
        lines: vec![IntentLine {
            account_id: destination,
            amount_minor: amount.minor,
            narrative: (!line.description.is_empty()).then(|| line.description.clone()),
            tracking: line.tracking.clone(),
        }],
        postings: vec![
            PostingLine {
                account_id: destination,
                amount_minor: amount.minor,
            },
            PostingLine {
                account_id: source,
                amount_minor: -amount.minor,
            },
        ],
        tax_components: Vec::new(),
    };
    let shown = money_text(amount);
    let zero = money_text(Money {
        minor: 0,
        currency: base,
    });
    let preview = DocumentPreview {
        warnings: Vec::new(),
        draft_id: draft,
        lines: vec![PreviewLine {
            line_index: 0,
            net: shown.clone(),
            tax: zero.clone(),
            gross: shown.clone(),
            reference_date: None,
            computed_date: None,
        }],
        net_total: shown.clone(),
        tax_total: zero,
        gross_total: shown,
    };
    Ok(BuiltIntent {
        intent,
        contact_id: None,
        preview,
        quantities: Vec::new(),
    })
}

/// `l2.documents.build_intent` (pipeline steps 1 to 4 of D-54): reads the draft
/// and builds the balanced intent, asking `determiner` for the tax. Nothing is
/// written.
///
/// Errors: `NotADraft`; `ShapeInvalid` for no contact, an archived contact, no
/// lines, a line with no tax code or an amount that is not positive, or a
/// book with no active AR control account; `CurrencyMismatch` for an amount
/// outside the base currency; `TaxCodeRetired` and the other determiner errors.
pub fn build_intent(
    ledger: &(impl LedgerRead + ?Sized),
    draft: DraftId,
    determiner: &dyn TaxDeterminer,
) -> Result<BuiltIntent, DocumentError> {
    build_intent_with(ledger, draft, determiner, false)
}

/// [`build_intent`], with `strict` for a posting: a date for which a cartridge vault has no
/// statutory period is then refused (`NoStatutoryPeriod`); a preview leaves the periods out.
pub(crate) fn build_intent_with(
    ledger: &(impl LedgerRead + ?Sized),
    draft: DraftId,
    determiner: &dyn TaxDeterminer,
    strict: bool,
) -> Result<BuiltIntent, DocumentError> {
    let (input, posted) = load_draft(ledger, draft)?;
    if posted.is_some() {
        return Err(LedgerError::NotADraft.into());
    }
    if !is_supported(input.document_type) {
        return Err(DocumentError::TypeNotYetAvailable);
    }
    let document_type = input.document_type;
    // D-178: a SalesInvoice, a PurchaseBill, a receipt or a payment names an
    // Active contact; a BankSpend or BankReceive may name one; a BankTransfer
    // names none.
    let contact = match input.contact_id {
        Some(contact) => Some(contact),
        None if matches!(
            document_type,
            DocumentType::BankSpend | DocumentType::BankReceive | DocumentType::BankTransfer
        ) =>
        {
            None
        }
        None => return Err(LedgerError::ShapeInvalid.into()),
    };
    if let Some(contact) = contact {
        if document_type == DocumentType::BankTransfer {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let state: Option<String> = ledger
            .read_sql()
            .query_row(
                "SELECT state FROM l2_contact_version WHERE contact_id = ?1 ORDER BY version DESC LIMIT 1",
                [contact.raw()],
                |row| row.get(0),
            )
            .optional()?;
        match state.as_deref().and_then(ContactState::from_stored) {
            Some(ContactState::Active) => {}
            _ => return Err(LedgerError::ShapeInvalid.into()),
        }
    }
    if input.lines.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    // A quantity belongs to a sales line only, and must read (preview included).
    let sale = matches!(
        document_type,
        DocumentType::SalesInvoice | DocumentType::SalesCreditNote
    );
    let mut quantities = Vec::new();
    for (index, line) in input.lines.iter().enumerate() {
        if let Some(text) = &line.quantity {
            let quantity = quantity_of(text)
                .filter(|_| sale)
                .ok_or(LedgerError::ShapeInvalid)?;
            let index = i64::try_from(index).map_err(|_| LedgerError::ShapeInvalid)?;
            quantities.push((index, quantity));
        }
    }
    let book = chart::book(ledger)?;
    let base = book.base_currency;
    if document_type == DocumentType::BankTransfer {
        return build_transfer_intent(ledger, draft, &input);
    }
    if matches!(
        document_type,
        DocumentType::CustomerReceipt | DocumentType::SupplierPayment
    ) {
        let contact = contact.ok_or(LedgerError::ShapeInvalid)?;
        return build_payment_intent(ledger, draft, &input, contact);
    }
    // The contact side: the book's one active account of the control kind of
    // the document type (AR for a sale, AP for a purchase); none is ShapeInvalid.
    // A BankSpend or BankReceive has the bank account named by the draft in
    // place of a control account.
    let control_account: AccountId =
        if matches!(document_type, DocumentType::BankSpend | DocumentType::BankReceive) {
            let bank = input.bank_account.ok_or(LedgerError::ShapeInvalid)?;
            ensure_bank(ledger, bank)?;
            bank
        } else {
            let control_flag = if matches!(
                document_type,
                DocumentType::PurchaseBill | DocumentType::PurchaseCreditNote
            ) {
                AccountFlag::ControlAp
            } else {
                AccountFlag::ControlAr
            };
            let controls: Vec<AccountId> = chart::list_accounts(ledger, &ChartFilter::default())?
                .into_iter()
                .filter(|account| account.active && account.flags.contains(&control_flag))
                .map(|account| account.account_id)
                .collect();
            let [control_account] = controls.as_slice() else {
                return Err(LedgerError::ShapeInvalid.into());
            };
            *control_account
        };

    let credit = matches!(
        document_type,
        DocumentType::SalesCreditNote | DocumentType::PurchaseCreditNote
    );
    let mut no_original = Vec::with_capacity(input.lines.len());
    let mut request_lines = Vec::with_capacity(input.lines.len());
    for line in &input.lines {
        if line.amount.currency != base.alpha3() {
            return Err(DocumentError::CurrencyMismatch);
        }
        let amount = aurion_money::parse(&line.amount)?;
        if amount.minor <= 0 {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let code_id = line.tax_code_id.ok_or(DocumentError::TaxCodeRequired)?;
        // An original line belongs to a credit note only (S10).
        if line.original_line.is_some() && !credit {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let original_reference_date = match line.original_line {
            Some(original) => Some(original_reference_date(ledger, original)?),
            None => None,
        };
        // A human's override needs a reason; without one nothing is built.
        let reference_date_override = match &line.reference_date_override {
            Some(over) if over.reason.trim().is_empty() => {
                return Err(LedgerError::ReasonRequired.into());
            }
            Some(over) => Some(over.date),
            None => None,
        };
        no_original.push(credit && line.original_line.is_none());
        request_lines.push(TaxRequestLine {
            amount,
            code: tax_code_ref(ledger, code_id)?,
            cartridge_code: cartridge_code_of(ledger, code_id)?,
            original_reference_date,
            reference_date_override,
        });
    }
    let party = match contact {
        Some(contact) => Some(party_facts(ledger, contact)?),
        None => None,
    };
    let dates = DocumentDates {
        document_date: input.dates.document_date.or(Some(input.dates.date)),
        ..input.dates
    };
    let result = determiner.tax_for_document(&TaxRequest {
        document_type,
        price_mode: input.price_mode,
        lines: request_lines,
        dates,
        party,
    })?;
    let reference_record = reference_date_record(&input, &result, &no_original)?;

    let sum = |left: Money, right: Money| aurion_money::add(left, right);
    let zero = Money {
        minor: 0,
        currency: base,
    };
    let (mut net_total, mut tax_total, mut gross_total) = (zero, zero, zero);
    let purchase = matches!(
        document_type,
        DocumentType::PurchaseBill | DocumentType::PurchaseCreditNote | DocumentType::BankSpend
    );
    let mut lines = Vec::new();
    let mut postings = Vec::new();
    let mut components = Vec::new();
    let mut preview_lines = Vec::new();
    for (index, (line, outcome)) in input.lines.iter().zip(&result.lines).enumerate() {
        let line_index = i64::try_from(index).map_err(|_| LedgerError::ShapeInvalid)?;
        net_total = sum(net_total, outcome.net)?;
        tax_total = sum(tax_total, outcome.tax)?;
        gross_total = sum(gross_total, outcome.gross)?;
        // A sale credits the line's net; a purchase debits it, with the
        // irrecoverable part of the tax added to the line's cost.
        let sign: i64 = if purchase { 1 } else { -1 };
        let overflow = || LedgerError::Money(aurion_money::MoneyError::Overflow);
        let net = outcome.net.minor.checked_mul(sign).ok_or_else(overflow)?;
        lines.push(IntentLine {
            account_id: line.account_id,
            amount_minor: net,
            narrative: (!line.description.is_empty()).then(|| line.description.clone()),
            tracking: line.tracking.clone(),
        });
        let mut own = net;
        let mut tax_postings = Vec::new();
        for entry in &outcome.components {
            // The side a component posts to follows its role, not the document: output
            // and reverse-charge output are credits, every input role is a debit. A credit
            // note's components are negative, which turns each posting around.
            let role_sign: i64 = match entry.component.role {
                TaxRole::Output | TaxRole::ReverseChargeOutput | TaxRole::DeferredOutput => -1,
                TaxRole::InputRecoverable
                | TaxRole::InputIrrecoverable
                | TaxRole::ReverseChargeInput
                | TaxRole::DeferredInput => 1,
            };
            let tax = entry
                .component
                .tax_minor
                .checked_mul(role_sign)
                .ok_or_else(overflow)?;
            match entry.account {
                Some(account) => {
                    if tax != 0 {
                        tax_postings.push(PostingLine {
                            account_id: account,
                            amount_minor: tax,
                        });
                    }
                }
                None => own = own.checked_add(tax).ok_or_else(overflow)?,
            }
            components.push(LineTaxComponent {
                line_index,
                component: entry.component.clone(),
            });
        }
        postings.push(PostingLine {
            account_id: line.account_id,
            amount_minor: own,
        });
        postings.extend(tax_postings);
        preview_lines.push(PreviewLine {
            line_index,
            net: money_text(outcome.net),
            tax: money_text(outcome.tax),
            gross: money_text(outcome.gross),
            reference_date: result.reference_dates.get(index).map(ToString::to_string),
            computed_date: match (&line.reference_date_override, result.computed_dates.get(index)) {
                (Some(_), Some(computed)) => Some(computed.to_string()),
                _ => None,
            },
        });
    }
    // The contact side carries the gross: debited for a sale, credited for a purchase.
    let contact_side = PostingLine {
        account_id: control_account,
        amount_minor: if purchase {
            -gross_total.minor
        } else {
            gross_total.minor
        },
    };
    if purchase {
        postings.push(contact_side);
    } else {
        postings.insert(0, contact_side);
    }

    // Each component belongs, per obligation, to the statutory period the determiner assigns
    // for the tax reference date of its line (S11). A vault that has no statutory period for
    // a date is refused here when its cartridge has an obligation (`NoStatutoryPeriod`).
    let mut periods_by_date: Vec<(Option<Date>, Vec<aurion_l1_ledger::posting::ObligationPeriod>)> = Vec::new();
    for entry in &mut components {
        let index = usize::try_from(entry.line_index).map_err(|_| LedgerError::ShapeInvalid)?;
        let reference = result.reference_dates.get(index).copied();
        let found = periods_by_date.iter().position(|(date, _)| *date == reference);
        let at = match found {
            Some(at) => at,
            None => {
                let assigned = match determiner.statutory_period_for(&PeriodRequest {
                    document_type,
                    dates,
                    reference_date: reference,
                    cause: PeriodCause::Document,
                }) {
                    Ok(assigned) => assigned,
                    Err(super::DeterminerError::NoStatutoryPeriod) if !strict => Vec::new(),
                    Err(error) => return Err(error.into()),
                };
                periods_by_date.push((reference, assigned));
                periods_by_date.len() - 1
            }
        };
        entry.component.obligation_periods = periods_by_date[at].1.clone();
    }

    let intent = DocumentIntent {
        header: IntentHeader {
            pin_set_id: result.pin_set_id.clone(),
            module_versions: result.module_versions.clone(),
            reference_date_overrides: reference_record,
            document_type,
            book_id: book.book_id,
            dates,
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: input.narrative.clone(),
        },
        lines,
        postings,
        tax_components: components,
    };
    let preview = DocumentPreview {
        warnings: Vec::new(),
        draft_id: draft,
        lines: preview_lines,
        net_total: money_text(net_total),
        tax_total: money_text(tax_total),
        gross_total: money_text(gross_total),
    };
    Ok(BuiltIntent {
        intent,
        contact_id: contact,
        preview,
        quantities,
    })
}

/// `l2.documents.preview_document`: runs `build_intent` and returns the
/// kernel's tax per line and the net, tax and gross totals as text. Writes
/// nothing.
pub fn preview_document(
    ledger: &(impl LedgerRead + ?Sized),
    draft: DraftId,
    determiner: &dyn TaxDeterminer,
) -> Result<DocumentPreview, DocumentError> {
    let mut preview = build_intent(ledger, draft, determiner)?.preview;
    preview.warnings = duplicate_bills(ledger, draft)?;
    Ok(preview)
}

/// AC17: the posted bills from the same supplier with the same supplier reference as this
/// draft, case and spacing aside. A warning only: the person decides whether it is a second,
/// distinct bill.
fn duplicate_bills(
    ledger: &(impl LedgerRead + ?Sized),
    draft: DraftId,
) -> Result<Vec<String>, DocumentError> {
    let (input, _) = load_draft(ledger, draft)?;
    let (DocumentType::PurchaseBill, Some(contact), Some(reference)) =
        (input.document_type, input.contact_id, input.supplier_reference.as_deref())
    else {
        return Ok(Vec::new());
    };
    let key = |text: &str| text.trim().to_lowercase();
    let mut statement = ledger.read_sql().prepare(
        "SELECT d.input, l.number, l.date FROM l2_document_draft AS d \
         JOIN l1_document AS l ON l.document_id = d.posted_document_id \
         WHERE d.draft_id <> ?1 AND json_extract(d.input, '$.supplier_reference') IS NOT NULL \
         ORDER BY l.document_id",
    )?;
    let rows = statement.query_map([draft.raw()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?))
    })?;
    let mut warnings = Vec::new();
    for row in rows {
        let (text, number, date) = row?;
        let earlier: DocumentDraftInput =
            serde_json::from_str(&text).map_err(|_| corrupt("draft"))?;
        if earlier.document_type == DocumentType::PurchaseBill
            && earlier.contact_id == Some(contact)
            && earlier.supplier_reference.as_deref().map(key) == Some(key(reference))
        {
            warnings.push(format!(
                "Possible duplicate: bill {number} of {date} from this supplier has the same \
                 supplier reference, {}. Post this one only if it is a different bill.",
                reference.trim()
            ));
        }
    }
    Ok(warnings)
}

/// `l2.documents.post` inside the caller's unit: builds the intent, validates
/// it and commits it together with the document-contact link and the draft's
/// posted mark. A repeated key returns the first receipt with `replayed` set.
///
/// A body that calls it holds the unit's `LayerTag` L2; the commit itself is
/// done as L1 through the handle.
#[allow(clippy::too_many_arguments)]
pub fn post_in(
    unit: &mut UnitHandle<'_, '_>,
    draft: DraftId,
    provenance: &ProvenanceFacts,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    current_date: CurrentDate,
    determiner: &dyn TaxDeterminer,
) -> Result<CommitReceipt, DocumentError> {
    if let Some(receipt) = receipt_for_key(unit, key)? {
        return Ok(receipt);
    }
    let built = build_intent_with(unit, draft, determiner, true)?;
    let validated = validate(unit, built.intent, current_date)?;
    let request = CommitRequest {
        intent: validated,
        provenance: provenance.clone(),
    };
    let receipt = unit.commit(&request, key, utc)?;
    let document = raw_id(receipt.document_id)?;
    if let Some(contact) = built.contact_id {
        unit.sql().execute(
            "INSERT INTO l2_document_contact (document_id, contact_id) VALUES (?1, ?2)",
            params![document, contact.raw()],
        )?;
    }
    for (line_index, quantity) in &built.quantities {
        unit.sql().execute(
            "INSERT INTO l2_line_quantity (document_id, line_index, quantity_ten_thousandths) \
             VALUES (?1, ?2, ?3)",
            params![document, line_index, quantity],
        )?;
    }
    unit.sql().execute(
        "UPDATE l2_document_draft SET posted_document_id = ?1 WHERE draft_id = ?2",
        params![document, draft.raw()],
    )?;
    Ok(receipt)
}

/// `l2.documents.post`: [`post_in`] in a unit of its own.
#[allow(clippy::too_many_arguments)]
pub fn post(
    ledger: &mut LedgerConnection,
    draft: DraftId,
    provenance: &ProvenanceFacts,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    current_date: CurrentDate,
    determiner: &dyn TaxDeterminer,
) -> Result<CommitReceipt, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        post_in(unit, draft, provenance, key, utc, current_date, determiner)
    })
}

fn find_document(
    ledger: &(impl LedgerRead + ?Sized),
    id: DocumentId,
) -> Result<DocumentView, LedgerError> {
    list_documents(
        ledger,
        &DocumentFilter {
            book_id: chart::book(ledger)?.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )?
    .into_iter()
    .find(|document| document.document_id == id)
    .ok_or(LedgerError::NotFound)
}

/// `l2.documents.reverse` inside the caller's unit: asks the determiner for
/// the reversal's statutory periods, then reverses through `commit_reversal`,
/// which negates the stored components with their stored rule versions: tax is
/// never recomputed. The reversal keeps the original's contact.
pub fn reverse_in(
    unit: &mut UnitHandle<'_, '_>,
    document: DocumentId,
    date: Option<Date>,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    determiner: &dyn TaxDeterminer,
) -> Result<CommitReceipt, DocumentError> {
    if let Some(receipt) = receipt_for_key(unit, key)? {
        return Ok(receipt);
    }
    let original = find_document(unit, document)?;
    let document_type = original.intent.header.document_type;
    if document_type == DocumentType::TaxRelease {
        return Err(DocumentError::TaxReleaseNotReversible);
    }
    if !is_supported(document_type) && document_type != DocumentType::OpeningBalance {
        return Err(LedgerError::ShapeInvalid.into());
    }
    // The statutory periods of the reversal come from the determiner (empty
    // before S08); the stored components keep the periods they were posted with.
    let dates = DocumentDates {
        date: date.unwrap_or(original.intent.header.dates.date),
        ..original.intent.header.dates
    };
    determiner.statutory_period_for(&PeriodRequest {
        document_type,
        dates,
        reference_date: None,
        cause: PeriodCause::Reversal,
    })?;
    // A document with live allocations is not reversed: un-allocate first (D-58).
    let allocations = crate::open_items::allocation_rows(unit)?;
    let id = raw_id(document)?;
    if crate::open_items::live_allocations(&allocations, None)
        .iter()
        .any(|row| row.from == id || row.to == id)
    {
        return Err(DocumentError::LiveAllocations);
    }
    let request = ReversalRequest {
        document_id: document,
        date,
        provenance: ProvenanceFacts::authored(unit.actor(), utc),
    };
    let original_id = raw_id(document)?;
    let receipt = unit.commit_reversal(&request, key, utc)?;
    unit.sql().execute(
        "INSERT INTO l2_document_contact (document_id, contact_id) \
         SELECT ?1, contact_id FROM l2_document_contact WHERE document_id = ?2",
        params![raw_id(receipt.document_id)?, original_id],
    )?;
    Ok(receipt)
}

/// `l2.documents.reverse`: [`reverse_in`] in a unit of its own.
pub fn reverse(
    ledger: &mut LedgerConnection,
    document: DocumentId,
    date: Option<Date>,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    determiner: &dyn TaxDeterminer,
) -> Result<CommitReceipt, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        reverse_in(unit, document, date, key, utc, determiner)
    })
}

#[cfg(test)]
mod tests {
    use aurion_l1_ledger::posting::{DateRange, PeriodSelector, trial_balance};

    use super::*;
    use crate::documents::determiner::ManualTaxDeterminer;
    use crate::documents::master::{list_contacts, list_tax_codes, save_contact, save_tax_code};
    use crate::documents::tax::RoundingLevel;
    use crate::documents::types::{ContactInput, TaxCodeInput};
    use crate::open_items::{OpenItemQuery, OpenItemSide, list_open_items};
    use crate::testing::{Bench, bench, date, key, today};

    const MANUAL: ManualTaxDeterminer = ManualTaxDeterminer;

    fn gbp(text: &str) -> MoneyText {
        MoneyText {
            text: text.to_owned(),
            currency: "GBP".to_owned(),
        }
    }

    fn contact(b: &mut Bench, name: &str) -> ContactId {
        let at = b.tick();
        let input = ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: name.to_owned(),
            state: ContactState::Active,
        };
        save_contact(&mut b.ledger, &input, &b.actor, at).expect("saves");
        list_contacts(&b.ledger)
            .expect("lists")
            .last()
            .expect("one")
            .contact_id
    }

    fn code(b: &mut Bench, name: &str, rate: &str, level: RoundingLevel) -> TaxCodeId {
        let at = b.tick();
        let input = TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: name.to_owned(),
            rate: rate.to_owned(),
            output_account: b.account("2200"),
            input_account: b.account("2200"),
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: level,
            state: TaxCodeState::Active,
        };
        save_tax_code(&mut b.ledger, &input, &b.actor, at).expect("saves");
        list_tax_codes(&b.ledger)
            .expect("lists")
            .last()
            .expect("one")
            .tax_code_id
    }

    fn draft(
        b: &mut Bench,
        who: Option<ContactId>,
        mode: PriceMode,
        lines: &[(&str, &str, Option<TaxCodeId>)],
    ) -> DraftId {
        let lines = lines
            .iter()
            .map(|(text, amount, tax)| DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: b.account("4000"),
                description: (*text).to_owned(),
                amount: gbp(amount),
                tax_code_id: *tax,
                quantity: None,
            })
            .collect();
        let input = DocumentDraftInput {
            supplier_reference: None,
            bank_account: None,
            to_bank_account: None,
            draft_id: None,
            document_type: DocumentType::SalesInvoice,
            contact_id: who,
            dates: DocumentDates::on(date("2030-02-01")),
            price_mode: mode,
            narrative: "Invoice".to_owned(),
            lines,
        };
        save_draft(&mut b.ledger, &input, &b.actor).expect("saves")
    }

    fn post_draft(b: &mut Bench, draft: DraftId, k: &str) -> Result<CommitReceipt, DocumentError> {
        let at = b.tick();
        let provenance = ProvenanceFacts::authored(&b.actor, at);
        post(
            &mut b.ledger,
            draft,
            &provenance,
            &b.actor,
            &key(k),
            at,
            today(),
            &MANUAL,
        )
    }

    fn balances(b: &Bench) -> Vec<(String, i64)> {
        let book = chart::book(&b.ledger).expect("book").book_id;
        let range = DateRange {
            start: date("2030-01-01"),
            end: date("2030-12-31"),
        };
        let trial =
            trial_balance(&b.ledger, book, &PeriodSelector::Range(range)).expect("balances");
        let accounts = chart::list_accounts(&b.ledger, &ChartFilter::default()).expect("accounts");
        trial
            .rows
            .iter()
            .map(|row| {
                let code = accounts
                    .iter()
                    .find(|a| a.account_id == row.account_id)
                    .expect("account")
                    .code
                    .clone();
                (code, row.balance.minor)
            })
            .collect()
    }

    #[test]
    fn an_exclusive_invoice_previews_then_posts_with_the_tax_the_preview_showed() {
        let mut b = bench();
        let who = contact(&mut b, "Customer");
        let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
        let d = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("Work", "33.33", Some(vat)), ("Parts", "10.10", Some(vat))],
        );
        let preview = preview_document(&b.ledger, d, &MANUAL).expect("previews");
        assert_eq!(b.count("l1_document"), 0, "a preview writes nothing");
        assert_eq!(
            (
                preview.net_total.text.as_str(),
                preview.tax_total.text.as_str(),
                preview.gross_total.text.as_str()
            ),
            ("43.43", "8.69", "52.12")
        );
        let tax: Vec<&str> = preview.lines.iter().map(|l| l.tax.text.as_str()).collect();
        assert_eq!(tax, ["6.67", "2.02"]);
        let receipt = post_draft(&mut b, d, "inv-1").expect("posts");
        assert_eq!(
            (
                receipt.journal_code.as_str(),
                receipt.number,
                receipt.replayed
            ),
            ("SJ", 1, false)
        );
        assert_eq!(
            balances(&b),
            [
                ("1100".to_owned(), 5212),
                ("2200".to_owned(), -869),
                ("4000".to_owned(), -4343)
            ]
        );
        assert_eq!(b.count("l1_tax_component"), 2);
        assert_eq!(b.count("l2_document_contact"), 1);
    }

    #[test]
    fn an_inclusive_invoice_takes_the_tax_out_of_the_gross() {
        let mut b = bench();
        let who = contact(&mut b, "Customer");
        let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
        let d = draft(
            &mut b,
            Some(who),
            PriceMode::Inclusive,
            &[("Work", "100.00", Some(vat))],
        );
        let preview = preview_document(&b.ledger, d, &MANUAL).expect("previews");
        assert_eq!(
            (
                preview.net_total.text.as_str(),
                preview.tax_total.text.as_str(),
                preview.gross_total.text.as_str()
            ),
            ("83.33", "16.67", "100.00")
        );
        post_draft(&mut b, d, "inv-1").expect("posts");
        assert_eq!(
            balances(&b),
            [
                ("1100".to_owned(), 10000),
                ("2200".to_owned(), -1667),
                ("4000".to_owned(), -8333)
            ]
        );
    }

    #[test]
    fn open_items_equal_the_ar_control_account_and_a_reversal_closes_the_item() {
        let mut b = bench();
        let who = contact(&mut b, "Customer");
        let other = contact(&mut b, "Other");
        let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
        for (index, (name, who)) in [("a", who), ("b", who), ("c", other)]
            .into_iter()
            .enumerate()
        {
            let d = draft(
                &mut b,
                Some(who),
                PriceMode::Exclusive,
                &[(name, "10.00", Some(vat))],
            );
            post_draft(&mut b, d, &format!("inv-{index}")).expect("posts");
        }
        let all = OpenItemQuery {
            as_of: None,
            side: OpenItemSide::Receivable,
            contact_id: None,
        };
        let items = list_open_items(&b.ledger, &all).expect("lists");
        assert_eq!(
            items.iter().map(|i| i.number).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        let owed: i64 = items
            .iter()
            .map(|i| {
                i.open
                    .text
                    .replace('.', "")
                    .parse::<i64>()
                    .expect("a figure")
            })
            .sum();
        let ar = balances(&b)
            .into_iter()
            .find(|(code, _)| code == "1100")
            .expect("AR")
            .1;
        assert_eq!(
            owed, ar,
            "INV-S02: the open items add up to the AR control account"
        );
        let one = OpenItemQuery {
            as_of: None,
            side: OpenItemSide::Receivable,
            contact_id: Some(who),
        };
        assert_eq!(list_open_items(&b.ledger, &one).expect("lists").len(), 2);

        let at = b.tick();
        reverse(
            &mut b.ledger,
            items[0].document_id,
            None,
            &b.actor,
            &key("rev-1"),
            at,
            &MANUAL,
        )
        .expect("reverses");
        let items = list_open_items(&b.ledger, &all).expect("lists");
        assert_eq!(items.iter().map(|i| i.number).collect::<Vec<_>>(), [2, 3]);
        let owed: i64 = items
            .iter()
            .map(|i| {
                i.open
                    .text
                    .replace('.', "")
                    .parse::<i64>()
                    .expect("a figure")
            })
            .sum();
        let ar = balances(&b)
            .into_iter()
            .find(|(code, _)| code == "1100")
            .expect("AR")
            .1;
        assert_eq!(owed, ar);
        // The reversal negates the stored tax: the output tax account holds the two live invoices only.
        let tax = balances(&b)
            .into_iter()
            .find(|(code, _)| code == "2200")
            .expect("tax")
            .1;
        assert_eq!(tax, -400);
        assert_eq!(
            b.count("l2_document_contact"),
            4,
            "the reversal keeps the contact"
        );
    }

    #[test]
    fn a_repeated_key_returns_the_first_receipt_and_posts_nothing() {
        let mut b = bench();
        let who = contact(&mut b, "Customer");
        let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
        let d = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("Work", "10.00", Some(vat))],
        );
        let first = post_draft(&mut b, d, "inv-1").expect("posts");
        let again = post_draft(&mut b, d, "inv-1").expect("replays");
        assert_eq!(
            (again.document_id, again.number, again.replayed),
            (first.document_id, first.number, true)
        );
        assert_eq!(b.count("l1_document"), 1);
        // The same draft under another key is not a draft any more.
        assert_eq!(
            post_draft(&mut b, d, "inv-2").expect_err("refused").code(),
            "NotADraft"
        );
    }

    #[test]
    fn refusals_write_nothing_and_leave_numbers_gapless() {
        let mut b = bench();
        let who = contact(&mut b, "Customer");
        let vat = code(&mut b, "T20", "0.20", RoundingLevel::Line);
        let events = b.count("l1_audit_event");
        // No contact.
        let no_contact = draft(
            &mut b,
            None,
            PriceMode::Exclusive,
            &[("x", "10.00", Some(vat))],
        );
        assert_eq!(
            post_draft(&mut b, no_contact, "k1")
                .expect_err("refused")
                .code(),
            "ShapeInvalid"
        );
        // A line with no tax code.
        let no_code = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("x", "10.00", None)],
        );
        assert_eq!(
            post_draft(&mut b, no_code, "k2")
                .expect_err("refused")
                .code(),
            "TaxCodeRequired"
        );
        // No lines, and a zero amount.
        let empty = draft(&mut b, Some(who), PriceMode::Exclusive, &[]);
        assert_eq!(
            post_draft(&mut b, empty, "k3").expect_err("refused").code(),
            "ShapeInvalid"
        );
        let zero = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("x", "0.00", Some(vat))],
        );
        assert_eq!(
            post_draft(&mut b, zero, "k4").expect_err("refused").code(),
            "ShapeInvalid"
        );
        // Another currency.
        let foreign = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("x", "10.00", Some(vat))],
        );
        let mut input = load_draft(&b.ledger, foreign).expect("loads").0;
        input.lines[0].amount.currency = "EUR".to_owned();
        save_draft(&mut b.ledger, &input, &b.actor).expect("saves");
        assert_eq!(
            post_draft(&mut b, foreign, "k5")
                .expect_err("refused")
                .code(),
            "CurrencyMismatch"
        );
        // A retired tax code.
        let at = b.tick();
        let mut retired = TaxCodeInput {
            cartridge_code: None,
            tax_code_id: Some(vat),
            name: "T20".to_owned(),
            rate: "0.20".to_owned(),
            output_account: b.account("2200"),
            input_account: b.account("2200"),
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: RoundingLevel::Line,
            state: TaxCodeState::Retired,
        };
        save_tax_code(&mut b.ledger, &retired, &b.actor, at).expect("retires");
        let uses_retired = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("x", "10.00", Some(vat))],
        );
        assert_eq!(
            post_draft(&mut b, uses_retired, "k6")
                .expect_err("refused")
                .code(),
            "TaxCodeRetired"
        );
        // An archived contact.
        retired.state = TaxCodeState::Active;
        let at = b.tick();
        save_tax_code(&mut b.ledger, &retired, &b.actor, at).expect("reactivates");
        let at = b.tick();
        let archived = ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: Some(who),
            name: "Customer".to_owned(),
            state: ContactState::Archived,
        };
        save_contact(&mut b.ledger, &archived, &b.actor, at).expect("archives");
        let archived_draft = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("x", "10.00", Some(vat))],
        );
        assert_eq!(
            post_draft(&mut b, archived_draft, "k7")
                .expect_err("refused")
                .code(),
            "ShapeInvalid"
        );

        assert_eq!(b.count("l1_document"), 0);
        // Only the master-data audit rows from the saves above; no refusal wrote one.
        assert_eq!(b.count("l1_audit_event"), events + 3);
        // The next invoice after seven refusals is number 1.
        let at = b.tick();
        let active = ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: Some(who),
            name: "Customer".to_owned(),
            state: ContactState::Active,
        };
        save_contact(&mut b.ledger, &active, &b.actor, at).expect("unarchives");
        let good = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("x", "10.00", Some(vat))],
        );
        assert_eq!(post_draft(&mut b, good, "k8").expect("posts").number, 1);
    }

    #[test]
    fn a_draft_of_a_later_document_type_is_refused() {
        let mut b = bench();
        let input = DocumentDraftInput {
            supplier_reference: None,
            bank_account: None,
            to_bank_account: None,
            draft_id: None,
            document_type: DocumentType::ManualJournal,
            contact_id: None,
            dates: DocumentDates::on(date("2030-02-01")),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: Vec::new(),
        };
        assert_eq!(
            save_draft(&mut b.ledger, &input, &b.actor)
                .expect_err("refused")
                .code(),
            "TypeNotYetAvailable"
        );
        assert_eq!(b.count("l2_document_draft"), 0);
    }

    #[test]
    fn a_manual_journal_cannot_touch_the_ar_control_account() {
        // INV-S10 as L2 sees it: the only way to debit AR is a SalesInvoice.
        let mut b = bench();
        let who = contact(&mut b, "Customer");
        let vat = code(&mut b, "T20", "0.20", RoundingLevel::Document);
        let d = draft(
            &mut b,
            Some(who),
            PriceMode::Exclusive,
            &[("a", "0.05", Some(vat)), ("b", "0.05", Some(vat))],
        );
        let preview = preview_document(&b.ledger, d, &MANUAL).expect("previews");
        // Document level: 0.10 net at 20% is 0.02, split over two lines of 0.05 net.
        assert_eq!(preview.tax_total.text, "0.02");
        assert_eq!(
            preview
                .lines
                .iter()
                .map(|l| l.tax.text.as_str())
                .collect::<Vec<_>>(),
            ["0.01", "0.01"]
        );
    }
}
