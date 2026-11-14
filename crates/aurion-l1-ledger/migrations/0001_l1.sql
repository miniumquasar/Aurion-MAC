-- Migration 0001: the L1 ledger tables of S01.
--
-- Every table is STRICT and carries the prefix l1_. The connection that
-- applies and uses this schema sets journal_mode=WAL, synchronous=FULL and
-- foreign_keys=ON; they are connection settings, not part of the schema.
--
-- There is no period record and no lock date (S08).

CREATE TABLE l1_entity (
    entity_id INTEGER PRIMARY KEY,
    name TEXT NOT NULL
) STRICT;

-- One book per entity. The base currency is fixed for the book's life.
CREATE TABLE l1_book (
    book_id INTEGER PRIMARY KEY,
    entity_id INTEGER NOT NULL REFERENCES l1_entity (entity_id),
    base_currency TEXT NOT NULL
) STRICT;

-- The identity of an account. Its fields live in l1_account_version.
CREATE TABLE l1_account (
    account_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id)
) STRICT;

-- Master-data history: every save of an account inserts one row. The row
-- with the highest version is the account as it is now.
CREATE TABLE l1_account_version (
    account_id INTEGER NOT NULL REFERENCES l1_account (account_id),
    version INTEGER NOT NULL CHECK (version >= 1),
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    alt_name TEXT,
    account_type TEXT NOT NULL
        CHECK (account_type IN ('asset', 'liability', 'equity', 'income', 'expense')),
    control_kind TEXT CHECK (control_kind IN ('ar', 'ap', 'tax', 'bank')),
    suspense INTEGER NOT NULL CHECK (suspense IN (0, 1)),
    retained_earnings INTEGER NOT NULL CHECK (retained_earnings IN (0, 1)),
    restricted_equity INTEGER NOT NULL CHECK (restricted_equity IN (0, 1)),
    analysis_class TEXT,
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    PRIMARY KEY (account_id, version)
) STRICT;

-- A book of prime entry. Document numbers run per journal.
CREATE TABLE l1_journal (
    journal_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    UNIQUE (book_id, code)
) STRICT;

-- A posted document. The provenance facts (origin to guardrails_clear) are
-- immutable with the document. pin_set_id, module_versions and
-- reference_date_overrides are opaque fields that nothing writes before S09
-- and S10; L1 never interprets them.
CREATE TABLE l1_document (
    document_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    journal_id INTEGER NOT NULL REFERENCES l1_journal (journal_id),
    number INTEGER NOT NULL CHECK (number >= 1),
    document_type TEXT NOT NULL,
    date TEXT NOT NULL,
    adjustment INTEGER NOT NULL CHECK (adjustment IN (0, 1)),
    reversal INTEGER NOT NULL CHECK (reversal IN (0, 1)),
    reverses_document_id INTEGER REFERENCES l1_document (document_id),
    narrative TEXT NOT NULL,
    origin TEXT NOT NULL CHECK (origin IN ('human', 'rule', 'model')),
    source_ref TEXT,
    decision TEXT NOT NULL
        CHECK (decision IN ('authored', 'accepted_unchanged', 'accepted_edited')),
    approved_by INTEGER NOT NULL,
    approved_at TEXT NOT NULL,
    group_ref TEXT,
    guardrails_clear INTEGER CHECK (guardrails_clear IN (0, 1)),
    pin_set_id TEXT,
    module_versions TEXT,
    reference_date_overrides TEXT,
    idempotency_key TEXT NOT NULL,
    UNIQUE (journal_id, number),
    UNIQUE (book_id, idempotency_key),
    UNIQUE (reverses_document_id),
    CHECK ((reversal = 1) = (reverses_document_id IS NOT NULL))
) STRICT;

CREATE TABLE l1_line (
    document_id INTEGER NOT NULL REFERENCES l1_document (document_id),
    line_index INTEGER NOT NULL CHECK (line_index >= 0),
    account_id INTEGER NOT NULL REFERENCES l1_account (account_id),
    amount_minor INTEGER NOT NULL,
    narrative TEXT,
    PRIMARY KEY (document_id, line_index)
) STRICT;

