-- Migration 0042: revenue recognition. Insert-only; a save adds a version, a run adds occurrences.
CREATE TABLE l5_revenue_contract_version (
    contract_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (contract_id, version)
) STRICT;
CREATE TRIGGER l5_revenue_contract_version_no_update BEFORE UPDATE ON l5_revenue_contract_version
BEGIN SELECT RAISE(ABORT, 'l5_revenue_contract_version is insert-only'); END;
CREATE TRIGGER l5_revenue_contract_version_no_delete BEFORE DELETE ON l5_revenue_contract_version
BEGIN SELECT RAISE(ABORT, 'l5_revenue_contract_version is insert-only'); END;
-- One row per obligation and date a recognition draft was made for: the primary key refuses a
-- second draft. `obligation` is the obligation's place in the contract, from 1.
CREATE TABLE l5_revenue_occurrence (
    contract_id INTEGER NOT NULL,
    obligation INTEGER NOT NULL CHECK (obligation >= 1),
    recognised_on TEXT NOT NULL,
    version INTEGER NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    draft_id INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (contract_id, obligation, recognised_on)
) STRICT;
CREATE TRIGGER l5_revenue_occurrence_no_update BEFORE UPDATE ON l5_revenue_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_revenue_occurrence is insert-only'); END;
CREATE TRIGGER l5_revenue_occurrence_no_delete BEFORE DELETE ON l5_revenue_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_revenue_occurrence is insert-only'); END;
