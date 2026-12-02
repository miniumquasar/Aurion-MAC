//! L0 `vault_container` snapshot on close (S13, D-26): a backup-API snapshot
//! of the vault written to the application data folder, the last ten kept.
//! A failure of any step is returned as text; it never keeps the lock.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{CloseReport, VaultKeep};
use crate::backup::{self, BackupTarget};
use crate::{FilePath, L0Error};

/// How many snapshots of one vault stay in the folder.
pub const SNAPSHOTS_KEPT: usize = 10;

/// Where and when the snapshot of a close is written. `folder` is the
/// application data folder's snapshot folder; each vault gets its own
/// sub-folder named by its vault id. `utc_stamp` is the injected
/// `YYYYMMDDTHHMMSSZ` of the close (D-198).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotTarget {
    pub folder: PathBuf,
    pub utc_stamp: String,
}

#[cfg(any(test, feature = "test-fixtures"))]
thread_local! {
    static CLOSE_SNAPSHOT_FAULT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Arms the fault point `close.snapshot`, inside the closing snapshot of
/// [`close_parts_with_snapshot`]; it fires once, on this thread. Armed only
/// by a script or a selfcheck row, never by a UI command.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn arm_close_snapshot_fault() {
    CLOSE_SNAPSHOT_FAULT.with(|fault| fault.set(true));
}

#[cfg(any(test, feature = "test-fixtures"))]
fn close_snapshot_fault_fires() -> bool {
    CLOSE_SNAPSHOT_FAULT.with(|fault| fault.replace(false))
}

#[cfg(not(any(test, feature = "test-fixtures")))]
fn close_snapshot_fault_fires() -> bool {
    false
}

fn vault_stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "vault".to_owned(), |s| s.to_string_lossy().into_owned())
}

/// Writes one snapshot and prunes the folder to [`SNAPSHOTS_KEPT`]. Returns
/// the file written. The snapshot is a whole `.aurbak`, so it verifies and
/// restores like any backup, blobs included.
pub fn write_snapshot(
    keep: &VaultKeep,
    connection: &Connection,
    target: &SnapshotTarget,
) -> Result<FilePath, L0Error> {
    if close_snapshot_fault_fires() {
        return Err(L0Error::StorageFailed(
            "fault point close.snapshot".to_owned(),
        ));
    }
    let dir = target.folder.join(&keep.vault_id);
    fs::create_dir_all(&dir)
        .map_err(|e| L0Error::StorageFailed(format!("{}: {e}", dir.display())))?;
    let file = FilePath(dir.join(format!(
        "{}-{}.aurbak",
        vault_stem(&keep.path.0),
        target.utc_stamp
    )));
    backup::write_backup(
        keep,
        connection,
        &BackupTarget::External(file.clone()),
        &target.utc_stamp,
    )?;
    prune(&dir);
    Ok(file)
}

/// Removes every snapshot but the newest [`SNAPSHOTS_KEPT`] by name: the
/// stamp in the name sorts in time order. A file that cannot be removed is
/// left; the next close tries again.
fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "aurbak"))
        .collect();
    names.sort();
    let surplus = names.len().saturating_sub(SNAPSHOTS_KEPT);
    for old in names.into_iter().take(surplus) {
        let _ = fs::remove_file(old);
    }
}

