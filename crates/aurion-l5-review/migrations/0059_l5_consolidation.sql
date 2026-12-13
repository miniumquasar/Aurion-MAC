-- Migration 0059: consolidation. Insert-only; an entity return imported is a row, and a save adds
-- a version of a consolidation whose highest version is current. The worksheet is not stored: its
-- figures are worked out from these rows each time.
CREATE TABLE l5_consolidation_version (
    consolidation_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (consolidation_id, version)
) STRICT;
CREATE TRIGGER l5_consolidation_version_no_update BEFORE UPDATE ON l5_consolidation_version
BEGIN SELECT RAISE(ABORT, 'l5_consolidation_version is insert-only'); END;
CREATE TRIGGER l5_consolidation_version_no_delete BEFORE DELETE ON l5_consolidation_version
BEGIN SELECT RAISE(ABORT, 'l5_consolidation_version is insert-only'); END;
CREATE TABLE l5_consolidation_return (
    sha256 TEXT NOT NULL PRIMARY KEY CHECK (length(sha256) = 64),
    canonical TEXT NOT NULL,
    entity TEXT NOT NULL,
    currency TEXT NOT NULL,
    period_end TEXT NOT NULL,
    imported_by TEXT NOT NULL,
    imported_at TEXT NOT NULL
) STRICT;
CREATE TRIGGER l5_consolidation_return_no_update BEFORE UPDATE ON l5_consolidation_return
BEGIN SELECT RAISE(ABORT, 'l5_consolidation_return is insert-only'); END;
CREATE TRIGGER l5_consolidation_return_no_delete BEFORE DELETE ON l5_consolidation_return
BEGIN SELECT RAISE(ABORT, 'l5_consolidation_return is insert-only'); END;
