-- Migration 0010: the supersession link of S08.
--
-- Reopening a Finalised reconciliation creates a superseding Draft; the earlier
-- one stays Finalised and is linked to it by a row here (D-59). Insert-only.

CREATE TABLE l2_reconciliation_supersession (
    earlier_id INTEGER PRIMARY KEY REFERENCES l2_reconciliation (reconciliation_id),
    later_id INTEGER NOT NULL UNIQUE REFERENCES l2_reconciliation (reconciliation_id),
    reason TEXT NOT NULL,
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE TRIGGER l2_reconciliation_supersession_no_update BEFORE UPDATE ON l2_reconciliation_supersession
BEGIN SELECT RAISE(ABORT, 'l2_reconciliation_supersession is insert-only'); END;
CREATE TRIGGER l2_reconciliation_supersession_no_delete BEFORE DELETE ON l2_reconciliation_supersession
BEGIN SELECT RAISE(ABORT, 'l2_reconciliation_supersession is insert-only'); END;