/// `l0.vault_container.close` with the snapshot of D-26: writes the snapshot
/// first (when a target is given), then releases the vault lock. The lock is
/// released whether or not the snapshot is written; a failure comes back as
/// `snapshot_error` and committed data is untouched.
#[must_use]
pub fn close_parts_with_snapshot(
    connection: Connection,
    keep: VaultKeep,
    target: Option<&SnapshotTarget>,
) -> CloseReport {
    let snapshot_error = target.and_then(|target| {
        write_snapshot(&keep, &connection, target)
            .err()
            .map(|e| e.detail())
    });
    drop(connection);
    drop(keep);
    CloseReport {
        snapshot_error,
        lock_released: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultPath;
    use crate::backup::verify_backup;
    use crate::crypto::{Credential, KdfParams};
    use crate::lock;
    use crate::vault_container::{VaultCreateSpec, create, open, put_blob};

    fn spec(dir: &Path) -> VaultCreateSpec {
        VaultCreateSpec {
            path: VaultPath(dir.join("Test.aurion")),
            name: "Test.aurion".to_owned(),
            base_currency: "GBP".to_owned(),
            kdf: KdfParams::floor([3; 16]),
            credential: Credential::Passphrase("correct-pass-1".to_owned()),
        }
    }

    fn target(dir: &Path, stamp: &str) -> SnapshotTarget {
        SnapshotTarget {
            folder: dir.join("snapshots"),
            utc_stamp: stamp.to_owned(),
        }
    }

    #[test]
    fn close_writes_a_verified_snapshot_with_the_blobs_and_releases_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let made = create(spec(dir.path())).unwrap();
        let blob = put_blob(&made.handle.keep, b"an attachment").unwrap();
        let vault_id = made.handle.keep.vault_id.clone();
        let path = made.handle.path().clone();
        let (connection, keep) = made.handle.split();
        let report = close_parts_with_snapshot(
            connection,
            keep,
            Some(&target(dir.path(), "20300101T000001Z")),
        );
        assert!(report.lock_released);
        assert_eq!(report.snapshot_error, None);
        let file = dir
            .path()
            .join("snapshots")
            .join(vault_id)
            .join("Test-20300101T000001Z.aurbak");
        let verified = verify_backup(&FilePath(file)).unwrap();
        assert!(verified.ok);
        assert!(
            verified
                .members
                .iter()
                .any(|m| m.member == format!("blobs/{}", blob.0)),
            "the snapshot carries the blob"
        );
        assert!(lock::acquire(&path).is_ok());
    }

    #[test]
    fn only_the_newest_ten_snapshots_stay() {
        let dir = tempfile::tempdir().unwrap();
        let made = create(spec(dir.path())).unwrap();
        for n in 1..=12 {
            let stamp = format!("20300101T0000{n:02}Z");
            write_snapshot(
                &made.handle.keep,
                &made.handle.connection,
                &target(dir.path(), &stamp),
            )
            .unwrap();
        }
        let folder = dir
            .path()
            .join("snapshots")
            .join(&made.handle.keep.vault_id);
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), SNAPSHOTS_KEPT);
        assert_eq!(names.first().unwrap(), "Test-20300101T000003Z.aurbak");
        assert_eq!(names.last().unwrap(), "Test-20300101T000012Z.aurbak");
    }

    #[test]
    fn a_failed_snapshot_is_reported_and_the_lock_is_still_released() {
        let dir = tempfile::tempdir().unwrap();
        let made = create(spec(dir.path())).unwrap();
        made.handle
            .connection
            .execute_batch("CREATE TABLE kept (n INTEGER); INSERT INTO kept VALUES (7);")
            .unwrap();
        let path = made.handle.path().clone();
        let (connection, keep) = made.handle.split();
        arm_close_snapshot_fault();
        let report = close_parts_with_snapshot(
            connection,
            keep,
            Some(&target(dir.path(), "20300101T000001Z")),
        );
        assert!(report.lock_released);
        assert!(
            report
                .snapshot_error
                .as_deref()
                .is_some_and(|e| e.contains("close.snapshot"))
        );
        assert!(
            !dir.path().join("snapshots").exists(),
            "a faulted snapshot writes nothing"
        );
        // Committed data is unchanged and the vault opens again.
        let guard = lock::acquire(&path).unwrap();
        let reopened = open(
            &path,
            &Credential::Passphrase("correct-pass-1".to_owned()),
            guard,
        )
        .unwrap();
        let kept: i64 = reopened
            .connection
            .query_row("SELECT n FROM kept", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 7);
    }

    #[test]
    fn a_snapshot_name_that_exists_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let made = create(spec(dir.path())).unwrap();
        let (connection, keep) = made.handle.split();
        let at = target(dir.path(), "20300101T000001Z");
        assert_eq!(write_snapshot(&keep, &connection, &at).map(|_| ()), Ok(()));
        assert_eq!(
            write_snapshot(&keep, &connection, &at),
            Err(L0Error::TargetUnwritable)
        );
    }
}
