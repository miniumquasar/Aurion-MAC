-- Migration 0052: merger and acquisition deals and their terms. Insert-only; a save adds a version.
CREATE TABLE l5_deal_version (
    deal_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (deal_id, version)
) STRICT;
CREATE TRIGGER l5_deal_version_no_update BEFORE UPDATE ON l5_deal_version
BEGIN SELECT RAISE(ABORT, 'l5_deal_version is insert-only'); END;
CREATE TRIGGER l5_deal_version_no_delete BEFORE DELETE ON l5_deal_version
BEGIN SELECT RAISE(ABORT, 'l5_deal_version is insert-only'); END;
