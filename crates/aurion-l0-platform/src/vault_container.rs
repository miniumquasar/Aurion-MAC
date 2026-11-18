//! L0 `vault_container`: create, open, migrate and close the vault directory
//! `<Name>.aurion/` (D-23).
//!
//! Members: `vault.json` (format version, vault id and key slots; no client
//! data), `ledger.db` (SQLCipher, keyed with the raw 32-byte data key),
//! `blobs/` and `cache/` (created empty), `lock` and `lock.holder`.

use std::fs;
use std::path::Path;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::backup::BackupReceipt;
use crate::crypto::{self, Credential, DataKey, KdfParams, KeySlot, KeySlotId, KeySlotKind, KeySlotSet};
use crate::lock::{self, VaultLockGuard};
use crate::{L0Error, SchemaVersion, VaultPath};

/// The oldest SQLite release that fixes the WAL-reset corruption bug
/// [01 §B.10 #1]. The linked library is what counts, so it is read at run
/// time.
pub const SQLITE_FLOOR: (u32, u32, u32) = (3, 51, 3);

pub const VAULT_JSON: &str = "vault.json";
pub const LEDGER_DB: &str = "ledger.db";
pub const BLOBS_DIR: &str = "blobs";
pub const CACHE_DIR: &str = "cache";

/// The inputs of `l0.vault_container.create`. `base_currency` is alpha-3
/// text that L0 carries unread (D-151).
#[derive(Clone, Debug)]
pub struct VaultCreateSpec {
    pub path: VaultPath,
    pub name: String,
    pub base_currency: String,
    pub kdf: KdfParams,
    pub credential: Credential,
}

/// What stays of an open vault once its SQLite connection has gone to L1:
/// the path, ids and the vault lock, which is held until [`close`].
#[derive(Debug)]
pub struct VaultKeep {
    pub path: VaultPath,
    pub vault_id: String,
    pub schema_version: SchemaVersion,
    pub slot_id: KeySlotId,
    // Held only so that dropping the keep releases the vault lock.
    _lock: VaultLockGuard,
}

/// An open vault: its keep and the SQLCipher connection. The handle owns the
/// vault lock, so closing it always releases the lock.
#[derive(Debug)]
pub struct VaultHandle {
    pub keep: VaultKeep,
    pub connection: Connection,
}

impl VaultHandle {
    /// Hands the connection to the caller (L1 takes it as its
    /// `LedgerConnection`) and keeps the rest, with the lock.
    #[must_use]
    pub fn split(self) -> (Connection, VaultKeep) {
        (self.connection, self.keep)
    }

    #[must_use]
    pub fn path(&self) -> &VaultPath {
        &self.keep.path
    }

    #[must_use]
    pub fn schema_version(&self) -> SchemaVersion {
        self.keep.schema_version
    }
}

/// What `create` returns: the handle (which holds the vault lock it took,
/// D-185), the recovery key shown once and the id of the one `user` slot.
#[derive(Debug)]
pub struct VaultCreated {
    pub handle: VaultHandle,
    pub recovery_key: String,
    pub user_slot_id: KeySlotId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseReport {
    pub snapshot_error: Option<String>,
    pub lock_released: bool,
}

/// A migration unit: opaque statements supplied by an owning layer. `number`
/// is global across layers and contiguous from 1 (D-188).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationUnit {
    pub owning_layer: String,
    pub number: SchemaVersion,
    pub sha256: String,
    pub statements: Vec<String>,
}

// ---- the vault.json format -------------------------------------------------

#[derive(Serialize, Deserialize)]
struct KdfJson {
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
    salt: String,
}

#[derive(Serialize, Deserialize)]
struct SlotJson {
    id: u32,
    kind: String,
    nonce: String,
    wrapped_key: String,
    kdf: KdfJson,
}