-- amount_minor is signed and in the book's base currency: positive is
-- debit, negative is credit (D-39). txn_currency and txn_amount_minor stay
-- NULL until multi-currency.
CREATE TABLE l1_posting (
    document_id INTEGER NOT NULL REFERENCES l1_document (document_id),
    posting_index INTEGER NOT NULL CHECK (posting_index >= 0),
    account_id INTEGER NOT NULL REFERENCES l1_account (account_id),
    amount_minor INTEGER NOT NULL,
    txn_currency TEXT,
    txn_amount_minor INTEGER,
    PRIMARY KEY (document_id, posting_index)
) STRICT;

CREATE INDEX l1_posting_account ON l1_posting (account_id);

-- The audit chain (D-46): gapless seq, each row holding the hash of the
-- row before it.
CREATE TABLE l1_audit_event (
    seq INTEGER PRIMARY KEY CHECK (seq >= 1),
    utc TEXT NOT NULL,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    object_ref TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    prev_hash TEXT NOT NULL,
    hash TEXT NOT NULL
) STRICT;

CREATE INDEX l1_audit_event_object ON l1_audit_event (object_ref);

-- A manual-journal draft: the input as JSON text, updatable until posted.
CREATE TABLE l1_manual_journal_draft (
    draft_id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES l1_book (book_id),
    input TEXT NOT NULL,
    posted_document_id INTEGER REFERENCES l1_document (document_id)
) STRICT;

-- Immutability. Posted documents, their lines and postings, audit rows and
-- master-data version rows are insert-only; so are the rows they hang from.

CREATE TRIGGER l1_entity_no_update BEFORE UPDATE ON l1_entity
BEGIN SELECT RAISE(ABORT, 'l1_entity is insert-only'); END;
CREATE TRIGGER l1_entity_no_delete BEFORE DELETE ON l1_entity
BEGIN SELECT RAISE(ABORT, 'l1_entity is insert-only'); END;

CREATE TRIGGER l1_book_no_update BEFORE UPDATE ON l1_book
BEGIN SELECT RAISE(ABORT, 'l1_book is insert-only'); END;
CREATE TRIGGER l1_book_no_delete BEFORE DELETE ON l1_book
BEGIN SELECT RAISE(ABORT, 'l1_book is insert-only'); END;

CREATE TRIGGER l1_account_no_update BEFORE UPDATE ON l1_account
BEGIN SELECT RAISE(ABORT, 'l1_account is insert-only'); END;
CREATE TRIGGER l1_account_no_delete BEFORE DELETE ON l1_account
BEGIN SELECT RAISE(ABORT, 'l1_account is insert-only'); END;

CREATE TRIGGER l1_account_version_no_update BEFORE UPDATE ON l1_account_version
BEGIN SELECT RAISE(ABORT, 'l1_account_version is insert-only'); END;
CREATE TRIGGER l1_account_version_no_delete BEFORE DELETE ON l1_account_version
BEGIN SELECT RAISE(ABORT, 'l1_account_version is insert-only'); END;

CREATE TRIGGER l1_journal_no_update BEFORE UPDATE ON l1_journal
BEGIN SELECT RAISE(ABORT, 'l1_journal is insert-only'); END;
CREATE TRIGGER l1_journal_no_delete BEFORE DELETE ON l1_journal
BEGIN SELECT RAISE(ABORT, 'l1_journal is insert-only'); END;

CREATE TRIGGER l1_document_no_update BEFORE UPDATE ON l1_document
BEGIN SELECT RAISE(ABORT, 'l1_document is insert-only'); END;
CREATE TRIGGER l1_document_no_delete BEFORE DELETE ON l1_document
BEGIN SELECT RAISE(ABORT, 'l1_document is insert-only'); END;

CREATE TRIGGER l1_line_no_update BEFORE UPDATE ON l1_line
BEGIN SELECT RAISE(ABORT, 'l1_line is insert-only'); END;
CREATE TRIGGER l1_line_no_delete BEFORE DELETE ON l1_line
BEGIN SELECT RAISE(ABORT, 'l1_line is insert-only'); END;

CREATE TRIGGER l1_posting_no_update BEFORE UPDATE ON l1_posting
BEGIN SELECT RAISE(ABORT, 'l1_posting is insert-only'); END;
CREATE TRIGGER l1_posting_no_delete BEFORE DELETE ON l1_posting
BEGIN SELECT RAISE(ABORT, 'l1_posting is insert-only'); END;

