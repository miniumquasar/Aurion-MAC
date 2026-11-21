-- Migration 0009: the L1 `period` tables of S08.
--
-- Fiscal years, the ledger policy, the lock date, statutory periods and
-- management slices are insert-only records: a change is a new row (D-102), and
-- no row is ever updated or deleted. The Default policy version and the journal
-- CL are inserted for the books that exist when the migration runs; a book made
-- after it gets them from `l1.chart.create_book`.

CREATE TABLE l1_fiscal_year (
    fiscal_year_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    adjustment_period INTEGER NOT NULL CHECK (adjustment_period IN (0, 1)),
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE TABLE l1_ledger_policy_version (
    policy_version_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    valid_from TEXT NOT NULL,
    year_reopen_allowed INTEGER NOT NULL CHECK (year_reopen_allowed IN (0, 1)),
    adjustment_period_allowed INTEGER NOT NULL CHECK (adjustment_period_allowed IN (0, 1)),
    lock_move_back_allowed INTEGER NOT NULL CHECK (lock_move_back_allowed IN (0, 1)),
    back_posting_limit TEXT NOT NULL
        CHECK (back_posting_limit IN ('none', 'refused_after_following_period_ends')),
    max_year_months INTEGER NOT NULL CHECK (max_year_months >= 1),
    source TEXT NOT NULL,
    audit_seq INTEGER
) STRICT;

CREATE TABLE l1_lock_date_version (
    lock_version_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    lock_date TEXT NOT NULL,
    previous_lock_date TEXT,
    reason TEXT,
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE TABLE l1_statutory_period (
    statutory_period_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    obligation TEXT NOT NULL,
    code TEXT NOT NULL,
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE TABLE l1_statutory_period_state (
    state_id INTEGER PRIMARY KEY,
    statutory_period_id INTEGER NOT NULL REFERENCES l1_statutory_period (statutory_period_id),
    state TEXT NOT NULL CHECK (state IN ('open', 'finalised')),
    reason TEXT,
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE TABLE l1_management_slice (
    management_slice_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    name TEXT NOT NULL,
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    audit_seq INTEGER NOT NULL
) STRICT;

-- The year-end close of a fiscal year and its reversal by `reopen_year`. A year
-- is closed when its newest row is a close.
CREATE TABLE l1_year_close (
    year_close_id INTEGER PRIMARY KEY,
    fiscal_year_id INTEGER NOT NULL REFERENCES l1_fiscal_year (fiscal_year_id),
    kind TEXT NOT NULL CHECK (kind IN ('close', 'reopen')),
    document_id INTEGER NOT NULL REFERENCES l1_document (document_id),
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE TRIGGER l1_fiscal_year_no_update BEFORE UPDATE ON l1_fiscal_year
BEGIN SELECT RAISE(ABORT, 'l1_fiscal_year is insert-only'); END;
CREATE TRIGGER l1_fiscal_year_no_delete BEFORE DELETE ON l1_fiscal_year
BEGIN SELECT RAISE(ABORT, 'l1_fiscal_year is insert-only'); END;
CREATE TRIGGER l1_ledger_policy_version_no_update BEFORE UPDATE ON l1_ledger_policy_version
BEGIN SELECT RAISE(ABORT, 'l1_ledger_policy_version is insert-only'); END;
CREATE TRIGGER l1_ledger_policy_version_no_delete BEFORE DELETE ON l1_ledger_policy_version
BEGIN SELECT RAISE(ABORT, 'l1_ledger_policy_version is insert-only'); END;
CREATE TRIGGER l1_lock_date_version_no_update BEFORE UPDATE ON l1_lock_date_version
BEGIN SELECT RAISE(ABORT, 'l1_lock_date_version is insert-only'); END;
CREATE TRIGGER l1_lock_date_version_no_delete BEFORE DELETE ON l1_lock_date_version
BEGIN SELECT RAISE(ABORT, 'l1_lock_date_version is insert-only'); END;
CREATE TRIGGER l1_statutory_period_no_update BEFORE UPDATE ON l1_statutory_period
BEGIN SELECT RAISE(ABORT, 'l1_statutory_period is insert-only'); END;
CREATE TRIGGER l1_statutory_period_no_delete BEFORE DELETE ON l1_statutory_period
BEGIN SELECT RAISE(ABORT, 'l1_statutory_period is insert-only'); END;
CREATE TRIGGER l1_statutory_period_state_no_update BEFORE UPDATE ON l1_statutory_period_state
BEGIN SELECT RAISE(ABORT, 'l1_statutory_period_state is insert-only'); END;
CREATE TRIGGER l1_statutory_period_state_no_delete BEFORE DELETE ON l1_statutory_period_state
BEGIN SELECT RAISE(ABORT, 'l1_statutory_period_state is insert-only'); END;
CREATE TRIGGER l1_management_slice_no_update BEFORE UPDATE ON l1_management_slice
BEGIN SELECT RAISE(ABORT, 'l1_management_slice is insert-only'); END;
CREATE TRIGGER l1_management_slice_no_delete BEFORE DELETE ON l1_management_slice
BEGIN SELECT RAISE(ABORT, 'l1_management_slice is insert-only'); END;
CREATE TRIGGER l1_year_close_no_update BEFORE UPDATE ON l1_year_close
BEGIN SELECT RAISE(ABORT, 'l1_year_close is insert-only'); END;
CREATE TRIGGER l1_year_close_no_delete BEFORE DELETE ON l1_year_close
BEGIN SELECT RAISE(ABORT, 'l1_year_close is insert-only'); END;

INSERT INTO l1_journal (book_id, code, name)
SELECT book.book_id, 'CL', 'Closing' FROM l1_book AS book
WHERE NOT EXISTS (
    SELECT 1 FROM l1_journal AS journal
    WHERE journal.book_id = book.book_id AND journal.code = 'CL');

-- The Default policy: year reopen, the adjustment period and Owner lock-date
-- move-back allowed, no back-posting limit, a twelve-month fiscal year at most.
INSERT INTO l1_ledger_policy_version (
    book_id, valid_from, year_reopen_allowed, adjustment_period_allowed,
    lock_move_back_allowed, back_posting_limit, max_year_months, source)
SELECT book.book_id, '0001-01-01', 1, 1, 1, 'none', 12, 'default' FROM l1_book AS book
WHERE NOT EXISTS (
    SELECT 1 FROM l1_ledger_policy_version AS version WHERE version.book_id = book.book_id);
