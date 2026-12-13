//! F1 (AC31): the hash of the source tree a `check-all` report speaks for. Every file under the
//! source roots, sorted by path, is hashed as its path, its length and its bytes, so a report can
//! be matched to the exact tree it was made from. Build output, installed packages and stray
//! Finder files are left out.

use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The folders and files of the app that make the tree.
const ROOTS: [&str; 11] = [
    "crates",
    "scripts",
    "ui/src",
    "ui/index.html",
    "ui/package.json",
    "ui/package-lock.json",
    "Cargo.toml",
    "Cargo.lock",
    "FROZEN.lock",
    "rust-toolchain.toml",
    "SLICE",
];
const SKIPPED: [&str; 4] = ["target", "node_modules", "dist", ".DS_Store"];

fn collect(path: &Path, files: &mut Vec<PathBuf>) {
    if path.file_name().and_then(|name| name.to_str()).is_some_and(|name| SKIPPED.contains(&name)) {
        return;
    }
    if path.is_dir() {
        if let Ok(read) = fs::read_dir(path) {
            for entry in read.flatten() {
                collect(&entry.path(), files);
            }
        }
    } else if path.is_file() {
        files.push(path.to_owned());
    }
}

/// The SHA-256 of the tree under `app`, and how many files it covers.
pub fn tree_hash(app: &Path) -> Result<(String, usize), String> {
    let mut files = Vec::new();
    for root in ROOTS {
        collect(&app.join(root), &mut files);
    }
    let mut named: Vec<(String, PathBuf)> = files
        .into_iter()
        .map(|file| (file.strip_prefix(app).unwrap_or(&file).to_string_lossy().replace('\\', "/"), file))
        .collect();
    named.sort();
    let mut hasher = Sha256::new();
    for (name, file) in &named {
        let bytes = fs::read(file).map_err(|error| format!("{name}: {error}"))?;
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(bytes.len().to_string().as_bytes());
        hasher.update([0]);
        hasher.update(&bytes);
    }
    Ok((hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect(), named.len()))
}

#[cfg(test)]
mod tests {
    /// The hash is the same for the same tree and changes with one byte.
    #[test]
    fn one_changed_byte_changes_the_tree_hash() {
        let dir = std::env::temp_dir().join(format!("aurion-tree-hash-{}", std::process::id()));
        let file = dir.join("crates").join("a.rs");
        std::fs::create_dir_all(file.parent().expect("a folder")).expect("a folder");
        std::fs::write(&file, "fn a() {}").expect("a file");
        let first = super::tree_hash(&dir).expect("a hash");
        assert_eq!(first, super::tree_hash(&dir).expect("a hash"));
        std::fs::write(&file, "fn b() {}").expect("a file");
        let second = super::tree_hash(&dir).expect("a hash");
        let _ = std::fs::remove_dir_all(&dir);
        assert_ne!(first.0, second.0);
        assert_eq!(first.1, 1);
    }
}
