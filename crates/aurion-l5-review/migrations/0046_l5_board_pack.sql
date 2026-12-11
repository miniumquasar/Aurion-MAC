-- Migration 0046: the commentary of a month's board pack. Insert-only; a save adds a version, and
-- the highest version is current. A final version carries its reason; a draft carries none.
CREATE TABLE l5_board_pack_version (
    fiscal_year_id INTEGER NOT NULL,
    month TEXT NOT NULL CHECK (length(month) = 7),
    version INTEGER NOT NULL CHECK (version >= 1),
    status TEXT NOT NULL CHECK (status IN ('draft', 'final')),
    sections TEXT NOT NULL,
    reason TEXT,
    saved_by TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    CHECK ((status = 'draft' AND reason IS NULL) OR (status = 'final' AND reason IS NOT NULL AND length(trim(reason)) > 0)),
    PRIMARY KEY (fiscal_year_id, month, version)
) STRICT;
CREATE TRIGGER l5_board_pack_version_no_update BEFORE UPDATE ON l5_board_pack_version
BEGIN SELECT RAISE(ABORT, 'l5_board_pack_version is insert-only'); END;
CREATE TRIGGER l5_board_pack_version_no_delete BEFORE DELETE ON l5_board_pack_version
BEGIN SELECT RAISE(ABORT, 'l5_board_pack_version is insert-only'); END;
