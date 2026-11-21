-- Migration 0011: the L4 user versions and key-slot removals of S08.
--
-- A user is Active or Disabled, never deleted; every change of a user's name,
-- role or state is a new version row (D-102). The version rows are the source of
-- the user's current role and state; `l4_user` keeps the identity. A removed
-- key slot is recorded here, since a binding row is never deleted (D-153).

CREATE TABLE l4_user_version (
    user_id INTEGER NOT NULL REFERENCES l4_user (user_id),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('owner', 'reviewer', 'preparer', 'viewer')),
    state TEXT NOT NULL CHECK (state IN ('active', 'disabled')),
    audit_seq INTEGER,
    PRIMARY KEY (user_id, version)
) STRICT;

CREATE TABLE l4_key_slot_removal (
    slot_id INTEGER PRIMARY KEY REFERENCES l4_key_slot_binding (slot_id),
    audit_seq INTEGER NOT NULL
) STRICT;

CREATE TRIGGER l4_user_version_no_update BEFORE UPDATE ON l4_user_version
BEGIN SELECT RAISE(ABORT, 'l4_user_version is insert-only'); END;
CREATE TRIGGER l4_user_version_no_delete BEFORE DELETE ON l4_user_version
BEGIN SELECT RAISE(ABORT, 'l4_user_version is insert-only'); END;
CREATE TRIGGER l4_key_slot_removal_no_update BEFORE UPDATE ON l4_key_slot_removal
BEGIN SELECT RAISE(ABORT, 'l4_key_slot_removal is insert-only'); END;
CREATE TRIGGER l4_key_slot_removal_no_delete BEFORE DELETE ON l4_key_slot_removal
BEGIN SELECT RAISE(ABORT, 'l4_key_slot_removal is insert-only'); END;

-- The users that exist when the migration runs start at version 1.
INSERT INTO l4_user_version (user_id, version, name, role, state, audit_seq)
SELECT user_id, 1, name, role, state, NULL FROM l4_user;
