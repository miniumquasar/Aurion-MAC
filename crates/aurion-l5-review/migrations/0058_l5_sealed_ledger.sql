-- Migration 0058: the sealed ledger. Insert-only; a sales document sealed and sent, a sealed file
-- received with the purchase draft made from it, and a buyer's acknowledgement are each a row.
CREATE TABLE l5_sealed_document (
    document_id INTEGER NOT NULL PRIMARY KEY,
    sha256 TEXT NOT NULL UNIQUE CHECK (length(sha256) = 64),
    canonical TEXT NOT NULL,
    sealed_by TEXT NOT NULL,
    sealed_at TEXT NOT NULL
) STRICT;
CREATE TRIGGER l5_sealed_document_no_update BEFORE UPDATE ON l5_sealed_document
BEGIN SELECT RAISE(ABORT, 'l5_sealed_document is insert-only'); END;
CREATE TRIGGER l5_sealed_document_no_delete BEFORE DELETE ON l5_sealed_document
BEGIN SELECT RAISE(ABORT, 'l5_sealed_document is insert-only'); END;
CREATE TABLE l5_sealed_receipt (
    sha256 TEXT NOT NULL PRIMARY KEY CHECK (length(sha256) = 64),
    canonical TEXT NOT NULL,
    draft_id INTEGER NOT NULL,
    received_by TEXT NOT NULL,
    received_at TEXT NOT NULL
) STRICT;
CREATE TRIGGER l5_sealed_receipt_no_update BEFORE UPDATE ON l5_sealed_receipt
BEGIN SELECT RAISE(ABORT, 'l5_sealed_receipt is insert-only'); END;
CREATE TRIGGER l5_sealed_receipt_no_delete BEFORE DELETE ON l5_sealed_receipt
BEGIN SELECT RAISE(ABORT, 'l5_sealed_receipt is insert-only'); END;
CREATE TABLE l5_sealed_acknowledgement (
    sha256 TEXT NOT NULL PRIMARY KEY CHECK (length(sha256) = 64),
    buyer TEXT NOT NULL,
    received_at TEXT NOT NULL,
    imported_by TEXT NOT NULL,
    imported_at TEXT NOT NULL
) STRICT;
CREATE TRIGGER l5_sealed_acknowledgement_no_update BEFORE UPDATE ON l5_sealed_acknowledgement
BEGIN SELECT RAISE(ABORT, 'l5_sealed_acknowledgement is insert-only'); END;
CREATE TRIGGER l5_sealed_acknowledgement_no_delete BEFORE DELETE ON l5_sealed_acknowledgement
BEGIN SELECT RAISE(ABORT, 'l5_sealed_acknowledgement is insert-only'); END;