#[derive(Serialize, Deserialize)]
struct VaultJson {
    format_version: u32,
    vault_id: String,
    key_slots: Vec<SlotJson>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

fn slot_to_json(slot: &KeySlot) -> SlotJson {
    SlotJson {
        id: slot.id.0,
        kind: match slot.kind {
            KeySlotKind::User => "user",
            KeySlotKind::Recovery => "recovery",
        }
        .to_owned(),
        nonce: hex(&slot.nonce),
        wrapped_key: hex(&slot.wrapped_key),
        kdf: KdfJson {
            memory_kib: slot.kdf.memory_kib,
            iterations: slot.kdf.iterations,
            parallelism: slot.kdf.parallelism,
            salt: hex(&slot.kdf.salt),
        },
    }
}

fn slot_from_json(json: &SlotJson) -> Option<KeySlot> {
    Some(KeySlot {
        id: KeySlotId(json.id),
        kind: match json.kind.as_str() {
            "user" => KeySlotKind::User,
            "recovery" => KeySlotKind::Recovery,
            _ => return None,
        },
        nonce: unhex(&json.nonce)?.try_into().ok()?,
        wrapped_key: unhex(&json.wrapped_key)?,
        kdf: KdfParams {
            memory_kib: json.kdf.memory_kib,
            iterations: json.kdf.iterations,
            parallelism: json.kdf.parallelism,
            salt: unhex(&json.kdf.salt)?.try_into().ok()?,
        },
    })
}

fn storage<E: std::fmt::Display>(what: &Path, error: E) -> L0Error {
    L0Error::StorageFailed(format!("{}: {error}", what.display()))
}

fn read_vault_json(dir: &Path) -> Result<VaultJson, L0Error> {
    let file = dir.join(VAULT_JSON);
    let text = fs::read_to_string(&file).map_err(|e| storage(&file, e))?;
    serde_json::from_str(&text).map_err(|e| storage(&file, e))
}

/// Writes `vault.json` through a temporary file and a rename, so a crash
/// leaves the old file or the new one, never half of one.
fn write_vault_json(dir: &Path, json: &VaultJson) -> Result<(), L0Error> {
    let target = dir.join(VAULT_JSON);
    let temporary = dir.join("vault.json.new");
    let text = serde_json::to_string_pretty(json).map_err(|e| storage(&target, e))?;
    fs::write(&temporary, text).map_err(|e| storage(&temporary, e))?;
    fs::rename(&temporary, &target).map_err(|e| storage(&target, e))
}

fn slot_set(json: &VaultJson) -> Result<KeySlotSet, L0Error> {
    let slots = json
        .key_slots
        .iter()
        .map(|slot| slot_from_json(slot).ok_or_else(|| L0Error::StorageFailed(format!("{VAULT_JSON}: a key slot is unreadable"))))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(KeySlotSet { slots })
}

// ---- the SQLite floor ------------------------------------------------------

/// The version text of the linked SQLite, read at run time.
#[must_use]
pub fn linked_sqlite_version() -> String {
    rusqlite::version().to_owned()
}

/// Fails closed with `SqliteTooOld` below 3.51.3. `version` is the text the
/// linked library reports; tests pass a stub.
pub fn check_sqlite_floor(version: &str) -> Result<(), L0Error> {
    let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
    let found = (parts.next().flatten(), parts.next().flatten(), parts.next().flatten());
    match found {
        (Some(a), Some(b), Some(c)) if (a, b, c) >= SQLITE_FLOOR => Ok(()),
        _ => Err(L0Error::SqliteTooOld { found: version.to_owned() }),
    }
}

// ---- the contract ----------------------------------------------------------

/// `l0.vault_container.check_path`: applies the path rule, writes nothing.
pub fn check_path(path: &VaultPath) -> Result<(), L0Error> {
    crate::path_rule::check(
        path,
        &crate::path_rule::RuleData::standard(),
        &crate::path_rule::LocationFacts::read(&path.0),
    )
}

/// Opens the SQLCipher file with the raw data key, sets the pragmas of D-13
/// and D-27 and runs `quick_check`.
fn open_connection(file: &Path, key: &DataKey) -> Result<Connection, L0Error> {
    let connection = Connection::open(file).map_err(|e| storage(file, e))?;
    connection
        .execute_batch(&format!("PRAGMA key = \"x'{}'\";", hex(&key.0)))
        .map_err(|e| storage(file, e))?;
    connection
        .execute_batch("PRAGMA temp_store = MEMORY; PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL;")
        .map_err(|e| storage(file, e))?;
    // The key is already proved right by the slot, so a file that will not
    // read now is damaged, not keyed wrongly.
    let mode: String = connection
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .map_err(|_| L0Error::QuickCheckFailed)?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(L0Error::QuickCheckFailed);
    }
    connection
        .execute_batch("PRAGMA locking_mode = EXCLUSIVE;")
        .map_err(|e| storage(file, e))?;
    let verdict: String = connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|_| L0Error::QuickCheckFailed)?;
    if verdict != "ok" {
        return Err(L0Error::QuickCheckFailed);
    }
    Ok(connection)
}

