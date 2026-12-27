//! L0 `updates`: verify and install side-loaded signed cartridge packs
//! (S09, D-75). Below L3, no network, no pin: installing changes no vault.
//!
//! A pack is `<cartridge_id>-<pack_version>.aurpack`, an uncompressed tar
//! with the members `manifest.json`, `manifest.sig`, then every data file
//! under `data/` in manifest order, and no other member. `manifest.sig` is an
//! Ed25519 signature over the exact bytes of `manifest.json`; the manifest
//! lists the SHA-256 of every data file, so the signature covers every byte.

use std::path::{Path, PathBuf};

use crate::FilePath;
use crate::crypto::TrustedKeySet;

/// The pack format version this build reads.
pub const SUPPORTED_FORMAT_VERSION: u64 = 1;

/// A refusal of `l0.updates.verify_pack_file`. A refused pack is refused
/// whole: no `VerifiedPackFile`, nothing written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackRefusal {
    /// `manifest.sig` missing, the signer not in the `TrustedKeySet`, or the
    /// signature not valid for `manifest.json`.
    SignatureInvalid,
    /// Wrong extension, a member the manifest does not list, a member that is
    /// no file, or members out of the fixed order.
    UnexpectedMember,
    /// A listed file missing, truncated or with a different SHA-256.
    HashMismatch,
    /// `format_version` newer than this build reads.
    FormatNewer,
    /// Not a readable uncompressed tar, or a member that cannot be read or
    /// parsed.
    Unreadable,
}

/// A refusal of `l0.updates.install_pack`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// The same `cartridge_id` and `pack_version` is already installed; the
    /// stored pack is unchanged.
    PackVersionExists,
    /// The store could not be written, or the manifest has no `cartridge_id`
    /// or `pack_version` to name the file by.
    Store(String),
}

/// One data file of a pack with its SHA-256 (lowercase hex).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackMember {
    pub path: String,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

/// A pack file whose container, signature and hashes were verified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedPackFile {
    /// The parsed manifest.
    pub manifest: serde_json::Value,
    /// The exact bytes of `manifest.json`, which the signature covers.
    pub manifest_bytes: Vec<u8>,
    /// The data files in manifest order.
    pub members: Vec<PackMember>,
    pub signer_key_id: String,
    /// The manifest field `covers_from`, as written; L3 checks its form.
    pub covers_from: Option<String>,
    pub format_version: u64,
    /// The whole file, kept so that `install_pack` stores what was verified.
    pub file_bytes: Vec<u8>,
}

/// A pack stored by `install_pack`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledPack {
    /// SHA-256 (lowercase hex) of the manifest bytes.
    pub manifest_digest: String,
    pub store_path: PathBuf,
}

/// `l0.updates.verify_pack_file`: verifies the pack at `file` against the
/// `TrustedKeySet` compiled into this build.
pub fn verify_pack_file(file: &FilePath) -> Result<VerifiedPackFile, PackRefusal> {
    verify_with(file, &TrustedKeySet::compiled())
}

