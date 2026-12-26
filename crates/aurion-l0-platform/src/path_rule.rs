//! The path rule of D-28: no read-write vault on a network share or in a
//! cloud-sync folder. A PRODUCT heuristic held as data ([`RuleData`]) and
//! tested by INV-V06.
//!
//! The file-system type names, sync-root names, marker files and iCloud
//! folder paths in [`RuleData::standard`] are vendor signatures not sourced
//! in 01_RESEARCH.md: UNVERIFIED. They are used as data. The mechanics that
//! read a path's volume are sourced: a UNC name starts with two backslashes
//! [01 §B.12 #100]; `GetDriveTypeW` takes the root directory with a trailing
//! backslash and returns `DRIVE_REMOTE` for a remote drive [01 §B.12 #99];
//! on macOS `statfs` reports the mounted file system and `f_fstypename` holds
//! its type name [01 §B.12 #98].

use std::path::{Path, PathBuf};

use crate::{L0Error, PathRule, VaultPath};

/// The signatures the rule looks for. The list is data and can grow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleData {
    /// macOS file-system type names of a network volume (UNVERIFIED).
    pub network_fs_types: Vec<String>,
    /// An ancestor directory name that begins with one of these is a sync
    /// root (UNVERIFIED).
    pub sync_root_prefixes: Vec<String>,
    /// A marker file inside an ancestor directory (UNVERIFIED).
    pub sync_markers: Vec<String>,
}

impl RuleData {
    /// The standard rule data of 05 section 7.
    #[must_use]
    pub fn standard() -> Self {
        let own = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        Self {
            network_fs_types: own(&["smbfs", "nfs", "afpfs", "webdav"]),
            sync_root_prefixes: own(&[
                "OneDrive",
                "Dropbox",
                "Google Drive",
                "GoogleDrive",
                "My Drive",
                "iCloud Drive",
                "Box",
                "pCloud",
                "Nextcloud",
                "MEGA",
            ]),
            sync_markers: own(&[".dropbox", ".stfolder", ".nextcloudsync.log"]),
        }
    }
}

/// What the machine says about a path, injected in tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocationFacts {
    /// The macOS file-system type name of the path's volume.
    pub fs_type_name: Option<String>,
    /// Windows: the drive of the path is a remote drive.
    pub remote_drive: bool,
    /// The platform is macOS, where the iCloud rule applies.
    pub macos: bool,
    /// The user's home directory.
    pub home: Option<PathBuf>,
    /// iCloud Desktop and Documents is on.
    pub icloud_desktop_documents_on: bool,
}

impl LocationFacts {
    /// Reads the facts of this machine for `path`.
    #[must_use]
    pub fn read(path: &Path) -> Self {
        let macos = cfg!(target_os = "macos");
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|_| macos);
        let icloud_desktop_documents_on = home
            .as_ref()
            .is_some_and(|home| home.join(ICLOUD_DESKTOP).is_dir());
        Self {
            fs_type_name: volume_type_name(path),
            remote_drive: remote_drive(path),
            macos,
            home,
            icloud_desktop_documents_on,
        }
    }
}

/// The folder whose presence means iCloud Desktop and Documents is on.
pub const ICLOUD_DESKTOP: &str = "Library/Mobile Documents/com~apple~CloudDocs/Desktop";

/// The path of the nearest ancestor of `path` (or `path` itself) that exists.
fn nearest_existing(path: &Path) -> Option<&Path> {
    path.ancestors()
        .find(|candidate| !candidate.as_os_str().is_empty() && candidate.exists())
}

/// `path` with every link in its existing part resolved, the part not yet
/// made kept as typed. `None` when nothing of it exists or it will not resolve.
#[must_use]
pub fn resolved(path: &Path) -> Option<PathBuf> {
    let existing = nearest_existing(path)?;
    let rest = path.strip_prefix(existing).ok()?;
    Some(plain(std::fs::canonicalize(existing).ok()?).join(rest))
}

