-- Migration 0064: the L1 table change of the unified gate (INV-X02, owner go-ahead
-- of 25 December 2026).
--
-- A group book is the book of a group workspace: a vault of its own that reads
-- authorised snapshots of entity vaults and holds the group's eliminations. A book is
-- declared one before it holds any document, and an Elimination document is refused
-- in every book without a row here, so nothing of a group is ever written into an
-- entity's statutory book. No existing book has a row.

CREATE TABLE l1_group_book (
    book_id INTEGER PRIMARY KEY REFERENCES l1_book (book_id)
) STRICT;

CREATE TRIGGER l1_group_book_no_update BEFORE UPDATE ON l1_group_book
BEGIN SELECT RAISE(ABORT, 'l1_group_book is insert-only'); END;
CREATE TRIGGER l1_group_book_no_delete BEFORE DELETE ON l1_group_book
BEGIN SELECT RAISE(ABORT, 'l1_group_book is insert-only'); END;
