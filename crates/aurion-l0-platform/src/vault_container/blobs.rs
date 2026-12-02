//! L0 `vault_container` blobs (S13, D-23): one AES-256-GCM file per
//! attachment in `blobs/`, named by keyed hash. L0 knows no document and no
//! link: the caller passes the list of referenced names, and a blob that is
//! on no list is "unreferenced". A damaged or missing blob is reported and
//! never repaired.

use std::fs;
use std::path::PathBuf;

use super::{BLOBS_DIR, CACHE_DIR, VaultKeep};
use crate::L0Error;
use crate::crypto;

/// The keyed-hash name of a blob: 64 lower-case hex characters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlobRef(pub String);

/// What `check_blobs` found, each list sorted by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlobCheckReport {
    /// Referenced, present, decrypts, and its plaintext hashes to its name.
    pub present: Vec<BlobRef>,
    /// Referenced, and no file of that name.
    pub missing: Vec<BlobRef>,
    /// Referenced, present, but does not decrypt or does not hash to its name.
    pub damaged: Vec<BlobRef>,
    /// A blob file that is on no referenced list (a blob written whose link
    /// failed).
    pub unreferenced: Vec<BlobRef>,
}

/// What `remove_blobs` did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlobRemovalReport {
    pub removed: Vec<BlobRef>,
    /// Named, but there was no such file.
    pub absent: Vec<BlobRef>,
}

fn blob_path(keep: &VaultKeep, blob: &BlobRef) -> Result<PathBuf, L0Error> {
    if !crypto::is_blob_name(&blob.0) {
        return Err(L0Error::BlobMissing);
    }
    Ok(keep.path.0.join(BLOBS_DIR).join(&blob.0))
}

fn storage<E: std::fmt::Display>(what: &str, error: E) -> L0Error {
    L0Error::StorageFailed(format!("{what}: {error}"))
}

/// `l0.vault_container.put_blob`: encrypts the bytes under their own
/// per-blob key and writes `blobs/<keyed hash>`. The same bytes give the same
/// name, and a file that is already there is kept, so a second attach of one
/// file stores nothing new. The file appears whole or not at all: it is
/// written under `cache/` and renamed.
pub fn put_blob(keep: &VaultKeep, bytes: &[u8]) -> Result<BlobRef, L0Error> {
    let name = crypto::blob_name(&keep.data_key, bytes)?;
    let target = keep.path.0.join(BLOBS_DIR).join(&name);
    if target.is_file() {
        return Ok(BlobRef(name));
    }
    let sealed = crypto::seal_blob(&keep.data_key, &name, bytes)?;
    let staging = keep
        .path
        .0
        .join(CACHE_DIR)
        .join(format!("blob-{name}.partial"));
    fs::write(&staging, &sealed).map_err(|e| storage("blob write", e))?;
    fs::rename(&staging, &target).map_err(|e| {
        let _ = fs::remove_file(&staging);
        storage("blob rename", e)
    })?;
    Ok(BlobRef(name))
}

/// The plaintext of a blob, verified: decrypted under its key and hashed
/// again. `BlobMissing` when there is no file, `BlobDamaged` when it does
/// not decrypt or does not hash to its name.
pub fn open_blob(keep: &VaultKeep, blob: &BlobRef) -> Result<Vec<u8>, L0Error> {
    let path = blob_path(keep, blob)?;
    let file = match fs::read(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(L0Error::BlobMissing),
        Err(e) => return Err(storage("blob read", e)),
    };
    let plain =
        crypto::open_sealed_blob(&keep.data_key, &blob.0, &file).ok_or(L0Error::BlobDamaged)?;
    if crypto::blob_name(&keep.data_key, &plain)? != blob.0 {
        return Err(L0Error::BlobDamaged);
    }
    Ok(plain)
}