/// The members of a tar as `(name, bytes)`, in file order. Anything that is
/// not a readable uncompressed tar of regular files is `Unreadable`, except a
/// member that is no regular file, which is an unexpected member.
fn members_of(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, PackRefusal> {
    use std::io::Read;

    let mut archive = tar::Archive::new(bytes);
    let entries = archive.entries().map_err(|_| PackRefusal::Unreadable)?;
    let mut members = Vec::new();
    for entry in entries {
        let mut entry = entry.map_err(|_| PackRefusal::Unreadable)?;
        if !entry.header().entry_type().is_file() {
            return Err(PackRefusal::UnexpectedMember);
        }
        let name = entry
            .path()
            .map_err(|_| PackRefusal::Unreadable)?
            .to_string_lossy()
            .into_owned();
        let mut content = Vec::new();
        entry
            .read_to_end(&mut content)
            .map_err(|_| PackRefusal::Unreadable)?;
        members.push((name, content));
    }
    if members.is_empty() {
        return Err(PackRefusal::Unreadable);
    }
    Ok(members)
}

/// Whether a member name is `data/` followed by a plain relative path.
fn is_data_name(name: &str) -> bool {
    name.strip_prefix("data/").is_some_and(|rest| {
        !rest.is_empty()
            && !rest.contains('\\')
            && rest
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The verification behind `verify_pack_file`, against a given key set.
///
/// Order of the checks, so that one defect gives one code: extension, then
/// the container, then the format version, then the signature, then the
/// listed files, then the member order.
/// `verify_pack_file` against a given key set, for tests of the layers above
/// (a build with `test-fixtures`).
#[cfg(feature = "test-fixtures")]
pub fn verify_pack_file_with(
    file: &FilePath,
    trusted: &TrustedKeySet,
) -> Result<VerifiedPackFile, PackRefusal> {
    verify_with(file, trusted)
}

pub(crate) fn verify_with(
    file: &FilePath,
    trusted: &TrustedKeySet,
) -> Result<VerifiedPackFile, PackRefusal> {
    if file.0.extension().and_then(|extension| extension.to_str()) != Some("aurpack") {
        return Err(PackRefusal::UnexpectedMember);
    }
    let file_bytes = std::fs::read(&file.0).map_err(|_| PackRefusal::Unreadable)?;
    let mut members = members_of(&file_bytes)?;

    let manifest_position = members
        .iter()
        .position(|(name, _)| name == "manifest.json")
        .ok_or(PackRefusal::Unreadable)?;
    let Some(signature_position) = members.iter().position(|(name, _)| name == "manifest.sig")
    else {
        return Err(PackRefusal::SignatureInvalid);
    };
    if manifest_position != 0 || signature_position != 1 {
        return Err(PackRefusal::UnexpectedMember);
    }
    let data_members = members.split_off(2);
    let (manifest_bytes, signature) = (members.remove(0).1, members.remove(0).1);
    if data_members.iter().any(|(name, _)| !is_data_name(name)) {
        return Err(PackRefusal::UnexpectedMember);
    }

    let manifest: serde_json::Value =
        serde_json::from_slice(&manifest_bytes).map_err(|_| PackRefusal::Unreadable)?;
    let format_version = manifest
        .get("format_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or(PackRefusal::Unreadable)?;
    if format_version > SUPPORTED_FORMAT_VERSION {
        return Err(PackRefusal::FormatNewer);
    }

    let signer_key_id = manifest
        .get("signer_key_id")
        .and_then(serde_json::Value::as_str)
        .ok_or(PackRefusal::SignatureInvalid)?
        .to_owned();
    if !trusted.verify(&signer_key_id, &manifest_bytes, &signature) {
        return Err(PackRefusal::SignatureInvalid);
    }

    let listed = manifest
        .get("files")
        .and_then(serde_json::Value::as_array)
        .ok_or(PackRefusal::Unreadable)?;
    let mut listed_files: Vec<(String, String)> = Vec::new();
    for item in listed {
        let path = item.get("path").and_then(serde_json::Value::as_str);
        let sha = item.get("sha256").and_then(serde_json::Value::as_str);
        let (Some(path), Some(sha)) = (path, sha) else {
            return Err(PackRefusal::Unreadable);
        };
        listed_files.push((path.to_owned(), sha.to_owned()));
    }
    if data_members
        .iter()
        .any(|(name, _)| !listed_files.iter().any(|(path, _)| path == name))
    {
        return Err(PackRefusal::UnexpectedMember);
    }
    let mut verified_members = Vec::new();
    for (path, sha) in &listed_files {
        let Some((_, bytes)) = data_members.iter().find(|(name, _)| name == path) else {
            return Err(PackRefusal::HashMismatch);
        };
        if &sha256_hex(bytes) != sha {
            return Err(PackRefusal::HashMismatch);
        }
        verified_members.push(PackMember {
            path: path.clone(),
            sha256: sha.clone(),
            bytes: bytes.clone(),
        });
    }
    let in_manifest_order = data_members.len() == listed_files.len()
        && data_members
            .iter()
            .zip(&listed_files)
            .all(|((name, _), (path, _))| name == path);
    if !in_manifest_order {
        return Err(PackRefusal::UnexpectedMember);
    }

    Ok(VerifiedPackFile {
        covers_from: manifest
            .get("covers_from")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        manifest,
        manifest_bytes,
        members: verified_members,
        signer_key_id,
        format_version,
        file_bytes,
    })
}

/// `l0.updates.install_pack`: stores the verified pack in `store_dir` as
/// `<cartridge_id>-<pack_version>.aurpack`. It changes no pin and no vault.
pub fn install_pack(
    pack: &VerifiedPackFile,
    store_dir: &Path,
) -> Result<InstalledPack, InstallError> {
    use std::io::Write;

    let cartridge_id = pack
        .manifest
        .get("cartridge_id")
        .and_then(serde_json::Value::as_str);
    let pack_version = pack
        .manifest
        .get("pack_version")
        .and_then(serde_json::Value::as_u64);
    let (Some(cartridge_id), Some(pack_version)) = (cartridge_id, pack_version) else {
        return Err(InstallError::Store(
            "the manifest has no cartridge_id or pack_version".to_owned(),
        ));
    };
    // A hyphen parts the words of an id (06 section 1). The version is digits alone, so
    // the last hyphen of the stored name still parts the id from the version.
    let plain = !cartridge_id.is_empty()
        && cartridge_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-');
    if !plain {
        return Err(InstallError::Store(
            "the cartridge_id is not a plain name".to_owned(),
        ));
    }
    std::fs::create_dir_all(store_dir).map_err(|error| InstallError::Store(error.to_string()))?;
    let store_path = store_dir.join(format!("{cartridge_id}-{pack_version}.aurpack"));
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&store_path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(InstallError::PackVersionExists);
        }
        Err(error) => return Err(InstallError::Store(error.to_string())),
    };
    if let Err(error) = file
        .write_all(&pack.file_bytes)
        .and_then(|()| file.sync_all())
    {
        let _ = std::fs::remove_file(&store_path);
        return Err(InstallError::Store(error.to_string()));
    }
    Ok(InstalledPack {
        manifest_digest: sha256_hex(&pack.manifest_bytes),
        store_path,
    })
}

/// Assembling and signing test packs, for the tests of every layer and the
/// development-only pack tool of `aurion-cli`. Compiled only with
/// `test-fixtures`; the secret key is RFC 8032 TEST 1, which is public.
#[cfg(feature = "test-fixtures")]
pub mod testing {
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::{Value, json};

    use super::{FilePath, TrustedKeySet, sha256_hex};
    use crate::crypto::{TEST_KEY_ID, TEST_PUBLIC_KEY, TrustedKey};

    /// RFC 8032 section 7.1, TEST 1: the secret key of the test pack key.
    pub const TEST_SECRET: [u8; 32] = [
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c,
        0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae,
        0x7f, 0x60,
    ];

    /// A key set that trusts the test key, whatever the build features.
    pub fn trusted_for_tests() -> TrustedKeySet {
        TrustedKeySet::of(vec![TrustedKey {
            key_id: TEST_KEY_ID,
            public_key: TEST_PUBLIC_KEY,
        }])
    }

    /// A pack under construction: a manifest without its `files` list and the
    /// data files in manifest order. `build` fills `files` with the SHA-256 of
    /// each file, signs the exact manifest bytes and writes the tar.
    #[derive(Clone, Debug)]
    pub struct PackBuilder {
        pub manifest: Value,
        pub files: Vec<(String, String, Vec<u8>)>,
        pub secret: [u8; 32],
    }

    impl PackBuilder {
        /// A pack of cartridge `cartridge_id` signed by the test key, with
        /// format version 1, no obligations and an empty configuration schema.
        pub fn new(cartridge_id: &str, kind: &str, pack_version: u64) -> PackBuilder {
            PackBuilder {
                manifest: json!({
                    "format_version": 1,
                    "cartridge_id": cartridge_id,
                    "kind": kind,
                    "pack_version": pack_version,
                    "module_version": 1,
                    "covers_from": "2030-01-01",
                    "obligations": [],
                    "configuration_schema": {"keys": []},
                    "signer_key_id": TEST_KEY_ID,
                }),
                files: Vec::new(),
                secret: TEST_SECRET,
            }
        }

        /// Sets a manifest field.
        pub fn field(mut self, name: &str, value: Value) -> PackBuilder {
            self.manifest[name] = value;
            self
        }

        /// Adds a data file `path` of content class `class`.
        pub fn file(mut self, path: &str, class: &str, bytes: &[u8]) -> PackBuilder {
            self.files
                .push((path.to_owned(), class.to_owned(), bytes.to_vec()));
            self
        }

        /// The manifest with its `files` list filled from the data files.
        pub fn manifest_value(&self) -> Value {
            let mut manifest = self.manifest.clone();
            let listed: Vec<Value> = self
                .files
                .iter()
                .map(|(path, class, bytes)| {
                    json!({"path": path, "sha256": sha256_hex(bytes), "content_class": class})
                })
                .collect();
            manifest["files"] = Value::Array(listed);
            manifest
        }

        /// The exact manifest bytes that the signature covers.
        pub fn manifest_bytes(&self) -> Vec<u8> {
            serde_json::to_vec(&self.manifest_value()).expect("a manifest serialises")
        }

        /// The signature of this builder's key over `manifest_bytes`.
        pub fn sign(&self, manifest_bytes: &[u8]) -> Vec<u8> {
            SigningKey::from_bytes(&self.secret)
                .sign(manifest_bytes)
                .to_bytes()
                .to_vec()
        }

        /// The signed pack as tar bytes.
        pub fn build(&self) -> Vec<u8> {
            let manifest_bytes = self.manifest_bytes();
            let signature = self.sign(&manifest_bytes);
            tar_of(&manifest_bytes, &signature, &self.files)
        }

        /// Writes the signed pack to `dir/name`.
        pub fn write(&self, dir: &std::path::Path, name: &str) -> FilePath {
            let path = dir.join(name);
            std::fs::write(&path, self.build()).expect("a pack file");
            FilePath(path)
        }
    }

    /// A tar of the fixed member order.
    pub fn tar_of(
        manifest_bytes: &[u8],
        signature: &[u8],
        files: &[(String, String, Vec<u8>)],
    ) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        let mut add = |name: &str, bytes: &[u8]| {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, name, bytes)
                .expect("a member");
        };
        add("manifest.json", manifest_bytes);
        add("manifest.sig", signature);
        for (path, _, bytes) in files {
            add(path, bytes);
        }
        builder.into_inner().expect("a tar")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{TEST_PUBLIC_KEY, TrustedKey};
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;
    use sha2::{Digest, Sha256};

    /// RFC 8032 section 7.1, TEST 1: the secret key of the test pack key.
    const TEST_SECRET: [u8; 32] = [
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c,
        0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae,
        0x7f, 0x60,
    ];

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn sha(bytes: &[u8]) -> String {
        hex(&Sha256::digest(bytes))
    }

    fn trusted() -> TrustedKeySet {
        TrustedKeySet::of(vec![TrustedKey {
            key_id: "k1",
            public_key: TEST_PUBLIC_KEY,
        }])
    }

    fn data() -> Vec<(String, Vec<u8>)> {
        vec![
            (
                "data/rules.json".to_owned(),
                b"{\"rate.standard\":[]}".to_vec(),
            ),
            ("data/chart.json".to_owned(), b"{\"accounts\":[]}".to_vec()),
        ]
    }

    fn manifest_for(files: &[(String, Vec<u8>)], format_version: u64) -> serde_json::Value {
        let listed: Vec<serde_json::Value> = files
            .iter()
            .map(|(path, bytes)| json!({"path": path, "sha256": sha(bytes), "content_class": "rules"}))
            .collect();
        json!({
            "format_version": format_version,
            "cartridge_id": "tp",
            "kind": "national",
            "pack_version": 1,
            "module_version": 1,
            "covers_from": "2030-01-01",
            "obligations": [],
            "configuration_schema": {},
            "files": listed,
            "signer_key_id": "k1",
        })
    }

    fn sign(secret: [u8; 32], manifest_bytes: &[u8]) -> Vec<u8> {
        SigningKey::from_bytes(&secret)
            .sign(manifest_bytes)
            .to_bytes()
            .to_vec()
    }

    /// A tar from named members, in the given order.
    fn tar_of(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, bytes) in members {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, name, *bytes)
                .expect("a member");
        }
        builder.into_inner().expect("a tar")
    }

    /// A valid signed pack as tar bytes, with each part replaceable.
    struct Pack {
        manifest_bytes: Vec<u8>,
        signature: Option<Vec<u8>>,
        files: Vec<(String, Vec<u8>)>,
    }

    impl Pack {
        fn valid() -> Pack {
            let files = data();
            let manifest_bytes = serde_json::to_vec(&manifest_for(&files, 1)).expect("json");
            let signature = Some(sign(TEST_SECRET, &manifest_bytes));
            Pack {
                manifest_bytes,
                signature,
                files,
            }
        }

        fn with_manifest(mut self, manifest: &serde_json::Value, secret: [u8; 32]) -> Pack {
            self.manifest_bytes = serde_json::to_vec(manifest).expect("json");
            self.signature = Some(sign(secret, &self.manifest_bytes));
            self
        }

        fn tar(&self) -> Vec<u8> {
            let mut members: Vec<(&str, &[u8])> = vec![("manifest.json", &self.manifest_bytes)];
            if let Some(signature) = &self.signature {
                members.push(("manifest.sig", signature));
            }
            for (path, bytes) in &self.files {
                members.push((path, bytes));
            }
            tar_of(&members)
        }
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> FilePath {
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("a file");
        FilePath(path)
    }

    fn verify(pack: &Pack) -> Result<VerifiedPackFile, PackRefusal> {
        let dir = tempfile::tempdir().expect("a directory");
        let file = write(dir.path(), "tp-1.aurpack", &pack.tar());
        verify_with(&file, &trusted())
    }

    #[test]
    fn a_valid_signed_pack_verifies_and_reports_what_it_holds() {
        let verified = verify(&Pack::valid()).expect("a valid pack");
        assert_eq!(verified.signer_key_id, "k1");
        assert_eq!(verified.covers_from.as_deref(), Some("2030-01-01"));
        assert_eq!(verified.format_version, 1);
        let paths: Vec<&str> = verified.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(paths, vec!["data/rules.json", "data/chart.json"]);
        assert_eq!(verified.members[0].sha256, sha(b"{\"rate.standard\":[]}"));
    }

    #[test]
    fn variant_a_a_removed_signature_is_signature_invalid() {
        let mut pack = Pack::valid();
        pack.signature = None;
        assert_eq!(verify(&pack), Err(PackRefusal::SignatureInvalid));
    }

    #[test]
    fn variant_b_a_signature_by_a_key_outside_the_set_is_signature_invalid() {
        let manifest = manifest_for(&data(), 1);
        let pack = Pack::valid().with_manifest(&manifest, [9; 32]);
        assert_eq!(verify(&pack), Err(PackRefusal::SignatureInvalid));
        let mut unknown = manifest;
        unknown["signer_key_id"] = json!("not-trusted");
        let pack = Pack::valid().with_manifest(&unknown, TEST_SECRET);
        assert_eq!(verify(&pack), Err(PackRefusal::SignatureInvalid));
    }

    #[test]
    fn variant_c_an_edited_manifest_hash_is_hash_mismatch() {
        let mut manifest = manifest_for(&data(), 1);
        manifest["files"][0]["sha256"] = json!(sha(b"something else"));
        let pack = Pack::valid().with_manifest(&manifest, TEST_SECRET);
        assert_eq!(verify(&pack), Err(PackRefusal::HashMismatch));
    }

    #[test]
    fn variant_d_a_changed_data_byte_is_hash_mismatch() {
        let mut pack = Pack::valid();
        pack.files[0].1[3] ^= 1;
        assert_eq!(verify(&pack), Err(PackRefusal::HashMismatch));
    }

    #[test]
    fn a_listed_file_that_is_missing_is_hash_mismatch() {
        let mut pack = Pack::valid();
        pack.files.pop();
        assert_eq!(verify(&pack), Err(PackRefusal::HashMismatch));
    }

    #[test]
    fn variant_e_a_data_file_the_manifest_does_not_list_is_unexpected_member() {
        let mut pack = Pack::valid();
        pack.files
            .push(("data/extra.json".to_owned(), b"{}".to_vec()));
        assert_eq!(verify(&pack), Err(PackRefusal::UnexpectedMember));
    }

    #[test]
    fn variant_f_members_in_another_order_are_unexpected_member() {
        let pack = Pack::valid();
        let sig = pack.signature.clone().expect("a signature");
        let swapped = tar_of(&[
            ("manifest.sig", &sig),
            ("manifest.json", &pack.manifest_bytes),
            (&pack.files[0].0, &pack.files[0].1),
            (&pack.files[1].0, &pack.files[1].1),
        ]);
        let dir = tempfile::tempdir().expect("a directory");
        let file = write(dir.path(), "tp-1.aurpack", &swapped);
        assert_eq!(
            verify_with(&file, &trusted()),
            Err(PackRefusal::UnexpectedMember)
        );

        let mut reordered = Pack::valid();
        reordered.files.reverse();
        assert_eq!(verify(&reordered), Err(PackRefusal::UnexpectedMember));
    }

    #[test]
    fn variant_g_a_truncated_tar_is_unreadable() {
        let bytes = Pack::valid().tar();
        let dir = tempfile::tempdir().expect("a directory");
        let file = write(dir.path(), "tp-1.aurpack", &bytes[..bytes.len() / 2 + 100]);
        assert_eq!(verify_with(&file, &trusted()), Err(PackRefusal::Unreadable));
        let file = write(dir.path(), "tp-2.aurpack", b"not a tar at all");
        assert_eq!(verify_with(&file, &trusted()), Err(PackRefusal::Unreadable));
    }

    #[test]
    fn variant_h_a_newer_format_version_is_format_newer() {
        let manifest = manifest_for(&data(), SUPPORTED_FORMAT_VERSION + 1);
        let pack = Pack::valid().with_manifest(&manifest, TEST_SECRET);
        assert_eq!(verify(&pack), Err(PackRefusal::FormatNewer));
    }

    #[test]
    fn a_file_without_the_aurpack_extension_is_unexpected_member() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = write(dir.path(), "tp-1.tar", &Pack::valid().tar());
        assert_eq!(
            verify_with(&file, &trusted()),
            Err(PackRefusal::UnexpectedMember)
        );
    }

    #[test]
    fn the_public_entry_trusts_the_test_key_only_in_a_build_with_test_keys() {
        let mut manifest = manifest_for(&data(), 1);
        manifest["signer_key_id"] = json!("aurion-test-1");
        let pack = Pack::valid().with_manifest(&manifest, TEST_SECRET);
        let dir = tempfile::tempdir().expect("a directory");
        let file = write(dir.path(), "tp-1.aurpack", &pack.tar());
        let result = verify_pack_file(&file);
        if cfg!(feature = "test-keys") {
            assert!(result.is_ok(), "{result:?}");
        } else {
            assert_eq!(result, Err(PackRefusal::SignatureInvalid));
        }
    }

    #[test]
    fn installing_stores_the_verified_bytes_once_and_changes_nothing_else() {
        let verified = verify(&Pack::valid()).expect("a valid pack");
        let store = tempfile::tempdir().expect("a directory");
        let installed = install_pack(&verified, store.path()).expect("installed");
        assert_eq!(installed.store_path, store.path().join("tp-1.aurpack"));
        assert_eq!(installed.manifest_digest, sha(&verified.manifest_bytes));
        assert_eq!(
            std::fs::read(&installed.store_path).expect("stored"),
            verified.file_bytes
        );
        assert_eq!(
            install_pack(&verified, store.path()),
            Err(InstallError::PackVersionExists)
        );
        let names: Vec<String> = std::fs::read_dir(store.path())
            .expect("a listing")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["tp-1.aurpack".to_owned()]);
    }

    #[test]
    fn an_id_of_several_words_is_stored_and_an_id_with_a_path_in_it_is_not() {
        let store = tempfile::tempdir().expect("a directory");
        for (id, stored) in [("tp-part-two", Some("tp-part-two-1.aurpack")), ("tp/two", None), ("", None)] {
            let mut manifest = manifest_for(&data(), 1);
            manifest["cartridge_id"] = json!(id);
            let verified = verify(&Pack::valid().with_manifest(&manifest, TEST_SECRET)).expect("a valid pack");
            let installed = install_pack(&verified, store.path());
            match stored {
                Some(name) => assert_eq!(installed.expect("installed").store_path, store.path().join(name)),
                None => assert!(matches!(installed, Err(InstallError::Store(_))), "{id}: {installed:?}"),
            }
        }
    }
}
