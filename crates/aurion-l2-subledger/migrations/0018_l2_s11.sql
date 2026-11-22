-- Migration 0018: the tax releases of S11 (payment-basis accounting).
--
-- Each TaxRelease document moves, per deferred component, the base and the tax that
-- an allocation (or un-allocation) releases. One row per released component, written
-- in the unit of the allocation, insert-only: a release is undone by the negative
-- release of an un-allocation, never by an update.

CREATE TABLE l2_tax_release (
    release_row_id INTEGER PRIMARY KEY,
    release_document_id INTEGER NOT NULL,
    allocation_id INTEGER NOT NULL REFERENCES l2_allocation (allocation_id),
    source_document_id INTEGER NOT NULL,
    source_component_id INTEGER NOT NULL,
    line_index INTEGER NOT NULL,
    base_minor INTEGER NOT NULL,
    tax_minor INTEGER NOT NULL,
    reference_date TEXT NOT NULL
) STRICT;

CREATE INDEX l2_tax_release_by_source ON l2_tax_release (source_document_id);
CREATE INDEX l2_tax_release_by_document ON l2_tax_release (release_document_id);

CREATE TRIGGER l2_tax_release_no_update BEFORE UPDATE ON l2_tax_release
BEGIN SELECT RAISE(ABORT, 'l2_tax_release is insert-only'); END;
CREATE TRIGGER l2_tax_release_no_delete BEFORE DELETE ON l2_tax_release
BEGIN SELECT RAISE(ABORT, 'l2_tax_release is insert-only'); END;
