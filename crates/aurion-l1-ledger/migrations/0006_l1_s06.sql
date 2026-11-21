-- Migration 0006: the L1 additions of S06.
--
-- Every account flagged Bank has its own journal BK-<account code>, in which the
-- receipts and payments of that account are numbered. A bank account saved
-- after this migration gets its journal from `l1.chart.save_account`; the books
-- that already have one get it here.

INSERT INTO l1_journal (book_id, code, name)
SELECT account.book_id, 'BK-' || version.code, 'Bank ' || version.code
FROM l1_account AS account
JOIN l1_account_version AS version ON version.account_id = account.account_id
WHERE version.control_kind = 'bank'
  AND version.version = (
      SELECT MAX(latest.version) FROM l1_account_version AS latest
      WHERE latest.account_id = account.account_id)
  AND NOT EXISTS (
      SELECT 1 FROM l1_journal AS journal
      WHERE journal.book_id = account.book_id AND journal.code = 'BK-' || version.code);
