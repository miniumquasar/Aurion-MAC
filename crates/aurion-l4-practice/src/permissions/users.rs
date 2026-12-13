//! Users and key slots (S08, D-29, D-153, D-172): adding a user with a passphrase
//! and a role, disabling one, changing a role, removing a key slot and changing
//! one's own passphrase. Each change is a new version row and writes
//! `USER_CHANGED`. A user is never deleted; the last Owner cannot be disabled,
//! demoted or have the slot removed (`LastOwner`); the recovery slot is never
//! removed.

use std::sync::atomic::{AtomicBool, Ordering};

use aurion_l1_ledger::period::PassphraseChecked;
use aurion_l0_platform::crypto::{Credential, KdfParams, KeySlot, KeySlotId, KeySlotKind, unwrap_key, wrap_key};
use aurion_l0_platform::vault_container::{read_key_slots, write_key_slots};
use aurion_l0_platform::L0Error;
use aurion_l1_ledger::audit::{MasterDataReceipt, UserId};
use aurion_l1_ledger::{LedgerError, UtcTimestamp};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::vault::{digest_of, record};
use super::{Role, Session, roles};
use crate::commands::CommandError;

static FLOOR_KDF: AtomicBool = AtomicBool::new(false);

/// Makes the slots that `add_user` and `change_passphrase` write use the floor
/// Argon2id parameters, for tests and scripts that must stay fast. The
/// composition root sets it with the KDF profile of `create_vault`.
pub fn use_floor_kdf(floor: bool) {
    FLOOR_KDF.store(floor, Ordering::Relaxed);
}

fn new_kdf() -> Result<KdfParams, CommandError> {
    let made = if FLOOR_KDF.load(Ordering::Relaxed) {
        KdfParams::floor_random()
    } else {
        KdfParams::standard_random()
    };
    made.map_err(l0)
}

fn l0(error: L0Error) -> CommandError {
    CommandError::Vault {
        code: error.code().to_owned(),
        detail: error.detail(),
    }
}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

/// A user's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UserState {
    /// May open the vault and work.
    Active,
    /// Refused at open and at every command; never deleted.
    Disabled,
}

impl UserState {
    fn as_text(self) -> &'static str {
        match self {
            UserState::Active => "active",
            UserState::Disabled => "disabled",
        }
    }

    pub(crate) fn from_text(text: &str) -> Option<UserState> {
        match text {
            "active" => Some(UserState::Active),
            "disabled" => Some(UserState::Disabled),
            _ => None,
        }
    }
}

/// What the Owner types to add a user.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserInput {
    /// The user's name.
    pub name: String,
    /// The user's role.
    pub role: Role,
    /// The new user's passphrase.
    pub passphrase: String,
}

impl std::fmt::Debug for UserInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UserInput")
            .field("name", &self.name)
            .field("role", &self.role)
            .field("passphrase", &"..")
            .finish()
    }
}

/// A user as `list_users` shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserView {
    /// The user.
    pub user_id: UserId,
    /// The name.
    pub name: String,
    /// The role.
    pub role: Role,
    /// Active or Disabled.
    pub state: UserState,
    /// The user's key slot that is still in the vault; absent when it was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_id: Option<u32>,
    /// The version of this row, from 1.
    pub version: i64,
}

pub(crate) fn role_text(role: Role) -> &'static str {
    match role {
        Role::Owner => "owner",
        Role::Reviewer => "reviewer",
        Role::Preparer => "preparer",
        Role::Viewer => "viewer",
    }
}

pub(crate) fn role_of(text: &str) -> Option<Role> {
    match text {
        "owner" => Some(Role::Owner),
        "reviewer" => Some(Role::Reviewer),
        "preparer" => Some(Role::Preparer),
        "viewer" => Some(Role::Viewer),
        _ => None,
    }
}

type Row = (i64, String, Role, UserState, i64);

