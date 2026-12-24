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
pub mod egress;
pub mod keychain;
pub mod licence;
pub mod lock;
pub mod path_rule;
pub mod updates;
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
    SqliteTooOld {
        found: String,
    },
    HeldBy(HolderInfo),
    WrongKey,
    /// The check character of this recovery-key group (counted from 1) does not match.
    RecoveryKeyMistyped(usize),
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
    /// A blob named by a link has no file (or the name is not a blob name).
    BlobMissing,
    /// A blob file does not decrypt, or its plaintext hash is not its name.
    BlobDamaged,
    /// A removal named a blob that is on the referenced list.
    BlobReferenced,
    NotYetBuilt,
}

/// The integer schema version of a vault: the highest applied migration
/// number (D-188).
pub type SchemaVersion = u32;

impl L0Error {
    /// The code as written in the blueprint.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            L0Error::PathRefused(_) => "PathRefused",
            L0Error::PathExists => "PathExists",
            L0Error::SqliteTooOld { .. } => "SqliteTooOld",
            L0Error::HeldBy(_) => "HeldBy",
            L0Error::WrongKey => "WrongKey",
            L0Error::RecoveryKeyMistyped(_) => "RecoveryKeyMistyped",
            L0Error::QuickCheckFailed => "QuickCheckFailed",
            L0Error::SchemaNewer => "SchemaNewer",
            L0Error::FrozenHashMismatch => "FrozenHashMismatch",
            L0Error::MigrationFailed => "MigrationFailed",
            L0Error::RecoverySlotMissing => "RecoverySlotMissing",
            L0Error::KdfParamsInvalid => "KdfParamsInvalid",
            L0Error::TargetUnwritable => "TargetUnwritable",
            L0Error::NotABackup => "NotABackup",
            L0Error::HashMismatch => "HashMismatch",
            L0Error::TargetExists => "TargetExists",
            L0Error::ReplaceFailed(_) => "ReplaceFailed",
            L0Error::StorageFailed(_) => "StorageFailed",
            L0Error::BlobMissing => "BlobMissing",
            L0Error::BlobDamaged => "BlobDamaged",
            L0Error::BlobReferenced => "BlobReferenced",
            L0Error::NotYetBuilt => "NotYetBuilt",
        }
    }

    /// What a person is told: the code and, where one exists, what it names
    /// (the rule that fired, the holder, the paths as they now are).
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            L0Error::PathRefused(rule) => format!("PathRefused({rule:?})"),
            L0Error::HeldBy(holder) => format!("HeldBy: {}", holder.text),
            L0Error::SqliteTooOld { found } => format!("SqliteTooOld: found {found}"),
            L0Error::ReplaceFailed(paths) => {
                let named: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                format!("ReplaceFailed: {}", named.join(", "))
            }
            L0Error::StorageFailed(text) => format!("StorageFailed: {text}"),
            L0Error::RecoveryKeyMistyped(group) => format!("RecoveryKeyMistyped: group {group}"),
            other => other.code().to_owned(),
        }
    }
}

impl std::fmt::Display for L0Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail())
    }
}

impl std::error::Error for L0Error {}
