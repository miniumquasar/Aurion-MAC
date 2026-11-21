-- Migration 0007: the allocation table of S06.
--
-- An allocation settles part of an invoice or bill with part of a receipt or
-- payment. A row is immutable: an un-allocation is a new row that names the
-- allocation it cancels (D-58). An allocation writes no posting. Open amounts
-- are derived from the live rows and are never stored.

CREATE TABLE l2_allocation (
    allocation_id INTEGER PRIMARY KEY,
    from_document_id INTEGER NOT NULL,
    to_document_id INTEGER NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    date TEXT NOT NULL,
    cancels_allocation_id INTEGER REFERENCES l2_allocation (allocation_id),
    idempotency_key TEXT NOT NULL UNIQUE,
    audit_seq INTEGER NOT NULL
) STRICT;

-- One allocation is cancelled at most once.
CREATE UNIQUE INDEX l2_allocation_one_cancel
    ON l2_allocation (cancels_allocation_id) WHERE cancels_allocation_id IS NOT NULL;
CREATE INDEX l2_allocation_from ON l2_allocation (from_document_id);
CREATE INDEX l2_allocation_to ON l2_allocation (to_document_id);

CREATE TRIGGER l2_allocation_no_update BEFORE UPDATE ON l2_allocation
BEGIN SELECT RAISE(ABORT, 'l2_allocation is insert-only'); END;
CREATE TRIGGER l2_allocation_no_delete BEFORE DELETE ON l2_allocation
BEGIN SELECT RAISE(ABORT, 'l2_allocation is insert-only'); END;
