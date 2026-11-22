-- Migration 0017: the L1 table change of S11.
--
-- A statutory period may now be Prepared (Open -> Prepared -> Finalised). SQLite
-- cannot alter a CHECK, so the insert-only state table is rebuilt with the same
-- columns and every existing row, keeping each state_id.

CREATE TABLE l1_statutory_period_state_new (
    state_id INTEGER PRIMARY KEY,
    statutory_period_id INTEGER NOT NULL REFERENCES l1_statutory_period (statutory_period_id),
    state TEXT NOT NULL CHECK (state IN ('open', 'prepared', 'finalised')),
    reason TEXT,
    audit_seq INTEGER NOT NULL
) STRICT;

INSERT INTO l1_statutory_period_state_new (state_id, statutory_period_id, state, reason, audit_seq)
SELECT state_id, statutory_period_id, state, reason, audit_seq FROM l1_statutory_period_state;

DROP TABLE l1_statutory_period_state;

ALTER TABLE l1_statutory_period_state_new RENAME TO l1_statutory_period_state;

CREATE TRIGGER l1_statutory_period_state_no_update BEFORE UPDATE ON l1_statutory_period_state
BEGIN SELECT RAISE(ABORT, 'l1_statutory_period_state is insert-only'); END;
CREATE TRIGGER l1_statutory_period_state_no_delete BEFORE DELETE ON l1_statutory_period_state
BEGIN SELECT RAISE(ABORT, 'l1_statutory_period_state is insert-only'); END;
