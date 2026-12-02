//! L4 `library` (S13): the practitioner's list of client vaults.
//!
//! The index is one file, `library.json`, in the application data folder. It holds only the
//! fields of a `VaultEntry`: the vault's path, its display name and when it was last opened.
//! No client figure, no balance and no document is ever written to it, and it never reads the
//! `ledger.db` of a vault that is closed: an entry is added when a vault is created or opened
//! and its time is refreshed each time. The index is a convenience that opening a vault
//! rebuilds, so a file that cannot be read is moved aside and a fresh one started.
//!
//! Only one vault is open read-write at a time (D-32). Switching client is a close and an
//! open, both ordinary commands.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// One client vault the library knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct VaultEntry {
    /// The vault directory, as written on the machine.
    pub path: String,
    /// The name shown in the list.
    pub name: String,
    /// When the vault was last opened or created, `YYYY-MM-DDTHH:MM:SSZ`.
    pub last_opened: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct IndexFile {
    vaults: Vec<VaultEntry>,
}

/// The entries of the index, most recently opened first. A missing file is an empty library.
/// A file that does not parse is moved aside as `library.json.unreadable` and counts as empty.
pub fn list_entries(file: &Path) -> Vec<VaultEntry> {
    let Ok(text) = fs::read_to_string(file) else {
        return Vec::new();
    };
    match serde_json::from_str::<IndexFile>(&text) {
        Ok(mut index) => {
            index
                .vaults
                .sort_by(|a, b| b.last_opened.cmp(&a.last_opened).then(a.path.cmp(&b.path)));
            index.vaults
        }
        Err(_) => {
            let aside = file.with_extension("json.unreadable");
            let _ = fs::rename(file, aside);
            Vec::new()
        }
    }
}

/// Adds the vault to the index, or refreshes its name and time when its path is already there.
/// The file is written whole under a temporary name and renamed over the index.
pub fn record_opened(file: &Path, entry: VaultEntry) -> Result<(), String> {
    let mut vaults = list_entries(file);
    vaults.retain(|known| known.path != entry.path);
    vaults.push(entry);
    let text = serde_json::to_string_pretty(&IndexFile { vaults }).map_err(|e| e.to_string())?;
    if let Some(parent) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let partial = file.with_extension("json.partial");
    fs::write(&partial, text).map_err(|e| format!("{}: {e}", partial.display()))?;
    fs::rename(&partial, file).map_err(|e| {
        let _ = fs::remove_file(&partial);
        format!("{}: {e}", file.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, name: &str, at: &str) -> VaultEntry {
        VaultEntry {
            path: path.to_owned(),
            name: name.to_owned(),
            last_opened: at.to_owned(),
        }
    }

    #[test]
    fn a_missing_index_is_an_empty_library() {
        let dir = tempfile::tempdir().unwrap();
        assert!(list_entries(&dir.path().join("library.json")).is_empty());
    }

    #[test]
    fn a_vault_is_added_once_and_listed_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("library.json");
        record_opened(&file, entry("/c/A.aurion", "A", "2030-01-01T09:00:00Z")).unwrap();
        record_opened(&file, entry("/c/B.aurion", "B", "2030-01-02T09:00:00Z")).unwrap();
        record_opened(&file, entry("/c/A.aurion", "A", "2030-01-03T09:00:00Z")).unwrap();
        let names: Vec<_> = list_entries(&file).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["A", "B"]);
        assert_eq!(list_entries(&file).len(), 2);
    }

    #[test]
    fn the_index_holds_only_the_three_fields_of_an_entry() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("library.json");
        record_opened(&file, entry("/c/A.aurion", "A", "2030-01-01T09:00:00Z")).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let fields: Vec<&str> = value["vaults"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(fields, ["last_opened", "name", "path"]);
        assert_eq!(value.as_object().unwrap().len(), 1);
        assert!(!dir.path().join("library.json.partial").exists());
    }

    #[test]
    fn an_unreadable_index_is_moved_aside_and_a_fresh_one_started() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("library.json");
        fs::write(&file, "{ not json").unwrap();
        assert!(list_entries(&file).is_empty());
        assert!(dir.path().join("library.json.unreadable").is_file());
        record_opened(&file, entry("/c/A.aurion", "A", "2030-01-01T09:00:00Z")).unwrap();
        assert_eq!(list_entries(&file).len(), 1);
    }
}
