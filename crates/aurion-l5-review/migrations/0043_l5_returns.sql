-- Migration 0043: the capital structure assumptions. Insert-only; a save adds a version, and the
-- highest version is current. There is one structure.
CREATE TABLE l5_capital_structure_version (
    structure_id INTEGER NOT NULL CHECK (structure_id = 1),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (structure_id, version)
) STRICT;
CREATE TRIGGER l5_capital_structure_version_no_update BEFORE UPDATE ON l5_capital_structure_version
BEGIN SELECT RAISE(ABORT, 'l5_capital_structure_version is insert-only'); END;
CREATE TRIGGER l5_capital_structure_version_no_delete BEFORE DELETE ON l5_capital_structure_version
BEGIN SELECT RAISE(ABORT, 'l5_capital_structure_version is insert-only'); END;
