//! Sealed ledger (v1): a posted sales invoice or sales credit note written as a sealed file for its
//! buyer, a sealed file from a seller received as a purchase draft, and a buyer's acknowledgement
//! of a seal. The seal is the SHA-256 of the document's canonical JSON, so a file changed after it
//! was sealed does not open. Nothing here posts: a received file becomes a draft that a person
//! previews and posts. A seal, a receipt and an acknowledgement are each a row; none is edited.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read, Write};

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, detached_sha256};
use aurion_l1_ledger::chart::{AccountFlag, AccountId, Book, ChartFilter, book, list_accounts};
use aurion_l1_ledger::posting::{
    DocumentDates, DocumentFilter, DocumentType, DocumentView, LayerTag, TaxRole, UnitHandle,
    list_documents, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::{
    ContactState, DocumentDraftInput, DraftLine, PriceMode, TaxCodeState, document_contact,
    list_contacts, list_document_drafts, list_tax_codes, money_text, save_draft_in,
};
use aurion_l2_subledger::ids::{ContactId, TaxCodeId};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{Money, MoneyError, MoneyText};
use rusqlite::{OptionalExtension, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ts_rs::TS;

use super::budgets::money;
use super::forecast::shape;
use super::journal_audit::{name_of, reference, user_names};
use crate::proposal::{ProposalError, add, digest_of, refused};

/// The format a sealed document names.
const DOCUMENT_FORMAT: &str = "aurion-sealed-document/1";
/// The format an acknowledgement names.
const ACKNOWLEDGEMENT_FORMAT: &str = "aurion-seal-acknowledgement/1";
/// The largest file read, in bytes.
const MAX_FILE: u64 = 1 << 20;

/// Which file `export_sealed` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SealedFile {
    /// A sealed sales document, for its buyer; `id` is the posted document.
    Document,
    /// The acknowledgement of a sealed file received, for its seller; `id` is its SHA-256.
    Acknowledgement,
}

/// What a sealed document is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SealedKind {
    /// A sales invoice; the buyer receives it as a purchase bill.
    Invoice,
    /// A sales credit note; the buyer receives it as a purchase credit note.
    CreditNote,
}

/// One line of a sealed document, its figures as printed: positive for a usual line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SealedLine {
    /// The name of the seller's account.
    pub account: String,
    /// The line's narrative, or empty.
    pub description: String,
    /// Net plus tax.
    pub gross: String,
    /// Net of tax.
    pub net: String,
    /// The tax charged; reverse charge is none.
    pub tax: String,
}

/// A sales document as it is sealed. Its canonical JSON has the keys in byte order and no
/// whitespace; every figure is text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SealedDocument {
    /// The buyer's name.
    pub buyer: String,
    /// The currency of every figure.
    pub currency: String,
    /// The accounting date.
    pub date: String,
    /// The date printed on the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub document_date: Option<String>,
    /// The payment due date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub due_date: Option<String>,
    /// `aurion-sealed-document/1`.
    pub format: String,
    /// The gross total.
    pub gross_total: String,
    /// Invoice or credit note.
    pub kind: SealedKind,
    /// The lines.
    pub lines: Vec<SealedLine>,
    /// The document's narrative.
    pub narrative: String,
    /// The net total.
    pub net_total: String,
    /// The seller's reference, as `SJ-12`.
    pub reference: String,
    /// The seller's name.
    pub seller: String,
    /// The delivery or performance date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub supply_date: Option<String>,
    /// The tax total.
    pub tax_total: String,
}

/// `sealed_ledger`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SealedLedgerArgs {}

/// `export_sealed`: writes a sealed document or an acknowledgement to a new file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ExportSealedArgs {
    /// Which file.
    pub file: SealedFile,
    /// The posted document, decimal text, or the SHA-256 of a file received.
    pub id: String,
    /// A path that does not exist yet.
    pub save_to: String,
}

/// `receive_sealed`: reads a sealed file and makes a purchase draft of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReceiveSealedArgs {
    /// The sealed file.
    pub path: String,
    /// The supplier, an Active contact, decimal text.
    pub contact_id: String,
    /// The account every line is coded to: active and not a control account, decimal text.
    pub account_id: String,
    /// The tax code of every line, Active, decimal text.
    pub tax_code_id: String,
}

