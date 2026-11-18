//! L0 `lock`: the exclusive OS lock on a vault's `lock` file (D-27, D-152).
//! Stub of S03 build step 1.

use crate::{HolderInfo, L0Error, VaultPath};

/// The held vault lock. Dropping it releases the lock.
#[derive(Debug)]
pub struct VaultLockGuard {
    pub vault_path: VaultPath,
    pub holder: HolderInfo,
}

/// `l0.lock.acquire`.
pub fn acquire(_path: &VaultPath) -> Result<VaultLockGuard, L0Error> {
    Err(L0Error::NotYetBuilt)
}
