-- Migration 0032: recurring journals. Insert-only; a save adds a version, a run adds occurrences.
CREATE TABLE l5_recurring_journal_version (
    recurring_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (recurring_id, version)
) STRICT;
CREATE TRIGGER l5_recurring_journal_version_no_update BEFORE UPDATE ON l5_recurring_journal_version
BEGIN SELECT RAISE(ABORT, 'l5_recurring_journal_version is insert-only'); END;
CREATE TRIGGER l5_recurring_journal_version_no_delete BEFORE DELETE ON l5_recurring_journal_version
BEGIN SELECT RAISE(ABORT, 'l5_recurring_journal_version is insert-only'); END;
-- One row per date a draft was made for: the primary key refuses a second draft for the date.
CREATE TABLE l5_recurring_occurrence (
    recurring_id INTEGER NOT NULL,
    occurrence_date TEXT NOT NULL,
    version INTEGER NOT NULL,
    draft_id INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (recurring_id, occurrence_date)
) STRICT;
CREATE TRIGGER l5_recurring_occurrence_no_update BEFORE UPDATE ON l5_recurring_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_recurring_occurrence is insert-only'); END;
CREATE TRIGGER l5_recurring_occurrence_no_delete BEFORE DELETE ON l5_recurring_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_recurring_occurrence is insert-only'); END;
