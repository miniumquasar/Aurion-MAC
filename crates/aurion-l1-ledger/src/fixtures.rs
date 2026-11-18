//! Test fixtures of the ledger kernel (cargo feature `test-fixtures`, from
//! S01): the fault points and the ledger digest that scripts and selfcheck
//! rows use. A release build never compiles this module.

use std::fmt::Write as _;

use rusqlite::types::ValueRef;

use crate::canonical::sha256_hex;
use crate::{LedgerConnection, LedgerError};

/// A named place where an armed kernel operation fails once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultPoint {
    /// `commit.before_audit`: between the posting insert and the audit
    /// insert of a commit (INV-L05).
    CommitBeforeAudit,
    /// `unit.after_step(n)`: inside `l1.posting.with_unit`, after step `n`
    /// of the body (INV-L17, from S04).
    UnitAfterStep(u32),
    /// `unit.final`: after the body returned and before the unit commits.
    UnitFinal,
}

impl FaultPoint {
    /// The name of the fault point in the blueprint.
    pub fn name(self) -> &'static str {
        match self {
            FaultPoint::CommitBeforeAudit => "commit.before_audit",
            FaultPoint::UnitAfterStep(_) => "unit.after_step",
            FaultPoint::UnitFinal => "unit.final",
        }
    }
}

/// The tables of the digest D of 07 section 3, with their key order.
const DIGEST_TABLES: &[(&str, &str)] = &[
    ("l1_document", "document_id"),
    ("l1_line", "document_id, line_index"),
    ("l1_posting", "document_id, posting_index"),
];

/// The digest D of 07 section 3: SHA-256 over every row of documents, lines
/// and postings, in key order. Two ledgers with equal digests hold the same
/// posted rows.
pub fn ledger_digest(ledger: &LedgerConnection) -> Result<String, LedgerError> {
    let mut text = String::new();
    for (table, key) in DIGEST_TABLES {
        let _ = writeln!(text, "[{table}]");
        let mut statement = ledger
            .connection
            .prepare(&format!("SELECT * FROM {table} ORDER BY {key}"))?;
        let columns = statement.column_count();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            for index in 0..columns {
                if index > 0 {
                    text.push('|');
                }
                match row.get_ref(index)? {
                    ValueRef::Null => text.push_str("NULL"),
                    ValueRef::Integer(value) => {
                        let _ = write!(text, "i{value}");
                    }
                    ValueRef::Text(value) => {
                        let value = String::from_utf8_lossy(value);
                        let _ = write!(text, "t{}:{value}", value.len());
                    }
                    ValueRef::Real(_) | ValueRef::Blob(_) => {
                        return Err(LedgerError::StorageFailed(format!(
                            "{table} holds a value that is neither text nor a whole number"
                        )));
                    }
                }
            }
            text.push('\n');
        }
    }
    Ok(sha256_hex(text.as_bytes()))
}
