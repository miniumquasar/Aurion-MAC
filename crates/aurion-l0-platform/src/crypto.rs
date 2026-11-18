//! L0 `crypto`: the data key, Argon2id key slots and the recovery key
//! (D-29, D-153). Stubs of S03 build step 1.

use crate::L0Error;

/// What a person types to open a vault.
#[derive(Clone, PartialEq, Eq)]
pub enum Credential {
    Passphrase(String),
    RecoveryKey(String),
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A credential is never printed.
        f.write_str("Credential(..)")
    }
}

/// Argon2id parameters and the salt of one slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
    pub salt: [u8; 16],
}

/// The random 256-bit data key. Never serialised, never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct DataKey(pub [u8; 32]);

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataKey(..)")
    }
}

/// An opaque L0 id of a key slot. L0 knows no user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeySlotId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySlotKind {
    User,
    Recovery,
}

/// One slot: the data key wrapped by AES-256-GCM under a key derived from a
/// credential, with a random 96-bit nonce.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeySlot {
    pub id: KeySlotId,
    pub kind: KeySlotKind,
    pub nonce: [u8; 12],
    pub wrapped_key: Vec<u8>,
    pub kdf: KdfParams,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct KeySlotSet {
    pub slots: Vec<KeySlot>,
}

/// A fresh key set: one user slot, one recovery slot and the recovery key,
/// shown once.
#[derive(Clone, Debug)]
pub struct KeySet {
    pub data_key: DataKey,
    pub user_slot: KeySlot,
    pub recovery_slot: KeySlot,
    pub recovery_key: String,
}

#[derive(Clone, Debug)]
pub struct UnlockedKey {
    pub data_key: DataKey,
    pub slot_id: KeySlotId,
}

/// `l0.crypto.create_key_set`.
pub fn create_key_set(_credential: &Credential, _kdf: &KdfParams) -> Result<KeySet, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.crypto.wrap_key`.
pub fn wrap_key(_key: &DataKey, _credential: &Credential, _kdf: &KdfParams) -> Result<KeySlot, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.crypto.unwrap_key`.
pub fn unwrap_key(_slots: &KeySlotSet, _credential: &Credential) -> Result<UnlockedKey, L0Error> {
    Err(L0Error::NotYetBuilt)
}
