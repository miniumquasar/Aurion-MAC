-- Migration 0044: the corporate tax computations. Insert-only; a save adds a version, and the
-- highest version is current. A run adds an occurrence.
CREATE TABLE l5_tax_computation_version (
    computation_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (computation_id, version)
) STRICT;
CREATE TRIGGER l5_tax_computation_version_no_update BEFORE UPDATE ON l5_tax_computation_version
BEGIN SELECT RAISE(ABORT, 'l5_tax_computation_version is insert-only'); END;
CREATE TRIGGER l5_tax_computation_version_no_delete BEFORE DELETE ON l5_tax_computation_version
BEGIN SELECT RAISE(ABORT, 'l5_tax_computation_version is insert-only'); END;
-- One row per version a tax journal draft was made for: the primary key refuses a second draft.
CREATE TABLE l5_tax_occurrence (
    fiscal_year_id INTEGER NOT NULL,
    version INTEGER NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor <> 0),
    draft_id INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (fiscal_year_id, version)
) STRICT;
CREATE TRIGGER l5_tax_occurrence_no_update BEFORE UPDATE ON l5_tax_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_tax_occurrence is insert-only'); END;
CREATE TRIGGER l5_tax_occurrence_no_delete BEFORE DELETE ON l5_tax_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_tax_occurrence is insert-only'); END;
