-- Migration 0019: the stored return drafts of S11.
--
-- `l3.report_maps.prepare_return` stores the draft it built, as text, in the unit that moves
-- the statutory period to Prepared. Insert-only: a new preparation writes a new row.

CREATE TABLE l3_return_draft (
    return_draft_id INTEGER PRIMARY KEY,
    statutory_period_id INTEGER NOT NULL,
    obligation TEXT NOT NULL,
    body TEXT NOT NULL,
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE INDEX l3_return_draft_by_period ON l3_return_draft (statutory_period_id);

CREATE TRIGGER l3_return_draft_no_update BEFORE UPDATE ON l3_return_draft
BEGIN SELECT RAISE(ABORT, 'l3_return_draft is insert-only'); END;
CREATE TRIGGER l3_return_draft_no_delete BEFORE DELETE ON l3_return_draft
BEGIN SELECT RAISE(ABORT, 'l3_return_draft is insert-only'); END;
