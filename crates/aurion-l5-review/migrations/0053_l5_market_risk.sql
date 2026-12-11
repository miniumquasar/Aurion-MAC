-- Migration 0053: fixed or floating rate per facility. Insert-only; one map, the highest version is current.
CREATE TABLE l5_rate_basis_version (
    map_id INTEGER NOT NULL CHECK (map_id = 1),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (map_id, version)
) STRICT;
CREATE TRIGGER l5_rate_basis_version_no_update BEFORE UPDATE ON l5_rate_basis_version
BEGIN SELECT RAISE(ABORT, 'l5_rate_basis_version is insert-only'); END;
CREATE TRIGGER l5_rate_basis_version_no_delete BEFORE DELETE ON l5_rate_basis_version
BEGIN SELECT RAISE(ABORT, 'l5_rate_basis_version is insert-only'); END;
