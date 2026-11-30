-- Migration 0023: the opening balance lines of S12.
--
-- An OpeningBalance document holds many lines on the AR and AP control accounts, for many
-- contacts, so a contact cannot be one fact of the whole document. Each such line is one
-- open item: this table holds its contact, reference and due date, insert-only.
--
-- An allocation names the item it settles by document and, for an opening balance line,
-- by line. A NULL line means the whole document, as before.

CREATE TABLE l2_opening_line (
    document_id INTEGER NOT NULL,
    line_index INTEGER NOT NULL CHECK (line_index >= 0),
    contact_id INTEGER NOT NULL,
    reference TEXT CHECK (reference IS NULL OR reference <> ''),
    due_date TEXT,
    PRIMARY KEY (document_id, line_index)
) STRICT;

CREATE INDEX l2_opening_line_by_contact ON l2_opening_line (contact_id);

CREATE TRIGGER l2_opening_line_no_update BEFORE UPDATE ON l2_opening_line
BEGIN SELECT RAISE(ABORT, 'l2_opening_line is insert-only'); END;
CREATE TRIGGER l2_opening_line_no_delete BEFORE DELETE ON l2_opening_line
BEGIN SELECT RAISE(ABORT, 'l2_opening_line is insert-only'); END;

ALTER TABLE l2_allocation ADD COLUMN from_line INTEGER CHECK (from_line IS NULL OR from_line >= 0);
ALTER TABLE l2_allocation ADD COLUMN to_line INTEGER CHECK (to_line IS NULL OR to_line >= 0);
