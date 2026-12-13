-- Migration 0057: transfer pricing policies and their recorded tests. Insert-only; a save adds a
-- version of a policy and the highest version is current. A test is a row.
CREATE TABLE l5_transfer_pricing_version (
    policy_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (policy_id, version)
) STRICT;
CREATE TRIGGER l5_transfer_pricing_version_no_update BEFORE UPDATE ON l5_transfer_pricing_version
BEGIN SELECT RAISE(ABORT, 'l5_transfer_pricing_version is insert-only'); END;
CREATE TRIGGER l5_transfer_pricing_version_no_delete BEFORE DELETE ON l5_transfer_pricing_version
BEGIN SELECT RAISE(ABORT, 'l5_transfer_pricing_version is insert-only'); END;
CREATE TABLE l5_transfer_pricing_test (
    policy_id INTEGER NOT NULL,
    test_no INTEGER NOT NULL CHECK (test_no >= 1),
    policy_version INTEGER NOT NULL,
    from_date TEXT NOT NULL,
    to_date TEXT NOT NULL,
    tested_measure TEXT NOT NULL CHECK (tested_measure IN ('markup_on_cost', 'gross_margin')),
    lower TEXT NOT NULL,
    upper TEXT NOT NULL,
    cost_base TEXT NOT NULL,
    net_sales TEXT NOT NULL,
    result TEXT,
    outcome TEXT NOT NULL CHECK (outcome IN ('within', 'below', 'above', 'not_computable')),
    tested_by TEXT NOT NULL,
    tested_at TEXT NOT NULL,
    PRIMARY KEY (policy_id, test_no)
) STRICT;
CREATE TRIGGER l5_transfer_pricing_test_no_update BEFORE UPDATE ON l5_transfer_pricing_test
BEGIN SELECT RAISE(ABORT, 'l5_transfer_pricing_test is insert-only'); END;
CREATE TRIGGER l5_transfer_pricing_test_no_delete BEFORE DELETE ON l5_transfer_pricing_test
BEGIN SELECT RAISE(ABORT, 'l5_transfer_pricing_test is insert-only'); END;
