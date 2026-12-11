-- Migration 0036: continuous audit. A person's review of one held journal, with the reason.
-- Insert-only; a review adds a version and the highest version is current.
CREATE TABLE l5_audit_review (
    document_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    reason TEXT NOT NULL,
    reviewed_by TEXT NOT NULL,
    reviewed_at TEXT NOT NULL,
    PRIMARY KEY (document_id, version)
) STRICT;
CREATE TRIGGER l5_audit_review_no_update BEFORE UPDATE ON l5_audit_review
BEGIN SELECT RAISE(ABORT, 'l5_audit_review is insert-only'); END;
CREATE TRIGGER l5_audit_review_no_delete BEFORE DELETE ON l5_audit_review
BEGIN SELECT RAISE(ABORT, 'l5_audit_review is insert-only'); END;
