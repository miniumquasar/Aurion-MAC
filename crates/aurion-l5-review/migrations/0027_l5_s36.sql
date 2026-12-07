-- Migration 0027: the proposal queue and the learning record (S36).
--
-- A proposal is a classification of one statement line, made by a rule (S36) or a model (S39).
-- It holds no amount, confidence, score, probability or reference date (D-65): the amount is
-- read from the source record and the tax is computed by the kernel when the proposal is shown
-- and when it is approved. Its state moves Pending to one of Approved, ApprovedEdited, Rejected,
-- Superseded or Expired and never back.

CREATE TABLE l5_proposal (
    proposal_id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('classification')),
    proposer TEXT NOT NULL CHECK (proposer IN ('rule', 'model')),
    source_line_id INTEGER NOT NULL,
    target_date TEXT NOT NULL,
    pin_set_id INTEGER,
    payload TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'approved', 'approved_edited', 'rejected', 'superseded', 'expired')),
    created_at TEXT NOT NULL,
    decided_at TEXT,
    decided_by TEXT,
    reason TEXT,
    final_payload TEXT,
    document_id INTEGER,
    CHECK ((state = 'pending') = (decided_at IS NULL))
) STRICT;

CREATE INDEX l5_proposal_by_line ON l5_proposal (source_line_id, state);
CREATE INDEX l5_proposal_by_state ON l5_proposal (state, target_date);

-- A decided proposal never changes again.
CREATE TRIGGER l5_proposal_decided_is_final BEFORE UPDATE ON l5_proposal
WHEN OLD.state <> 'pending'
BEGIN SELECT RAISE(ABORT, 'a decided proposal does not change'); END;
CREATE TRIGGER l5_proposal_no_delete BEFORE DELETE ON l5_proposal
BEGIN SELECT RAISE(ABORT, 'l5_proposal is never deleted'); END;
-- The payload and the source never change, even while Pending.
CREATE TRIGGER l5_proposal_payload_is_fixed BEFORE UPDATE ON l5_proposal
WHEN OLD.payload <> NEW.payload OR OLD.source_line_id <> NEW.source_line_id
    OR OLD.target_date <> NEW.target_date OR OLD.proposer <> NEW.proposer
BEGIN SELECT RAISE(ABORT, 'a proposal keeps its payload and its source'); END;

-- What a person changed when approving an edited proposal: the proposal as made and as approved.
-- A learning record is evidence for a later rule index (S37); it posts nothing.
CREATE TABLE l5_learning_record (
    learning_id INTEGER PRIMARY KEY,
    proposal_id INTEGER NOT NULL REFERENCES l5_proposal (proposal_id),
    original_payload TEXT NOT NULL,
    final_payload TEXT NOT NULL,
    recorded_by TEXT NOT NULL,
    recorded_at TEXT NOT NULL
) STRICT;

CREATE TRIGGER l5_learning_record_no_update BEFORE UPDATE ON l5_learning_record
BEGIN SELECT RAISE(ABORT, 'l5_learning_record is insert-only'); END;
CREATE TRIGGER l5_learning_record_no_delete BEFORE DELETE ON l5_learning_record
BEGIN SELECT RAISE(ABORT, 'l5_learning_record is insert-only'); END;
