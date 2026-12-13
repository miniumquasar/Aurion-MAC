//! F4: the ratchet that every write leaves an audit row. Built only for tests and the
//! `test-fixtures` feature: around each handler the connection's `total_changes()` and the newest
//! audit seq are read, and a command that changed rows without adding an audit row panics, so the
//! test that ran it fails, unless it is listed in `UNAUDITED` with its reason. The list may only
//! shrink.
//!
//! shortcut: only commands some test dispatches are seen, and writes to files outside the vault
//! database are not; a command with no test is caught when its first test is written.

use super::CommandName;
use crate::permissions::Session;

/// The commands that change rows without an audit row of their own, with the reason.
const UNAUDITED: [(CommandName, &str); 3] = [
    (CommandName::SaveDocumentDraft, DRAFT),
    (CommandName::SaveManualJournalDraft, DRAFT),
    (CommandName::SaveReconciliation, DRAFT),
];
const DRAFT: &str = "a Draft is working state changed in place; posting or finalising it writes the audit row";

/// `(rows changed so far on this connection, newest audit seq)`, or `None` when unreadable.
pub(super) fn mark(session: &Session) -> Option<(i64, i64)> {
    session
        .connection()
        .sqlite()
        .query_row(
            "SELECT total_changes(), (SELECT COALESCE(MAX(seq), 0) FROM l1_audit_event)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok()
}

/// Panics when `command` changed rows after `before`, wrote no audit row and is not listed.
pub(super) fn check(command: CommandName, session: &Session, before: (i64, i64)) {
    let Some(after) = mark(session) else { return };
    let listed = UNAUDITED.iter().any(|(name, _)| *name == command);
    assert!(
        after.0 == before.0 || after.1 > before.1 || listed,
        "F4: {command} changed {} rows and wrote no audit row; audit the write, or list it in \
         commands/write_probe.rs with its reason",
        after.0 - before.0
    );
}

#[cfg(test)]
mod tests {
    use super::{CommandName, check, mark};

    /// A write without an audit row fails an unlisted command and passes a listed one.
    #[test]
    fn a_write_without_an_audit_row_fails_unless_listed() {
        let file = crate::testing::TestFile::new();
        let session = file.session();
        let before = mark(&session).expect("a mark");
        check(CommandName::TrialBalance, &session, before);
        session
            .connection()
            .sqlite()
            .execute_batch("CREATE TEMP TABLE probe (x INTEGER); INSERT INTO probe VALUES (1);")
            .expect("a write");
        check(CommandName::SaveDocumentDraft, &session, before);
        let unlisted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check(CommandName::TrialBalance, &session, before);
        }));
        assert!(unlisted.is_err());
    }
}
