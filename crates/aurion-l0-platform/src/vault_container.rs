//! L0 `vault_container`: create, open, migrate and close the vault directory
//! `<Name>.aurion/` (D-23). Stubs of S03 build step 1.

use crate::backup::BackupReceipt;
use crate::crypto::{Credential, KdfParams, KeySlotId, KeySlotSet};
use crate::lock::VaultLockGuard;
use crate::{L0Error, SchemaVersion, VaultPath};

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

/// An open vault: its id, schema version, the slot it was opened with and
/// the SQLCipher connection.
#[derive(Debug)]
pub struct VaultHandle {
    pub vault_id: String,
    pub schema_version: SchemaVersion,
    pub slot_id: KeySlotId,
    pub connection: rusqlite::Connection,
}

/// What `create` returns: the handle, the lock it took (D-185), the recovery
/// key shown once and the id of the one `user` slot.
#[derive(Debug)]
pub struct VaultCreated {
    pub handle: VaultHandle,
    pub lock: VaultLockGuard,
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

/// `l0.vault_container.check_path`: applies the path rule, writes nothing.
pub fn check_path(path: &VaultPath) -> Result<(), L0Error> {
    crate::path_rule::check(path, &crate::path_rule::RuleData::standard(), &crate::path_rule::LocationFacts::read(&path.0))
}

/// `l0.vault_container.create`.
pub fn create(_spec: VaultCreateSpec) -> Result<VaultCreated, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.vault_container.open`.
pub fn open(_path: &VaultPath, _credential: &Credential, _lock: VaultLockGuard) -> Result<VaultHandle, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.vault_container.close`: always releases the vault lock.
pub fn close(_vault: VaultHandle) -> CloseReport {
    CloseReport { snapshot_error: None, lock_released: true }
}

/// `l0.vault_container.migrate`.
pub fn migrate(
    _vault: &mut VaultHandle,
    _backup: Option<&BackupReceipt>,
    _units: &[MigrationUnit],
) -> Result<SchemaVersion, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.vault_container.read_key_slots`.
pub fn read_key_slots(_vault: &VaultHandle) -> Result<KeySlotSet, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.vault_container.write_key_slots`.
pub fn write_key_slots(_vault: &VaultHandle, _slots: &KeySlotSet) -> Result<KeySlotSet, L0Error> {
    Err(L0Error::NotYetBuilt)
}
