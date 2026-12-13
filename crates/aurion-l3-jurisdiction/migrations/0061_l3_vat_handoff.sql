-- AC24: the VAT handoff record. One row per handoff file written (generated) and per file a
-- filing product gave back (received, reconciled or refused). Insert-only: the history of a
-- handoff, retries included, is never rewritten. AURION files nothing.

CREATE TABLE l3_vat_handoff (
    handoff_row_id INTEGER PRIMARY KEY,
    statutory_period_id INTEGER NOT NULL,
    return_draft_id INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('generated', 'received', 'reconciled', 'refused')),
    attempt INTEGER NOT NULL,
    file_digest TEXT NOT NULL,
    detail TEXT NOT NULL,
    utc TEXT NOT NULL,
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE INDEX l3_vat_handoff_by_period ON l3_vat_handoff (statutory_period_id);

CREATE TRIGGER l3_vat_handoff_no_update BEFORE UPDATE ON l3_vat_handoff
BEGIN SELECT RAISE(ABORT, 'l3_vat_handoff is insert-only'); END;
CREATE TRIGGER l3_vat_handoff_no_delete BEFORE DELETE ON l3_vat_handoff
BEGIN SELECT RAISE(ABORT, 'l3_vat_handoff is insert-only'); END;
