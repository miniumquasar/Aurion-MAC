-- Migration 0016: the account-role map of each pinned pack version (S10).
--
-- The role map says which account each tax component posts to (06 section 7.3).
-- The vault keeps a copy beside the rule versions so that tax can be computed
-- and recomputed without the pack file (D-78). Like the other l3_ tables it is
-- insert-only.

CREATE TABLE l3_pack_roles (
    cartridge_id TEXT NOT NULL,
    pack_version INTEGER NOT NULL,
    roles_json TEXT NOT NULL,
    PRIMARY KEY (cartridge_id, pack_version),
    FOREIGN KEY (cartridge_id, pack_version)
        REFERENCES l3_pack_version (cartridge_id, pack_version)
) STRICT;

CREATE TRIGGER l3_pack_roles_no_update BEFORE UPDATE ON l3_pack_roles
BEGIN SELECT RAISE(ABORT, 'l3_pack_roles is insert-only'); END;
CREATE TRIGGER l3_pack_roles_no_delete BEFORE DELETE ON l3_pack_roles
BEGIN SELECT RAISE(ABORT, 'l3_pack_roles is insert-only'); END;
