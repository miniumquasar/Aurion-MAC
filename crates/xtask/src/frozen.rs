//! `check-frozen`: every entry of `app/FROZEN.lock` matches the SHA-256 of
//! its file.
//!
//! Format: one line per frozen file, `<lowercase hex SHA-256><two
//! spaces><path relative to app/>`, as `sha256sum` prints it. An empty file
//! is the empty list.

use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::report::FixtureResult;
use crate::tree_copy::TreeCopy;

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

/// The migration files of the tree: `crates/<crate>/migrations/<number>_<name>.sql`,
/// as `(path relative to app/, number)`. A file whose name does not start
/// with a number is returned with `None`.
fn migration_files(app: &Path) -> Vec<(String, Option<u32>)> {
    let mut found = Vec::new();
    let Ok(crates) = fs::read_dir(app.join("crates")) else {
        return found;
    };
    for krate in crates.flatten() {
        let dir = krate.path().join("migrations");
        let Ok(files) = fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".sql") {
                continue;
            }
            let number = name
                .split('_')
                .next()
                .and_then(|digits| digits.parse::<u32>().ok());
            let crate_name = krate.file_name().to_string_lossy().into_owned();
            found.push((format!("crates/{crate_name}/migrations/{name}"), number));
        }
    }
    found.sort();
    found
}

