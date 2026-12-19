//! L0 `backup`: write, verify, unpack and swap `.aurbak` files (D-24, D-25,
//! D-180).
//!
//! A backup file is an uncompressed tar with the members `manifest.json`,
//! `vault.json`, `ledger.db`, `blobs/...`, `MANIFEST.sha256` and, from format 2,
//! `MANIFEST.mac`, the listing's tag under the vault's key, in that order. `ledger.db` is a snapshot by the SQLite backup API, never a copy of
//! the live file, and stays encrypted. `cache/` is not a member.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::vault_container::{BLOBS_DIR, LEDGER_DB, VAULT_JSON, VaultKeep, hex};
use crate::{FilePath, L0Error, VaultPath};

pub const MANIFEST_JSON: &str = "manifest.json";
pub const MANIFEST_SHA256: &str = "MANIFEST.sha256";
pub const MANIFEST_MAC: &str = "MANIFEST.mac";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupTarget {
    /// The final path of the backup file, named by the caller as
    /// `<Name>-<UTC stamp>.aurbak` (D-198).
    External(FilePath),
    /// The snapshot on close (S13).
    LocalSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupReceipt {
    pub path: FilePath,
    pub utc_stamp: String,
    /// SHA-256 of the file `MANIFEST.sha256`: the backup's manifest hash.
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

fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn storage<E: std::fmt::Display>(what: &Path, error: E) -> L0Error {
    L0Error::StorageFailed(format!("{}: {error}", what.display()))
}

/// Names a member may have: the three fixed files and `blobs/<one name>`.
fn member_is_allowed(name: &str) -> bool {
    match name.strip_prefix("blobs/") {
        Some(blob) => {
            !blob.is_empty()
                && !blob.contains('/')
                && !blob.contains('\\')
                && blob != "."
                && blob != ".."
        }
        None => matches!(
            name,
            MANIFEST_JSON | VAULT_JSON | LEDGER_DB | MANIFEST_SHA256 | MANIFEST_MAC
        ),
    }
}

/// A snapshot of the open ledger through the SQLite backup API, keyed with
/// the vault's data key and closed to one self-contained file.
fn snapshot_ledger(
    connection: &Connection,
    keep: &VaultKeep,
    snapshot: &Path,
) -> Result<Vec<u8>, L0Error> {
    {
        let mut target = Connection::open(snapshot).map_err(|e| storage(snapshot, e))?;
        target
            .execute_batch(&format!("PRAGMA key = \"x'{}'\";", hex(&keep.data_key.0)))
            .map_err(|e| storage(snapshot, e))?;
        let backup = rusqlite::backup::Backup::new(connection, &mut target)
            .map_err(|e| storage(snapshot, e))?;
        backup
            .run_to_completion(64, Duration::from_millis(0), None)
            .map_err(|e| storage(snapshot, e))?;
        drop(backup);
        // One self-contained file: no journal beside it.
        target
            .query_row("PRAGMA journal_mode = DELETE", [], |row| {
                row.get::<_, String>(0)
            })
            .map_err(|e| storage(snapshot, e))?;
    }
    fs::read(snapshot).map_err(|e| storage(snapshot, e))
}

fn tar_member(
    builder: &mut tar::Builder<File>,
    name: &str,
    bytes: &[u8],
    file: &Path,
) -> Result<(), L0Error> {
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o644);
    header.set_mtime(0);
    builder
        .append_data(&mut header, name, bytes)
        .map_err(|e| storage(file, e))
}

/// `l0.backup.write_backup`: members in fixed order. The file is written
/// under a temporary name and renamed, and an existing path is never
/// overwritten (`TargetUnwritable`, D-198).
pub fn write_backup(
    keep: &VaultKeep,
    connection: &Connection,
    target: &BackupTarget,
    utc_stamp: &str,
) -> Result<BackupReceipt, L0Error> {
    let BackupTarget::External(file) = target else {
        return Err(L0Error::NotYetBuilt);
    };
    let final_path = &file.0;
    if final_path.exists() {
        return Err(L0Error::TargetUnwritable);
    }
    let parent = final_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let partial = PathBuf::from(format!("{}.partial", final_path.display()));
    let snapshot = PathBuf::from(format!("{}.snapshot", final_path.display()));
    let outcome = write_members(keep, connection, &partial, &snapshot, utc_stamp, parent);
    let _ = fs::remove_file(&snapshot);
    let _ = fs::remove_file(PathBuf::from(format!("{}-journal", snapshot.display())));
    match outcome {
        Ok(manifest_sha256) => {
            fs::rename(&partial, final_path).map_err(|_| {
                let _ = fs::remove_file(&partial);
                L0Error::TargetUnwritable
            })?;
            Ok(BackupReceipt {
                path: file.clone(),
                utc_stamp: utc_stamp.to_owned(),
                manifest_sha256: Some(manifest_sha256),
            })
        }
        Err(error) => {
            let _ = fs::remove_file(&partial);
            Err(error)
        }
    }
}

fn write_members(
    keep: &VaultKeep,
    connection: &Connection,
    partial: &Path,
    snapshot: &Path,
    utc_stamp: &str,
    parent: &Path,
) -> Result<String, L0Error> {
    if !parent.is_dir() {
        return Err(L0Error::TargetUnwritable);
    }
    let vault_json =
        fs::read(keep.path.0.join(VAULT_JSON)).map_err(|e| storage(&keep.path.0, e))?;
    let ledger = snapshot_ledger(connection, keep, snapshot)?;
    let mut blobs: Vec<(String, Vec<u8>)> = Vec::new();
    if let Ok(entries) = fs::read_dir(keep.path.0.join(BLOBS_DIR)) {
        for entry in entries.flatten() {
            if entry.path().is_file() {
                let name = format!("blobs/{}", entry.file_name().to_string_lossy());
                blobs.push((
                    name,
                    fs::read(entry.path()).map_err(|e| storage(&entry.path(), e))?,
                ));
            }
        }
    }
    blobs.sort();
    let manifest_json = format!(
        "{{\"format_version\":2,\"vault_id\":\"{}\",\"schema_version\":{},\"utc_stamp\":\"{}\"}}",
        keep.vault_id, keep.schema_version, utc_stamp
    )
    .into_bytes();

    let mut members: Vec<(String, Vec<u8>)> = vec![
        (MANIFEST_JSON.to_owned(), manifest_json),
        (VAULT_JSON.to_owned(), vault_json),
        (LEDGER_DB.to_owned(), ledger),
    ];
    members.extend(blobs);
    let listing: String = members
        .iter()
        .map(|(name, bytes)| format!("{}  {name}\n", sha(bytes)))
        .collect();

    let file = File::create(partial).map_err(|_| L0Error::TargetUnwritable)?;
    let mut builder = tar::Builder::new(file);
    for (name, bytes) in &members {
        tar_member(&mut builder, name, bytes, partial)?;
    }
    tar_member(&mut builder, MANIFEST_SHA256, listing.as_bytes(), partial)?;
    let tag = crate::crypto::manifest_tag(&keep.data_key, listing.as_bytes())?;
    tar_member(&mut builder, MANIFEST_MAC, tag.as_bytes(), partial)?;
    builder.finish().map_err(|e| storage(partial, e))?;
    Ok(sha(listing.as_bytes()))
}

/// Reads every member of a backup file in order, as `(name, bytes)`.
fn read_members(file: &FilePath) -> Result<Vec<(String, Vec<u8>)>, L0Error> {
    let handle = File::open(&file.0).map_err(|_| L0Error::NotABackup)?;
    let mut archive = tar::Archive::new(handle);
    let entries = archive.entries().map_err(|_| L0Error::NotABackup)?;
    let mut members = Vec::new();
    for entry in entries {
        let mut entry = entry.map_err(|_| L0Error::NotABackup)?;
        let name = entry
            .path()
            .map_err(|_| L0Error::NotABackup)?
            .to_string_lossy()
            .into_owned();
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|_| L0Error::NotABackup)?;
        members.push((name, bytes));
    }
    Ok(members)
}