fn schema_version_of(connection: &Connection) -> Result<SchemaVersion, L0Error> {
    connection
        .query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))
        .map_err(|_| L0Error::QuickCheckFailed)
}

/// `l0.vault_container.create`: path rule, SQLite floor, then the directory
/// and the vault lock before any other member is written (D-185). A failure
/// after the lock releases it and removes the directory made here.
pub fn create(spec: VaultCreateSpec) -> Result<VaultCreated, L0Error> {
    create_with_version(spec, &linked_sqlite_version())
}

/// `create` against a stated SQLite version, for the stub of INV-V02.
pub fn create_with_version(spec: VaultCreateSpec, sqlite_version: &str) -> Result<VaultCreated, L0Error> {
    check_path(&spec.path)?;
    check_sqlite_floor(sqlite_version)?;
    let dir = &spec.path.0;
    if dir.exists() {
        return Err(L0Error::PathExists);
    }
    fs::create_dir(dir).map_err(|e| storage(dir, e))?;
    let outcome = build_new_vault(&spec);
    if outcome.is_err() {
        // The lock guard dropped inside `build_new_vault`; the directory is
        // ours, made a moment ago.
        let _ = fs::remove_dir_all(dir);
    }
    outcome
}

fn build_new_vault(spec: &VaultCreateSpec) -> Result<VaultCreated, L0Error> {
    let dir = &spec.path.0;
    let guard = lock::acquire(&spec.path)?;
    let keys = crypto::create_key_set(&spec.credential, &spec.kdf)?;
    let vault_id = hex(&random_16()?);
    let json = VaultJson {
        format_version: 1,
        vault_id: vault_id.clone(),
        key_slots: vec![slot_to_json(&keys.user_slot), slot_to_json(&keys.recovery_slot)],
    };
    write_vault_json(dir, &json)?;
    fs::create_dir(dir.join(BLOBS_DIR)).map_err(|e| storage(dir, e))?;
    fs::create_dir(dir.join(CACHE_DIR)).map_err(|e| storage(dir, e))?;
    let connection = open_connection(&dir.join(LEDGER_DB), &keys.data_key)?;
    connection.execute_batch("PRAGMA user_version = 0;").map_err(|e| storage(dir, e))?;
    let keep = VaultKeep {
        path: spec.path.clone(),
        vault_id,
        schema_version: 0,
        slot_id: keys.user_slot.id,
        _lock: guard,
    };
    Ok(VaultCreated {
        user_slot_id: keys.user_slot.id,
        recovery_key: keys.recovery_key,
        handle: VaultHandle { keep, connection },
    })
}

fn random_16() -> Result<[u8; 16], L0Error> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| L0Error::StorageFailed(format!("no random data: {e}")))?;
    Ok(bytes)
}

/// `l0.vault_container.open`: the path rule again, the SQLite floor, the key
/// from a slot, SQLCipher with WAL and `locking_mode=EXCLUSIVE`, and
/// `quick_check`. Any refusal drops `lock`, which releases the vault lock.
pub fn open(path: &VaultPath, credential: &Credential, lock: VaultLockGuard) -> Result<VaultHandle, L0Error> {
    open_with_version(path, credential, lock, &linked_sqlite_version())
}

