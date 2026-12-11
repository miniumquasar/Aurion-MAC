-- Migration 0047: valuations and their assumptions. Insert-only; a save adds a version.
CREATE TABLE l5_valuation_version (
    valuation_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (valuation_id, version)
) STRICT;
CREATE TRIGGER l5_valuation_version_no_update BEFORE UPDATE ON l5_valuation_version
BEGIN SELECT RAISE(ABORT, 'l5_valuation_version is insert-only'); END;
CREATE TRIGGER l5_valuation_version_no_delete BEFORE DELETE ON l5_valuation_version
BEGIN SELECT RAISE(ABORT, 'l5_valuation_version is insert-only'); END;
