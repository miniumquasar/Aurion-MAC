-- Migration 0051: shareholder returns. Insert-only; a save adds a version, a dividend draft adds an
-- occurrence. There is one distributable reserves map, and its highest version is current.
CREATE TABLE l5_distributable_map_version (
    map_id INTEGER NOT NULL CHECK (map_id = 1),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (map_id, version)
) STRICT;
CREATE TRIGGER l5_distributable_map_version_no_update BEFORE UPDATE ON l5_distributable_map_version
BEGIN SELECT RAISE(ABORT, 'l5_distributable_map_version is insert-only'); END;
CREATE TRIGGER l5_distributable_map_version_no_delete BEFORE DELETE ON l5_distributable_map_version
BEGIN SELECT RAISE(ABORT, 'l5_distributable_map_version is insert-only'); END;
CREATE TABLE l5_shareholder_return_version (
    proposal_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (proposal_id, version)
) STRICT;
CREATE TRIGGER l5_shareholder_return_version_no_update BEFORE UPDATE ON l5_shareholder_return_version
BEGIN SELECT RAISE(ABORT, 'l5_shareholder_return_version is insert-only'); END;
CREATE TRIGGER l5_shareholder_return_version_no_delete BEFORE DELETE ON l5_shareholder_return_version
BEGIN SELECT RAISE(ABORT, 'l5_shareholder_return_version is insert-only'); END;
-- One row per version a dividend draft was made for, with the figures it was checked against: the
-- primary key refuses a second draft.
CREATE TABLE l5_shareholder_return_occurrence (
    proposal_id INTEGER NOT NULL,
    version INTEGER NOT NULL,
    dated_on TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    reserves_minor INTEGER NOT NULL,
    earlier_minor INTEGER NOT NULL,
    debit_account_id INTEGER NOT NULL,
    payable_account_id INTEGER NOT NULL,
    draft_id INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (proposal_id, version)
) STRICT;
CREATE TRIGGER l5_shareholder_return_occurrence_no_update BEFORE UPDATE ON l5_shareholder_return_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_shareholder_return_occurrence is insert-only'); END;
CREATE TRIGGER l5_shareholder_return_occurrence_no_delete BEFORE DELETE ON l5_shareholder_return_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_shareholder_return_occurrence is insert-only'); END;