/// `acknowledge_sealed`: reads a buyer's acknowledgement of a seal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AcknowledgeSealedArgs {
    /// The acknowledgement file.
    pub path: String,
}

/// A posted sales document that can be sealed, as it would be sealed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SealableDocument {
    /// The posted document, decimal text.
    pub document_id: String,
    /// What the seal would hold.
    pub document: SealedDocument,
}

/// A buyer's acknowledgement of a seal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SealAcknowledgement {
    /// The buyer, as the acknowledgement names it.
    pub buyer: String,
    /// When the buyer received the sealed file.
    pub received_at: String,
    /// Who read the acknowledgement in.
    pub imported_by: String,
    /// When it was read in.
    pub imported_at: String,
}

/// A sales document sealed and sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SealRecord {
    /// The posted document, decimal text.
    pub document_id: String,
    /// The seal.
    pub sha256: String,
    /// What was sealed.
    pub document: SealedDocument,
    /// Who sealed it.
    pub sealed_by: String,
    /// When.
    pub sealed_at: String,
    /// The buyer's acknowledgement, when read in.
    pub acknowledgement: Option<SealAcknowledgement>,
}

/// A sealed file received, and the draft made of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReceiptRecord {
    /// The seal.
    pub sha256: String,
    /// What the seller sealed.
    pub document: SealedDocument,
    /// The purchase draft, decimal text.
    pub draft_id: String,
    /// Whether a person has posted the draft.
    pub draft_posted: bool,
    /// Who received it.
    pub received_by: String,
    /// When.
    pub received_at: String,
}

/// The answer of every sealed ledger command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SealedLedgerView {
    /// The book's entity, the seller of what it seals.
    pub entity_name: String,
    /// The posted sales documents not yet sealed, newest first.
    pub sealable: Vec<SealableDocument>,
    /// The documents sealed, newest first.
    pub sealed: Vec<SealRecord>,
    /// The sealed files received, newest first.
    pub received: Vec<ReceiptRecord>,
}

/// The envelope of a sealed file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    document: Value,
    sha256: String,
}

/// An acknowledgement file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcknowledgementFile {
    acknowledges: String,
    buyer: String,
    format: String,
    received_at: String,
}

pub(super) fn code(text: &str) -> CommandError {
    CommandError::Other(text.to_owned())
}

pub(super) fn kernel(error: impl Into<ProposalError>) -> CommandError {
    refused(error.into())
}

/// The SHA-256 of `text` in lower-case hex: the trail tool's, as `export_audit_trail` takes it.
fn sha256_of(text: &str) -> String {
    detached_sha256(text, "").chars().take(64).collect()
}

/// A printed line's net, tax and gross from its posted amount (a credit for an invoice) and the
/// tax of its components. Reverse charge changes no amount owed, as in the gross of `tax_module`.
fn printed_line(
    credit_note: bool,
    line: Money,
    taxes: &[(TaxRole, Money)],
) -> Result<[Money; 3], MoneyError> {
    let zero = Money {
        minor: 0,
        currency: line.currency,
    };
    let mut charged = zero;
    for (role, tax) in taxes {
        if !matches!(role, TaxRole::ReverseChargeOutput | TaxRole::ReverseChargeInput) {
            charged = aurion_money::add(charged, *tax)?;
        }
    }
    let (net, tax) = if credit_note {
        (line, aurion_money::sub(zero, charged)?)
    } else {
        (aurion_money::sub(zero, line)?, charged)
    };
    Ok([net, tax, aurion_money::add(net, tax)?])
}

