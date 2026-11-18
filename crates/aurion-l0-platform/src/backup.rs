//! L0 `backup`: write, verify, unpack and swap `.aurbak` files (D-24, D-25,
//! D-180). Stubs of S03 build step 1.

use crate::vault_container::VaultHandle;
use crate::{FilePath, L0Error, VaultPath};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupTarget {
    External(FilePath),
    LocalSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupReceipt {
    pub path: FilePath,
    pub utc_stamp: String,
    pub manifest_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberCheck {
    pub member: String,
    pub sha256: String,
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupVerification {
    pub ok: bool,
    pub manifest_sha256: String,
    pub members: Vec<MemberCheck>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceReceipt {
    pub destination: VaultPath,
    pub replaced_path: Option<VaultPath>,
}

/// `l0.backup.write_backup`.
pub fn write_backup(_vault: &VaultHandle, _target: &BackupTarget) -> Result<BackupReceipt, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.backup.verify_backup`.
pub fn verify_backup(_file: &FilePath) -> Result<BackupVerification, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.backup.unpack_backup`: into the staging directory only.
pub fn unpack_backup(_file: &FilePath, _staging: &VaultPath) -> Result<VaultPath, L0Error> {
    Err(L0Error::NotYetBuilt)
}

/// `l0.backup.replace_vault`: at most two renames, deletes nothing.
pub fn replace_vault(
    _staging: &VaultPath,
    _destination: &VaultPath,
    _replaced: Option<&VaultPath>,
) -> Result<ReplaceReceipt, L0Error> {
    Err(L0Error::NotYetBuilt)
}
