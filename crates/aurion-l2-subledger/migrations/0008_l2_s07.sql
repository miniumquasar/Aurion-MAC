-- Migration 0008: statement lines, matches and reconciliations of S07.
--
-- A statement line is an immutable fact read from a bank file (D-59, D-155).
-- A match links statement lines to ledger postings on the bank account; an
-- un-match is a new row that names the match it cancels. Neither is ever
-- updated or deleted. A reconciliation is a Draft until it is finalised; a
-- finalised one is never changed.

CREATE TABLE l2_import_batch (
    batch_id INTEGER PRIMARY KEY,
    bank_account_id INTEGER NOT NULL,
    source TEXT NOT NULL,
    new_lines INTEGER NOT NULL CHECK (new_lines >= 1)
) STRICT;

CREATE TABLE l2_statement_line (
    line_id INTEGER PRIMARY KEY,
    batch_id INTEGER NOT NULL REFERENCES l2_import_batch (batch_id),
    bank_account_id INTEGER NOT NULL,
    date TEXT NOT NULL,
    amount_minor INTEGER NOT NULL,
    description TEXT NOT NULL,
    reference TEXT NOT NULL,
    occurrence INTEGER NOT NULL CHECK (occurrence >= 0),
    UNIQUE (bank_account_id, date, amount_minor, description, reference, occurrence)
) STRICT;

CREATE INDEX l2_statement_line_account ON l2_statement_line (bank_account_id, date);

CREATE TABLE l2_match (
    match_id INTEGER PRIMARY KEY,
    cancels_match_id INTEGER REFERENCES l2_match (match_id),
    audit_seq INTEGER NOT NULL
) STRICT;

-- One match is cancelled at most once.
CREATE UNIQUE INDEX l2_match_one_cancel
    ON l2_match (cancels_match_id) WHERE cancels_match_id IS NOT NULL;

CREATE TABLE l2_match_line (
    match_id INTEGER NOT NULL REFERENCES l2_match (match_id),
    line_id INTEGER NOT NULL REFERENCES l2_statement_line (line_id),
    PRIMARY KEY (match_id, line_id)
) STRICT;

CREATE TABLE l2_match_posting (
    match_id INTEGER NOT NULL REFERENCES l2_match (match_id),
    document_id INTEGER NOT NULL,
    posting_index INTEGER NOT NULL,
    PRIMARY KEY (match_id, document_id, posting_index)
) STRICT;

CREATE TABLE l2_reconciliation (
    reconciliation_id INTEGER PRIMARY KEY,
    bank_account_id INTEGER NOT NULL,
    statement_date TEXT NOT NULL,
    statement_balance_minor INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('draft', 'finalised')),
    -- The figures of the equation, written once when the Draft is finalised.
    finalised_ledger_minor INTEGER,
    finalised_unreconciled_minor INTEGER
) STRICT;

-- The match set a reconciliation recorded when it was finalised.
CREATE TABLE l2_reconciliation_match (
    reconciliation_id INTEGER NOT NULL REFERENCES l2_reconciliation (reconciliation_id),
    match_id INTEGER NOT NULL REFERENCES l2_match (match_id),
    PRIMARY KEY (reconciliation_id, match_id)
) STRICT;

CREATE TRIGGER l2_import_batch_no_update BEFORE UPDATE ON l2_import_batch
BEGIN SELECT RAISE(ABORT, 'l2_import_batch is insert-only'); END;
CREATE TRIGGER l2_import_batch_no_delete BEFORE DELETE ON l2_import_batch
BEGIN SELECT RAISE(ABORT, 'l2_import_batch is insert-only'); END;
CREATE TRIGGER l2_statement_line_no_update BEFORE UPDATE ON l2_statement_line
BEGIN SELECT RAISE(ABORT, 'l2_statement_line is insert-only'); END;
CREATE TRIGGER l2_statement_line_no_delete BEFORE DELETE ON l2_statement_line
BEGIN SELECT RAISE(ABORT, 'l2_statement_line is insert-only'); END;
CREATE TRIGGER l2_match_no_update BEFORE UPDATE ON l2_match
BEGIN SELECT RAISE(ABORT, 'l2_match is insert-only'); END;
CREATE TRIGGER l2_match_no_delete BEFORE DELETE ON l2_match
BEGIN SELECT RAISE(ABORT, 'l2_match is insert-only'); END;
CREATE TRIGGER l2_match_line_no_update BEFORE UPDATE ON l2_match_line
BEGIN SELECT RAISE(ABORT, 'l2_match_line is insert-only'); END;
CREATE TRIGGER l2_match_line_no_delete BEFORE DELETE ON l2_match_line
BEGIN SELECT RAISE(ABORT, 'l2_match_line is insert-only'); END;
CREATE TRIGGER l2_match_posting_no_update BEFORE UPDATE ON l2_match_posting
BEGIN SELECT RAISE(ABORT, 'l2_match_posting is insert-only'); END;
CREATE TRIGGER l2_match_posting_no_delete BEFORE DELETE ON l2_match_posting
BEGIN SELECT RAISE(ABORT, 'l2_match_posting is insert-only'); END;
CREATE TRIGGER l2_reconciliation_match_no_update BEFORE UPDATE ON l2_reconciliation_match
BEGIN SELECT RAISE(ABORT, 'l2_reconciliation_match is insert-only'); END;
CREATE TRIGGER l2_reconciliation_match_no_delete BEFORE DELETE ON l2_reconciliation_match
BEGIN SELECT RAISE(ABORT, 'l2_reconciliation_match is insert-only'); END;
CREATE TRIGGER l2_reconciliation_no_delete BEFORE DELETE ON l2_reconciliation
BEGIN SELECT RAISE(ABORT, 'l2_reconciliation is never deleted'); END;
CREATE TRIGGER l2_reconciliation_finalised_is_final BEFORE UPDATE ON l2_reconciliation
WHEN OLD.state = 'finalised'
BEGIN SELECT RAISE(ABORT, 'a finalised reconciliation is never changed'); END;