/// A posted sales document as it is sealed: each line printed from its posted amount and tax
/// components, the totals summed from the lines.
fn document_of(
    view: &DocumentView,
    seller: &Book,
    buyer: &str,
    accounts: &BTreeMap<AccountId, String>,
) -> Result<SealedDocument, ProposalError> {
    let header = &view.intent.header;
    let credit_note = header.document_type == DocumentType::SalesCreditNote;
    let currency = seller.base_currency;
    let at = |minor| Money { minor, currency };
    let (mut net_total, mut tax_total, mut gross_total) = (at(0), at(0), at(0));
    let mut lines = Vec::new();
    for (index, line) in view.intent.lines.iter().enumerate() {
        let taxes: Vec<(TaxRole, Money)> = view
            .intent
            .tax_components
            .iter()
            .filter(|entry| usize::try_from(entry.line_index).ok() == Some(index))
            .map(|entry| (entry.component.role, at(entry.component.tax_minor)))
            .collect();
        let [net, tax, gross] =
            printed_line(credit_note, at(line.amount_minor), &taxes).map_err(money)?;
        net_total = aurion_money::add(net_total, net).map_err(money)?;
        tax_total = aurion_money::add(tax_total, tax).map_err(money)?;
        gross_total = aurion_money::add(gross_total, gross).map_err(money)?;
        lines.push(SealedLine {
            account: accounts.get(&line.account_id).cloned().unwrap_or_default(),
            description: line.narrative.clone().unwrap_or_default(),
            gross: money_text(gross).text,
            net: money_text(net).text,
            tax: money_text(tax).text,
        });
    }
    let dates = header.dates;
    let text = |date: Option<Date>| date.map(|date| date.to_string());
    Ok(SealedDocument {
        buyer: buyer.to_owned(),
        currency: currency.alpha3().to_owned(),
        date: dates.date.to_string(),
        document_date: text(dates.document_date),
        due_date: text(dates.due_date),
        format: DOCUMENT_FORMAT.to_owned(),
        gross_total: money_text(gross_total).text,
        kind: if credit_note {
            SealedKind::CreditNote
        } else {
            SealedKind::Invoice
        },
        lines,
        narrative: header.narrative.clone(),
        net_total: money_text(net_total).text,
        reference: reference(view),
        seller: seller.entity_name.clone(),
        supply_date: text(dates.supply_date),
        tax_total: money_text(tax_total).text,
    })
}

/// The canonical JSON of a document (keys in byte order, no whitespace) and its SHA-256.
pub(super) fn canonical_of<T: Serialize>(document: &T) -> Result<(String, String), ProposalError> {
    let value = serde_json::to_value(document).map_err(shape)?;
    let canonical = serde_json::to_string(&value).map_err(shape)?;
    let sha256 = sha256_of(&canonical);
    Ok((canonical, sha256))
}

/// The text of a sealed file.
pub(super) fn sealed_text(canonical: &str, sha256: &str) -> String {
    format!("{{\"document\":{canonical},\"sha256\":\"{sha256}\"}}\n")
}

/// A sealed file of any document opened: the document, its canonical JSON and its SHA-256. The
/// document read is written again canonically, so layout and a null optional field do not matter
/// and any other change does.
///
/// # Errors
/// `ShapeInvalid` for a file that is not a sealed `T`; `SealMismatch` when the document is not the
/// one sealed.
pub(super) fn unsealed<T: Serialize + DeserializeOwned>(
    text: &str,
) -> Result<(T, String, String), CommandError> {
    let envelope: Envelope = serde_json::from_str(text).map_err(|_| code("ShapeInvalid"))?;
    let document: T =
        serde_json::from_value(envelope.document).map_err(|_| code("ShapeInvalid"))?;
    let (canonical, sha256) = canonical_of(&document).map_err(refused)?;
    if sha256 != envelope.sha256 {
        return Err(code("SealMismatch"));
    }
    Ok((document, canonical, sha256))
}

/// A sealed sales document opened: its document, its canonical JSON and its SHA-256.
///
/// # Errors
/// As `unsealed`, and `ShapeInvalid` for a file that is not a sealed sales document.
fn opened(text: &str) -> Result<(SealedDocument, String, String), CommandError> {
    let (document, canonical, sha256) = unsealed::<SealedDocument>(text)?;
    if document.format != DOCUMENT_FORMAT {
        return Err(code("ShapeInvalid"));
    }
    Ok((document, canonical, sha256))
}

