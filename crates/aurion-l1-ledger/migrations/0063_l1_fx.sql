-- Migration 0063: the L1 table change of the multi-currency gate (INV-X01, owner
-- go-ahead of 25 December 2026).
--
-- A rate is a stored fact: the base-currency amount of one unit of a currency on a
-- date, for one purpose (book or tax), with its publisher. Rates are insert-only; a
-- correction is a new rate for another date or purpose, never an edit.
--
-- A document in another currency names its currency and the book rate it was
-- translated at; each of its postings then carries txn_currency and
-- txn_amount_minor (columns 0001 reserved). A base-currency document has no row
-- here and its postings keep those columns NULL, so no existing document changes.

CREATE TABLE l1_fx_rate (
    rate_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    currency TEXT NOT NULL CHECK (length(currency) = 3 AND currency = upper(currency)),
    date TEXT NOT NULL,
    purpose TEXT NOT NULL CHECK (purpose IN ('book', 'tax')),
    rate TEXT NOT NULL,
    publisher TEXT NOT NULL CHECK (length(publisher) > 0),
    UNIQUE (book_id, currency, date, purpose)
) STRICT;

CREATE TRIGGER l1_fx_rate_no_update BEFORE UPDATE ON l1_fx_rate
BEGIN SELECT RAISE(ABORT, 'l1_fx_rate is insert-only'); END;
CREATE TRIGGER l1_fx_rate_no_delete BEFORE DELETE ON l1_fx_rate
BEGIN SELECT RAISE(ABORT, 'l1_fx_rate is insert-only'); END;

CREATE TABLE l1_document_fx (
    document_id INTEGER PRIMARY KEY REFERENCES l1_document (document_id),
    currency TEXT NOT NULL,
    rate_id INTEGER NOT NULL REFERENCES l1_fx_rate (rate_id)
) STRICT;

CREATE TRIGGER l1_document_fx_no_update BEFORE UPDATE ON l1_document_fx
BEGIN SELECT RAISE(ABORT, 'l1_document_fx is insert-only'); END;
CREATE TRIGGER l1_document_fx_no_delete BEFORE DELETE ON l1_document_fx
BEGIN SELECT RAISE(ABORT, 'l1_document_fx is insert-only'); END;
