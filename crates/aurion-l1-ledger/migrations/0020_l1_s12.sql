-- Migration 0020: the L1 table change of S12, stage A.
--
-- The OpeningBalance document type (S12) is numbered in its own journal OB. A book
-- that exists before this migration gets the journal here; a new book gets it from
-- `create_book`. The document type is stored as free text, so no table changes.

INSERT INTO l1_journal (book_id, code, name)
SELECT book.book_id, 'OB', 'Opening balances' FROM l1_book AS book
WHERE NOT EXISTS (
    SELECT 1 FROM l1_journal AS journal
    WHERE journal.book_id = book.book_id AND journal.code = 'OB');
