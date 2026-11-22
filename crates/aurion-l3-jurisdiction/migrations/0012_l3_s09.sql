-- Migration 0012: the L3 tables of S09 (rate tables and the pin set).
--
-- Every table is STRICT, carries the prefix l3_ and is insert-only: a rule
-- version, a pack version and a pin set are never edited or deleted (D-76).
-- The vault keeps a copy of every rule version of every pack it pins (D-78),
-- so a lookup never needs the pack file.

-- One row per pack version the vault has pinned at least once.
CREATE TABLE l3_pack_version (
    cartridge_id TEXT NOT NULL,
    pack_version INTEGER NOT NULL CHECK (pack_version >= 1),
    kind TEXT NOT NULL CHECK (kind IN ('national', 'overlay', 'adapter')),
    module_version INTEGER NOT NULL CHECK (module_version >= 1),
    covers_from TEXT NOT NULL,
    manifest_digest TEXT NOT NULL,
    requires TEXT NOT NULL,
    PRIMARY KEY (cartridge_id, pack_version)
) STRICT;

-- The rule versions of a pack version, copied at pin time. A version is in
-- force from its valid_from; a tombstone abolishes the rule from its
-- valid_from. A later version number may carry an earlier valid_from.
CREATE TABLE l3_rule_version (
    cartridge_id TEXT NOT NULL,
    pack_version INTEGER NOT NULL,
    rule_id TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    valid_from TEXT NOT NULL,
    tombstone INTEGER NOT NULL CHECK (tombstone IN (0, 1)),
    payload TEXT,
    source TEXT NOT NULL,
    PRIMARY KEY (cartridge_id, pack_version, rule_id, version),
    FOREIGN KEY (cartridge_id, pack_version)
        REFERENCES l3_pack_version (cartridge_id, pack_version)
) STRICT;

CREATE INDEX l3_rule_version_lookup ON l3_rule_version (rule_id, valid_from);

-- A pin set: one pinned pack version per loaded cartridge. A pin set is
-- replaced only as a whole; the vault's current pin set is the highest id.
CREATE TABLE l3_pin_set (
    pin_set_id INTEGER PRIMARY KEY,
    audit_seq INTEGER
) STRICT;

CREATE TABLE l3_pin_set_pack (
    pin_set_id INTEGER NOT NULL REFERENCES l3_pin_set (pin_set_id),
    cartridge_id TEXT NOT NULL,
    pack_version INTEGER NOT NULL,
    PRIMARY KEY (pin_set_id, cartridge_id),
    FOREIGN KEY (cartridge_id, pack_version)
        REFERENCES l3_pack_version (cartridge_id, pack_version)
) STRICT;

CREATE TRIGGER l3_pack_version_no_update BEFORE UPDATE ON l3_pack_version
BEGIN SELECT RAISE(ABORT, 'l3_pack_version is insert-only'); END;
CREATE TRIGGER l3_pack_version_no_delete BEFORE DELETE ON l3_pack_version
BEGIN SELECT RAISE(ABORT, 'l3_pack_version is insert-only'); END;
CREATE TRIGGER l3_rule_version_no_update BEFORE UPDATE ON l3_rule_version
BEGIN SELECT RAISE(ABORT, 'l3_rule_version is insert-only'); END;
CREATE TRIGGER l3_rule_version_no_delete BEFORE DELETE ON l3_rule_version
BEGIN SELECT RAISE(ABORT, 'l3_rule_version is insert-only'); END;
CREATE TRIGGER l3_pin_set_no_update BEFORE UPDATE ON l3_pin_set
BEGIN SELECT RAISE(ABORT, 'l3_pin_set is insert-only'); END;
CREATE TRIGGER l3_pin_set_no_delete BEFORE DELETE ON l3_pin_set
BEGIN SELECT RAISE(ABORT, 'l3_pin_set is insert-only'); END;
CREATE TRIGGER l3_pin_set_pack_no_update BEFORE UPDATE ON l3_pin_set_pack
BEGIN SELECT RAISE(ABORT, 'l3_pin_set_pack is insert-only'); END;
CREATE TRIGGER l3_pin_set_pack_no_delete BEFORE DELETE ON l3_pin_set_pack
BEGIN SELECT RAISE(ABORT, 'l3_pin_set_pack is insert-only'); END;