/// The purchase draft of a sealed document: a bill for an invoice, a credit note for a credit
/// note, net amounts, every line on the account and tax code chosen, received today.
///
/// # Errors
/// `ShapeInvalid` for no lines, a date that does not read, a figure that is not an amount in the
/// document's currency, a net not above zero, a line whose gross is not its net plus its tax, or
/// a total that is not the sum of its lines.
fn bill_draft(
    document: &SealedDocument,
    contact: ContactId,
    account: AccountId,
    tax_code: TaxCodeId,
    today: Date,
) -> Result<DocumentDraftInput, ProposalError> {
    let date = |text: &str| text.parse::<Date>().map_err(shape);
    let optional = |text: &Option<String>| text.as_deref().map(date).transpose();
    let figure = |text: &String| {
        aurion_money::parse(&MoneyText {
            text: text.clone(),
            currency: document.currency.clone(),
        })
        .map_err(shape)
    };
    let accounting = date(&document.date)?;
    let document_date = optional(&document.document_date)?;
    let totals = [
        figure(&document.net_total)?,
        figure(&document.tax_total)?,
        figure(&document.gross_total)?,
    ];
    let mut sums = totals.map(|total| Money {
        minor: 0,
        currency: total.currency,
    });
    let mut lines = Vec::new();
    for line in &document.lines {
        let parts = [figure(&line.net)?, figure(&line.tax)?, figure(&line.gross)?];
        if parts[0].minor <= 0 || aurion_money::add(parts[0], parts[1]).map_err(money)? != parts[2]
        {
            return Err(LedgerError::ShapeInvalid.into());
        }
        for (sum, part) in sums.iter_mut().zip(parts) {
            *sum = aurion_money::add(*sum, part).map_err(money)?;
        }
        let amount = MoneyText {
            text: line.net.clone(),
            currency: document.currency.clone(),
        };
        lines.push(DraftLine {
            account_id: account,
            description: if line.description.trim().is_empty() {
                line.account.clone()
            } else {
                line.description.clone()
            },
            amount,
            tax_code_id: Some(tax_code),
            reference_date_override: None,
            original_line: None,
            tracking: Vec::new(),
            quantity: None,
        });
    }
    if lines.is_empty() || sums != totals {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(DocumentDraftInput {
        supplier_reference: None,
        draft_id: None,
        document_type: match document.kind {
            SealedKind::Invoice => DocumentType::PurchaseBill,
            SealedKind::CreditNote => DocumentType::PurchaseCreditNote,
        },
        contact_id: Some(contact),
        bank_account: None,
        to_bank_account: None,
        dates: DocumentDates {
            date: document_date.unwrap_or(accounting),
            document_date,
            supply_date: optional(&document.supply_date)?,
            due_date: optional(&document.due_date)?,
            received_date: Some(today),
        },
        price_mode: PriceMode::Exclusive,
        narrative: format!("{} from {}", document.reference, document.seller),
        lines,
    })
}

/// The posted sales invoices and credit notes that are neither a reversal nor reversed nor
/// sealed, newest first, as each would be sealed.
fn sealable(
    ledger: &LedgerConnection,
    book: &Book,
    sealed: &BTreeSet<String>,
) -> Result<Vec<SealableDocument>, ProposalError> {
    let buyers: BTreeMap<String, String> = list_contacts(ledger)?
        .into_iter()
        .map(|contact| (contact.contact_id.to_string(), contact.name))
        .collect();
    let accounts: BTreeMap<AccountId, String> = list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .map(|account| (account.account_id, account.name))
        .collect();
    // shortcut: every read rebuilds this from all posted sales documents; page it or keep an
    // index by document when a vault holds many thousands of them.
    let mut documents = Vec::new();
    for document_type in [DocumentType::SalesInvoice, DocumentType::SalesCreditNote] {
        let filter = DocumentFilter {
            book_id: book.book_id,
            document_type: Some(document_type),
            journal_code: None,
            range: None,
        };
        documents.extend(list_documents(ledger, &filter)?.into_iter().filter(|document| {
            !document.intent.header.reversal
                && document.reversed_by.is_none()
                && !sealed.contains(&document.document_id.to_string())
        }));
    }
    documents.sort_by_key(|document| std::cmp::Reverse(document.document_id));
    documents
        .iter()
        .map(|view| -> Result<SealableDocument, ProposalError> {
            let buyer = document_contact(ledger, view.document_id)?
                .and_then(|contact| buyers.get(&contact.to_string()).cloned())
                .unwrap_or_default();
            Ok(SealableDocument {
                document_id: view.document_id.to_string(),
                document: document_of(view, book, &buyer, &accounts)?,
            })
        })
        .collect()
}

/// A stored canonical document.
fn stored_document(canonical: &str) -> rusqlite::Result<SealedDocument> {
    serde_json::from_str(canonical).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })
}

