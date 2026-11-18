//! L0 `lock`: the exclusive OS lock on a vault's `lock` file (D-27, D-152).
//!
//! The lock is taken with `std::fs::File::try_lock`, which returns
//! `TryLockError::WouldBlock` when another handle holds a lock. It may be
//! advisory or mandatory, and on Windows locking fails on a file opened only
//! for append, so `lock` is opened for write [01 §B.12 #97]. Nothing is read
//! from `lock`: holder details go to the unlocked file `lock.holder`, written
//! after the lock is taken and removed when it is released.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::PathBuf;

use crate::{HolderInfo, L0Error, VaultPath};

/// The name of the locked file inside the vault directory.
pub const LOCK_FILE: &str = "lock";
/// The name of the unlocked file that tells a refused opener who holds it.
pub const HOLDER_FILE: &str = "lock.holder";

/// The held vault lock. Dropping the guard releases the lock and removes
/// `lock.holder`.
#[derive(Debug)]
pub struct VaultLockGuard {
    pub vault_path: VaultPath,
    pub holder: HolderInfo,
    // Closing the handle releases the OS lock.
    _file: File,
    holder_file: PathBuf,
}

impl Drop for VaultLockGuard {
    fn drop(&mut self) {
        // The lock is released when `_file` closes; the details go first so
        // a refused opener never reads a stale holder.
        let _ = std::fs::remove_file(&self.holder_file);
    }
}

/// The text written to `lock.holder`: the process that holds the vault.
fn holder_text() -> String {
    format!("AURION process {}", std::process::id())
}

/// Reads the holder details of a vault that another process holds.
#[must_use]
pub fn read_holder(path: &VaultPath) -> HolderInfo {
    let text = std::fs::read_to_string(path.0.join(HOLDER_FILE))
        .map(|text| text.trim().to_owned())
        .ok()
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "another process (holder details unavailable)".to_owned());
    HolderInfo { text }
}

/// `l0.lock.acquire`: takes the exclusive lock on `lock`, then writes
/// `lock.holder`. `HeldBy` carries the holder read from `lock.holder`; the
/// holder's files are not touched.
pub fn acquire(path: &VaultPath) -> Result<VaultLockGuard, L0Error> {
    let lock_path = path.0.join(LOCK_FILE);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|error| L0Error::StorageFailed(format!("{}: {error}", lock_path.display())))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(L0Error::HeldBy(read_holder(path))),
        Err(TryLockError::Error(error)) => {
            return Err(L0Error::StorageFailed(format!(
                "{}: {error}",
                lock_path.display()
            )));
        }
    }
    let holder_file = path.0.join(HOLDER_FILE);
    let holder = HolderInfo {
        text: holder_text(),
    };
    std::fs::write(&holder_file, &holder.text)
        .map_err(|error| L0Error::StorageFailed(format!("{}: {error}", holder_file.display())))?;
    Ok(VaultLockGuard {
        vault_path: path.clone(),
        holder,
        _file: file,
        holder_file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault_dir() -> (tempfile::TempDir, VaultPath) {
        let dir = tempfile::tempdir().unwrap();
        let path = VaultPath(dir.path().join("Test.aurion"));
        std::fs::create_dir(&path.0).unwrap();
        (dir, path)
    }

    #[test]
    fn acquiring_writes_the_holder_file_and_the_lock_file() {
        let (_dir, path) = vault_dir();
        let guard = acquire(&path).unwrap();
        assert!(path.0.join(LOCK_FILE).is_file());
        let text = std::fs::read_to_string(path.0.join(HOLDER_FILE)).unwrap();
        assert_eq!(text, guard.holder.text);
        assert!(text.contains(&std::process::id().to_string()));
        // Nothing is kept in the locked file itself (D-152).
        assert_eq!(std::fs::metadata(path.0.join(LOCK_FILE)).unwrap().len(), 0);
    }

    #[test]
    fn a_second_opener_is_refused_with_the_holder_and_changes_nothing() {
        let (_dir, path) = vault_dir();
        let guard = acquire(&path).unwrap();
        let refused = acquire(&path).unwrap_err();
        assert_eq!(refused, L0Error::HeldBy(guard.holder.clone()));
        // The holder's file is still there after the refusal.
        assert_eq!(
            std::fs::read_to_string(path.0.join(HOLDER_FILE)).unwrap(),
            guard.holder.text
        );
    }

    #[test]
    fn releasing_removes_the_holder_file_and_lets_another_opener_in() {
        let (_dir, path) = vault_dir();
        let guard = acquire(&path).unwrap();
        drop(guard);
        assert!(!path.0.join(HOLDER_FILE).exists());
        let again = acquire(&path).unwrap();
        drop(again);
        assert!(!path.0.join(HOLDER_FILE).exists());
    }

    #[test]
    fn a_refused_opener_with_no_holder_file_is_still_told_it_is_held() {
        let (_dir, path) = vault_dir();
        let guard = acquire(&path).unwrap();
        std::fs::remove_file(path.0.join(HOLDER_FILE)).unwrap();
        match acquire(&path).unwrap_err() {
            L0Error::HeldBy(holder) => assert!(holder.text.contains("unavailable")),
            other => panic!("{other:?}"),
        }
        drop(guard);
    }

    #[test]
    fn a_missing_vault_directory_is_a_storage_failure_not_a_held_vault() {
        let dir = tempfile::tempdir().unwrap();
        let path = VaultPath(dir.path().join("Nothing.aurion"));
        assert!(matches!(
            acquire(&path).unwrap_err(),
            L0Error::StorageFailed(_)
        ));
    }
}
