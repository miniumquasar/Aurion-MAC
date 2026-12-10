-- Migration 0034: fixed assets. Insert-only; a save adds a version, a run adds occurrences.
CREATE TABLE l5_asset_version (
    asset_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (asset_id, version)
) STRICT;
CREATE TRIGGER l5_asset_version_no_update BEFORE UPDATE ON l5_asset_version
BEGIN SELECT RAISE(ABORT, 'l5_asset_version is insert-only'); END;
CREATE TRIGGER l5_asset_version_no_delete BEFORE DELETE ON l5_asset_version
BEGIN SELECT RAISE(ABORT, 'l5_asset_version is insert-only'); END;
-- One row per month a depreciation draft was made for: the primary key refuses a second draft.
CREATE TABLE l5_asset_occurrence (
    asset_id INTEGER NOT NULL,
    period_end TEXT NOT NULL,
    version INTEGER NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    draft_id INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (asset_id, period_end)
) STRICT;
CREATE TRIGGER l5_asset_occurrence_no_update BEFORE UPDATE ON l5_asset_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_asset_occurrence is insert-only'); END;
CREATE TRIGGER l5_asset_occurrence_no_delete BEFORE DELETE ON l5_asset_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_asset_occurrence is insert-only'); END;
