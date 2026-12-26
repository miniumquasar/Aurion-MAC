-- Migration 0066: the tracking categories of a pinned pack (S16).
--
-- `l3.rate_tables.pin_pack_set` copies the national pack's `TrackingCategories` into the vault
-- in the pin-set unit: the id, the kind (analysis, tax_fact or override_provenance, D-195) and
-- the values of each. The book's own categories of the same names are made from these rows,
-- and a proposal is refused a value of a category whose kind is not analysis.
-- Insert-only: a new pin set writes its own rows; the newest pin set's rows are the ones in force.

CREATE TABLE l3_tracking_category (
    pin_set_id INTEGER NOT NULL REFERENCES l3_pin_set (pin_set_id),
    category_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('analysis', 'tax_fact', 'override_provenance')),
    value_names TEXT NOT NULL,
    PRIMARY KEY (pin_set_id, category_id)
) STRICT;

CREATE TRIGGER l3_tracking_category_no_update BEFORE UPDATE ON l3_tracking_category
BEGIN SELECT RAISE(ABORT, 'l3_tracking_category is insert-only'); END;
CREATE TRIGGER l3_tracking_category_no_delete BEFORE DELETE ON l3_tracking_category
BEGIN SELECT RAISE(ABORT, 'l3_tracking_category is insert-only'); END;
