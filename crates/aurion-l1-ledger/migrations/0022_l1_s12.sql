-- Migration 0022: the L1 table change of S12, stage C.
--
-- Numbering per fiscal year (D-131). `number` stays the gapless running number of the
-- journal and is unique there, so it is never reused under either scheme. A document
-- posted while the book's numbering scheme is `per_fiscal_year` also records the
-- fiscal-year prefix (the year the fiscal year starts in) and its own number inside
-- (journal, prefix); that number restarts at 1 in each fiscal year. A document posted
-- under `continuous` leaves both columns NULL, so no existing document changes.

ALTER TABLE l1_document ADD COLUMN number_prefix TEXT CHECK (number_prefix <> '');
ALTER TABLE l1_document ADD COLUMN fiscal_number INTEGER CHECK (fiscal_number >= 1);

CREATE UNIQUE INDEX l1_document_fiscal_number
    ON l1_document (journal_id, number_prefix, fiscal_number)
    WHERE number_prefix IS NOT NULL;
