-- Migration 0045: the accounts mapped to the earnings quality inputs. Insert-only; a save adds a
-- version, and the highest version is current. There is one map.
CREATE TABLE l5_earnings_map_version (
    map_id INTEGER NOT NULL CHECK (map_id = 1),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (map_id, version)
) STRICT;
CREATE TRIGGER l5_earnings_map_version_no_update BEFORE UPDATE ON l5_earnings_map_version
BEGIN SELECT RAISE(ABORT, 'l5_earnings_map_version is insert-only'); END;
CREATE TRIGGER l5_earnings_map_version_no_delete BEFORE DELETE ON l5_earnings_map_version
BEGIN SELECT RAISE(ABORT, 'l5_earnings_map_version is insert-only'); END;
