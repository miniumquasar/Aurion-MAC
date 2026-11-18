//! L0 platform: `vault_container`, `crypto`, `backup` and `lock` (S03).
//!
//! The vault on disk: the container, the keys, the backup file and the vault
//! lock. L0 calls no other AURION layer, interprets no ledger content, takes
//! no actor and writes no audit row; it returns its events to its caller
//! (D-21).
//!
//! S03 build step 1 only: the public signatures of the S03 contract index,
//! each returning [`L0Error::NotYetBuilt`]. The bodies arrive in the steps
//! that follow.
#![forbid(unsafe_code)]

pub mod backup;
pub mod crypto;
pub mod lock;
pub mod path_rule;
pub mod vault_container;

use std::path::PathBuf;

/// A vault directory `<Name>.aurion/`; during a restore also the staging
/// directory and the replaced name beside it (D-180).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultPath(pub PathBuf);

/// A file path, such as a backup file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePath(pub PathBuf);

/// The rule of the path check that fired (D-28).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathRule {
    NetworkVolume,
    SyncRootName,
    SyncMarker,
    ICloudFolder,
}

/// Who holds a vault lock, as read from `lock.holder` (D-152).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HolderInfo {
    pub text: String,
}

/// Every L0 refusal. A function that cannot be built yet returns
/// [`L0Error::NotYetBuilt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum L0Error {
    PathRefused(PathRule),
    PathExists,
    SqliteTooOld { found: String },
    HeldBy(HolderInfo),
    WrongKey,
    QuickCheckFailed,
    SchemaNewer,
    FrozenHashMismatch,
    MigrationFailed,
    RecoverySlotMissing,
    KdfParamsInvalid,
    TargetUnwritable,
    NotABackup,
    HashMismatch,
    TargetExists,
    /// Every path as it now is after a failed rename (D-180).
    ReplaceFailed(Vec<PathBuf>),
    StorageFailed(String),
    NotYetBuilt,
}

/// The integer schema version of a vault: the highest applied migration
/// number (D-188).
pub type SchemaVersion = u32;
