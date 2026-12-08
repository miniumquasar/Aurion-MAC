-- Migration 0030: proposals of kind match (S37).
--
-- A match proposal pairs one statement line with one ledger posting that `find_candidates` offers
-- for it. It holds no amount, confidence or score: the amount is read from the line and the
-- posting when it is shown and when it is approved. It is a table of its own because the
-- classification proposals of migration 0027 keep their frozen shape. Its state moves Pending to
-- one of Approved, Rejected or Superseded and never back.

CREATE TABLE l5_match_proposal (
    match_proposal_id INTEGER PRIMARY KEY,
    source_line_id INTEGER NOT NULL,
    document_id INTEGER NOT NULL,
    posting_index INTEGER NOT NULL,
    criteria TEXT NOT NULL,
    target_date TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'approved', 'rejected', 'superseded')),
    created_at TEXT NOT NULL,
    decided_at TEXT,
    decided_by TEXT,
    reason TEXT,
    match_id INTEGER,
    CHECK ((state = 'pending') = (decided_at IS NULL))
) STRICT;

CREATE INDEX l5_match_proposal_by_line ON l5_match_proposal (source_line_id, state);

CREATE TRIGGER l5_match_proposal_decided_is_final BEFORE UPDATE ON l5_match_proposal
WHEN OLD.state <> 'pending'
BEGIN SELECT RAISE(ABORT, 'a decided match proposal does not change'); END;
CREATE TRIGGER l5_match_proposal_no_delete BEFORE DELETE ON l5_match_proposal
BEGIN SELECT RAISE(ABORT, 'l5_match_proposal is never deleted'); END;
CREATE TRIGGER l5_match_proposal_source_is_fixed BEFORE UPDATE ON l5_match_proposal
WHEN OLD.source_line_id <> NEW.source_line_id OR OLD.document_id <> NEW.document_id
    OR OLD.posting_index <> NEW.posting_index OR OLD.target_date <> NEW.target_date
BEGIN SELECT RAISE(ABORT, 'a match proposal keeps its source'); END;
