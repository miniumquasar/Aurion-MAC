-- Migration 0028: batch approval (S37).
--
-- A batch is one human act that released a set of Blue proposals together. The set is named by
-- the ids and a digest of them. A batch is never changed: its reversal is a second insert-only
-- row, written in the same unit as the reversal documents.

CREATE TABLE l5_batch (
    batch_id INTEGER PRIMARY KEY,
    digest TEXT NOT NULL,
    proposal_ids TEXT NOT NULL,
    approved_by TEXT NOT NULL,
    approved_at TEXT NOT NULL
) STRICT;

CREATE TABLE l5_batch_reversal (
    batch_id INTEGER PRIMARY KEY REFERENCES l5_batch (batch_id),
    reversed_by TEXT NOT NULL,
    reversed_at TEXT NOT NULL
) STRICT;

CREATE TRIGGER l5_batch_no_update BEFORE UPDATE ON l5_batch
BEGIN SELECT RAISE(ABORT, 'l5_batch is insert-only'); END;
CREATE TRIGGER l5_batch_no_delete BEFORE DELETE ON l5_batch
BEGIN SELECT RAISE(ABORT, 'l5_batch is insert-only'); END;
CREATE TRIGGER l5_batch_reversal_no_update BEFORE UPDATE ON l5_batch_reversal
BEGIN SELECT RAISE(ABORT, 'l5_batch_reversal is insert-only'); END;
CREATE TRIGGER l5_batch_reversal_no_delete BEFORE DELETE ON l5_batch_reversal
BEGIN SELECT RAISE(ABORT, 'l5_batch_reversal is insert-only'); END;
