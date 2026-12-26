//! `l1.books`: second books beside the statutory book (the multi-book gate, INV-X03).
//!
//! A second book is a second recognition pipeline, never a copy: the caller recognises
//! a document intent under the second book's policy set (L3) and hands L1 the
//! resulting postings, which are written with the document in one unit. One document
//! has one number; each book's postings sum to zero; a reversal negates every book in
//! the same unit. Single-country mode never has a second book.

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::audit::{self, AuditAction, AuditEventDraft, HumanActor, MasterDataReceipt};
use crate::canonical::ObjectBuilder;
use crate::chart::{self, AccountId};
use crate::connection::Unit;
use crate::posting::{self, CommitReceipt, CommitRequest, DocumentId, DocumentIntent, IdempotencyKey, PostingLine};
use crate::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};

/// A second book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondBook {
    /// Its id, the `book_id` its postings are tagged with.
    pub second_book_id: i64,
    /// Its name.
    pub name: String,
    /// Its policy set, as L3 wrote it.
    pub policy_set: String,
}

/// The postings a second book recognised for one document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recognised {
    /// The second book.
    pub second_book_id: i64,
    /// Its postings, summing to zero.
    pub postings: Vec<PostingLine>,
}

/// `l1.books.enable_second_book`: adds a second book with its policy set beside the
/// statutory book, with one `MASTER_DATA_CHANGED` audit row. `multi_country` is the
/// vault's mode, as the L4 handler read it.
///
/// Errors: `SingleCountryMode` for a single-country vault; `ShapeInvalid` for an empty
/// name or policy set; `NameTaken` for a second book of the same name.
pub fn enable_second_book(
    ledger: &mut LedgerConnection,
    name: &str,
    policy_set: &str,
    multi_country: bool,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, LedgerError> {
    if !multi_country {
        return Err(LedgerError::SingleCountryMode);
    }
    if name.trim().is_empty() || policy_set.trim().is_empty() {
        return Err(LedgerError::ShapeInvalid);
    }
    let book = chart::book(ledger)?;
    if second_books(ledger)?.iter().any(|second| second.name == name) {
        return Err(LedgerError::NameTaken);
    }
    let transaction = ledger.connection.transaction()?;
    transaction.execute(
        "INSERT INTO l1_second_book (book_id, name, policy_set) VALUES (?1, ?2, ?3)",
        params![book.book_id.0, name, policy_set],
    )?;
    let id = transaction.last_insert_rowid();
    let after_digest = ObjectBuilder::new()
        .text("name", name.to_owned())
        .text("policy_set", policy_set.to_owned())
        .build()
        .digest();
    let object_ref = format!("second_book:{id}");
    let appended = audit::append_in(
        &transaction,
        &ledger.registry,
        &AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: object_ref.clone(),
            payload_digest: ObjectBuilder::new()
                .text("after_digest", after_digest.clone())
                .build()
                .digest(),
            utc,
        },
        &actor.actor_ref(),
    )?;
    transaction.commit()?;
    Ok(MasterDataReceipt {
        object_ref,
        version: 1,
        before_digest: None,
        after_digest,
        audit_seq: appended.seq,
    })
}

/// `l1.books.second_books`: the second books of the vault, oldest first.
pub fn second_books(ledger: &(impl LedgerRead + ?Sized)) -> Result<Vec<SecondBook>, LedgerError> {
    books_in(ledger.read_sql())
}