/// `sealed_ledger`: the sealable documents, the seals with their acknowledgements and the files
/// received with their drafts, each newest first. `names` is the name of each user by id.
/// Writes nothing.
///
/// # Errors
/// A stored row that does not read; kernel errors.
pub fn sealed_ledger(
    ledger: &LedgerConnection,
    names: &BTreeMap<String, String>,
) -> Result<SealedLedgerView, ProposalError> {
    let book = book(ledger)?;
    let sql = ledger.read_sql();
    let mut acknowledgements = BTreeMap::new();
    let mut statement = sql.prepare(
        "SELECT sha256, buyer, received_at, imported_by, imported_at \
         FROM l5_sealed_acknowledgement",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            SealAcknowledgement {
                buyer: row.get(1)?,
                received_at: row.get(2)?,
                imported_by: name_of(names, &row.get::<_, String>(3)?),
                imported_at: row.get(4)?,
            },
        ))
    })?;
    for row in rows {
        let (sha256, acknowledgement) = row?;
        acknowledgements.insert(sha256, acknowledgement);
    }
    let mut statement = sql.prepare(
        "SELECT document_id, sha256, canonical, sealed_by, sealed_at FROM l5_sealed_document \
         ORDER BY sealed_at DESC, document_id DESC",
    )?;
    let sealed = statement
        .query_map([], |row| {
            let sha256: String = row.get(1)?;
            Ok(SealRecord {
                document_id: row.get::<_, i64>(0)?.to_string(),
                document: stored_document(&row.get::<_, String>(2)?)?,
                sealed_by: name_of(names, &row.get::<_, String>(3)?),
                sealed_at: row.get(4)?,
                acknowledgement: acknowledgements.remove(&sha256),
                sha256,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let open: BTreeSet<i64> = list_document_drafts(ledger)?
        .iter()
        .map(|draft| draft.draft_id.raw())
        .collect();
    let mut statement = sql.prepare(
        "SELECT sha256, canonical, draft_id, received_by, received_at FROM l5_sealed_receipt \
         ORDER BY received_at DESC, rowid DESC",
    )?;
    let received = statement
        .query_map([], |row| {
            let draft_id: i64 = row.get(2)?;
            Ok(ReceiptRecord {
                sha256: row.get(0)?,
                document: stored_document(&row.get::<_, String>(1)?)?,
                draft_id: draft_id.to_string(),
                draft_posted: !open.contains(&draft_id),
                received_by: name_of(names, &row.get::<_, String>(3)?),
                received_at: row.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let ids: BTreeSet<String> = sealed.iter().map(|seal| seal.document_id.clone()).collect();
    Ok(SealedLedgerView {
        entity_name: book.entity_name.clone(),
        sealable: sealable(ledger, &book, &ids)?,
        sealed,
        received,
    })
}

/// Whether `sql` finds a row for `key`.
pub(super) fn found(ledger: &LedgerConnection, sql: &str, key: &str) -> Result<bool, CommandError> {
    let row: Option<i64> = ledger
        .read_sql()
        .query_row(sql, [key], |row| row.get(0))
        .optional()
        .map_err(kernel)?;
    Ok(row.is_some())
}

/// Whether a file received before holds the same seller's document of the same kind and
/// reference: a re-seal gives new bytes for the same document, and it is received once.
fn received_before(
    ledger: &LedgerConnection,
    document: &SealedDocument,
) -> Result<bool, CommandError> {
    let sql = ledger.read_sql();
    let mut statement = sql
        .prepare("SELECT canonical FROM l5_sealed_receipt")
        .map_err(kernel)?;
    let rows = statement
        .query_map([], |row| stored_document(&row.get::<_, String>(0)?))
        .map_err(kernel)?;
    for row in rows {
        let stored = row.map_err(kernel)?;
        if (&stored.seller, &stored.reference, stored.kind)
            == (&document.seller, &document.reference, document.kind)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Reads a file of at most 1 MiB as text; `FileUnreadable` otherwise.
pub(super) fn read_file(path: &str) -> Result<String, CommandError> {
    let mut text = String::new();
    let read = fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE + 1).read_to_string(&mut text));
    match read.map(u64::try_from) {
        Ok(Ok(length)) if length <= MAX_FILE => Ok(text),
        _ => Err(code("FileUnreadable")),
    }
}

/// Writes `text` to a path that does not exist yet: `FileExists` when it does, `FileUnwritable`
/// when the write fails, and then the partial file is removed.
pub(super) fn write_new(path: &str, text: &str) -> Result<(), CommandError> {
    let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(code("FileExists")),
        Err(_) => return Err(code("FileUnwritable")),
    };
    if file.write_all(text.as_bytes()).is_err() {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(code("FileUnwritable"));
    }
    Ok(())
}

/// Inserts a row and its `MASTER_DATA_CHANGED`, the digest naming the seal.
pub(super) fn record(
    unit: &mut UnitHandle<'_, '_>,
    insert: &str,
    values: &[&dyn rusqlite::ToSql],
    object_ref: String,
    sha256: &str,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    unit.sql().execute(insert, values)?;
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
        object_ref,
        payload_digest: digest_of(&json!({ "sha256": sha256 })),
        utc,
    })?;
    Ok(())
}

/// Writes the sealed file of a posted sales document. A document sealed before is written again
/// from its stored text and nothing is recorded; otherwise the seal is recorded with the file, and
/// the file is removed when the record fails.
fn export_document(
    session: &mut Session,
    id: &str,
    save_to: &str,
    utc: UtcTimestamp,
) -> Result<(), CommandError> {
    let raw: i64 = id.trim().parse().map_err(|_| code("ShapeInvalid"))?;
    let stored: Option<(String, String)> = session
        .connection()
        .read_sql()
        .query_row(
            "SELECT canonical, sha256 FROM l5_sealed_document WHERE document_id = ?1",
            [raw],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(kernel)?;
    if let Some((canonical, sha256)) = stored {
        return write_new(save_to, &sealed_text(&canonical, &sha256));
    }
    let ledger = session.connection();
    let book = book(ledger).map_err(kernel)?;
    let document = sealable(ledger, &book, &BTreeSet::new())
        .map_err(refused)?
        .into_iter()
        .find(|candidate| candidate.document_id == raw.to_string())
        .ok_or_else(|| code("NotFound"))?
        .document;
    let (canonical, sha256) = canonical_of(&document).map_err(refused)?;
    write_new(save_to, &sealed_text(&canonical, &sha256))?;
    let (ledger, actor) = session.parts();
    let recorded = with_unit(ledger, actor, LayerTag::L5, |unit| {
        record(
            unit,
            "INSERT INTO l5_sealed_document (document_id, sha256, canonical, sealed_by, sealed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![raw, sha256, canonical, actor.user_id().to_string(), utc.to_string()],
            format!("sealed_document:{raw}"),
            &sha256,
            utc,
        )
    });
    if let Err(error) = recorded {
        let _ = fs::remove_file(save_to);
        return Err(refused(error));
    }
    Ok(())
}

/// Writes the acknowledgement of a sealed file received; records nothing.
fn export_acknowledgement(
    session: &Session,
    sha256: &str,
    save_to: &str,
) -> Result<(), CommandError> {
    let ledger = session.connection();
    let received_at: String = ledger
        .read_sql()
        .query_row(
            "SELECT received_at FROM l5_sealed_receipt WHERE sha256 = ?1",
            [sha256],
            |row| row.get(0),
        )
        .optional()
        .map_err(kernel)?
        .ok_or_else(|| code("NotFound"))?;
    let text = serde_json::to_string(&json!({
        "acknowledges": sha256,
        "buyer": book(ledger).map_err(kernel)?.entity_name,
        "format": ACKNOWLEDGEMENT_FORMAT,
        "received_at": received_at,
    }))
    .map_err(|_| code("ShapeInvalid"))?;
    write_new(save_to, &format!("{text}\n"))
}

/// Receives a sealed file as a purchase draft, with the receipt row, in one unit.
fn receive(
    session: &mut Session,
    arguments: &ReceiveSealedArgs,
    clock: &dyn Clock,
) -> Result<(), CommandError> {
    let text = read_file(&arguments.path)?;
    let (document, canonical, sha256) = opened(&text)?;
    let ledger = session.connection();
    if received_before(ledger, &document)? {
        return Err(code("AlreadyReceived"));
    }
    if found(ledger, "SELECT 1 FROM l5_sealed_document WHERE sha256 = ?1", &sha256)? {
        return Err(code("OwnSeal"));
    }
    if document.currency != book(ledger).map_err(kernel)?.base_currency.alpha3() {
        return Err(code("CurrencyMismatch"));
    }
    let id = |text: &str| text.trim().to_owned();
    let contact: ContactId = id(&arguments.contact_id).parse().map_err(kernel)?;
    let account: AccountId = id(&arguments.account_id).parse().map_err(kernel)?;
    let tax_code: TaxCodeId = id(&arguments.tax_code_id).parse().map_err(kernel)?;
    let contact_active = list_contacts(ledger)
        .map_err(kernel)?
        .iter()
        .any(|row| row.contact_id == contact && row.state == ContactState::Active);
    let code_active = list_tax_codes(ledger)
        .map_err(kernel)?
        .iter()
        .any(|row| row.tax_code_id == tax_code && row.state == TaxCodeState::Active);
    let account_open = list_accounts(ledger, &ChartFilter::default())
        .map_err(kernel)?
        .iter()
        .any(|row| {
            row.account_id == account
                && row.active
                && !row.flags.iter().any(|flag| {
                    matches!(
                        flag,
                        AccountFlag::ControlAr
                            | AccountFlag::ControlAp
                            | AccountFlag::ControlTax
                            | AccountFlag::ControlBank
                    )
                })
        });
    if !(contact_active && code_active && account_open) {
        return Err(code("ShapeInvalid"));
    }
    let draft =
        bill_draft(&document, contact, account, tax_code, clock.today().0).map_err(refused)?;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let draft_id = unit.with_layer(LayerTag::L2, |unit| save_draft_in(unit, &draft))?;
        record(
            unit,
            "INSERT INTO l5_sealed_receipt (sha256, canonical, draft_id, received_by, received_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                sha256,
                canonical,
                draft_id.raw(),
                actor.user_id().to_string(),
                utc.to_string()
            ],
            format!("sealed_receipt:{sha256}"),
            &sha256,
            utc,
        )
    })
    .map_err(refused)
}

/// Reads a buyer's acknowledgement of one of this book's seals.
fn acknowledge(
    session: &mut Session,
    arguments: &AcknowledgeSealedArgs,
    utc: UtcTimestamp,
) -> Result<(), CommandError> {
    let text = read_file(&arguments.path)?;
    let file: AcknowledgementFile =
        serde_json::from_str(&text).map_err(|_| code("ShapeInvalid"))?;
    let received_at: UtcTimestamp = file
        .received_at
        .parse()
        .map_err(|_| code("ShapeInvalid"))?;
    if file.format != ACKNOWLEDGEMENT_FORMAT {
        return Err(code("ShapeInvalid"));
    }
    let sha256 = file.acknowledges;
    let ledger = session.connection();
    if !found(ledger, "SELECT 1 FROM l5_sealed_document WHERE sha256 = ?1", &sha256)? {
        return Err(code("SealUnknown"));
    }
    if found(ledger, "SELECT 1 FROM l5_sealed_acknowledgement WHERE sha256 = ?1", &sha256)? {
        return Err(code("AlreadyAcknowledged"));
    }
    let (ledger, actor) = session.parts();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        record(
            unit,
            "INSERT INTO l5_sealed_acknowledgement \
             (sha256, buyer, received_at, imported_by, imported_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                sha256,
                file.buyer,
                received_at.to_string(),
                actor.user_id().to_string(),
                utc.to_string()
            ],
            format!("sealed_acknowledgement:{sha256}"),
            &sha256,
            utc,
        )
    })
    .map_err(refused)
}