/// `open` against a stated SQLite version, for the stub of INV-V02.
pub fn open_with_version(
    path: &VaultPath,
    credential: &Credential,
    lock: VaultLockGuard,
    sqlite_version: &str,
) -> Result<VaultHandle, L0Error> {
    check_path(path)?;
    check_sqlite_floor(sqlite_version)?;
    let json = read_vault_json(&path.0)?;
    let slots = slot_set(&json)?;
    let unlocked = crypto::unwrap_key(&slots, credential)?;
    // `cache/` is rebuildable: a missing folder is made again (INV-V05).
    fs::create_dir_all(path.0.join(CACHE_DIR)).map_err(|e| storage(&path.0, e))?;
    fs::create_dir_all(path.0.join(BLOBS_DIR)).map_err(|e| storage(&path.0, e))?;
    let connection = open_connection(&path.0.join(LEDGER_DB), &unlocked.data_key)?;
    let schema_version = schema_version_of(&connection)?;
    Ok(VaultHandle {
        keep: VaultKeep {
            path: path.clone(),
            vault_id: json.vault_id,
            schema_version,
            slot_id: unlocked.slot_id,
            _lock: lock,
        },
        connection,
    })
}

/// Closes the connection and releases the vault lock.
#[must_use]
pub fn close_parts(connection: Connection, keep: VaultKeep) -> CloseReport {
    drop(connection);
    drop(keep);
    CloseReport { snapshot_error: None, lock_released: true }
}

/// `l0.vault_container.close`: always releases the vault lock. Before S13 it
/// writes no snapshot.
#[must_use]
pub fn close(vault: VaultHandle) -> CloseReport {
    let (connection, keep) = vault.split();
    close_parts(connection, keep)
}