CREATE TRIGGER l1_audit_event_no_update BEFORE UPDATE ON l1_audit_event
BEGIN SELECT RAISE(ABORT, 'l1_audit_event is insert-only'); END;
CREATE TRIGGER l1_audit_event_no_delete BEFORE DELETE ON l1_audit_event
BEGIN SELECT RAISE(ABORT, 'l1_audit_event is insert-only'); END;

-- An insert may not take the place of a stored row. SQLite's REPLACE
-- conflict resolution (INSERT OR REPLACE, REPLACE INTO) deletes the
-- conflicting row without firing a DELETE trigger, so every insert-only
-- table also refuses an insert whose key, or any other unique value, is
-- already stored.

CREATE TRIGGER l1_entity_no_replace BEFORE INSERT ON l1_entity
WHEN EXISTS (SELECT 1 FROM l1_entity WHERE entity_id = NEW.entity_id)
BEGIN SELECT RAISE(ABORT, 'l1_entity is insert-only'); END;

CREATE TRIGGER l1_book_no_replace BEFORE INSERT ON l1_book
WHEN EXISTS (SELECT 1 FROM l1_book WHERE book_id = NEW.book_id)
BEGIN SELECT RAISE(ABORT, 'l1_book is insert-only'); END;

CREATE TRIGGER l1_account_no_replace BEFORE INSERT ON l1_account
WHEN EXISTS (SELECT 1 FROM l1_account WHERE account_id = NEW.account_id)
BEGIN SELECT RAISE(ABORT, 'l1_account is insert-only'); END;

CREATE TRIGGER l1_account_version_no_replace BEFORE INSERT ON l1_account_version
WHEN EXISTS (SELECT 1 FROM l1_account_version
             WHERE account_id = NEW.account_id AND version = NEW.version)
BEGIN SELECT RAISE(ABORT, 'l1_account_version is insert-only'); END;

CREATE TRIGGER l1_journal_no_replace BEFORE INSERT ON l1_journal
WHEN EXISTS (SELECT 1 FROM l1_journal
             WHERE journal_id = NEW.journal_id
                OR (book_id = NEW.book_id AND code = NEW.code))
BEGIN SELECT RAISE(ABORT, 'l1_journal is insert-only'); END;

CREATE TRIGGER l1_document_no_replace BEFORE INSERT ON l1_document
WHEN EXISTS (SELECT 1 FROM l1_document
             WHERE document_id = NEW.document_id
                OR (journal_id = NEW.journal_id AND number = NEW.number)
                OR (book_id = NEW.book_id AND idempotency_key = NEW.idempotency_key)
                OR reverses_document_id = NEW.reverses_document_id)
BEGIN SELECT RAISE(ABORT, 'l1_document is insert-only'); END;

CREATE TRIGGER l1_line_no_replace BEFORE INSERT ON l1_line
WHEN EXISTS (SELECT 1 FROM l1_line
             WHERE document_id = NEW.document_id AND line_index = NEW.line_index)
BEGIN SELECT RAISE(ABORT, 'l1_line is insert-only'); END;

CREATE TRIGGER l1_posting_no_replace BEFORE INSERT ON l1_posting
WHEN EXISTS (SELECT 1 FROM l1_posting
             WHERE document_id = NEW.document_id AND posting_index = NEW.posting_index)
BEGIN SELECT RAISE(ABORT, 'l1_posting is insert-only'); END;

CREATE TRIGGER l1_audit_event_no_replace BEFORE INSERT ON l1_audit_event
WHEN EXISTS (SELECT 1 FROM l1_audit_event WHERE seq = NEW.seq)
BEGIN SELECT RAISE(ABORT, 'l1_audit_event is insert-only'); END;

-- A draft is updatable until it is posted; a posted draft never changes.
CREATE TRIGGER l1_manual_journal_draft_posted_no_update
BEFORE UPDATE ON l1_manual_journal_draft
WHEN OLD.posted_document_id IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a posted draft is immutable'); END;
CREATE TRIGGER l1_manual_journal_draft_posted_no_delete
BEFORE DELETE ON l1_manual_journal_draft
WHEN OLD.posted_document_id IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a posted draft is immutable'); END;
CREATE TRIGGER l1_manual_journal_draft_posted_no_replace
BEFORE INSERT ON l1_manual_journal_draft
WHEN EXISTS (SELECT 1 FROM l1_manual_journal_draft
             WHERE draft_id = NEW.draft_id AND posted_document_id IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'a posted draft is immutable'); END;
