-- Migration 0004: the first l2_ tables (S04).
--
-- Every table is STRICT and carries the prefix l2_. Contacts and tax codes are
-- versioned master data: version rows are insert-only (INV-L16). A draft is
-- the user's working copy of a document and may be rewritten until it is
-- posted. The document-contact link is written in the unit that posts the
-- document and is insert-only.

CREATE TABLE l2_contact (
    contact_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL
) STRICT;

CREATE TABLE l2_contact_version (
    contact_id INTEGER NOT NULL REFERENCES l2_contact (contact_id),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('active', 'archived')),
    PRIMARY KEY (contact_id, version)
) STRICT;

CREATE TABLE l2_tax_code (
    tax_code_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL
) STRICT;

CREATE TABLE l2_tax_code_version (
    tax_code_id INTEGER NOT NULL REFERENCES l2_tax_code (tax_code_id),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL,
    rate TEXT NOT NULL,
    output_account_id INTEGER NOT NULL,
    input_account_id INTEGER NOT NULL,
    recoverable_percent TEXT NOT NULL,
    rounding_mode TEXT NOT NULL
        CHECK (rounding_mode IN ('half_up', 'half_even', 'down', 'up', 'floor', 'ceiling')),
    rounding_level TEXT NOT NULL CHECK (rounding_level IN ('line', 'document')),
    state TEXT NOT NULL CHECK (state IN ('active', 'retired')),
    PRIMARY KEY (tax_code_id, version)
) STRICT;

CREATE TABLE l2_document_draft (
    draft_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL,
    input TEXT NOT NULL,
    posted_document_id INTEGER
) STRICT;

CREATE TABLE l2_document_contact (
    document_id INTEGER PRIMARY KEY,
    contact_id INTEGER NOT NULL REFERENCES l2_contact (contact_id)
) STRICT;

CREATE TRIGGER l2_contact_no_update BEFORE UPDATE ON l2_contact
BEGIN SELECT RAISE(ABORT, 'l2_contact is insert-only'); END;
CREATE TRIGGER l2_contact_no_delete BEFORE DELETE ON l2_contact
BEGIN SELECT RAISE(ABORT, 'l2_contact is insert-only'); END;
CREATE TRIGGER l2_contact_version_no_update BEFORE UPDATE ON l2_contact_version
BEGIN SELECT RAISE(ABORT, 'l2_contact_version is insert-only'); END;
CREATE TRIGGER l2_contact_version_no_delete BEFORE DELETE ON l2_contact_version
BEGIN SELECT RAISE(ABORT, 'l2_contact_version is insert-only'); END;
CREATE TRIGGER l2_tax_code_no_update BEFORE UPDATE ON l2_tax_code
BEGIN SELECT RAISE(ABORT, 'l2_tax_code is insert-only'); END;
CREATE TRIGGER l2_tax_code_no_delete BEFORE DELETE ON l2_tax_code
BEGIN SELECT RAISE(ABORT, 'l2_tax_code is insert-only'); END;
CREATE TRIGGER l2_tax_code_version_no_update BEFORE UPDATE ON l2_tax_code_version
BEGIN SELECT RAISE(ABORT, 'l2_tax_code_version is insert-only'); END;
CREATE TRIGGER l2_tax_code_version_no_delete BEFORE DELETE ON l2_tax_code_version
BEGIN SELECT RAISE(ABORT, 'l2_tax_code_version is insert-only'); END;
CREATE TRIGGER l2_document_contact_no_update BEFORE UPDATE ON l2_document_contact
BEGIN SELECT RAISE(ABORT, 'l2_document_contact is insert-only'); END;
CREATE TRIGGER l2_document_contact_no_delete BEFORE DELETE ON l2_document_contact
BEGIN SELECT RAISE(ABORT, 'l2_document_contact is insert-only'); END;