/// The newest version of every user.
fn users_in(connection: &Connection) -> Result<Vec<Row>, CommandError> {
    let mut statement = connection
        .prepare(
            "SELECT version.user_id, version.name, version.role, version.state, version.version \
             FROM l4_user_version AS version WHERE version.version = \
             (SELECT MAX(newest.version) FROM l4_user_version AS newest \
              WHERE newest.user_id = version.user_id) ORDER BY version.user_id",
        )
        .map_err(LedgerError::from)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })
        .map_err(LedgerError::from)?;
    let mut users = Vec::new();
    for row in rows {
        let (id, name, role, state, version) = row.map_err(LedgerError::from)?;
        users.push((
            id,
            name,
            role_of(&role).ok_or_else(|| other("StorageFailed"))?,
            UserState::from_text(&state).ok_or_else(|| other("StorageFailed"))?,
            version,
        ));
    }
    Ok(users)
}

/// The current state of one user, for the check every command makes. A ledger
/// without the L4 tables (the development file) has no disabled user.
pub(crate) fn state_of(connection: &Connection, user: UserId) -> UserState {
    let found: Result<Option<String>, _> = connection
        .query_row(
            "SELECT state FROM l4_user_version WHERE user_id = ?1 ORDER BY version DESC LIMIT 1",
            [user.to_string().parse::<i64>().unwrap_or(0)],
            |row| row.get(0),
        )
        .optional();
    match found {
        Ok(Some(text)) => UserState::from_text(&text).unwrap_or(UserState::Active),
        _ => UserState::Active,
    }
}

