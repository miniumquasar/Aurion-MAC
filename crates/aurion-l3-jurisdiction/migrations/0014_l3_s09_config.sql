-- Migration 0014: the configuration schema of each pinned pack version.
--
-- A pack declares its configuration keys in its manifest (06 section 7.7). The
-- vault keeps the schema beside the rule versions it copies, so that a value
-- can be checked against the pinned pack without the pack file (D-78). The
-- table is insert-only like the other l3_ tables. Migration 0012 is frozen,
-- so the column could not be added to l3_pack_version.

CREATE TABLE l3_pack_configuration (
    cartridge_id TEXT NOT NULL,
    pack_version INTEGER NOT NULL,
    schema_json TEXT NOT NULL,
    PRIMARY KEY (cartridge_id, pack_version),
    FOREIGN KEY (cartridge_id, pack_version)
        REFERENCES l3_pack_version (cartridge_id, pack_version)
) STRICT;

CREATE TRIGGER l3_pack_configuration_no_update BEFORE UPDATE ON l3_pack_configuration
BEGIN SELECT RAISE(ABORT, 'l3_pack_configuration is insert-only'); END;
CREATE TRIGGER l3_pack_configuration_no_delete BEFORE DELETE ON l3_pack_configuration
BEGIN SELECT RAISE(ABORT, 'l3_pack_configuration is insert-only'); END;
