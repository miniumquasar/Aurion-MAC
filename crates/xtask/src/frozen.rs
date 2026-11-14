//! `check-frozen`: every entry of `app/FROZEN.lock` matches the SHA-256 of
//! its file.
//!
//! Format: one line per frozen file, `<lowercase hex SHA-256><two
//! spaces><path relative to app/>`, as `sha256sum` prints it. An empty file
//! is the empty list.

use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

/// One line of `FROZEN.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenEntry {
    /// Lowercase hex SHA-256 of the file.
    pub sha256: String,
    /// The path of the file, relative to `app/`, with `/` separators.
    pub path: String,
}

/// Reads the text of `FROZEN.lock`.
pub fn parse_lock(text: &str) -> Result<Vec<FrozenEntry>, String> {
    let mut entries = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let fault = |what: &str| format!("FROZEN.lock line {}: {what}", index + 1);
        let (sha256, path) = line
            .split_once("  ")
            .ok_or_else(|| fault("expected <sha256><two spaces><path>"))?;
        let is_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        if sha256.len() != 64 || !sha256.bytes().all(is_hex) {
            return Err(fault("the hash is not 64 lowercase hex digits"));
        }
        let inside_app = !path.is_empty()
            && !path.contains('\\')
            && path
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".." && part.trim() == part);
        if !inside_app {
            return Err(fault("the path is not a relative path inside app/"));
        }
        entries.push(FrozenEntry {
            sha256: sha256.to_owned(),
            path: path.to_owned(),
        });
    }
    Ok(entries)
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The faults of `<app>/FROZEN.lock` against the files of the tree.
pub fn tree_faults(app: &Path) -> Vec<String> {
    let text = match fs::read_to_string(app.join("FROZEN.lock")) {
        Ok(text) => text,
        Err(error) => return vec![format!("FROZEN.lock cannot be read: {error}")],
    };
    let entries = match parse_lock(&text) {
        Ok(entries) => entries,
        Err(fault) => return vec![fault],
    };
    let mut faults = Vec::new();
    for entry in entries {
        match fs::read(app.join(&entry.path)) {
            Ok(bytes) => {
                if hex_sha256(&bytes) != entry.sha256 {
                    faults.push(format!("{} does not match its frozen hash", entry.path));
                }
            }
            Err(error) => faults.push(format!("{} cannot be read: {error}", entry.path)),
        }
    }
    faults
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree_copy::TreeCopy;

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn sha256_matches_the_published_test_vector() {
        assert_eq!(hex_sha256(b"abc"), ABC);
    }

    #[test]
    fn an_empty_lock_is_the_empty_list() {
        assert_eq!(parse_lock(""), Ok(Vec::new()));
    }

    #[test]
    fn a_line_is_a_hash_two_spaces_and_a_relative_path() {
        let text = format!("{ABC}  crates/aurion-l1-ledger/migrations/0001_init.sql\n");
        assert_eq!(
            parse_lock(&text),
            Ok(vec![FrozenEntry {
                sha256: ABC.to_owned(),
                path: "crates/aurion-l1-ledger/migrations/0001_init.sql".to_owned(),
            }])
        );
    }

    #[test]
    fn a_malformed_line_is_refused() {
        let upper = ABC.to_uppercase();
        for line in [
            format!("{ABC} one-space.sql"),
            format!("{upper}  upper.sql"),
            format!("{}  short.sql", &ABC[..63]),
            format!("{ABC}  /absolute.sql"),
            format!("{ABC}  ../outside.sql"),
            format!("{ABC}  a/../b.sql"),
            format!("{ABC}  "),
            "not a line".to_owned(),
            String::new() + "\n" + ABC,
        ] {
            assert!(parse_lock(&line).is_err(), "{line:?}");
        }
    }

    #[test]
    fn a_changed_or_missing_frozen_file_is_a_fault() {
        let tree = TreeCopy::fresh_directory().expect("a scratch tree");
        let root = tree.path();
        fs::write(root.join("frozen.sql"), "abc").expect("a file");

        fs::write(root.join("FROZEN.lock"), "").expect("a lock");
        assert_eq!(tree_faults(root), Vec::<String>::new());

        fs::write(root.join("FROZEN.lock"), format!("{ABC}  frozen.sql\n")).expect("a lock");
        assert_eq!(tree_faults(root), Vec::<String>::new());

        fs::write(root.join("frozen.sql"), "abd").expect("a file");
        let faults = tree_faults(root);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("frozen.sql"), "{faults:?}");

        fs::remove_file(root.join("frozen.sql")).expect("removed");
        let faults = tree_faults(root);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("frozen.sql"), "{faults:?}");

        fs::remove_file(root.join("FROZEN.lock")).expect("removed");
        let faults = tree_faults(root);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("FROZEN.lock"), "{faults:?}");
    }
}
