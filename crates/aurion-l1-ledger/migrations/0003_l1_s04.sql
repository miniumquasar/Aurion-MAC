-- Migration 0003: the L1 additions of S04.
--
-- The neutral date fields of a document beyond its accounting date (D-100;
-- L1 stores them, only cartridges interpret them), the tax components of D-55
-- (insert-only, one row per component of a line), and the journal SJ for the
-- books that already exist. A book made after this migration gets SJ from
-- `l1.chart.create_book`.

ALTER TABLE l1_document ADD COLUMN document_date TEXT;
ALTER TABLE l1_document ADD COLUMN supply_date TEXT;
ALTER TABLE l1_document ADD COLUMN due_date TEXT;

CREATE TABLE l1_tax_component (
    document_id INTEGER NOT NULL REFERENCES l1_document (document_id),
    line_index INTEGER NOT NULL CHECK (line_index >= 0),
    component_id INTEGER NOT NULL CHECK (component_id >= 0),
    role TEXT NOT NULL CHECK (role IN (
        'output', 'input_recoverable', 'input_irrecoverable',
        'reverse_charge_output', 'reverse_charge_input',
        'deferred_output', 'deferred_input')),
    base_minor INTEGER NOT NULL,
    tax_minor INTEGER NOT NULL,
    rate TEXT NOT NULL,
    rule_version_ids TEXT NOT NULL,
    deferred INTEGER NOT NULL CHECK (deferred IN (0, 1)),
    obligation_periods TEXT NOT NULL,
    PRIMARY KEY (document_id, line_index, component_id),
    FOREIGN KEY (document_id, line_index) REFERENCES l1_line (document_id, line_index)
) STRICT;

CREATE TRIGGER l1_tax_component_no_update BEFORE UPDATE ON l1_tax_component
BEGIN SELECT RAISE(ABORT, 'l1_tax_component is insert-only'); END;
CREATE TRIGGER l1_tax_component_no_delete BEFORE DELETE ON l1_tax_component
BEGIN SELECT RAISE(ABORT, 'l1_tax_component is insert-only'); END;

INSERT INTO l1_journal (book_id, code, name)
SELECT book.book_id, 'SJ', 'Sales' FROM l1_book AS book
WHERE NOT EXISTS (
    SELECT 1 FROM l1_journal AS journal
    WHERE journal.book_id = book.book_id AND journal.code = 'SJ');
