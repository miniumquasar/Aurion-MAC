//! L1 `journal`: the books of prime entry, the manual-journal draft, the
//! ManualJournal intent and its reversal (D-42).
//!
//! A ManualJournal posts to journal GJ. Tax determination does not run for
//! it. A draft is updatable until it is posted; saving a draft writes no
//! audit row.

use aurion_money::{MoneyError, MoneyText};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::audit::HumanActor;
use crate::chart::{self, AccountId};
use crate::ids::opaque_id;
use crate::posting::{
    self, BookId, CommitReceipt, CurrentDate, DocumentDates, DocumentId, DocumentIntent,
    DocumentType, IdempotencyKey, IntentHeader, IntentLine, PostingLine, ProvenanceFacts,
    ReversalRequest, UnitHandle,
};
use crate::{Date, LedgerConnection, LedgerError, UtcTimestamp};

opaque_id!(
    /// The id of a journal, a book of prime entry.
    JournalId
);

opaque_id!(
    /// The id of a manual-journal draft row.
    ManualJournalDraftId
);

/// The code of the general journal, which `create_book` seeds.
pub const GENERAL_JOURNAL: &str = "GJ";

/// The code of the journal that SalesInvoice documents are numbered in (S04).
pub const SALES_JOURNAL: &str = "SJ";

/// The code of the journal that PurchaseBill documents are numbered in (S05).
pub const PURCHASE_JOURNAL: &str = "PJ";

/// The start of the code of a bank account's journal, `BK-<account code>` (S06).
pub const BANK_JOURNAL_PREFIX: &str = "BK-";

/// The code of the journal that numbers year-end closes (S08).
pub const CLOSING_JOURNAL: &str = "CL";

/// The code of the journal that numbers opening balances (S12).
pub const OPENING_JOURNAL: &str = "OB";

/// One line of a manual journal. The amount is signed text in the book's
/// base currency: positive is debit, negative is credit (D-39).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineInput {
    /// The account the line posts to.
    pub account_id: AccountId,
    /// The signed amount.
    #[serde(with = "money_text_form")]
    pub amount: MoneyText,
    /// The line's narrative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narrative: Option<String>,
}

/// `MoneyText` crosses serde in its own form, `{"text":...,"currency":...}`,
/// and here with nothing else: an amount that carries an unknown field is
/// not read as one with the field dropped.
mod money_text_form {
    use aurion_money::MoneyText;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Form {
        text: String,
        currency: String,
    }

    pub(super) fn serialize<S: Serializer>(
        value: &MoneyText,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<MoneyText, D::Error> {
        let form = Form::deserialize(deserializer)?;
        Ok(MoneyText {
            text: form.text,
            currency: form.currency,
        })
    }
}

/// A manual journal as typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualJournalInput {
    /// The book.
    pub book_id: BookId,
    /// The dates; the accounting date at S01.
    pub dates: DocumentDates,
    /// Whether the journal belongs to the adjustment period.
    pub adjustment: bool,
    /// The lines.
    pub lines: Vec<LineInput>,
    /// The journal's narrative.
    pub narrative: String,
}

/// An unposted draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualJournalDraftView {
    /// The draft's id.
    pub draft_id: ManualJournalDraftId,
    /// The journal as last saved.
    pub input: ManualJournalInput,
}

/// A draft row that does not hold a journal input: the file is not one
/// this kernel wrote.
fn corrupt_draft() -> LedgerError {
    LedgerError::StorageFailed("l1_manual_journal_draft holds an unreadable input".to_owned())
}

