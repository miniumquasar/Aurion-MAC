-- Migration 0041: borrowing facilities and covenants. Insert-only; a save adds a version.
CREATE TABLE l5_facility_version (
    facility_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (facility_id, version)
) STRICT;
CREATE TRIGGER l5_facility_version_no_update BEFORE UPDATE ON l5_facility_version
BEGIN SELECT RAISE(ABORT, 'l5_facility_version is insert-only'); END;
CREATE TRIGGER l5_facility_version_no_delete BEFORE DELETE ON l5_facility_version
BEGIN SELECT RAISE(ABORT, 'l5_facility_version is insert-only'); END;
CREATE TABLE l5_covenant_version (
    covenant_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (covenant_id, version)
) STRICT;
CREATE TRIGGER l5_covenant_version_no_update BEFORE UPDATE ON l5_covenant_version
BEGIN SELECT RAISE(ABORT, 'l5_covenant_version is insert-only'); END;
CREATE TRIGGER l5_covenant_version_no_delete BEFORE DELETE ON l5_covenant_version
BEGIN SELECT RAISE(ABORT, 'l5_covenant_version is insert-only'); END;
