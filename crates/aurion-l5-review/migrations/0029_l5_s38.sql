-- Migration 0029: the token map of the redaction filter (S38).
--
-- A token stands for a contact name in what leaves the machine. The map is never placed in
-- `cache/` and never sent: tokenised text stays personal data. Rows are insert-only; a token is
-- stable for a contact for the life of the vault.

CREATE TABLE l5_token_map (
    token TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('contact')),
    original TEXT NOT NULL,
    source_id TEXT NOT NULL,
    UNIQUE (kind, source_id)
) STRICT;

CREATE TRIGGER l5_token_map_no_update BEFORE UPDATE ON l5_token_map
BEGIN SELECT RAISE(ABORT, 'l5_token_map is insert-only'); END;
CREATE TRIGGER l5_token_map_no_delete BEFORE DELETE ON l5_token_map
BEGIN SELECT RAISE(ABORT, 'l5_token_map is insert-only'); END;
