-- Migration 0005: the L1 additions of S05.
--
-- The received date joins the neutral date fields of a document (D-100; L1
-- stores it, only cartridges interpret it), and the journal PJ is added for
-- the books that already exist. A book made after this migration gets PJ from
-- `l1.chart.create_book`.

ALTER TABLE l1_document ADD COLUMN received_date TEXT;

INSERT INTO l1_journal (book_id, code, name)
SELECT book.book_id, 'PJ', 'Purchases' FROM l1_book AS book
WHERE NOT EXISTS (
    SELECT 1 FROM l1_journal AS journal
    WHERE journal.book_id = book.book_id AND journal.code = 'PJ');