fn books_in(connection: &Connection) -> Result<Vec<SecondBook>, LedgerError> {
    let mut statement = connection.prepare(
        "SELECT second_book_id, name, policy_set FROM l1_second_book ORDER BY second_book_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(SecondBook {
            second_book_id: row.get(0)?,
            name: row.get(1)?,
            policy_set: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// `l1.books.commit`: commits a document to the statutory book exactly as
/// `l1.posting.commit` does and, in the same unit, writes what every second book
/// recognised for it, as given here instead of by the connection's recogniser.
///
/// Errors: those of `l1.posting.commit`; `ShapeInvalid` when the recognised sets do
/// not name each second book once; those of [`recognise_in`]. Nothing is written on an error.
pub fn commit(
    ledger: &mut LedgerConnection,
    request: CommitRequest,
    recognised: &[Recognised],
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<CommitReceipt, LedgerError> {
    let mut books: Vec<i64> = second_books(ledger)?.iter().map(|book| book.second_book_id).collect();
    let mut named: Vec<i64> = recognised.iter().map(|set| set.second_book_id).collect();
    books.sort_unstable();
    named.sort_unstable();
    if books != named {
        return Err(LedgerError::ShapeInvalid);
    }
    let given = recognised.to_vec();
    let earlier = ledger.set_recogniser(Some(Box::new(move |_intent, book: &SecondBook| {
        given
            .iter()
            .find(|set| set.second_book_id == book.second_book_id)
            .map(|set| set.postings.clone())
            .ok_or(LedgerError::ShapeInvalid)
    })));
    let outcome = posting::commit(ledger, request, actor, key, utc);
    ledger.set_recogniser(earlier);
    outcome
}

/// Writes, in the commit's unit, what every second book of the vault recognises for a
/// document just written; nothing when the vault has none.
///
/// Errors: `SecondBookUnrecognised` when the vault has a second book and the connection no
/// recogniser; `NotFound` for an unknown account; `ShapeInvalid` for an empty set;
/// `Unbalanced` for a set that does not sum to zero.
pub(crate) fn recognise_in(unit: &Unit<'_>, intent: &DocumentIntent, document_id: i64) -> Result<(), LedgerError> {
    let books = books_in(unit.connection)?;
    if books.is_empty() {
        return Ok(());
    }
    let recogniser = unit.recogniser.ok_or(LedgerError::SecondBookUnrecognised)?;
    for book in &books {
        let postings = recogniser(intent, book)?;
        if postings.is_empty() {
            return Err(LedgerError::ShapeInvalid);
        }
        if postings.iter().map(|posting| i128::from(posting.amount_minor)).sum::<i128>() != 0 {
            return Err(LedgerError::Unbalanced);
        }
        for posting in &postings {
            let known: bool = unit.connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM l1_account WHERE account_id = ?1)",
                [posting.account_id.0],
                |row| row.get(0),
            )?;
            if !known {
                return Err(LedgerError::NotFound);
            }
        }
        write_set(
            unit.connection,
            document_id,
            book.second_book_id,
            postings.iter().map(|posting| (posting.account_id.0, posting.amount_minor)),
        )?;
    }
    Ok(())
}

fn write_set(
    connection: &Connection,
    document_id: i64,
    second_book_id: i64,
    postings: impl Iterator<Item = (i64, i64)>,
) -> Result<(), LedgerError> {
    for ((account_id, amount_minor), index) in postings.zip(0_i64..) {
        connection.execute(
            "INSERT INTO l1_second_posting (document_id, second_book_id, posting_index, account_id, amount_minor) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![document_id, second_book_id, index, account_id, amount_minor],
        )?;
    }
    Ok(())
}

/// The second-book postings of a reversed document, negated onto its reversal, in the
/// reversal's unit.
pub(crate) fn reverse_second(connection: &Connection, original: i64, reversal: i64) -> Result<(), LedgerError> {
    let mut statement = connection.prepare(
        "SELECT second_book_id, account_id, amount_minor FROM l1_second_posting \
         WHERE document_id = ?1 ORDER BY second_book_id, posting_index",
    )?;
    let rows: Vec<(i64, i64, i64)> = statement
        .query_map([original], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut books: Vec<i64> = rows.iter().map(|row| row.0).collect();
    books.dedup();
    for book in books {
        let negated = rows
            .iter()
            .filter(|row| row.0 == book)
            .map(|row| row.2.checked_neg().map(|amount| (row.1, amount)))
            .collect::<Option<Vec<_>>>()
            .ok_or(LedgerError::Money(aurion_money::MoneyError::Overflow))?;
        write_set(connection, reversal, book, negated.into_iter())?;
    }
    Ok(())
}

/// `l1.books.second_postings`: what each second book recognised for a document, as
/// (second book, posting), in book and posting order.
pub fn second_postings(
    ledger: &(impl LedgerRead + ?Sized),
    document: DocumentId,
) -> Result<Vec<(i64, PostingLine)>, LedgerError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT second_book_id, account_id, amount_minor FROM l1_second_posting \
         WHERE document_id = ?1 ORDER BY second_book_id, posting_index",
    )?;
    let rows = statement.query_map([document.0], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            PostingLine {
                account_id: AccountId(row.get(1)?),
                amount_minor: row.get(2)?,
            },
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// `l1.books.second_trial_balance`: per account, the sum of a second book's postings, in
/// account order; accounts whose sum is zero are left out. Writes nothing.
pub fn second_trial_balance(
    ledger: &(impl LedgerRead + ?Sized),
    second_book_id: i64,
) -> Result<Vec<PostingLine>, LedgerError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT account_id, SUM(amount_minor) FROM l1_second_posting WHERE second_book_id = ?1 \
         GROUP BY account_id HAVING SUM(amount_minor) != 0 ORDER BY account_id",
    )?;
    let rows = statement.query_map([second_book_id], |row| {
        Ok(PostingLine {
            account_id: AccountId(row.get(0)?),
            amount_minor: row.get(1)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