/// The current role and state of the user a slot is bound to.
pub(crate) fn user_of_slot(
    connection: &Connection,
    slot: u32,
) -> Result<Option<(i64, Role, UserState)>, CommandError> {
    let found: Option<(i64, String, String)> = connection
        .query_row(
            "SELECT binding.user_id, version.role, version.state FROM l4_key_slot_binding AS binding \
             JOIN l4_user_version AS version ON version.user_id = binding.user_id \
             WHERE binding.slot_id = ?1 AND version.version = \
             (SELECT MAX(newest.version) FROM l4_user_version AS newest WHERE newest.user_id = binding.user_id)",
            [slot],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(LedgerError::from)?;
    found
        .map(|(user, role, state)| {
            Ok((
                user,
                role_of(&role).ok_or_else(|| other("StorageFailed"))?,
                UserState::from_text(&state).ok_or_else(|| other("StorageFailed"))?,
            ))
        })
        .transpose()
}

fn user_slot_of(connection: &Connection, user: i64) -> Result<Option<u32>, CommandError> {
    Ok(connection
        .query_row(
            "SELECT binding.slot_id FROM l4_key_slot_binding AS binding \
             WHERE binding.user_id = ?1 AND binding.kind = 'user' \
             AND binding.slot_id NOT IN (SELECT slot_id FROM l4_key_slot_removal) \
             ORDER BY binding.slot_id DESC LIMIT 1",
            [user],
            |row| row.get(0),
        )
        .optional()
        .map_err(LedgerError::from)?)
}

/// `l4.permissions.list_users`: every user with role, state and slot.
pub fn list_users(session: &Session) -> Result<Vec<UserView>, CommandError> {
    let connection = session.connection().sqlite();
    let mut views = Vec::new();
    for (id, name, role, state, version) in users_in(connection)? {
        views.push(UserView {
            user_id: id.to_string().parse()?,
            name,
            role,
            state,
            slot_id: user_slot_of(connection, id)?,
            version,
        });
    }
    Ok(views)
}

/// Whether `user` is the only Active Owner.
fn is_last_owner(users: &[Row], user: i64) -> bool {
    let active_owners: Vec<i64> = users
        .iter()
        .filter(|row| row.2 == Role::Owner && row.3 == UserState::Active)
        .map(|row| row.0)
        .collect();
    active_owners == [user]
}

fn insert_version(
    session: &mut Session,
    user: i64,
    name: &str,
    role: Role,
    state: UserState,
    version: i64,
    extra: impl FnOnce(&Connection) -> Result<(), CommandError>,
) -> Result<(), CommandError> {
    let (ledger, _) = session.parts();
    ledger.write_unit::<(), CommandError>(|unit| {
        let sql = unit.sql();
        sql.execute(
            "INSERT INTO l4_user_version (user_id, version, name, role, state, audit_seq) \
             VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
            params![user, version, name, role_text(role), state.as_text()],
        )
        .map_err(LedgerError::from)?;
        extra(sql)
    })
}

fn receipt(
    session: &mut Session,
    user: i64,
    version: i64,
    before: Option<String>,
    after: String,
    what: &str,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, CommandError> {
    let payload = json!({ "user": user, "version": version, "change": what, "after": after, "before": before });
    record(session, "USER_CHANGED", format!("user:{user}"), &payload, utc)?;
    let seq: i64 = session
        .connection()
        .sqlite()
        .query_row("SELECT MAX(seq) FROM l1_audit_event", [], |row| row.get(0))
        .map_err(LedgerError::from)?;
    Ok(MasterDataReceipt {
        object_ref: format!("user:{user}"),
        version,
        before_digest: before,
        after_digest: after,
        audit_seq: seq,
    })
}

fn digest_of_user(name: &str, role: Role, state: UserState) -> String {
    digest_of(&json!({ "name": name, "role": role_text(role), "state": state.as_text() }))
}

fn owner_credential(text: &str) -> Result<Credential, CommandError> {
    if text.is_empty() {
        return Err(other("PassphraseEmpty"));
    }
    Ok(Credential::Passphrase(text.to_owned()))
}

/// `l4.permissions.add_user`: unwraps the data key with the Owner's current
/// passphrase, wraps it into a new slot under the new user's passphrase, writes
/// the slot set, binds the slot to the new user and inserts version 1 with
/// `USER_CHANGED`. Owner only.
///
/// Errors: `RedLine`; `WrongKey` for the Owner's passphrase; `PassphraseEmpty`;
/// `ShapeInvalid` for an empty name; `NoSession` for a session with no vault.
pub fn add_user(
    session: &mut Session,
    input: &UserInput,
    owner_passphrase: &str,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, CommandError> {
    roles::require_owner(session)?;
    if input.name.trim().is_empty() {
        return Err(CommandError::Ledger(LedgerError::ShapeInvalid));
    }
    let credential = owner_credential(&input.passphrase)?;
    let owner = owner_credential(owner_passphrase)?;
    let vault = session.vault().ok_or(CommandError::NoSession)?;
    let mut slots = read_key_slots(vault).map_err(l0)?;
    let unlocked = unwrap_key(&slots, &owner).map_err(l0)?;
    let mut slot = wrap_key(&unlocked.data_key, &credential, &new_kdf()?).map_err(l0)?;
    let slot_id = slots.slots.iter().map(|existing| existing.id.0).max().unwrap_or(0) + 1;
    slot.id = KeySlotId(slot_id);
    slots.slots.push(slot);
    let user: i64 = session
        .connection()
        .sqlite()
        .query_row("SELECT COALESCE(MAX(user_id), 0) + 1 FROM l4_user", [], |row| row.get(0))
        .map_err(LedgerError::from)?;
    let (ledger, _) = session.parts();
    ledger.write_unit::<(), CommandError>(|unit| {
        let sql = unit.sql();
        sql.execute(
            "INSERT INTO l4_user (user_id, name, role, state) VALUES (?1, ?2, ?3, 'active')",
            params![user, input.name, role_text(input.role)],
        )
        .map_err(LedgerError::from)?;
        sql.execute(
            "INSERT INTO l4_user_version (user_id, version, name, role, state, audit_seq) \
             VALUES (?1, 1, ?2, ?3, 'active', NULL)",
            params![user, input.name, role_text(input.role)],
        )
        .map_err(LedgerError::from)?;
        sql.execute(
            "INSERT INTO l4_key_slot_binding (slot_id, user_id, kind) VALUES (?1, ?2, 'user')",
            params![slot_id, user],
        )
        .map_err(LedgerError::from)?;
        Ok(())
    })?;
    let vault = session.vault().ok_or(CommandError::NoSession)?;
    write_key_slots(vault, &slots).map_err(l0)?;
    receipt(
        session,
        user,
        1,
        None,
        digest_of_user(&input.name, input.role, UserState::Active),
        "added",
        utc,
    )
}

fn newest(users: &[Row], user: i64) -> Result<&Row, CommandError> {
    users
        .iter()
        .find(|row| row.0 == user)
        .ok_or(CommandError::Ledger(LedgerError::NotFound))
}

/// `l4.permissions.disable_user`: a new version in state Disabled. Owner only.
///
/// Errors: `RedLine`; `NotFound`; `LastOwner` for the only Active Owner.
pub fn disable_user(
    session: &mut Session,
    user: UserId,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, CommandError> {
    roles::require_owner(session)?;
    let id: i64 = user.to_string().parse().map_err(|_| CommandError::ShapeInvalid)?;
    let users = users_in(session.connection().sqlite())?;
    let row = newest(&users, id)?.clone();
    if row.3 == UserState::Disabled {
        return Err(CommandError::Ledger(LedgerError::ShapeInvalid));
    }
    if is_last_owner(&users, id) {
        return Err(other("LastOwner"));
    }
    let before = digest_of_user(&row.1, row.2, row.3);
    let version = row.4 + 1;
    insert_version(session, id, &row.1, row.2, UserState::Disabled, version, |_| Ok(()))?;
    receipt(
        session,
        id,
        version,
        Some(before),
        digest_of_user(&row.1, row.2, UserState::Disabled),
        "disabled",
        utc,
    )
}

/// `l4.permissions.set_role`: a new version with the new role. Owner only.
///
/// Errors: `RedLine`; `NotFound`; `LastOwner` for demoting the only Active Owner.
pub fn set_role(
    session: &mut Session,
    user: UserId,
    role: Role,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, CommandError> {
    roles::require_owner(session)?;
    let id: i64 = user.to_string().parse().map_err(|_| CommandError::ShapeInvalid)?;
    let users = users_in(session.connection().sqlite())?;
    let row = newest(&users, id)?.clone();
    if row.2 == role {
        return Err(CommandError::Ledger(LedgerError::ShapeInvalid));
    }
    if role != Role::Owner && is_last_owner(&users, id) {
        return Err(other("LastOwner"));
    }
    let before = digest_of_user(&row.1, row.2, row.3);
    let version = row.4 + 1;
    insert_version(session, id, &row.1, role, row.3, version, |_| Ok(()))?;
    receipt(
        session,
        id,
        version,
        Some(before),
        digest_of_user(&row.1, role, row.3),
        "role changed",
        utc,
    )
}

/// `l4.permissions.remove_key_slot`: takes the user's passphrase slot out of the
/// vault, so that passphrase no longer opens it (`WrongKey`), and records it. The
/// recovery slot is never removed. Owner only.
///
/// Errors: `RedLine`; `NotFound`; `LastOwner` for the only Active Owner;
/// `RecoverySlotMissing` when the vault would hold no recovery slot;
/// `SlotNotBound` when the user has no slot left.
pub fn remove_key_slot(
    session: &mut Session,
    user: UserId,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, CommandError> {
    roles::require_owner(session)?;
    let id: i64 = user.to_string().parse().map_err(|_| CommandError::ShapeInvalid)?;
    let users = users_in(session.connection().sqlite())?;
    let row = newest(&users, id)?.clone();
    if is_last_owner(&users, id) {
        return Err(other("LastOwner"));
    }
    let slot = user_slot_of(session.connection().sqlite(), id)?.ok_or_else(|| other("SlotNotBound"))?;
    let vault = session.vault().ok_or(CommandError::NoSession)?;
    let mut slots = read_key_slots(vault).map_err(l0)?;
    let before = slots.slots.len();
    slots
        .slots
        .retain(|existing| !(existing.id.0 == slot && existing.kind == KeySlotKind::User));
    if slots.slots.len() == before {
        return Err(other("SlotNotBound"));
    }
    write_key_slots(vault, &slots).map_err(l0)?;
    let (ledger, _) = session.parts();
    ledger.write_unit::<(), CommandError>(|unit| {
        unit.sql()
            .execute(
                "INSERT INTO l4_key_slot_removal (slot_id, audit_seq) VALUES (?1, 0)",
                [slot],
            )
            .map_err(LedgerError::from)?;
        Ok(())
    })?;
    let after = digest_of(&json!({ "user": id, "removed_slot": slot }));
    receipt(
        session,
        id,
        row.4,
        Some(digest_of_user(&row.1, row.2, row.3)),
        after,
        "key slot removed",
        utc,
    )
}

/// `l4.permissions.passphrase_checked`: the session user re-enters their own passphrase;
/// only their own user key slot is tried. The proof lets one action into a locked period.
///
/// Errors: `PassphraseRequired`; `PassphraseWrong`; `SlotNotBound`.
pub fn passphrase_checked(session: &Session, passphrase: &str) -> Result<PassphraseChecked, CommandError> {
    let user: i64 = session
        .user_id()
        .to_string()
        .parse()
        .map_err(|_| CommandError::ShapeInvalid)?;
    let slot_id = user_slot_of(session.connection().sqlite(), user)?.ok_or_else(|| other("SlotNotBound"))?;
    let vault = session.vault().ok_or(CommandError::NoSession)?;
    let slots = read_key_slots(vault).map_err(l0)?;
    let own = aurion_l0_platform::crypto::KeySlotSet {
        slots: slots
            .slots
            .into_iter()
            .filter(|slot| slot.id.0 == slot_id && slot.kind == KeySlotKind::User)
            .collect(),
    };
    Ok(PassphraseChecked::verify(&own, passphrase)?)
}

/// `l4.permissions.change_passphrase`: re-wraps only the session user's own passphrase
/// slot, never the recovery slot. Every Active user may change their own.
///
/// Errors: `WrongKey` for the current passphrase; `PassphraseEmpty`;
/// `SlotNotBound` when the user has no passphrase slot.
pub fn change_passphrase(
    session: &mut Session,
    current: &str,
    new: &str,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, CommandError> {
    let current = owner_credential(current)?;
    let new = owner_credential(new)?;
    let user: i64 = session
        .user_id()
        .to_string()
        .parse()
        .map_err(|_| CommandError::ShapeInvalid)?;
    let slot_id = user_slot_of(session.connection().sqlite(), user)?.ok_or_else(|| other("SlotNotBound"))?;
    let vault = session.vault().ok_or(CommandError::NoSession)?;
    let mut slots = read_key_slots(vault).map_err(l0)?;
    // The current passphrase must open this user's own slot.
    let own: Vec<KeySlot> = slots
        .slots
        .iter()
        .filter(|existing| existing.id.0 == slot_id && existing.kind == KeySlotKind::User)
        .cloned()
        .collect();
    let own_set = aurion_l0_platform::crypto::KeySlotSet { slots: own };
    let unlocked = unwrap_key(&own_set, &current).map_err(l0)?;
    let mut fresh = wrap_key(&unlocked.data_key, &new, &new_kdf()?).map_err(l0)?;
    fresh.id = KeySlotId(slot_id);
    for existing in &mut slots.slots {
        if existing.id.0 == slot_id && existing.kind == KeySlotKind::User {
            *existing = fresh.clone();
        }
    }
    write_key_slots(vault, &slots).map_err(l0)?;
    let users = users_in(session.connection().sqlite())?;
    let row = newest(&users, user)?.clone();
    receipt(
        session,
        user,
        row.4,
        None,
        digest_of(&json!({ "user": user, "passphrase_changed": true })),
        "passphrase changed",
        utc,
    )
}
