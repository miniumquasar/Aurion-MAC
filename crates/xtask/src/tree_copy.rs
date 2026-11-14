//! A temporary copy of the tree for the checks that insert a fixture.
//!
//! The copy is a fresh directory under the system temporary directory,
//! outside `app/`, and is removed when the value is dropped, whether the
//! check passed or failed (D-168).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The folders of `app/.gitignore`, which hold build output, and `.git`.
/// None of them is copied.
const NOT_COPIED: [&str; 5] = [
    ".git",
    "target",
    "ui/node_modules",
    "ui/dist",
    "crates/aurion-app/gen",
];

/// A copy of the tree; the directory is removed on drop.
#[derive(Debug)]
pub struct TreeCopy {
    path: PathBuf,
}

impl TreeCopy {
    /// Makes a fresh, empty directory under the system temporary directory.
    /// Its name holds this process id and a counter; a name that exists is
    /// never reused.
    pub fn fresh_directory() -> io::Result<TreeCopy> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir();
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("aurion-xtask-{}-{number}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(TreeCopy { path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Copies the tree rooted at `app` into a fresh temporary directory.
    pub fn of(app: &Path) -> io::Result<TreeCopy> {
        let copy = TreeCopy::fresh_directory()?;
        // A temporary directory set inside the tree would be copied into
        // itself, and would not be "outside app/" (D-168).
        if copy.path.canonicalize()?.starts_with(app.canonicalize()?) {
            return Err(io::Error::other(
                "the system temporary directory lies inside the tree",
            ));
        }
        copy_directory(app, Path::new(""), &copy.path)?;
        Ok(copy)
    }

    /// The root of the copy.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TreeCopy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Copies the files and directories of `source/relative` into
/// `destination/relative`. Symbolic links are not copied.
fn copy_directory(source: &Path, relative: &Path, destination: &Path) -> io::Result<()> {
    for entry in fs::read_dir(source.join(relative))? {
        let entry = entry?;
        let child = relative.join(entry.file_name());
        if NOT_COPIED
            .iter()
            .any(|left_out| Path::new(left_out) == child)
        {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            fs::create_dir(destination.join(&child))?;
            copy_directory(source, &child, destination)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), destination.join(&child))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_holds_the_sources_and_no_build_output_and_is_removed() {
        let source = TreeCopy::fresh_directory().expect("a scratch tree");
        let root = source.path().to_path_buf();
        for (file, text) in [
            ("Cargo.toml", "[workspace]"),
            ("crates/aurion-money/src/lib.rs", "pub fn f() {}"),
            ("ui/src/App.tsx", "export {}"),
            (".git/HEAD", "ref"),
            ("target/debug/built", "x"),
            ("ui/node_modules/react/index.js", "x"),
            ("ui/dist/index.html", "x"),
            ("crates/aurion-app/gen/schemas/a.json", "{}"),
            ("crates/aurion-app/src/main.rs", "fn main() {}"),
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().expect("a parent")).expect("directories");
            fs::write(path, text).expect("a file");
        }

        let copy = TreeCopy::of(&root).expect("a copy");
        let copied = copy.path().to_path_buf();
        assert_ne!(copied, root);
        assert!(copied.starts_with(std::env::temp_dir()));
        for kept in [
            "Cargo.toml",
            "crates/aurion-money/src/lib.rs",
            "ui/src/App.tsx",
            "crates/aurion-app/src/main.rs",
        ] {
            assert!(copied.join(kept).is_file(), "{kept} is copied");
        }
        assert_eq!(
            fs::read_to_string(copied.join("crates/aurion-money/src/lib.rs")).expect("readable"),
            "pub fn f() {}"
        );
        for left_out in [
            ".git",
            "target",
            "ui/node_modules",
            "ui/dist",
            "crates/aurion-app/gen",
        ] {
            assert!(!copied.join(left_out).exists(), "{left_out} is not copied");
        }

        drop(copy);
        assert!(!copied.exists(), "the copy is removed");
        assert!(root.join("Cargo.toml").is_file(), "the source is untouched");
    }

    #[test]
    fn two_copies_never_share_a_directory() {
        let first = TreeCopy::fresh_directory().expect("a directory");
        let second = TreeCopy::fresh_directory().expect("a directory");
        assert_ne!(first.path(), second.path());
        assert!(first.path().is_dir() && second.path().is_dir());
    }
}