/// `l0.vault_container.migrate`.
pub fn migrate(
    _vault: &mut VaultHandle,
    _backup: Option<&BackupReceipt>,
    _units: &[MigrationUnit],
) -> Result<SchemaVersion, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.vault_container.read_key_slots`: the current slots of `vault.json`.
pub fn read_key_slots(vault: &VaultKeep) -> Result<KeySlotSet, L0Error> {
    slot_set(&read_vault_json(&vault.path.0)?)
}

/// `l0.vault_container.write_key_slots`: refused with `RecoverySlotMissing`,
/// and `vault.json` unchanged, when the set holds no recovery slot.
pub fn write_key_slots(vault: &VaultKeep, slots: &KeySlotSet) -> Result<KeySlotSet, L0Error> {
    if !slots.slots.iter().any(|slot| slot.kind == KeySlotKind::Recovery) {
        return Err(L0Error::RecoverySlotMissing);
    }
    let mut json = read_vault_json(&vault.path.0)?;
    json.key_slots = slots.slots.iter().map(slot_to_json).collect();
    write_vault_json(&vault.path.0, &json)?;
    read_key_slots(vault)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASS: &str = "correct-pass-1";

    fn spec(dir: &Path, name: &str) -> VaultCreateSpec {
        VaultCreateSpec {
            path: VaultPath(dir.join(name)),
            name: name.to_owned(),
            base_currency: "GBP".to_owned(),
            kdf: KdfParams::floor([3; 16]),
            credential: Credential::Passphrase(PASS.to_owned()),
        }
    }

    fn created(dir: &Path, name: &str) -> VaultCreated {
        create(spec(dir, name)).unwrap()
    }

    fn reopen(path: &VaultPath, credential: &Credential) -> Result<VaultHandle, L0Error> {
        let guard = lock::acquire(path)?;
        open(path, credential, guard)
    }

    #[test]
    fn create_makes_every_member_and_holds_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "New.aurion");
        let root = &made.handle.path().0;
        for member in [VAULT_JSON, LEDGER_DB, "lock", "lock.holder"] {
            assert!(root.join(member).is_file(), "{member}");
        }
        for member in [BLOBS_DIR, CACHE_DIR] {
            assert!(root.join(member).is_dir(), "{member}");
            assert_eq!(fs::read_dir(root.join(member)).unwrap().count(), 0, "{member} starts empty");
        }
        // INV-V03: the created vault holds its lock from creation.
        assert!(matches!(lock::acquire(made.handle.path()), Err(L0Error::HeldBy(_))));
        assert_eq!(made.recovery_key.len(), 79);
    }

    #[test]
    fn vault_json_holds_no_client_data_and_the_ledger_is_not_plain_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "Test.aurion");
        made.handle
            .connection
            .execute_batch("CREATE TABLE t (name TEXT); INSERT INTO t VALUES ('Retained earnings');")
            .unwrap();
        let root = made.handle.path().0.clone();
        let _ = close(made.handle);
        // INV-V02: the string is in neither file, and plain SQLite reads nothing.
        for member in [VAULT_JSON, LEDGER_DB] {
            let bytes = fs::read(root.join(member)).unwrap();
            assert!(!bytes.windows(17).any(|w| w == b"Retained earnings"), "{member}");
        }
        let plain = Connection::open(root.join(LEDGER_DB)).unwrap();
        assert!(plain.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_err());
        let text = fs::read_to_string(root.join(VAULT_JSON)).unwrap();
        assert!(!text.contains("Test.aurion") && !text.contains("GBP") && !text.contains(PASS));
    }

    #[test]
    fn the_right_passphrase_reopens_the_data_and_a_wrong_one_is_wrong_key_with_the_lock_released() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "Test.aurion");
        made.handle.connection.execute_batch("CREATE TABLE t (n INTEGER); INSERT INTO t VALUES (7);").unwrap();
        let path = made.handle.path().clone();
        assert!(close(made.handle).lock_released);

        let wrong = reopen(&path, &Credential::Passphrase("wrong-pass-1".to_owned())).unwrap_err();
        assert_eq!(wrong, L0Error::WrongKey);
        // The refused open released the vault lock: the next open can take it.
        let handle = reopen(&path, &Credential::Passphrase(PASS.to_owned())).unwrap();
        let seven: i64 = handle.connection.query_row("SELECT n FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(seven, 7);
    }

    #[test]
    fn the_recovery_key_opens_the_vault_through_the_recovery_slot() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "Test.aurion");
        let path = made.handle.path().clone();
        let recovery = Credential::RecoveryKey(made.recovery_key.clone());
        let user_slot = made.user_slot_id;
        let _ = close(made.handle);
        let handle = reopen(&path, &recovery).unwrap();
        assert_ne!(handle.keep.slot_id, user_slot);
        let slots = read_key_slots(&handle.keep).unwrap();
        let used = slots.slots.iter().find(|s| s.id == handle.keep.slot_id).unwrap();
        assert_eq!(used.kind, KeySlotKind::Recovery);
    }

    #[test]
    fn a_sqlite_below_the_floor_opens_and_creates_nothing_and_releases_the_lock() {
        assert_eq!(check_sqlite_floor("3.51.3"), Ok(()));
        assert_eq!(check_sqlite_floor("3.54.1"), Ok(()));
        assert_eq!(check_sqlite_floor("4.0.0"), Ok(()));
        assert!(matches!(check_sqlite_floor("3.51.2"), Err(L0Error::SqliteTooOld { .. })));
        assert!(matches!(check_sqlite_floor("3.9.9"), Err(L0Error::SqliteTooOld { .. })));
        assert!(matches!(check_sqlite_floor("nonsense"), Err(L0Error::SqliteTooOld { .. })));
        assert!(check_sqlite_floor(&linked_sqlite_version()).is_ok());

        let dir = tempfile::tempdir().unwrap();
        let refused = create_with_version(spec(dir.path(), "Old.aurion"), "3.51.2").unwrap_err();
        assert!(matches!(refused, L0Error::SqliteTooOld { .. }));
        assert!(!dir.path().join("Old.aurion").exists(), "nothing is created");

        let made = created(dir.path(), "Test.aurion");
        let path = made.handle.path().clone();
        let _ = close(made.handle);
        let guard = lock::acquire(&path).unwrap();
        let credential = Credential::Passphrase(PASS.to_owned());
        let refused = open_with_version(&path, &credential, guard, "3.51.2").unwrap_err();
        assert!(matches!(refused, L0Error::SqliteTooOld { .. }));
        assert!(lock::acquire(&path).is_ok(), "the refused open released the lock");
    }

    #[test]
    fn a_refused_path_creates_no_directory_and_no_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let sync = dir.path().join("OneDrive - Firm");
        fs::create_dir(&sync).unwrap();
        let refused = create(spec(&sync, "Test.aurion")).unwrap_err();
        assert_eq!(refused, L0Error::PathRefused(crate::PathRule::SyncRootName));
        assert_eq!(fs::read_dir(&sync).unwrap().count(), 0, "nothing was written");
    }

    #[test]
    fn creating_over_an_existing_path_is_path_exists_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "Test.aurion");
        let path = made.handle.path().clone();
        let _ = close(made.handle);
        let before = fs::read(path.0.join(VAULT_JSON)).unwrap();
        assert_eq!(create(spec(dir.path(), "Test.aurion")).unwrap_err(), L0Error::PathExists);
        assert_eq!(fs::read(path.0.join(VAULT_JSON)).unwrap(), before);
    }

    #[test]
    fn close_releases_the_lock_and_removes_the_holder_file() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "Test.aurion");
        let path = made.handle.path().clone();
        let report = close(made.handle);
        assert!(report.lock_released && report.snapshot_error.is_none());
        assert!(!path.0.join("lock.holder").exists());
        assert!(lock::acquire(&path).is_ok());
    }

    #[test]
    fn four_thousand_zeroed_bytes_make_open_fail_and_release_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "Test.aurion");
        made.handle.connection.execute_batch("CREATE TABLE t (n INTEGER);").unwrap();
        let path = made.handle.path().clone();
        let _ = close(made.handle);
        let mut bytes = fs::read(path.0.join(LEDGER_DB)).unwrap();
        assert!(bytes.len() >= 8192);
        bytes[4096..8192].fill(0);
        fs::write(path.0.join(LEDGER_DB), bytes).unwrap();
        let error = reopen(&path, &Credential::Passphrase(PASS.to_owned())).unwrap_err();
        assert_eq!(error, L0Error::QuickCheckFailed);
        assert!(lock::acquire(&path).is_ok(), "nothing stays locked");
    }

    #[test]
    fn deleting_cache_changes_nothing_and_open_makes_it_again() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "Test.aurion");
        let path = made.handle.path().clone();
        let _ = close(made.handle);
        fs::create_dir_all(path.0.join(CACHE_DIR)).unwrap();
        fs::remove_dir_all(path.0.join(CACHE_DIR)).unwrap();
        let handle = reopen(&path, &Credential::Passphrase(PASS.to_owned())).unwrap();
        assert!(path.0.join(CACHE_DIR).is_dir());
        drop(handle);
    }

    #[test]
    fn key_slots_read_back_and_a_set_without_a_recovery_slot_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let made = created(dir.path(), "Test.aurion");
        let keep = &made.handle.keep;
        let slots = read_key_slots(keep).unwrap();
        assert_eq!(slots.slots.len(), 2);
        let before = fs::read(keep.path.0.join(VAULT_JSON)).unwrap();
        let only_user = KeySlotSet {
            slots: slots.slots.iter().filter(|s| s.kind == KeySlotKind::User).cloned().collect(),
        };
        assert_eq!(write_key_slots(keep, &only_user).unwrap_err(), L0Error::RecoverySlotMissing);
        assert_eq!(fs::read(keep.path.0.join(VAULT_JSON)).unwrap(), before, "vault.json is unchanged");
        assert_eq!(write_key_slots(keep, &slots).unwrap(), slots);
    }
}