/// Windows resolves a path to its extended-length form (`\\?\C:\…`, `\\?\UNC\server\share\…`),
/// which starts like a UNC name, so a local disk would be refused as a network volume. The
/// same place in the plain form; any other path as it is. A text test, so it runs anywhere.
fn plain(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{share}"))
    } else if let Some(local) = text.strip_prefix(r"\\?\") {
        PathBuf::from(local)
    } else {
        path
    }
}

/// macOS: the `f_fstypename` of `statfs` for the volume holding `path`.
#[cfg(target_vendor = "apple")]
fn volume_type_name(path: &Path) -> Option<String> {
    let existing = nearest_existing(path)?;
    let stat = rustix::fs::statfs(existing).ok()?;
    let bytes: Vec<u8> = stat
        .f_fstypename
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| u8::try_from(*c).unwrap_or(b'?'))
        .collect();
    String::from_utf8(bytes).ok()
}

#[cfg(not(target_vendor = "apple"))]
fn volume_type_name(_path: &Path) -> Option<String> {
    None
}

/// The root directory of a drive-letter path with its trailing backslash,
/// such as the drive root of `Z:` followed by a backslash. A text test.
#[must_use]
pub fn drive_root(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':')).then(|| format!("{letter}:\\"))
}

fn remote_drive(path: &Path) -> bool {
    drive_root(&path.to_string_lossy())
        .is_some_and(|root| aurion_sys_volume::is_remote_drive(&root))
}

/// A UNC name starts with two backslashes, then server and share
/// [01 §B.12 #100]. A text test; it needs no binding.
#[must_use]
pub fn is_unc(path: &Path) -> bool {
    path.to_string_lossy().starts_with("\\\\")
}