/// The faults of the migration files against the lock (D-188, INV-V07): a
/// migration file that is not frozen (this includes one inserted below the
/// highest number), and a migration number that repeats or leaves a gap.
fn migration_faults(app: &Path, entries: &[FrozenEntry]) -> Vec<String> {
    let files = migration_files(app);
    let mut faults = Vec::new();
    for (path, number) in &files {
        if number.is_none() {
            faults.push(format!("{path} has no migration number"));
        }
        if !entries.iter().any(|entry| &entry.path == path) {
            faults.push(format!(
                "{path} is a migration that is not frozen in FROZEN.lock"
            ));
        }
    }
    let mut numbers: Vec<u32> = files.iter().filter_map(|(_, number)| *number).collect();
    numbers.sort_unstable();
    for (index, number) in numbers.iter().enumerate() {
        let expected = u32::try_from(index + 1).unwrap_or(u32::MAX);
        if *number != expected {
            faults.push(format!(
                "migration numbers are not unique and contiguous from 1: found {number} where {expected} is next"
            ));
            break;
        }
    }
    faults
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
    let mut faults = migration_faults(app, &entries);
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

/// What `check-frozen` finds on its two fixtures (INV-V07), each a scratch
/// copy of the lock and the migration files: one byte changed in migration
/// 1, and a migration inserted below the highest number. Both must fail, the
/// first with a hash fault on the changed file and the second with a fault
/// that names the inserted file as not frozen.
pub fn fixture_result(app: &Path) -> FixtureResult {
    let scratch = match TreeCopy::fresh_directory() {
        Ok(scratch) => scratch,
        Err(error) => {
            return FixtureResult::FailedOtherwise(format!("no scratch directory: {error}"));
        }
    };
    let root = scratch.path();
    let copied = (|| -> Result<Vec<String>, String> {
        fs::copy(app.join("FROZEN.lock"), root.join("FROZEN.lock"))
            .map_err(|e| format!("FROZEN.lock: {e}"))?;
        let files = migration_files(app);
        for (path, _) in &files {
            let target = root.join(path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{path}: {e}"))?;
            }
            fs::copy(app.join(path), &target).map_err(|e| format!("{path}: {e}"))?;
        }
        Ok(files.into_iter().map(|(path, _)| path).collect())
    })();
    let files = match copied {
        Ok(files) if !files.is_empty() => files,
        Ok(_) => {
            return FixtureResult::FailedOtherwise("the tree has no migration file".to_owned());
        }
        Err(error) => return FixtureResult::FailedOtherwise(error),
    };

    // Fixture 1: one byte changed in migration 1.
    let first = &files[0];
    let Ok(mut bytes) = fs::read(root.join(first)) else {
        return FixtureResult::FailedOtherwise(format!("{first} cannot be read"));
    };
    if bytes.is_empty() {
        return FixtureResult::FailedOtherwise(format!("{first} is empty"));
    }
    bytes[0] ^= 1;
    if fs::write(root.join(first), &bytes).is_err() {
        return FixtureResult::FailedOtherwise(format!("{first} cannot be changed"));
    }
    let changed = tree_faults(root);
    if !changed
        .iter()
        .any(|fault| fault.contains(first.as_str()) && fault.contains("frozen hash"))
    {
        return if changed.is_empty() {
            FixtureResult::DidNotFail
        } else {
            FixtureResult::FailedOtherwise(changed.join("; "))
        };
    }
    bytes[0] ^= 1;
    let _ = fs::write(root.join(first), &bytes);

    // Fixture 2: a migration inserted below the highest number.
    let inserted = "crates/aurion-l1-ledger/migrations/0001_inserted.sql";
    if let Some(parent) = root.join(inserted).parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::write(root.join(inserted), "CREATE TABLE inserted (x);").is_err() {
        return FixtureResult::FailedOtherwise(
            "the inserted migration cannot be written".to_owned(),
        );
    }
    let below = tree_faults(root);
    if !below
        .iter()
        .any(|fault| fault.contains("0001_inserted.sql") && fault.contains("not frozen"))
    {
        return if below.is_empty() {
            FixtureResult::DidNotFail
        } else {
            FixtureResult::FailedOtherwise(below.join("; "))
        };
    }
    FixtureResult::FailedAsIntended(format!("{}; {}", changed.join("; "), below.join("; ")))
}

/// Whether a path is a released rule module file: `crates/aurion-cart-<id>/modules/...`.
fn is_released_module(path: &str) -> bool {
    path.starts_with("crates/aurion-cart-") && path.contains("/modules/")
}

/// The faults of the released rule module files of the lock (INV-C05): a
/// frozen module whose bytes changed, and one that is gone. The faults of
/// the other frozen files belong to INV-V07.
pub fn module_faults(app: &Path) -> Vec<String> {
    tree_faults(app)
        .into_iter()
        .filter(|fault| is_released_module(fault.split(' ').next().unwrap_or("")))
        .collect()
}

/// What the module check finds on its two fixtures (INV-C05), each a scratch
/// lock and one released module file: one byte changed, and the file removed.
/// The first must fail with a hash fault on the module, the second with a
/// fault that says the module cannot be read.
pub fn module_fixture_result() -> FixtureResult {
    let scratch = match TreeCopy::fresh_directory() {
        Ok(scratch) => scratch,
        Err(error) => {
            return FixtureResult::FailedOtherwise(format!("no scratch directory: {error}"));
        }
    };
    let root = scratch.path();
    let module = "crates/aurion-cart-uk/modules/v1/example.rs";
    let original = b"pub fn rate() {}\n".to_vec();
    let target = root.join(module);
    if let Some(parent) = target.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return FixtureResult::FailedOtherwise(format!("{module}: {error}"));
    }
    let lock = format!("{}  {module}\n", hex_sha256(&original));
    if fs::write(root.join("FROZEN.lock"), lock).is_err() || fs::write(&target, &original).is_err()
    {
        return FixtureResult::FailedOtherwise("the scratch lock cannot be written".to_owned());
    }
    if !module_faults(root).is_empty() {
        return FixtureResult::FailedOtherwise(
            "an unchanged released module already fails".to_owned(),
        );
    }

    let mut changed_bytes = original;
    changed_bytes[0] ^= 1;
    if fs::write(&target, &changed_bytes).is_err() {
        return FixtureResult::FailedOtherwise(format!("{module} cannot be changed"));
    }
    let changed = module_faults(root);
    if !changed.iter().any(|fault| fault.contains("frozen hash")) {
        return if changed.is_empty() {
            FixtureResult::DidNotFail
        } else {
            FixtureResult::FailedOtherwise(changed.join("; "))
        };
    }

    if fs::remove_file(&target).is_err() {
        return FixtureResult::FailedOtherwise(format!("{module} cannot be removed"));
    }
    let deleted = module_faults(root);
    if !deleted.iter().any(|fault| fault.contains("cannot be read")) {
        return if deleted.is_empty() {
            FixtureResult::DidNotFail
        } else {
            FixtureResult::FailedOtherwise(deleted.join("; "))
        };
    }
    FixtureResult::FailedAsIntended(format!("{}; {}", changed.join("; "), deleted.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn write_migration(root: &Path, name: &str, text: &str) -> String {
        let dir = root.join("crates/aurion-l1-ledger/migrations");
        fs::create_dir_all(&dir).expect("a directory");
        fs::write(dir.join(name), text).expect("a migration");
        format!("crates/aurion-l1-ledger/migrations/{name}")
    }

    fn lock_line(text: &str, path: &str) -> String {
        format!("{}  {path}\n", hex_sha256(text.as_bytes()))
    }

    #[test]
    fn a_frozen_migration_passes_and_a_byte_changed_in_it_fails() {
        let tree = TreeCopy::fresh_directory().expect("a scratch tree");
        let root = tree.path();
        let path = write_migration(root, "0001_l1.sql", "CREATE TABLE a (x);");
        fs::write(
            root.join("FROZEN.lock"),
            lock_line("CREATE TABLE a (x);", &path),
        )
        .expect("a lock");
        assert_eq!(tree_faults(root), Vec::<String>::new());
        write_migration(root, "0001_l1.sql", "CREATE TABLE a (y);");
        let faults = tree_faults(root);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("0001_l1.sql"), "{faults:?}");
    }

    #[test]
    fn a_migration_inserted_below_the_highest_number_fails() {
        let tree = TreeCopy::fresh_directory().expect("a scratch tree");
        let root = tree.path();
        let first = write_migration(root, "0001_l1.sql", "A;");
        let second = write_migration(root, "0002_l1.sql", "B;");
        let lock = lock_line("A;", &first) + &lock_line("B;", &second);
        fs::write(root.join("FROZEN.lock"), lock).expect("a lock");
        assert_eq!(tree_faults(root), Vec::<String>::new());
        write_migration(root, "0001_inserted.sql", "C;");
        let faults = tree_faults(root);
        assert!(
            faults
                .iter()
                .any(|f| f.contains("0001_inserted.sql") && f.contains("not frozen")),
            "{faults:?}"
        );
        assert!(
            faults.iter().any(|f| f.contains("unique and contiguous")),
            "{faults:?}"
        );
    }

    #[test]
    fn a_gap_in_the_migration_numbers_fails() {
        let tree = TreeCopy::fresh_directory().expect("a scratch tree");
        let root = tree.path();
        let first = write_migration(root, "0001_l1.sql", "A;");
        let third = write_migration(root, "0003_l1.sql", "B;");
        let lock = lock_line("A;", &first) + &lock_line("B;", &third);
        fs::write(root.join("FROZEN.lock"), lock).expect("a lock");
        let faults = tree_faults(root);
        assert!(
            faults.iter().any(|f| f.contains("unique and contiguous")),
            "{faults:?}"
        );
    }
}
