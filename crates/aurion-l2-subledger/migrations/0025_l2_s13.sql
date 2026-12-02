-- Migration 0025: attachment links of S13.
--
-- An attachment is a file kept encrypted in the vault's blobs folder under its keyed hash
-- (the blob key). This table links a blob to one draft or to one posted document. A row is
-- never changed and never deleted: a posted document's row is not touched, a link is a new
-- row beside it. A draft's links follow it when the draft posts, because the document is
-- found through l2_document_draft.posted_document_id.
--
-- The blob key is 64 lower-case hex characters. The file name, media type and size are what
-- the person attached, kept for display only; the bytes are in the blob.

CREATE TABLE l2_attachment (
    attachment_id INTEGER PRIMARY KEY,
    draft_id INTEGER REFERENCES l2_document_draft (draft_id),
    document_id INTEGER REFERENCES l1_document (document_id),
    blob_key TEXT NOT NULL CHECK (length(blob_key) = 64 AND blob_key NOT GLOB '*[^0-9a-f]*'),
    file_name TEXT NOT NULL CHECK (file_name <> ''),
    byte_size INTEGER NOT NULL CHECK (byte_size >= 0),
    linked_at TEXT NOT NULL,
    CHECK ((draft_id IS NULL) <> (document_id IS NULL))
) STRICT;

CREATE INDEX l2_attachment_by_draft ON l2_attachment (draft_id);
CREATE INDEX l2_attachment_by_document ON l2_attachment (document_id);
CREATE INDEX l2_attachment_by_blob ON l2_attachment (blob_key);

CREATE TRIGGER l2_attachment_no_update BEFORE UPDATE ON l2_attachment
BEGIN SELECT RAISE(ABORT, 'l2_attachment is insert-only'); END;
CREATE TRIGGER l2_attachment_no_delete BEFORE DELETE ON l2_attachment
BEGIN SELECT RAISE(ABORT, 'l2_attachment is insert-only'); END;
