-- Migration 0037: credit risk. Insert-only; a save adds a version of the loss rates, a run adds
-- an occurrence.
-- One percent per aged bucket. The highest version is current only while its buckets are the
-- vault's.
CREATE TABLE l5_loss_rate_version (
    version INTEGER PRIMARY KEY CHECK (version >= 1),
    buckets TEXT NOT NULL,
    rates TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL
) STRICT;
CREATE TRIGGER l5_loss_rate_version_no_update BEFORE UPDATE ON l5_loss_rate_version
BEGIN SELECT RAISE(ABORT, 'l5_loss_rate_version is insert-only'); END;
CREATE TRIGGER l5_loss_rate_version_no_delete BEFORE DELETE ON l5_loss_rate_version
BEGIN SELECT RAISE(ABORT, 'l5_loss_rate_version is insert-only'); END;
-- One row per date a provision draft was made for: the primary key refuses a second draft.
CREATE TABLE l5_provision_occurrence (
    as_at TEXT PRIMARY KEY,
    rates_version INTEGER NOT NULL,
    expected_minor INTEGER NOT NULL,
    ledger_minor INTEGER NOT NULL,
    draft_id INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
) STRICT;
CREATE TRIGGER l5_provision_occurrence_no_update BEFORE UPDATE ON l5_provision_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_provision_occurrence is insert-only'); END;
CREATE TRIGGER l5_provision_occurrence_no_delete BEFORE DELETE ON l5_provision_occurrence
BEGIN SELECT RAISE(ABORT, 'l5_provision_occurrence is insert-only'); END;
