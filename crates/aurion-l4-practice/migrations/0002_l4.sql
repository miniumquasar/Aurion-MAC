-- Migration 0002: the L4 tables of S03.
--
-- Every table is STRICT and carries the prefix l4_. One user, the creating
-- Owner, binds a passphrase slot and the recovery slot (D-172). Vault
-- settings are versioned master data: version rows are insert-only.

CREATE TABLE l4_user (
    user_id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('owner', 'reviewer', 'preparer', 'viewer')),
    state TEXT NOT NULL CHECK (state IN ('active', 'disabled'))
) STRICT;

-- An L0 key slot belongs to exactly one user. L0 knows no user.
CREATE TABLE l4_key_slot_binding (
    slot_id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES l4_user (user_id),
    kind TEXT NOT NULL CHECK (kind IN ('user', 'recovery'))
) STRICT;

CREATE TABLE l4_vault_setting_version (
    setting_key TEXT NOT NULL,
    version INTEGER NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (setting_key, version)
) STRICT;

CREATE TRIGGER l4_key_slot_binding_no_update BEFORE UPDATE ON l4_key_slot_binding
BEGIN SELECT RAISE(ABORT, 'l4_key_slot_binding is insert-only'); END;
CREATE TRIGGER l4_key_slot_binding_no_delete BEFORE DELETE ON l4_key_slot_binding
BEGIN SELECT RAISE(ABORT, 'l4_key_slot_binding is insert-only'); END;

CREATE TRIGGER l4_vault_setting_version_no_update BEFORE UPDATE ON l4_vault_setting_version
BEGIN SELECT RAISE(ABORT, 'l4_vault_setting_version is insert-only'); END;
CREATE TRIGGER l4_vault_setting_version_no_delete BEFORE DELETE ON l4_vault_setting_version
BEGIN SELECT RAISE(ABORT, 'l4_vault_setting_version is insert-only'); END;