/// The members without the format 2 tag, and the tag. Only the last member may be the tag.
type Members = [(String, Vec<u8>)];

fn split_tag(members: &Members) -> (&Members, Option<&[u8]>) {
    match members.split_last() {
        Some(((name, tag), rest)) if name == MANIFEST_MAC => (rest, Some(tag.as_slice())),
        _ => (members, None),
    }
}

/// The fixed order: `manifest.json`, `vault.json`, `ledger.db`, then blobs,
/// then `MANIFEST.sha256` and the optional tag; every name allowed, none repeated.
fn shape_is_right(members: &[(String, Vec<u8>)]) -> bool {
    let names: Vec<&str> = split_tag(members).0.iter().map(|(name, _)| name.as_str()).collect();
    if names.len() < 4
        || names[..3] != [MANIFEST_JSON, VAULT_JSON, LEDGER_DB]
        || names[names.len() - 1] != MANIFEST_SHA256
    {
        return false;
    }
    let middle = &names[3..names.len() - 1];
    let unique: BTreeSet<&&str> = names.iter().collect();
    unique.len() == names.len()
        && names.iter().all(|name| member_is_allowed(name))
        && middle.iter().all(|name| name.starts_with("blobs/"))
        && middle.windows(2).all(|pair| pair[0] < pair[1])
}

