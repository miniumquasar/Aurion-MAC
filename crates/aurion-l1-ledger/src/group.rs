//! `l1.group`: the group book of a group workspace (the unified gate, INV-X02).
//!
//! A group workspace is a vault of its own. Its book is declared a group book while it
//! is still empty; only a group book accepts an Elimination document, so a group's
//! eliminations never reach an entity's statutory book.

use rusqlite::{Connection, OptionalExtension};

use crate::audit::{self, AuditAction, AuditEventDraft, HumanActor, MasterDataReceipt};
use crate::canonical::ObjectBuilder;
use crate::chart;
use crate::posting::BookId;
use crate::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};

/// Whether `book` is a group book.
pub fn is_group_book(ledger: &(impl LedgerRead + ?Sized), book: BookId) -> Result<bool, LedgerError> {
    is_group_in(ledger.read_sql(), book)
}

pub(crate) fn is_group_in(connection: &Connection, book: BookId) -> Result<bool, LedgerError> {
    Ok(connection
        .query_row("SELECT 1 FROM l1_group_book WHERE book_id = ?1", [book.0], |_| Ok(()))
        .optional()?
        .is_some())
}

/// `l1.group.declare_group_book`: declares the connection's book a group book, with one
/// `MASTER_DATA_CHANGED` audit row, in one transaction.
///
/// Errors: `ShapeInvalid` when the book already holds a document (an entity's book
/// never becomes a group book); `BookExists` when it is a group book already;
/// `NotFound` for a connection without a book.
pub fn declare_group_book(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, LedgerError> {
    let book = chart::book(ledger)?;
    let transaction = ledger.connection.transaction()?;
    if is_group_in(&transaction, book.book_id)? {
        return Err(LedgerError::BookExists);
    }
    let documents: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM l1_document WHERE book_id = ?1",
        [book.book_id.0],
        |row| row.get(0),
    )?;
    if documents > 0 {
        return Err(LedgerError::ShapeInvalid);
    }
    transaction.execute("INSERT INTO l1_group_book (book_id) VALUES (?1)", [book.book_id.0])?;
    let after_digest = ObjectBuilder::new()
        .text("group_book", book.book_id.0.to_string())
        .build()
        .digest();
    let object_ref = format!("group_book:{}", book.book_id.0);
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
