-- Migration 0013: the L1 tables and columns of S09.
--
-- The ledger policy gains the two long-year exceptions a cartridge may list
-- (`FirstYear` and `Cessation`, each with its longest length in months; NULL
-- means the policy does not list the kind), and the book gains a versioned
-- numbering scheme set by the pin-set unit. Existing policy versions keep
-- NULL: no exception is listed.

ALTER TABLE l1_ledger_policy_version ADD COLUMN first_year_max_months INTEGER
    CHECK (first_year_max_months IS NULL OR first_year_max_months >= 1);
ALTER TABLE l1_ledger_policy_version ADD COLUMN cessation_max_months INTEGER
    CHECK (cessation_max_months IS NULL OR cessation_max_months >= 1);

-- The numbering scheme of a book, one row per change. No row means
-- continuous, the default. Only continuous is accepted until S12; the check
-- already names the second scheme so that S12 needs no table rebuild.
CREATE TABLE l1_numbering_scheme_version (
    scheme_version_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    scheme TEXT NOT NULL CHECK (scheme IN ('continuous', 'per_fiscal_year')),
    valid_from TEXT NOT NULL
) STRICT;

CREATE TRIGGER l1_numbering_scheme_version_no_update BEFORE UPDATE ON l1_numbering_scheme_version
BEGIN SELECT RAISE(ABORT, 'l1_numbering_scheme_version is insert-only'); END;
CREATE TRIGGER l1_numbering_scheme_version_no_delete BEFORE DELETE ON l1_numbering_scheme_version
BEGIN SELECT RAISE(ABORT, 'l1_numbering_scheme_version is insert-only'); END;