/// `l0.backup.verify_backup`: checks every member against `MANIFEST.sha256`.
/// `NotABackup` for a file that is no backup; `HashMismatch` when any hash
/// differs or a listed member is absent.
pub fn verify_backup(file: &FilePath) -> Result<BackupVerification, L0Error> {
    let all = read_members(file)?;
    if !shape_is_right(&all) {
        return Err(L0Error::NotABackup);
    }
    let members = split_tag(&all).0;
    let (_, listing_bytes) = &members[members.len() - 1];
    let listing = String::from_utf8(listing_bytes.clone()).map_err(|_| L0Error::NotABackup)?;
    let mut checks = Vec::new();
    let mut all_ok = true;
    for (name, bytes) in &members[..members.len() - 1] {
        let actual = sha(bytes);
        let expected = listing.lines().find_map(|line| {
            line.split_once("  ")
                .filter(|(_, listed)| listed == name)
                .map(|(hash, _)| hash)
        });
        let ok = expected == Some(actual.as_str());
        all_ok &= ok;
        checks.push(MemberCheck {
            member: name.clone(),
            sha256: actual,
            ok,
        });
    }
    let listed_count = listing.lines().count();
    if listed_count != checks.len() || !all_ok {
        return Err(L0Error::HashMismatch);
    }
    Ok(BackupVerification {
        ok: true,
        manifest_sha256: sha(listing_bytes),
        members: checks,
    })
}

