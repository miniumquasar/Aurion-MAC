-- Migration 0060: what the guided exit from the cash accounting scheme released (AC23,
-- HMRC VAT Notice 731 section 6); insert-only. A source listed here releases nothing more.
CREATE TABLE l2_cash_exit (
    exit_row_id INTEGER PRIMARY KEY,
    release_document_id INTEGER NOT NULL,
    source_document_id INTEGER NOT NULL,
    source_component_id INTEGER NOT NULL,
    line_index INTEGER NOT NULL,
    base_minor INTEGER NOT NULL,
    tax_minor INTEGER NOT NULL,
    exit_date TEXT NOT NULL
) STRICT;
CREATE INDEX l2_cash_exit_by_source ON l2_cash_exit (source_document_id);
CREATE TRIGGER l2_cash_exit_no_update BEFORE UPDATE ON l2_cash_exit
BEGIN SELECT RAISE(ABORT, 'l2_cash_exit is insert-only'); END;
CREATE TRIGGER l2_cash_exit_no_delete BEFORE DELETE ON l2_cash_exit
BEGIN SELECT RAISE(ABORT, 'l2_cash_exit is insert-only'); END;