/// The view, after a write or for a read.
fn answer(session: &Session) -> Result<SealedLedgerView, CommandError> {
    let names = user_names(session)?;
    sealed_ledger(session.connection(), &names).map_err(refused)
}

fn view_command(
    session: &mut Session,
    _arguments: SealedLedgerArgs,
    _clock: &dyn Clock,
) -> Result<SealedLedgerView, CommandError> {
    answer(session)
}

fn export_command(
    session: &mut Session,
    arguments: ExportSealedArgs,
    clock: &dyn Clock,
) -> Result<SealedLedgerView, CommandError> {
    match arguments.file {
        SealedFile::Document => {
            export_document(session, &arguments.id, &arguments.save_to, clock.now())?;
        }
        SealedFile::Acknowledgement => {
            export_acknowledgement(session, arguments.id.trim(), &arguments.save_to)?;
        }
    }
    answer(session)
}

fn receive_command(
    session: &mut Session,
    arguments: ReceiveSealedArgs,
    clock: &dyn Clock,
) -> Result<SealedLedgerView, CommandError> {
    receive(session, &arguments, clock)?;
    answer(session)
}

fn acknowledge_command(
    session: &mut Session,
    arguments: AcknowledgeSealedArgs,
    clock: &dyn Clock,
) -> Result<SealedLedgerView, CommandError> {
    acknowledge(session, &arguments, clock.now())?;
    answer(session)
}