/// `l1.journal.save_manual_journal_draft`: inserts one draft row, or
/// updates the row `draft_id` names. A draft need not balance. The save
/// writes no audit row.
///
/// Errors: `NotADraft` when the draft is posted; `NotFound` for an unknown
/// draft id or book. The draft is unchanged on an error.
pub fn save_manual_journal_draft(
    ledger: &mut LedgerConnection,
    input: &ManualJournalInput,
    draft_id: Option<ManualJournalDraftId>,
    actor: &HumanActor,
) -> Result<ManualJournalDraftId, LedgerError> {
    // The actor is not recorded: a draft save writes no audit row. The
    // parameter makes the caller prove that a human is acting.
    let _ = actor;
    let text = serde_json::to_string(input)
        .map_err(|error| LedgerError::StorageFailed(error.to_string()))?;
    ledger.unit(|unit| {
        let connection = unit.connection;
        let Some(draft_id) = draft_id else {
            return insert_draft(connection, input.book_id, &text);
        };
        check_book(connection, input.book_id)?;
        let posted: Option<Option<i64>> = connection
            .query_row(
                "SELECT posted_document_id FROM l1_manual_journal_draft \
                 WHERE draft_id = ?1 AND book_id = ?2",
                params![draft_id.0, input.book_id.0],
                |row| row.get(0),
            )
            .optional()?;
        match posted {
            None => Err(LedgerError::NotFound),
            Some(Some(_)) => Err(LedgerError::NotADraft),
            Some(None) => {
                connection.execute(
                    "UPDATE l1_manual_journal_draft SET input = ?1 WHERE draft_id = ?2",
                    params![text, draft_id.0],
                )?;
                Ok(draft_id)
            }
        }
    })
}

/// The book check of a draft save: `NotFound` for an unknown book.
fn check_book(connection: &Connection, book_id: BookId) -> Result<(), LedgerError> {
    chart::book_in(connection)?
        .filter(|book| book.book_id == book_id)
        .map(|_| ())
        .ok_or(LedgerError::NotFound)
}

/// The book check and the INSERT of a new draft row.
fn insert_draft(
    connection: &Connection,
    book_id: BookId,
    text: &str,
) -> Result<ManualJournalDraftId, LedgerError> {
    check_book(connection, book_id)?;
    connection.execute(
        "INSERT INTO l1_manual_journal_draft (book_id, input) VALUES (?1, ?2)",
        params![book_id.0, text],
    )?;
    Ok(ManualJournalDraftId(connection.last_insert_rowid()))
}

/// A new manual-journal draft inside an open unit, so a higher layer's row commits with it or
/// not at all. The unit holds the acting human; like any draft save it writes no audit row.
///
/// Errors: `NotFound` for an unknown book. Nothing is written on an error.
pub fn insert_manual_journal_draft_in(
    unit: &UnitHandle<'_, '_>,
    input: &ManualJournalInput,
) -> Result<ManualJournalDraftId, LedgerError> {
    let text = serde_json::to_string(input)
        .map_err(|error| LedgerError::StorageFailed(error.to_string()))?;
    insert_draft(unit.sql(), input.book_id, &text)
}

