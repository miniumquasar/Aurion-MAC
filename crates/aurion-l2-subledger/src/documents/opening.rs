//! The opening balance builder (S12, D-61).
//!
//! An OpeningBalance document carries the balances of a book that starts part way through
//! its life: one line per account balance, debit or credit. It is built by L2 from what the
//! import supplies and committed by L1 into the journal OB. It generates no suspense or
//! balancing line: the lines must balance, or nothing is written.
//!
//! A line on an AR or AP control account is one open item: it names its contact and may
//! carry a reference and a due date. The three are stored per line in `l2_opening_line`.

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::{self, AccountFlag, AccountId, ChartFilter};
use aurion_l1_ledger::posting::{
    CommitReceipt, CommitRequest, CurrentDate, DocumentDates, DocumentIntent, DocumentType,
    IdempotencyKey, IntentHeader, IntentLine, LayerTag, PostingLine, ProvenanceFacts, UnitHandle,
    receipt_for_key, validate, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_money::{Money, MoneyText};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::invoice::money_text;
use super::types::ContactState;
use crate::DocumentError;
use crate::ids::ContactId;

/// Which side of the ledger an opening balance line stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BalanceSide {
    /// The account is debited.
    Debit,
    /// The account is credited.
    Credit,
}

/// One balance of an opening trial balance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpeningLineInput {
    /// The account.
    pub account_id: AccountId,
    /// Debit or credit.
    pub side: BalanceSide,
    /// The amount, positive, in the base currency.
    pub amount: MoneyText,
    /// The line's description.
    #[serde(default)]
    pub description: String,
    /// The contact of an AR or AP line; required there and refused elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<ContactId>,
    /// The reference of the open item (an invoice number, say), on an AR or AP line only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The due date of the open item, on an AR or AP line only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_date: Option<Date>,
}

/// An opening trial balance as a person or an import supplies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpeningBalanceInput {
    /// The accounting date: the day the book opens.
    pub date: Date,
    /// The narrative.
    #[serde(default)]
    pub narrative: String,
    /// The lines.
    pub lines: Vec<OpeningLineInput>,
}

/// What the builder worked out, nothing written yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltOpening {
    /// The intent L1 validates and commits.
    pub intent: DocumentIntent,
    /// Per open-item line: its index, contact, reference and due date.
    pub open_lines: Vec<OpeningOpenLine>,
    /// The sum of the debits.
    pub debit_total: MoneyText,
    /// The sum of the credits.
    pub credit_total: MoneyText,
}

/// The facts stored for one AR or AP line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningOpenLine {
    /// The line within the document, from 0.
    pub line_index: i64,
    /// The contact.
    pub contact_id: ContactId,
    /// The reference.
    pub reference: Option<String>,
    /// The due date.
    pub due_date: Option<Date>,
}

fn raw_id(id: impl std::fmt::Display) -> Result<i64, LedgerError> {
    id.to_string().parse().map_err(|_| LedgerError::ShapeInvalid)
}