/// `l0.vault_container.check_blobs`: compares the blob files with the
/// referenced list it is given. It writes nothing.
pub fn check_blobs(keep: &VaultKeep, referenced: &[BlobRef]) -> Result<BlobCheckReport, L0Error> {
    let mut report = BlobCheckReport::default();
    let mut wanted: Vec<&BlobRef> = referenced.iter().collect();
    wanted.sort();
    wanted.dedup();
    for blob in &wanted {
        match open_blob(keep, blob) {
            Ok(_) => report.present.push((*blob).clone()),
            Err(L0Error::BlobMissing) => report.missing.push((*blob).clone()),
            Err(L0Error::BlobDamaged) => report.damaged.push((*blob).clone()),
            Err(other) => return Err(other),
        }
    }
    let dir = keep.path.0.join(BLOBS_DIR);
    let entries = fs::read_dir(&dir).map_err(|e| storage("blobs folder", e))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_file()
            && crypto::is_blob_name(&name)
            && wanted.binary_search(&&BlobRef(name.clone())).is_err()
        {
            report.unreferenced.push(BlobRef(name));
        }
    }
    report.unreferenced.sort();
    Ok(report)
}

/// `l0.vault_container.remove_blobs`: deletes only blobs absent from the
/// referenced list. A name on both lists refuses the whole call with
/// `BlobReferenced` and removes nothing. Reached only through an Owner
/// command.
pub fn remove_blobs(
    keep: &VaultKeep,
    referenced: &[BlobRef],
    to_remove: &[BlobRef],
) -> Result<BlobRemovalReport, L0Error> {
    if to_remove.iter().any(|blob| referenced.contains(blob)) {
        return Err(L0Error::BlobReferenced);
    }
    let mut paths = Vec::new();
    for blob in to_remove {
        paths.push((blob.clone(), blob_path(keep, blob)?));
    }
    let mut report = BlobRemovalReport::default();
    for (blob, path) in paths {
        match fs::remove_file(&path) {
            Ok(()) => report.removed.push(blob),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => report.absent.push(blob),
            Err(e) => return Err(storage("blob removal", e)),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultPath;
    use crate::crypto::{Credential, KdfParams};
    use crate::vault_container::{VaultCreateSpec, VaultHandle, close, create};

    fn vault(dir: &std::path::Path, name: &str) -> VaultHandle {
        create(VaultCreateSpec {
            path: VaultPath(dir.join(name)),
            name: name.to_owned(),
            base_currency: "GBP".to_owned(),
            kdf: KdfParams::floor([3; 16]),
            credential: Credential::Passphrase("correct-pass-1".to_owned()),
        })
        .unwrap()
        .handle
    }

    #[test]
    fn a_blob_is_encrypted_named_by_keyed_hash_and_read_back_verified() {
        let dir = tempfile::tempdir().unwrap();
        let handle = vault(dir.path(), "A.aurion");
        let bytes = b"%PDF-1.7 an invoice for the practice".to_vec();
        let blob = put_blob(&handle.keep, &bytes).unwrap();
        assert!(crypto::is_blob_name(&blob.0));
        let file = fs::read(handle.keep.path.0.join("blobs").join(&blob.0)).unwrap();
        assert!(
            !file.windows(bytes.len()).any(|w| w == bytes.as_slice()),
            "the file holds no plaintext"
        );
        assert_eq!(open_blob(&handle.keep, &blob).unwrap(), bytes);
        let _ = close(handle);
    }

    #[test]
    fn the_same_bytes_give_the_same_name_and_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let handle = vault(dir.path(), "A.aurion");
        let first = put_blob(&handle.keep, b"same").unwrap();
        let second = put_blob(&handle.keep, b"same").unwrap();
        let other = put_blob(&handle.keep, b"different").unwrap();
        assert_eq!(first, second);
        assert_ne!(first, other);
        assert_eq!(
            fs::read_dir(handle.keep.path.0.join("blobs"))
                .unwrap()
                .count(),
            2
        );
        assert_eq!(
            fs::read_dir(handle.keep.path.0.join("cache"))
                .unwrap()
                .count(),
            0,
            "no staging file is left"
        );
        let _ = close(handle);
    }

    #[test]
    fn the_name_depends_on_the_data_key() {
        let dir = tempfile::tempdir().unwrap();
        let a = vault(dir.path(), "A.aurion");
        let b = vault(dir.path(), "B.aurion");
        let in_a = put_blob(&a.keep, b"one file").unwrap();
        let in_b = put_blob(&b.keep, b"one file").unwrap();
        assert_ne!(in_a, in_b, "a name reveals nothing across vaults");
        // A's file does not open in B, even placed under B's name for it.
        fs::copy(
            a.keep.path.0.join("blobs").join(&in_a.0),
            b.keep.path.0.join("blobs").join(&in_a.0),
        )
        .unwrap();
        assert_eq!(open_blob(&b.keep, &in_a), Err(L0Error::BlobDamaged));
        let _ = close(a);
        let _ = close(b);
    }

    #[test]
    fn a_missing_a_damaged_and_an_unreferenced_blob_are_each_reported() {
        let dir = tempfile::tempdir().unwrap();
        let handle = vault(dir.path(), "A.aurion");
        let kept = put_blob(&handle.keep, b"kept").unwrap();
        let gone = put_blob(&handle.keep, b"gone").unwrap();
        let hurt = put_blob(&handle.keep, b"hurt").unwrap();
        let stray = put_blob(&handle.keep, b"stray").unwrap();
        let root = handle.keep.path.0.join("blobs");
        fs::remove_file(root.join(&gone.0)).unwrap();
        let mut bytes = fs::read(root.join(&hurt.0)).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        fs::write(root.join(&hurt.0), bytes).unwrap();

        let referenced = vec![kept.clone(), gone.clone(), hurt.clone()];
        let report = check_blobs(&handle.keep, &referenced).unwrap();
        assert_eq!(report.present, vec![kept]);
        assert_eq!(report.missing, vec![gone]);
        assert_eq!(report.damaged, vec![hurt]);
        assert_eq!(report.unreferenced, vec![stray]);
        let _ = close(handle);
    }

    #[test]
    fn only_an_unreferenced_blob_is_removable() {
        let dir = tempfile::tempdir().unwrap();
        let handle = vault(dir.path(), "A.aurion");
        let kept = put_blob(&handle.keep, b"kept").unwrap();
        let stray = put_blob(&handle.keep, b"stray").unwrap();
        let referenced = vec![kept.clone()];
        assert_eq!(
            remove_blobs(&handle.keep, &referenced, &[kept.clone(), stray.clone()]),
            Err(L0Error::BlobReferenced),
            "a referenced name refuses the whole call"
        );
        assert!(handle.keep.path.0.join("blobs").join(&stray.0).is_file());
        let done = remove_blobs(&handle.keep, &referenced, std::slice::from_ref(&stray)).unwrap();
        assert_eq!(done.removed, vec![stray.clone()]);
        assert!(!handle.keep.path.0.join("blobs").join(&stray.0).exists());
        assert_eq!(
            remove_blobs(&handle.keep, &referenced, std::slice::from_ref(&stray))
                .unwrap()
                .absent,
            vec![stray]
        );
        assert_eq!(open_blob(&handle.keep, &kept).unwrap(), b"kept");
        let _ = close(handle);
    }

    #[test]
    fn a_name_that_is_not_a_blob_name_never_leaves_the_blobs_folder() {
        let dir = tempfile::tempdir().unwrap();
        let handle = vault(dir.path(), "A.aurion");
        let walk = BlobRef("../vault.json".to_owned());
        assert_eq!(open_blob(&handle.keep, &walk), Err(L0Error::BlobMissing));
        assert_eq!(
            remove_blobs(&handle.keep, &[], &[walk]),
            Err(L0Error::BlobMissing)
        );
        assert!(handle.keep.path.0.join("vault.json").is_file());
        let _ = close(handle);
    }
}