/// Applies the rule: the first rule that fires, or `Ok`. A UNC path fires
/// `NetworkVolume` before the drive type is read.
pub fn check(path: &VaultPath, data: &RuleData, facts: &LocationFacts) -> Result<(), L0Error> {
    let refuse = |rule| Err(L0Error::PathRefused(rule));

    // (a) a network volume
    if is_unc(&path.0) {
        return refuse(PathRule::NetworkVolume);
    }
    if facts.remote_drive
        || facts
            .fs_type_name
            .as_ref()
            .is_some_and(|name| data.network_fs_types.iter().any(|network| network == name))
    {
        return refuse(PathRule::NetworkVolume);
    }

    // (b) a sync root: by name, then by marker. Ancestors only: the vault
    // directory's own name is not one.
    let ancestors: Vec<&Path> = path.0.ancestors().skip(1).collect();
    for ancestor in &ancestors {
        let name = ancestor
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        if name.is_some_and(|name| {
            data.sync_root_prefixes
                .iter()
                .any(|prefix| name.starts_with(prefix.as_str()))
        }) {
            return refuse(PathRule::SyncRootName);
        }
    }
    for ancestor in &ancestors {
        if !ancestor.as_os_str().is_empty()
            && data
                .sync_markers
                .iter()
                .any(|marker| ancestor.join(marker).exists())
        {
            return refuse(PathRule::SyncMarker);
        }
    }

    // (c) iCloud, macOS only
    if facts.macos
        && let Some(home) = &facts.home
    {
        let mobile = home.join("Library/Mobile Documents");
        let synced_folder = |name: &str| path.0.starts_with(home.join(name));
        if path.0.starts_with(&mobile)
            || (facts.icloud_desktop_documents_on
                && (synced_folder("Desktop") || synced_folder("Documents")))
        {
            return refuse(PathRule::ICloudFolder);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(text: &str) -> VaultPath {
        VaultPath(PathBuf::from(text))
    }

    fn local() -> LocationFacts {
        LocationFacts {
            macos: true,
            home: Some(PathBuf::from("/Users/test")),
            ..LocationFacts::default()
        }
    }

    fn fired(result: Result<(), L0Error>) -> Option<PathRule> {
        match result {
            Err(L0Error::PathRefused(rule)) => Some(rule),
            Ok(()) => None,
            Err(other) => panic!("{other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_into_a_sync_folder_is_refused_where_it_leads() {
        let dir = tempfile::tempdir().unwrap();
        let synced = dir.path().join("Dropbox");
        std::fs::create_dir(&synced).unwrap();
        let link = dir.path().join("Plain");
        std::os::unix::fs::symlink(&synced, &link).unwrap();
        let typed = link.join("Books.aurion");
        assert_eq!(fired(check(&vault(&typed.to_string_lossy()), &RuleData::standard(), &local())), None);
        let real = resolved(&typed).unwrap();
        assert_eq!(
            fired(check(&VaultPath(real), &RuleData::standard(), &local())),
            Some(PathRule::SyncRootName)
        );
        assert!(crate::vault_container::check_path(&VaultPath(typed)).is_err());
    }

    #[test]
    fn a1_a_unc_path_is_a_network_volume_before_any_drive_type_is_read() {
        let facts = LocationFacts {
            remote_drive: false,
            ..local()
        };
        let rule = fired(check(
            &vault("\\\\server\\share\\Test.aurion"),
            &RuleData::standard(),
            &facts,
        ));
        assert_eq!(rule, Some(PathRule::NetworkVolume));
    }

    #[test]
    fn a2_a_volume_of_type_smbfs_is_a_network_volume() {
        for name in ["smbfs", "nfs", "afpfs", "webdav"] {
            let facts = LocationFacts {
                fs_type_name: Some(name.to_owned()),
                ..local()
            };
            assert_eq!(
                fired(check(
                    &vault("/Volumes/Share/Test.aurion"),
                    &RuleData::standard(),
                    &facts
                )),
                Some(PathRule::NetworkVolume),
                "{name}"
            );
        }
        let apfs = LocationFacts {
            fs_type_name: Some("apfs".to_owned()),
            ..local()
        };
        assert_eq!(
            fired(check(
                &vault("/Users/test/Test.aurion"),
                &RuleData::standard(),
                &apfs
            )),
            None
        );
    }

    #[test]
    fn a_remote_windows_drive_is_a_network_volume() {
        let facts = LocationFacts {
            remote_drive: true,
            ..local()
        };
        assert_eq!(
            fired(check(
                &vault("Z:/Test.aurion"),
                &RuleData::standard(),
                &facts
            )),
            Some(PathRule::NetworkVolume)
        );
    }

    #[test]
    fn b1_to_b3_a_sync_root_name_among_the_ancestors_is_refused() {
        for text in [
            "Clients/OneDrive - Firm/Test.aurion",
            "Clients/Dropbox (Personal)/Test.aurion",
            "Clients/Google Drive/Test.aurion",
            "Clients/My Drive/Deep/Test.aurion",
        ] {
            assert_eq!(
                fired(check(&vault(text), &RuleData::standard(), &local())),
                Some(PathRule::SyncRootName),
                "{text}"
            );
        }
    }

    #[test]
    fn b4_a_marker_file_in_an_ancestor_is_a_sync_marker() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("Clients/Shared");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join(".dropbox"), "").unwrap();
        let path = VaultPath(shared.join("Test.aurion"));
        assert_eq!(
            fired(check(&path, &RuleData::standard(), &local())),
            Some(PathRule::SyncMarker)
        );
        for marker in [".stfolder", ".nextcloudsync.log"] {
            let other = dir.path().join("Other");
            std::fs::create_dir_all(&other).unwrap();
            std::fs::write(other.join(marker), "").unwrap();
            let path = VaultPath(other.join("Test.aurion"));
            assert_eq!(
                fired(check(&path, &RuleData::standard(), &local())),
                Some(PathRule::SyncMarker),
                "{marker}"
            );
            std::fs::remove_file(other.join(marker)).unwrap();
        }
    }

    #[test]
    fn c1_a_path_under_mobile_documents_is_an_icloud_folder() {
        let path = vault("/Users/test/Library/Mobile Documents/com~apple~CloudDocs/Test.aurion");
        assert_eq!(
            fired(check(&path, &RuleData::standard(), &local())),
            Some(PathRule::ICloudFolder)
        );
    }

    #[test]
    fn c2_documents_and_desktop_are_icloud_only_while_desktop_and_documents_is_on() {
        let on = LocationFacts {
            icloud_desktop_documents_on: true,
            ..local()
        };
        for text in [
            "/Users/test/Documents/Test.aurion",
            "/Users/test/Desktop/Test.aurion",
        ] {
            assert_eq!(
                fired(check(&vault(text), &RuleData::standard(), &on)),
                Some(PathRule::ICloudFolder),
                "{text}"
            );
        }
        // d1: the same path with the iCloud folder absent opens.
        assert_eq!(
            fired(check(
                &vault("/Users/test/Documents/Test.aurion"),
                &RuleData::standard(),
                &local()
            )),
            None
        );
    }

    #[test]
    fn d2_a_name_that_only_contains_a_listed_name_does_not_begin_with_it() {
        assert_eq!(
            fired(check(
                &vault("Clients/MyDropbox/Test.aurion"),
                &RuleData::standard(),
                &local()
            )),
            None
        );
    }

    #[test]
    fn the_vault_directorys_own_name_is_not_an_ancestor() {
        assert_eq!(
            fired(check(
                &vault("Clients/Dropbox.aurion"),
                &RuleData::standard(),
                &local()
            )),
            None
        );
    }

    #[test]
    fn the_list_is_data_a_name_added_to_it_is_refused() {
        let mut data = RuleData::standard();
        assert_eq!(
            fired(check(
                &vault("Clients/SyncThing/Test.aurion"),
                &data,
                &local()
            )),
            None
        );
        data.sync_root_prefixes.push("SyncThing".to_owned());
        assert_eq!(
            fired(check(
                &vault("Clients/SyncThing/Test.aurion"),
                &data,
                &local()
            )),
            Some(PathRule::SyncRootName)
        );
    }

    #[test]
    fn the_icloud_rule_does_not_apply_off_macos() {
        let facts = LocationFacts {
            macos: false,
            ..local()
        };
        let path = vault("/Users/test/Library/Mobile Documents/com~apple~CloudDocs/Test.aurion");
        assert_eq!(fired(check(&path, &RuleData::standard(), &facts)), None);
    }

    #[test]
    fn a_drive_root_is_read_from_text() {
        assert_eq!(drive_root("Z:\\data\\Test.aurion"), Some("Z:\\".to_owned()));
        assert_eq!(drive_root("/Users/test"), None);
        assert_eq!(drive_root("12:x"), None);
    }

    #[test]
    fn the_extended_length_form_of_windows_is_read_as_the_plain_path() {
        let local = plain(PathBuf::from(r"\\?\C:\Users\a\Books.aurion"));
        assert_eq!(local, PathBuf::from(r"C:\Users\a\Books.aurion"));
        assert!(!is_unc(&local));
        let share = plain(PathBuf::from(r"\\?\UNC\server\share\Books.aurion"));
        assert_eq!(share, PathBuf::from(r"\\server\share\Books.aurion"));
        assert!(is_unc(&share));
        assert_eq!(plain(PathBuf::from("/Users/a/Books.aurion")), PathBuf::from("/Users/a/Books.aurion"));
    }

    #[test]
    fn this_machine_reads_the_volume_type_of_an_existing_path() {
        let dir = tempfile::tempdir().unwrap();
        let facts = LocationFacts::read(&dir.path().join("Not.aurion"));
        if cfg!(target_vendor = "apple") {
            // A temporary folder lives on a local file system, never smbfs.
            let name = facts
                .fs_type_name
                .expect("statfs gives a file-system type name");
            assert!(!name.is_empty());
            assert!(
                !RuleData::standard().network_fs_types.contains(&name),
                "{name}"
            );
        }
    }
}