/// The sums of an opening trial balance, each side as text in the base currency. Nothing is
/// written and nothing is refused for a difference: a preview shows an unbalanced file.
///
/// Errors: `ShapeInvalid` for an amount that is not positive; `CurrencyMismatch` for an
/// amount outside the base currency.
pub fn opening_totals(
    ledger: &(impl LedgerRead + ?Sized),
    input: &OpeningBalanceInput,
) -> Result<(MoneyText, MoneyText), DocumentError> {
    let base = chart::book(ledger)?.base_currency;
    let (mut debit, mut credit): (i64, i64) = (0, 0);
    for line in &input.lines {
        if line.amount.currency != base.alpha3() {
            return Err(DocumentError::CurrencyMismatch);
        }
        let amount = aurion_money::parse(&line.amount)?.minor;
        if amount <= 0 {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let side = match line.side {
            BalanceSide::Debit => &mut debit,
            BalanceSide::Credit => &mut credit,
        };
        *side = side.checked_add(amount).ok_or(LedgerError::ShapeInvalid)?;
    }
    Ok((
        money_text(Money {
            minor: debit,
            currency: base,
        }),
        money_text(Money {
            minor: credit,
            currency: base,
        }),
    ))
}

/// Builds the intent of an opening trial balance. Nothing is written.
///
/// Errors: `ShapeInvalid` for no lines, an amount that is not positive, an unknown account,
/// an AR or AP line with no Active contact, or a contact, reference or due date on any other
/// line; `CurrencyMismatch` for an amount outside the base currency; `Unbalanced` when the
/// debits and credits differ.
pub fn build_opening(
    ledger: &(impl LedgerRead + ?Sized),
    input: &OpeningBalanceInput,
) -> Result<BuiltOpening, DocumentError> {
    if input.lines.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let book = chart::book(ledger)?;
    let base = book.base_currency;
    let accounts = chart::list_accounts(ledger, &ChartFilter::default())?;
    let mut lines = Vec::new();
    let mut open_lines = Vec::new();
    let (mut debit, mut credit): (i64, i64) = (0, 0);
    for (index, line) in input.lines.iter().enumerate() {
        if line.amount.currency != base.alpha3() {
            return Err(DocumentError::CurrencyMismatch);
        }
        let amount = aurion_money::parse(&line.amount)?.minor;
        if amount <= 0 {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let account = accounts
            .iter()
            .find(|account| account.account_id == line.account_id)
            .ok_or(LedgerError::ShapeInvalid)?;
        let controlled = account.flags.contains(&AccountFlag::ControlAr)
            || account.flags.contains(&AccountFlag::ControlAp);
        if controlled {
            let contact = line.contact_id.ok_or(LedgerError::ShapeInvalid)?;
            let state: Option<String> = ledger
                .read_sql()
                .query_row(
                    "SELECT state FROM l2_contact_version WHERE contact_id = ?1 \
                     ORDER BY version DESC LIMIT 1",
                    [contact.raw()],
                    |row| row.get(0),
                )
                .optional()?;
            if state.as_deref().and_then(ContactState::from_stored) != Some(ContactState::Active) {
                return Err(LedgerError::ShapeInvalid.into());
            }
            if line.reference.as_deref() == Some("") {
                return Err(LedgerError::ShapeInvalid.into());
            }
            open_lines.push(OpeningOpenLine {
                line_index: i64::try_from(index).map_err(|_| LedgerError::ShapeInvalid)?,
                contact_id: contact,
                reference: line.reference.clone(),
                due_date: line.due_date,
            });
        } else if line.contact_id.is_some() || line.reference.is_some() || line.due_date.is_some()
        {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let signed = match line.side {
            BalanceSide::Debit => {
                debit = debit.checked_add(amount).ok_or(LedgerError::ShapeInvalid)?;
                amount
            }
            BalanceSide::Credit => {
                credit = credit.checked_add(amount).ok_or(LedgerError::ShapeInvalid)?;
                -amount
            }
        };
        lines.push(IntentLine {
            account_id: line.account_id,
            amount_minor: signed,
            narrative: (!line.description.is_empty()).then(|| line.description.clone()),
            tracking: Vec::new(),
        });
    }
    if debit != credit {
        return Err(LedgerError::Unbalanced.into());
    }
    let postings = lines
        .iter()
        .map(|line| PostingLine {
            account_id: line.account_id,
            amount_minor: line.amount_minor,
        })
        .collect();
    let intent = DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::OpeningBalance,
            book_id: book.book_id,
            dates: DocumentDates {
                document_date: Some(input.date),
                ..DocumentDates::on(input.date)
            },
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: input.narrative.clone(),
        },
        lines,
        postings,
        tax_components: Vec::new(),
        fx: None,
    };
    Ok(BuiltOpening {
        intent,
        open_lines,
        debit_total: money_text(Money {
            minor: debit,
            currency: base,
        }),
        credit_total: money_text(Money {
            minor: credit,
            currency: base,
        }),
    })
}

/// Whether the book holds an opening balance that no reversal has cancelled. A book has
/// one live opening at most (AC13): a second one, under any key, is refused.
pub fn has_live_opening(ledger: &(impl LedgerRead + ?Sized)) -> Result<bool, DocumentError> {
    let book = chart::book(ledger)?;
    let live: i64 = ledger.read_sql().query_row(
        "SELECT COUNT(*) FROM l1_document AS opening \
         WHERE opening.book_id = ?1 AND opening.document_type = 'opening_balance' \
           AND opening.reversal = 0 \
           AND NOT EXISTS (SELECT 1 FROM l1_document AS reversal \
                           WHERE reversal.reverses_document_id = opening.document_id)",
        [raw_id(book.book_id)?],
        |row| row.get(0),
    )?;
    Ok(live > 0)
}

/// How many documents of the book, opening balances aside, are dated before `date`: an
/// opening at that date would sit after them, so the screen warns before Post (AC13).
pub fn documents_dated_before(ledger: &(impl LedgerRead + ?Sized), date: Date) -> Result<u64, DocumentError> {
    let book = chart::book(ledger)?;
    let earlier: i64 = ledger.read_sql().query_row(
        "SELECT COUNT(*) FROM l1_document \
         WHERE book_id = ?1 AND date < ?2 AND document_type <> 'opening_balance'",
        rusqlite::params![raw_id(book.book_id)?, date.to_string()],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(earlier).unwrap_or(0))
}

/// Posts an opening trial balance inside the caller's unit: builds, validates and commits
/// the document in journal OB, then stores the open-item facts of its AR and AP lines. A
/// repeated key returns the first receipt; a new key while a live opening exists is
/// refused with `OpeningAlreadyPosted`.
pub fn post_opening_in(
    unit: &mut UnitHandle<'_, '_>,
    input: &OpeningBalanceInput,
    provenance: &ProvenanceFacts,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    current_date: CurrentDate,
) -> Result<CommitReceipt, DocumentError> {
    if let Some(receipt) = receipt_for_key(unit, key)? {
        return Ok(receipt);
    }
    if has_live_opening(unit)? {
        return Err(DocumentError::OpeningAlreadyPosted);
    }
    let built = build_opening(unit, input)?;
    let validated = validate(unit, built.intent, current_date)?;
    let request = CommitRequest {
        intent: validated,
        provenance: provenance.clone(),
    };
    let receipt = unit.commit(&request, key, utc)?;
    let document = raw_id(receipt.document_id)?;
    for line in &built.open_lines {
        unit.sql().execute(
            "INSERT INTO l2_opening_line (document_id, line_index, contact_id, reference, due_date) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                document,
                line.line_index,
                line.contact_id.raw(),
                line.reference,
                line.due_date.map(|date| date.to_string()),
            ],
        )?;
    }
    Ok(receipt)
}

/// [`post_opening_in`] in a unit of its own.
pub fn post_opening(
    ledger: &mut LedgerConnection,
    input: &OpeningBalanceInput,
    provenance: &ProvenanceFacts,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    current_date: CurrentDate,
) -> Result<CommitReceipt, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        post_opening_in(unit, input, provenance, key, utc, current_date)
    })
}