/// `l1.journal.post_manual_journal_draft` (D-183): loads the draft, runs
/// `build_manual_journal`, `validate` and `commit` with provenance origin
/// human, decision authored, `approved_by` the actor's user and
/// `approved_at` the injected `utc`, and marks the draft posted in the
/// commit's transaction. A repeated idempotency key returns the first
/// receipt with `replayed` set and writes nothing.
///
/// Errors: `NotADraft` when the draft is posted; `NotFound` for an unknown
/// draft; the errors of `build_manual_journal`, `validate` and `commit`.
/// The draft is unchanged and nothing is posted on an error.
pub fn post_manual_journal_draft(
    ledger: &mut LedgerConnection,
    draft_id: ManualJournalDraftId,
    current_date: CurrentDate,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<CommitReceipt, LedgerError> {
    ledger.unit(|unit| {
        // The key is looked up before the draft: the second send of an
        // entry form finds its draft posted, and must still get the first
        // receipt (INV-L14).
        if let Some(receipt) = posting::replayed(unit.connection, key)? {
            return Ok(receipt);
        }
        let found: Option<(String, Option<i64>)> = unit
            .connection
            .query_row(
                "SELECT input, posted_document_id FROM l1_manual_journal_draft \
                 WHERE draft_id = ?1",
                [draft_id.0],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (text, posted) = found.ok_or(LedgerError::NotFound)?;
        if posted.is_some() {
            return Err(LedgerError::NotADraft);
        }
        let input: ManualJournalInput = serde_json::from_str(&text).map_err(|_| corrupt_draft())?;

        let intent = build_in(unit.connection, &input)?;
        let validated = posting::validate_in(unit.connection, intent, current_date)?;
        let provenance = ProvenanceFacts::authored(actor, utc);
        let receipt = posting::commit_in(unit, &validated, &provenance, actor, key, utc)?;
        unit.connection.execute(
            "UPDATE l1_manual_journal_draft SET posted_document_id = ?1 WHERE draft_id = ?2",
            params![receipt.document_id.0, draft_id.0],
        )?;
        Ok(receipt)
    })
}

/// `l1.journal.list_manual_journal_drafts`: the book's unposted drafts, in
/// id order.
pub fn list_manual_journal_drafts(
    ledger: &LedgerConnection,
    book_id: BookId,
) -> Result<Vec<ManualJournalDraftView>, LedgerError> {
    let mut statement = ledger.connection.prepare(
        "SELECT draft_id, input FROM l1_manual_journal_draft \
         WHERE book_id = ?1 AND posted_document_id IS NULL ORDER BY draft_id",
    )?;
    let rows = statement.query_map([book_id.0], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut drafts = Vec::new();
    for row in rows {
        let (draft_id, text) = row?;
        drafts.push(ManualJournalDraftView {
            draft_id: ManualJournalDraftId(draft_id),
            input: serde_json::from_str(&text).map_err(|_| corrupt_draft())?,
        });
    }
    Ok(drafts)
}

/// One unposted draft of the book by its id, or none. It reads one row by its key, so a post
/// costs the same in a book of a hundred thousand journals as in a new one (F3).
pub fn unposted_manual_journal_draft(
    ledger: &LedgerConnection,
    book_id: BookId,
    draft_id: ManualJournalDraftId,
) -> Result<Option<ManualJournalDraftView>, LedgerError> {
    let text = ledger
        .connection
        .query_row(
            "SELECT input FROM l1_manual_journal_draft \
             WHERE draft_id = ?1 AND book_id = ?2 AND posted_document_id IS NULL",
            [draft_id.0, book_id.0],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    text.map(|text| {
        Ok(ManualJournalDraftView {
            draft_id,
            input: serde_json::from_str(&text).map_err(|_| corrupt_draft())?,
        })
    })
    .transpose()
}

/// `build_manual_journal` on a connection inside or outside a transaction.
fn build_in(
    connection: &Connection,
    input: &ManualJournalInput,
) -> Result<DocumentIntent, LedgerError> {
    let book = chart::book_in(connection)?
        .filter(|book| book.book_id == input.book_id)
        .ok_or(LedgerError::NotFound)?;
    if input.lines.is_empty() {
        return Err(LedgerError::ShapeInvalid);
    }
    let mut lines = Vec::with_capacity(input.lines.len());
    // Taken in 128 bits, so that no order of the lines overflows on the
    // way to a sum that fits.
    let mut sum: i128 = 0;
    for line in &input.lines {
        let money = aurion_money::parse(&line.amount)?;
        if money.currency != book.base_currency {
            return Err(LedgerError::Money(MoneyError::CurrencyMismatch));
        }
        posting::check_amount(money.minor)?;
        sum += i128::from(money.minor);
        lines.push(IntentLine {
            account_id: line.account_id,
            amount_minor: money.minor,
            narrative: line.narrative.clone(),
            tracking: Vec::new(),
        });
    }
    if sum != 0 {
        return Err(LedgerError::Unbalanced);
    }
    // A manual journal has no tax and no subledger: each line is a posting.
    let postings = lines
        .iter()
        .map(|line| PostingLine {
            account_id: line.account_id,
            amount_minor: line.amount_minor,
        })
        .collect();
    Ok(DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::ManualJournal,
            book_id: input.book_id,
            dates: input.dates,
            adjustment: input.adjustment,
            reversal: false,
            reverses_document_id: None,
            narrative: input.narrative.clone(),
        },
        lines,
        postings,
        tax_components: Vec::new(),
        fx: None,
    })
}

/// `l1.journal.build_manual_journal`: the intent of a manual journal
/// (pipeline step 1 of D-54): one posting per line, no tax.
///
/// Errors: `ShapeInvalid` for a journal with no lines; `Unbalanced` when
/// the amounts do not sum to zero; the errors of `l1.money.parse` for an
/// amount, `CurrencyMismatch` for an amount in another currency than the
/// book's and `Overflow` for a sum outside the range; `NotFound` for an
/// unknown book. No intent on an error.
pub fn build_manual_journal(
    ledger: &LedgerConnection,
    input: &ManualJournalInput,
) -> Result<DocumentIntent, LedgerError> {
    build_in(&ledger.connection, input)
}

/// `l1.journal.reverse_manual_journal`: reverses a posted manual journal
/// through `l1.posting.commit_reversal`, with provenance origin human,
/// decision authored, approved by the actor at the injected `utc` (D-182).
/// The reversal is dated `date`, or the original's date when none is given.
///
/// Errors: `NotAManualJournal`; `NotFound` for an unknown document; the
/// errors of `commit_reversal`. Nothing is written on an error.
pub fn reverse_manual_journal(
    ledger: &mut LedgerConnection,
    document_id: DocumentId,
    date: Option<Date>,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<CommitReceipt, LedgerError> {
    ledger.unit(|unit| {
        if let Some(receipt) = posting::replayed(unit.connection, key)? {
            return Ok(receipt);
        }
        let original =
            posting::load_document(unit.connection, document_id)?.ok_or(LedgerError::NotFound)?;
        // L1 `journal` builds the reversal of a manual journal and of no
        // other type; a type that enters later is refused here until the
        // layer that builds its intent reverses it.
        match original.view.intent.header.document_type {
            DocumentType::ManualJournal => {}
            // A sales invoice is reversed by L2 `documents`, which builds its
            // intent; this function reverses manual journals only.
            DocumentType::SalesInvoice
            | DocumentType::PurchaseBill
            | DocumentType::SalesCreditNote
            | DocumentType::PurchaseCreditNote
            | DocumentType::CustomerReceipt
            | DocumentType::SupplierPayment
            | DocumentType::BankSpend
            | DocumentType::BankReceive
            | DocumentType::BankTransfer
            | DocumentType::TaxRelease
            | DocumentType::OpeningBalance
            | DocumentType::FxRealisation
            | DocumentType::Revaluation
            | DocumentType::Elimination
            | DocumentType::YearEndClose => {
                return Err(LedgerError::NotAManualJournal);
            }
        }
        let request = ReversalRequest {
            document_id,
            date,
            provenance: ProvenanceFacts::authored(actor, utc),
        };
        posting::commit_reversal_in(unit, &request, actor, key, utc)
    })
}

/// How document numbers are assigned (D-131). Numbers are gapless per
/// journal and never reused under either scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberingScheme {
    /// One running number per journal. The default.
    Continuous,
    /// The number restarts per fiscal year with the year as prefix (S12): `2030-1`, `2030-2`,
    /// `2031-1`. The journal still keeps its own gapless running number beside it.
    PerFiscalYear,
}

impl NumberingScheme {
    fn as_text(self) -> &'static str {
        match self {
            NumberingScheme::Continuous => "continuous",
            NumberingScheme::PerFiscalYear => "per_fiscal_year",
        }
    }
}

/// `l1.journal.set_numbering_scheme`: records the numbering scheme of the
/// book from `valid_from`. It is called only by `l3.rate_tables.pin_pack_set`
/// inside its unit, covered by that unit's `PACK_PINNED` row, so it writes no
/// audit row of its own. L1 reads no pack: the scheme arrives as a value.
///
/// Both schemes are accepted. A scheme applies to the documents posted after it is set.
pub fn set_numbering_scheme(
    connection: &Connection,
    book: BookId,
    scheme: NumberingScheme,
    valid_from: Date,
) -> Result<(), LedgerError> {
    connection.execute(
        "INSERT INTO l1_numbering_scheme_version (book_id, scheme, valid_from) VALUES (?1, ?2, ?3)",
        params![book.0, scheme.as_text(), valid_from.to_string()],
    )?;
    Ok(())
}

/// The numbering scheme in force for the book: the latest version, or
/// `Continuous` when none was ever set.
pub fn numbering_scheme(
    connection: &Connection,
    book: BookId,
) -> Result<NumberingScheme, LedgerError> {
    let text: Option<String> = connection
        .query_row(
            "SELECT scheme FROM l1_numbering_scheme_version WHERE book_id = ?1 \
             ORDER BY scheme_version_id DESC LIMIT 1",
            [book.0],
            |row| row.get(0),
        )
        .optional()?;
    match text.as_deref() {
        None | Some("continuous") => Ok(NumberingScheme::Continuous),
        Some("per_fiscal_year") => Ok(NumberingScheme::PerFiscalYear),
        Some(_) => Err(LedgerError::StorageFailed(
            "an l1_ journal table holds an unreadable numbering scheme".to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests;
