-- Migration 0024: the L1 table change of S12, stage F.
--
-- Tracking on lines. A line of a document may carry tracking values (at most one per
-- category, checked before the commit). The rows are written with the document and are
-- insert-only, like the line they belong to; a document with no tracking has no row here,
-- so no existing document changes.

CREATE TABLE l1_line_tracking (
    document_id INTEGER NOT NULL,
    line_index INTEGER NOT NULL,
    value_id INTEGER NOT NULL REFERENCES l1_tracking_value (value_id),
    PRIMARY KEY (document_id, line_index, value_id),
    FOREIGN KEY (document_id, line_index) REFERENCES l1_line (document_id, line_index)
) STRICT;

CREATE TRIGGER l1_line_tracking_no_update BEFORE UPDATE ON l1_line_tracking
BEGIN SELECT RAISE(ABORT, 'l1_line_tracking is insert-only'); END;
CREATE TRIGGER l1_line_tracking_no_delete BEFORE DELETE ON l1_line_tracking
BEGIN SELECT RAISE(ABORT, 'l1_line_tracking is insert-only'); END;
