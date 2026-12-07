-- Migration 0026: the checklist rules of a pinned pack (S14).
--
-- `l3.rate_tables.pin_pack_set` copies the national pack's `ChecklistRules` into the vault in
-- the pin-set unit, so the month-end checklist reads stored data and never a pack file.
-- Insert-only: a new pin set writes its own rows; the newest pin set's rows are the ones in force.

CREATE TABLE l3_checklist_rule (
    pin_set_id INTEGER NOT NULL REFERENCES l3_pin_set (pin_set_id),
    item_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    label_key TEXT NOT NULL,
    params TEXT,
    PRIMARY KEY (pin_set_id, item_id)
) STRICT;

CREATE TRIGGER l3_checklist_rule_no_update BEFORE UPDATE ON l3_checklist_rule
BEGIN SELECT RAISE(ABORT, 'l3_checklist_rule is insert-only'); END;
CREATE TRIGGER l3_checklist_rule_no_delete BEFORE DELETE ON l3_checklist_rule
BEGIN SELECT RAISE(ABORT, 'l3_checklist_rule is insert-only'); END;
