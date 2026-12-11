-- Migration 0048: a person's review of one version of a saved model. Insert-only.
CREATE TABLE l5_model_review (
    kind TEXT NOT NULL CHECK (kind IN ('forecast', 'driver', 'scenario', 'budget',
        'capital_project', 'credit_loss_matrix', 'capital_structure', 'valuation',
        'tax_computation', 'treatment_skill', 'recurring_journal')),
    object_id INTEGER NOT NULL,
    review_no INTEGER NOT NULL CHECK (review_no >= 1),
    model_version INTEGER NOT NULL CHECK (model_version >= 1),
    outcome TEXT NOT NULL CHECK (outcome IN ('approved', 'changes_needed')),
    note TEXT NOT NULL CHECK (length(trim(note)) > 0),
    reviewed_by TEXT NOT NULL,
    reviewed_at TEXT NOT NULL,
    PRIMARY KEY (kind, object_id, review_no)
) STRICT;
CREATE TRIGGER l5_model_review_no_update BEFORE UPDATE ON l5_model_review
BEGIN SELECT RAISE(ABORT, 'l5_model_review is insert-only'); END;
CREATE TRIGGER l5_model_review_no_delete BEFORE DELETE ON l5_model_review
BEGIN SELECT RAISE(ABORT, 'l5_model_review is insert-only'); END;
