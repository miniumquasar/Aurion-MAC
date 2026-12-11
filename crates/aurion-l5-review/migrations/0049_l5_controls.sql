-- Migration 0049: controls, their tests and the certification of a month. Insert-only; a save adds
-- a version of a control and the highest version is current. A test or a certification is a row.
CREATE TABLE l5_control_version (
    control_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    definition TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (control_id, version)
) STRICT;
CREATE TRIGGER l5_control_version_no_update BEFORE UPDATE ON l5_control_version
BEGIN SELECT RAISE(ABORT, 'l5_control_version is insert-only'); END;
CREATE TRIGGER l5_control_version_no_delete BEFORE DELETE ON l5_control_version
BEGIN SELECT RAISE(ABORT, 'l5_control_version is insert-only'); END;
CREATE TABLE l5_control_test (
    control_id INTEGER NOT NULL,
    test_no INTEGER NOT NULL CHECK (test_no >= 1),
    fiscal_year_id INTEGER NOT NULL,
    month TEXT NOT NULL CHECK (length(month) = 7),
    control_version INTEGER NOT NULL,
    tested_on TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('passed', 'failed')),
    evidence TEXT NOT NULL CHECK (length(trim(evidence)) > 0),
    attachment_id INTEGER,
    tested_by TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    PRIMARY KEY (control_id, test_no)
) STRICT;
CREATE TRIGGER l5_control_test_no_update BEFORE UPDATE ON l5_control_test
BEGIN SELECT RAISE(ABORT, 'l5_control_test is insert-only'); END;
CREATE TRIGGER l5_control_test_no_delete BEFORE DELETE ON l5_control_test
BEGIN SELECT RAISE(ABORT, 'l5_control_test is insert-only'); END;
CREATE TABLE l5_control_certification (
    fiscal_year_id INTEGER NOT NULL,
    month TEXT NOT NULL CHECK (length(month) = 7),
    statement TEXT NOT NULL CHECK (length(trim(statement)) > 0),
    certified_by TEXT NOT NULL,
    certified_at TEXT NOT NULL,
    PRIMARY KEY (fiscal_year_id, month)
) STRICT;
CREATE TRIGGER l5_control_certification_no_update BEFORE UPDATE ON l5_control_certification
BEGIN SELECT RAISE(ABORT, 'l5_control_certification is insert-only'); END;
CREATE TRIGGER l5_control_certification_no_delete BEFORE DELETE ON l5_control_certification
BEGIN SELECT RAISE(ABORT, 'l5_control_certification is insert-only'); END;