/// `l0.backup.unpack_backup`: after every hash verifies, into the staging
/// directory, which must not exist (`TargetExists`). Nothing is written when
/// a hash differs.
pub fn unpack_backup(file: &FilePath, staging: &VaultPath) -> Result<VaultPath, L0Error> {
    if staging.0.exists() {
        return Err(L0Error::TargetExists);
    }
    verify_backup(file)?;
    let members = read_members(file)?;
    fs::create_dir(&staging.0).map_err(|e| storage(&staging.0, e))?;
    let written = (|| -> Result<(), L0Error> {
        fs::create_dir(staging.0.join(BLOBS_DIR)).map_err(|e| storage(&staging.0, e))?;
        for (name, bytes) in &members {
            if matches!(name.as_str(), MANIFEST_JSON | MANIFEST_SHA256 | MANIFEST_MAC) {
                continue;
            }
            let target = staging.0.join(name);
            fs::write(&target, bytes).map_err(|e| storage(&target, e))?;
        }
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_dir_all(&staging.0);
        return Err(error);
    }
    Ok(staging.clone())
}

/// `l0.backup.check_tag`: with the restored vault open, whether the backup's listing carries
/// the tag of that vault's key. `Ok(false)` for a format 1 backup, which has none; a tag that
/// does not match is `HashMismatch`: the listing was not written by a holder of the key.
pub fn check_tag(file: &FilePath, keep: &VaultKeep) -> Result<bool, L0Error> {
    let all = read_members(file)?;
    let (members, tag) = split_tag(&all);
    let (Some(tag), Some((_, listing))) = (tag, members.last()) else {
        return Ok(false);
    };
    if tag == crate::crypto::manifest_tag(&keep.data_key, listing)?.as_bytes() {
        Ok(true)
    } else {
        Err(L0Error::HashMismatch)
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
thread_local! {
    static RESTORE_SWAP_FAULT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Arms the fault point `restore.swap`, between the two renames of
/// [`replace_vault`]; it fires once, on this thread. Armed only by a script
/// or a selfcheck row, never by a UI command.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn arm_restore_swap_fault() {
    RESTORE_SWAP_FAULT.with(|fault| fault.set(true));
}

#[cfg(any(test, feature = "test-fixtures"))]
fn restore_swap_fault_fires() -> bool {
    RESTORE_SWAP_FAULT.with(|fault| fault.replace(false))
}

#[cfg(not(any(test, feature = "test-fixtures")))]
fn restore_swap_fault_fires() -> bool {
    false
}

/// `l0.backup.replace_vault`: when the destination exists, renames it to its
/// replaced name, then renames the staging directory to the destination. At
/// most those two renames; nothing is deleted and nothing is reversed.
/// `ReplaceFailed` names every path involved.
pub fn replace_vault(
    staging: &VaultPath,
    destination: &VaultPath,
    replaced: Option<&VaultPath>,
) -> Result<ReplaceReceipt, L0Error> {
    let involved = || {
        let mut paths = vec![staging.0.clone(), destination.0.clone()];
        paths.extend(replaced.map(|r| r.0.clone()));
        L0Error::ReplaceFailed(paths)
    };
    if !staging.0.is_dir() {
        return Err(involved());
    }
    let replaced_path = if destination.0.exists() {
        let Some(name) = replaced else {
            return Err(involved());
        };
        if name.0.exists() {
            return Err(involved());
        }
        fs::rename(&destination.0, &name.0).map_err(|_| involved())?;
        Some(name.clone())
    } else {
        None
    };
    if restore_swap_fault_fires() {
        return Err(involved());
    }
    fs::rename(&staging.0, &destination.0).map_err(|_| involved())?;
    Ok(ReplaceReceipt {
        destination: destination.clone(),
        replaced_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{Credential, KdfParams};
    use crate::lock;
    use crate::vault_container::{self, VaultCreateSpec};

    const PASS: &str = "correct-pass-1";

    fn new_vault(dir: &Path, name: &str) -> vault_container::VaultHandle {
        let spec = VaultCreateSpec {
            path: VaultPath(dir.join(name)),
            name: name.to_owned(),
            base_currency: "GBP".to_owned(),
            kdf: KdfParams::floor([5; 16]),
            credential: Credential::Passphrase(PASS.to_owned()),
        };
        vault_container::create(spec).unwrap().handle
    }

    fn backup_of(handle: &vault_container::VaultHandle, file: &Path) -> BackupReceipt {
        write_backup(
            &handle.keep,
            &handle.connection,
            &BackupTarget::External(FilePath(file.to_path_buf())),
            "20300101T000000Z",
        )
        .unwrap()
    }

    fn member_names(file: &Path) -> Vec<String> {
        read_members(&FilePath(file.to_path_buf()))
            .unwrap()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    #[test]
    fn a_backup_has_the_fixed_members_in_order_and_no_cache() {
        let dir = tempfile::tempdir().unwrap();
        let vault = new_vault(dir.path(), "Test.aurion");
        vault
            .connection
            .execute_batch("CREATE TABLE t (n INTEGER); INSERT INTO t VALUES (7);")
            .unwrap();
        fs::write(vault.path().0.join("blobs/b2"), "two").unwrap();
        fs::write(vault.path().0.join("blobs/b1"), "one").unwrap();
        fs::write(vault.path().0.join("cache/cache.db"), "rebuildable").unwrap();
        let file = dir.path().join("Test-20300101T000000Z.aurbak");
        let receipt = backup_of(&vault, &file);
        assert_eq!(
            member_names(&file),
            [
                "manifest.json",
                "vault.json",
                "ledger.db",
                "blobs/b1",
                "blobs/b2",
                "MANIFEST.sha256",
                "MANIFEST.mac"
            ]
        );
        let verified = verify_backup(&FilePath(file.clone())).unwrap();
        assert!(verified.ok);
        assert_eq!(Some(verified.manifest_sha256), receipt.manifest_sha256);
        // The listing carries the tag of this vault's key, and another vault's key refuses it.
        assert_eq!(check_tag(&FilePath(file.clone()), &vault.keep), Ok(true));
        let other = new_vault(dir.path(), "Other.aurion");
        assert_eq!(check_tag(&FilePath(file.clone()), &other.keep), Err(L0Error::HashMismatch));
        // The snapshot is no copy of the live file and leaves nothing behind.
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(
            leftovers
                .iter()
                .all(|n| !n.to_string_lossy().contains("partial")
                    && !n.to_string_lossy().ends_with(".snapshot"))
        );
    }

    #[test]
    fn a_backup_restores_to_a_vault_with_the_same_data_through_the_staging_directory() {
        let dir = tempfile::tempdir().unwrap();
        let vault = new_vault(dir.path(), "Test.aurion");
        vault
            .connection
            .execute_batch("CREATE TABLE t (n INTEGER); INSERT INTO t VALUES (7);")
            .unwrap();
        let file = dir.path().join("Test-20300101T000000Z.aurbak");
        backup_of(&vault, &file);
        let staging = VaultPath(dir.path().join("Test.aurion.restoring-20300101T000001Z"));
        let unpacked = unpack_backup(&FilePath(file), &staging).unwrap();
        assert_eq!(unpacked, staging);
        assert!(staging.0.join("vault.json").is_file() && staging.0.join("ledger.db").is_file());
        assert!(!staging.0.join("manifest.json").exists());
        // The copy opens with the passphrase and holds the data.
        let guard = lock::acquire(&staging).unwrap();
        let copy = vault_container::open(&staging, &Credential::Passphrase(PASS.to_owned()), guard)
            .unwrap();
        let seven: i64 = copy
            .connection
            .query_row("SELECT n FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(seven, 7);
        // The original is untouched and still open.
        assert!(vault.path().0.join("ledger.db").is_file());
    }

    #[test]
    fn one_flipped_byte_is_a_hash_mismatch_and_nothing_is_unpacked() {
        let dir = tempfile::tempdir().unwrap();
        let vault = new_vault(dir.path(), "Test.aurion");
        vault
            .connection
            .execute_batch("CREATE TABLE t (n INTEGER);")
            .unwrap();
        let file = dir.path().join("B1.aurbak");
        backup_of(&vault, &file);
        let mut bytes = fs::read(&file).unwrap();
        // The ledger snapshot is the largest member: flip a byte in its middle.
        let at = bytes.len() / 2;
        bytes[at] ^= 0x01;
        let copy = dir.path().join("B1-damaged.aurbak");
        fs::write(&copy, bytes).unwrap();
        assert_eq!(
            verify_backup(&FilePath(copy.clone())),
            Err(L0Error::HashMismatch)
        );
        let staging = VaultPath(dir.path().join("Test.aurion.restoring-20300101T000001Z"));
        assert_eq!(
            unpack_backup(&FilePath(copy), &staging),
            Err(L0Error::HashMismatch)
        );
        assert!(!staging.0.exists(), "nothing was unpacked");
    }

    #[test]
    fn a_file_that_is_no_backup_is_not_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.aurbak");
        fs::write(&file, "this is not a tar file at all").unwrap();
        assert_eq!(verify_backup(&FilePath(file)), Err(L0Error::NotABackup));
        assert_eq!(
            verify_backup(&FilePath(dir.path().join("missing.aurbak"))),
            Err(L0Error::NotABackup)
        );
    }

    #[test]
    fn an_existing_staging_directory_or_backup_path_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let vault = new_vault(dir.path(), "Test.aurion");
        let file = dir.path().join("B1.aurbak");
        backup_of(&vault, &file);
        let again = write_backup(
            &vault.keep,
            &vault.connection,
            &BackupTarget::External(FilePath(file.clone())),
            "20300101T000000Z",
        );
        assert_eq!(again, Err(L0Error::TargetUnwritable));
        let staging = VaultPath(dir.path().join("exists"));
        fs::create_dir(&staging.0).unwrap();
        assert_eq!(
            unpack_backup(&FilePath(file), &staging),
            Err(L0Error::TargetExists)
        );
    }

    #[test]
    fn a_backup_into_a_missing_folder_is_unwritable() {
        let dir = tempfile::tempdir().unwrap();
        let vault = new_vault(dir.path(), "Test.aurion");
        let target = BackupTarget::External(FilePath(dir.path().join("no/such/B1.aurbak")));
        assert_eq!(
            write_backup(&vault.keep, &vault.connection, &target, "20300101T000000Z"),
            Err(L0Error::TargetUnwritable)
        );
    }

    fn two_dirs(dir: &Path) -> (VaultPath, VaultPath, VaultPath) {
        let staging = VaultPath(dir.join("Test.aurion.restoring-20300101T000001Z"));
        let destination = VaultPath(dir.join("Test.aurion"));
        let replaced = VaultPath(dir.join("Test.aurion.replaced-20300101T000002Z"));
        fs::create_dir(&staging.0).unwrap();
        fs::write(staging.0.join("new.txt"), "new").unwrap();
        (staging, destination, replaced)
    }

    #[test]
    fn replace_keeps_the_old_vault_under_its_replaced_name_and_deletes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (staging, destination, replaced) = two_dirs(dir.path());
        fs::create_dir(&destination.0).unwrap();
        fs::write(destination.0.join("old.txt"), "old").unwrap();
        let receipt = replace_vault(&staging, &destination, Some(&replaced)).unwrap();
        assert_eq!(receipt.replaced_path, Some(replaced.clone()));
        assert_eq!(
            fs::read_to_string(destination.0.join("new.txt")).unwrap(),
            "new"
        );
        assert_eq!(
            fs::read_to_string(replaced.0.join("old.txt")).unwrap(),
            "old"
        );
        assert!(!staging.0.exists());
    }

    #[test]
    fn replace_into_a_path_that_does_not_exist_makes_no_replaced_directory() {
        let dir = tempfile::tempdir().unwrap();
        let (staging, destination, _) = two_dirs(dir.path());
        let receipt = replace_vault(&staging, &destination, None).unwrap();
        assert_eq!(receipt.replaced_path, None);
        assert!(destination.0.join("new.txt").is_file());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_fault_between_the_two_renames_leaves_both_directories_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (staging, destination, replaced) = two_dirs(dir.path());
        fs::create_dir(&destination.0).unwrap();
        fs::write(destination.0.join("old.txt"), "old").unwrap();
        arm_restore_swap_fault();
        let error = replace_vault(&staging, &destination, Some(&replaced)).unwrap_err();
        let L0Error::ReplaceFailed(paths) = error else {
            panic!("{error:?}")
        };
        assert_eq!(
            paths,
            [staging.0.clone(), destination.0.clone(), replaced.0.clone()]
        );
        // The old vault is whole under its replaced name; the copy is whole under its staging name.
        assert_eq!(
            fs::read_to_string(replaced.0.join("old.txt")).unwrap(),
            "old"
        );
        assert_eq!(
            fs::read_to_string(staging.0.join("new.txt")).unwrap(),
            "new"
        );
        assert!(!destination.0.exists());
        // The fault fired once: a fresh swap works.
        let fresh = VaultPath(dir.path().join("Test.aurion.restoring-20300101T000009Z"));
        fs::rename(&staging.0, &fresh.0).unwrap();
        let again = VaultPath(dir.path().join("Test.aurion.replaced-20300101T000010Z"));
        fs::create_dir(&destination.0).unwrap();
        assert!(replace_vault(&fresh, &destination, Some(&again)).is_ok());
    }

    #[test]
    fn a_replaced_name_that_exists_is_refused_before_anything_is_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let (staging, destination, replaced) = two_dirs(dir.path());
        fs::create_dir(&destination.0).unwrap();
        fs::create_dir(&replaced.0).unwrap();
        assert!(matches!(
            replace_vault(&staging, &destination, Some(&replaced)),
            Err(L0Error::ReplaceFailed(_))
        ));
        assert!(staging.0.is_dir() && destination.0.is_dir() && replaced.0.is_dir());
    }
}
