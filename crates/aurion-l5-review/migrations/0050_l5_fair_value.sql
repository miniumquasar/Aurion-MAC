-- Migration 0050: fair value. Insert-only; a save adds a version, a remeasurement adds an occurrence.
CREATE TABLE l5_fair_value_version (
    item_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (item_id, version)
) STRICT;
CREATE TRIGGER l5_fair_value_version_no_update BEFORE UPDATE ON l5_fair_value_version
BEGIN SELECT RAISE(ABORT, 'l5_fair_value_version is insert-only'); END;
CREATE TRIGGER l5_fair_value_version_no_delete BEFORE DELETE ON l5_fair_value_version
BEGIN SELECT RAISE(ABORT, 'l5_fair_value_version is insert-only'); END;
-- One row per version a remeasurement draft was made for: the primary key refuses a second draft.
CREATE TABLE l5_fair_value_occurrence (
    item_id INTEGER NOT NULL,
    version INTEGER NOT NULL,
    measured_on TEXT NOT NULL,
    carrying_minor INTEGER NOT NULL,
    difference_minor INTEGER NOT NULL CHECK (difference_minor <> 0),
    gain_loss_account_id INTEGER NOT NULL,
    draft_id INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (item_id, version)
) STRICT;
CREATE TRIGGER l5_fair_value_occurrence_no_update BEFORE UPDATE ON l5_fair_value_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_fair_value_occurrence is insert-only'); END;
CREATE TRIGGER l5_fair_value_occurrence_no_delete BEFORE DELETE ON l5_fair_value_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_fair_value_occurrence is insert-only'); END;
