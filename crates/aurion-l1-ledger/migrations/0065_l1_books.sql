-- Migration 0065: the L1 table change of the multi-book gate (INV-X03, owner
-- go-ahead of 25 December 2026).
--
-- A second book sits beside the statutory book of the vault: it recognises the same
-- documents under its own policy set (opaque text here; L3 reads it). Its postings are
-- its own rows, tagged with its id, written in the same unit as the document, so one
-- document keeps one number in every book. The statutory postings stay in l1_posting,
-- unchanged. A vault in single-country mode never has a row here.

CREATE TABLE l1_second_book (
    second_book_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    name TEXT NOT NULL CHECK (length(name) > 0),
    policy_set TEXT NOT NULL CHECK (length(policy_set) > 0),
    UNIQUE (book_id, name)
) STRICT;

CREATE TRIGGER l1_second_book_no_update BEFORE UPDATE ON l1_second_book
BEGIN SELECT RAISE(ABORT, 'l1_second_book is insert-only'); END;
CREATE TRIGGER l1_second_book_no_delete BEFORE DELETE ON l1_second_book
BEGIN SELECT RAISE(ABORT, 'l1_second_book is insert-only'); END;

CREATE TABLE l1_second_posting (
    document_id INTEGER NOT NULL REFERENCES l1_document (document_id),
    second_book_id INTEGER NOT NULL REFERENCES l1_second_book (second_book_id),
    posting_index INTEGER NOT NULL CHECK (posting_index >= 0),
    account_id INTEGER NOT NULL REFERENCES l1_account (account_id),
    amount_minor INTEGER NOT NULL,
    PRIMARY KEY (document_id, second_book_id, posting_index)
) STRICT;

CREATE TRIGGER l1_second_posting_no_update BEFORE UPDATE ON l1_second_posting
BEGIN SELECT RAISE(ABORT, 'l1_second_posting is insert-only'); END;
CREATE TRIGGER l1_second_posting_no_delete BEFORE DELETE ON l1_second_posting
BEGIN SELECT RAISE(ABORT, 'l1_second_posting is insert-only'); END;
