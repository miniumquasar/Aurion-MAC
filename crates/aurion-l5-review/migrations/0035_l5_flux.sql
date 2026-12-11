-- Migration 0035: flux review. The explanation of one account's movement between two periods.
-- Insert-only; a save adds a version and the highest version is current.
CREATE TABLE l5_flux_explanation (
    account_id INTEGER NOT NULL,
    current_from TEXT NOT NULL,
    current_to TEXT NOT NULL,
    prior_from TEXT NOT NULL,
    prior_to TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    explanation TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (account_id, current_from, current_to, prior_from, prior_to, version)
) STRICT;
CREATE TRIGGER l5_flux_explanation_no_update BEFORE UPDATE ON l5_flux_explanation
BEGIN SELECT RAISE(ABORT, 'l5_flux_explanation is insert-only'); END;
CREATE TRIGGER l5_flux_explanation_no_delete BEFORE DELETE ON l5_flux_explanation
BEGIN SELECT RAISE(ABORT, 'l5_flux_explanation is insert-only'); END;