/// Registers the four sealed ledger commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_sealed_ledger(commands: &mut Commands) -> Result<(), CommandError> {
    let posting = &[Role::Owner, Role::Reviewer, Role::Preparer];
    add(
        commands,
        CommandName::SealedLedger,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        view_command,
    )?;
    add(commands, CommandName::ExportSealed, posting, export_command)?;
    add(commands, CommandName::ReceiveSealed, posting, receive_command)?;
    add(commands, CommandName::AcknowledgeSealed, posting, acknowledge_command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_figures_are_positive_and_a_seal_survives_layout_but_not_a_change() {
        let gbp = aurion_money::currency("GBP").expect("GBP");
        let at = |minor| Money {
            minor,
            currency: gbp,
        };
        let minors = |line: [Money; 3]| line.map(|money| money.minor);
        let output = |minor| [(TaxRole::Output, at(minor))];
        let printed = |credit, line, taxes: &[(TaxRole, Money)]| {
            printed_line(credit, at(line), taxes).map(minors)
        };
        assert_eq!(printed(false, -10_000, &output(2_000)), Ok([10_000, 2_000, 12_000]));
        assert_eq!(printed(true, 1_000, &output(-200)), Ok([1_000, 200, 1_200]));
        let reverse_charge = [
            (TaxRole::ReverseChargeOutput, at(1_000)),
            (TaxRole::ReverseChargeInput, at(-1_000)),
        ];
        assert_eq!(printed(false, -5_000, &reverse_charge), Ok([5_000, 0, 5_000]));

        let text = |value: &str| value.to_owned();
        let document = SealedDocument {
            buyer: text("Buyer Ltd"),
            currency: text("GBP"),
            date: text("2030-02-01"),
            document_date: Some(text("2030-02-01")),
            due_date: None,
            format: text(DOCUMENT_FORMAT),
            gross_total: text("120.00"),
            kind: SealedKind::Invoice,
            lines: vec![SealedLine {
                account: text("Sales"),
                description: String::new(),
                gross: text("120.00"),
                net: text("100.00"),
                tax: text("20.00"),
            }],
            narrative: text("Invoice"),
            net_total: text("100.00"),
            reference: text("SJ-1"),
            seller: text("Seller Ltd"),
            supply_date: None,
            tax_total: text("20.00"),
        };
        let drafts = |document: &SealedDocument| {
            let id = "1";
            bill_draft(
                document,
                id.parse().expect("contact"),
                id.parse().expect("account"),
                id.parse().expect("tax code"),
                "2030-02-02".parse().expect("today"),
            )
            .is_ok()
        };
        assert!(drafts(&document));
        let wrong_total = SealedDocument {
            gross_total: text("12.00"),
            ..document.clone()
        };
        assert!(!drafts(&wrong_total));

        let (canonical, sha256) = canonical_of(&document).expect("seals");
        let file = sealed_text(&canonical, &sha256);
        let nulled = file.replacen("\"format\"", "\"due_date\":null,\"format\"", 1);
        assert_eq!(opened(&nulled).expect("opens").2, sha256);
        let value: Value = serde_json::from_str(&file).expect("reads");
        let pretty = serde_json::to_string_pretty(&value).expect("writes");
        assert_ne!(pretty.trim(), file.trim());
        let (read, _, sealed) = opened(&file).expect("opens");
        assert_eq!((read, sealed.as_str()), (document, sha256.as_str()));
        assert_eq!(opened(&pretty).expect("opens").2, sha256);
        let changed = file.replacen("100.00", "100.01", 1);
        let outcome = opened(&changed).map(|_| ()).map_err(|error| error.code().to_owned());
        assert_eq!(outcome, Err("SealMismatch".to_owned()));
    }
}
