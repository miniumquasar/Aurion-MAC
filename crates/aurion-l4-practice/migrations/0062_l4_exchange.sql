-- Migration 0062: the one-way OmniFinance import (Master Plan v0.7 section 35, C4).
--
-- A batch is kept by its sequence and its file's hash, which the next batch must
-- name. The person maps the OmniFinance organisation once and each OmniFinance bank
-- account to a bank account of this book; a mapping is never changed. Each bank
-- transaction is a draft keyed by its source, external id and bank account: a draft
-- changes only while it is open, is voided and kept rather than deleted, and once
-- taken into the bank statement only its review flag may still be set.

CREATE TABLE l4_exchange_map (
    kind TEXT NOT NULL CHECK (kind IN ('organisation', 'bank_account')),
    external TEXT NOT NULL,
    bank_account_id INTEGER,
    PRIMARY KEY (kind, external)
) STRICT;

CREATE UNIQUE INDEX l4_exchange_one_organisation ON l4_exchange_map (kind)
    WHERE kind = 'organisation';

CREATE TABLE l4_exchange_batch (
    sequence INTEGER PRIMARY KEY CHECK (sequence >= 1),
    batch_id TEXT NOT NULL UNIQUE,
    file_hash TEXT NOT NULL,
    records INTEGER NOT NULL CHECK (records >= 0)
) STRICT;

CREATE TABLE l4_exchange_draft (
    draft_id INTEGER PRIMARY KEY,
    source TEXT NOT NULL,
    external_id TEXT NOT NULL,
    bank_account_id INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 0),
    date TEXT NOT NULL,
    amount TEXT NOT NULL,
    currency TEXT NOT NULL,
    bank_description TEXT NOT NULL,
    reference TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('draft', 'void', 'taken')),
    review INTEGER NOT NULL DEFAULT 0 CHECK (review IN (0, 1)),
    UNIQUE (source, external_id, bank_account_id)
) STRICT;

CREATE TRIGGER l4_exchange_map_no_update BEFORE UPDATE ON l4_exchange_map
BEGIN SELECT RAISE(ABORT, 'l4_exchange_map is insert-only'); END;
CREATE TRIGGER l4_exchange_map_no_delete BEFORE DELETE ON l4_exchange_map
BEGIN SELECT RAISE(ABORT, 'l4_exchange_map is insert-only'); END;
CREATE TRIGGER l4_exchange_batch_no_update BEFORE UPDATE ON l4_exchange_batch
BEGIN SELECT RAISE(ABORT, 'l4_exchange_batch is insert-only'); END;
CREATE TRIGGER l4_exchange_batch_no_delete BEFORE DELETE ON l4_exchange_batch
BEGIN SELECT RAISE(ABORT, 'l4_exchange_batch is insert-only'); END;
CREATE TRIGGER l4_exchange_draft_no_delete BEFORE DELETE ON l4_exchange_draft
BEGIN SELECT RAISE(ABORT, 'l4_exchange_draft is never deleted'); END;
CREATE TRIGGER l4_exchange_draft_kept BEFORE UPDATE ON l4_exchange_draft
WHEN OLD.state <> 'draft'
    AND NOT (OLD.state = 'taken' AND NEW.state = 'taken' AND NEW.review = 1
        AND NEW.version = OLD.version AND NEW.date = OLD.date AND NEW.amount = OLD.amount)
BEGIN SELECT RAISE(ABORT, 'l4_exchange_draft changes only while it is open'); END;
