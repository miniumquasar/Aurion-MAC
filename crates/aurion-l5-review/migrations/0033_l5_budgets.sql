-- Migration 0033: budgets. One budget per fiscal year. Insert-only; a save adds a version.
CREATE TABLE l5_budget_version (
    fiscal_year_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    lines TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (fiscal_year_id, version)
) STRICT;
CREATE TRIGGER l5_budget_version_no_update BEFORE UPDATE ON l5_budget_version
BEGIN SELECT RAISE(ABORT, 'l5_budget_version is insert-only'); END;
CREATE TRIGGER l5_budget_version_no_delete BEFORE DELETE ON l5_budget_version
BEGIN SELECT RAISE(ABORT, 'l5_budget_version is insert-only'); END;
