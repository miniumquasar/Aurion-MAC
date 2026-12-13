//! The report of `check-all`: `app/target/aurion-checks.json`.
//!
//! `aurion-cli selfcheck` reads the result of every static invariant from
//! this file. It is a JSON array of `{id, result, cause}` with `result`
//! `PASS` or `FAIL`.

use std::fs;
use std::path::Path;

use serde::Serialize;

/// One entry of the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// The invariant id.
    pub id: String,
    /// `PASS` or `FAIL`.
    pub result: String,
    /// Why the entry is `FAIL`; empty for `PASS`.
    pub cause: String,
}

/// What a check found on its fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixtureResult {
    /// The fixture failed the check for the reason it was written for.
    FailedAsIntended(String),
    /// The fixture passed: the check does not see what it must see.
    DidNotFail,
    /// The fixture failed, but not for the reason it was written for.
    FailedOtherwise(String),
}

/// The result of one check on the tree and on its fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The faults found on the tree; empty when the tree passes.
    pub tree: Vec<String>,
    /// What the check found on its fixture.
    pub fixture: FixtureResult,
}

impl Checked {
    /// The report entry: `PASS` only when the tree passes and the fixture
    /// fails as intended (D-160).
    pub fn entry(&self, id: &str) -> Entry {
        let mut causes = Vec::new();
        if !self.tree.is_empty() {
            causes.push(format!("tree: {}", self.tree.join("; ")));
        }
        match &self.fixture {
            FixtureResult::FailedAsIntended(_) => {}
            FixtureResult::DidNotFail => causes.push("the fixture did not fail".to_owned()),
            FixtureResult::FailedOtherwise(cause) => {
                causes.push(format!("the fixture failed for another reason: {cause}"));
            }
        }
        let result = if causes.is_empty() { "PASS" } else { "FAIL" };
        Entry {
            id: id.to_owned(),
            result: result.to_owned(),
            cause: causes.join("; "),
        }
    }
}

/// The verdict on several fixtures of one check. Each case is the name of a
/// fixture, the faults the check found on it, and a text that a fault written
/// for that fixture must contain. Every fixture must fail for its own reason.
pub fn fixtures_verdict(cases: &[(&str, &[String], &str)]) -> FixtureResult {
    if cases.iter().all(|(_, faults, _)| faults.is_empty()) {
        return FixtureResult::DidNotFail;
    }
    let mut named = Vec::new();
    for (name, faults, expected) in cases {
        if faults.is_empty() {
            return FixtureResult::FailedOtherwise(format!(
                "fixture {name}: no fault found where one was written"
            ));
        }
        if !faults.iter().any(|fault| fault.contains(expected)) {
            return FixtureResult::FailedOtherwise(format!(
                "fixture {name}: no fault names {expected}: {}",
                faults.join("; ")
            ));
        }
        named.push(format!("{name}: {}", faults.join("; ")));
    }
    FixtureResult::FailedAsIntended(named.join(" | "))
}

/// Removes the report. `check-all` does this before it runs anything, so
/// that a run that stops half-way leaves no report, which selfcheck reads
/// as FAIL, rather than the report of an earlier run.
pub fn clear(app: &Path) -> Result<(), String> {
    for name in ["aurion-checks.json", "aurion-checks-tree.json"] {
        let path = app.join("target").join(name);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    Ok(())
}

/// F1 (AC31): writes the hash of the tree the report speaks for to
/// `<app>/target/aurion-checks-tree.json`.
pub fn write_tree(app: &Path, tree_sha256: &str, files: usize) -> Result<(), String> {
    let path = app.join("target").join("aurion-checks-tree.json");
    let json = serde_json::json!({ "tree_sha256": tree_sha256, "files": files, "report": "target/aurion-checks.json" });
    fs::write(&path, format!("{json:#}\n")).map_err(|error| format!("{}: {error}", path.display()))
}

/// Writes the report to `<app>/target/aurion-checks.json`.
pub fn write(app: &Path, entries: &[Entry]) -> Result<(), String> {
    let directory = app.join("target");
    fs::create_dir_all(&directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    let path = directory.join("aurion-checks.json");
    let mut json = serde_json::to_string_pretty(entries).map_err(|error| error.to_string())?;
    json.push('\n');
    fs::write(&path, json).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(tree: &[&str], fixture: FixtureResult) -> Checked {
        Checked {
            tree: tree.iter().map(|fault| (*fault).to_owned()).collect(),
            fixture,
        }
    }

    #[test]
    fn an_entry_passes_only_when_the_tree_passes_and_the_fixture_fails() {
        let intended = FixtureResult::FailedAsIntended("names the edge".to_owned());
        let entry = checked(&[], intended.clone()).entry("INV-A01");
        assert_eq!(
            entry,
            Entry {
                id: "INV-A01".to_owned(),
                result: "PASS".to_owned(),
                cause: String::new()
            }
        );

        let entry = checked(&["edge a -> b", "edge c -> d"], intended).entry("INV-A01");
        assert_eq!(entry.result, "FAIL");
        assert_eq!(entry.cause, "tree: edge a -> b; edge c -> d");

        let entry = checked(&[], FixtureResult::DidNotFail).entry("INV-M01");
        assert_eq!(entry.result, "FAIL");
        assert_eq!(entry.cause, "the fixture did not fail");

        let other = FixtureResult::FailedOtherwise("could not compile".to_owned());
        let entry = checked(&[], other).entry("INV-M01");
        assert_eq!(entry.result, "FAIL");
        assert_eq!(
            entry.cause,
            "the fixture failed for another reason: could not compile"
        );
    }

    #[test]
    fn clearing_removes_the_report_and_a_missing_report_is_no_error() {
        let tree = crate::tree_copy::TreeCopy::fresh_directory().expect("a scratch tree");
        let app = tree.path();
        let report = app.join("target").join("aurion-checks.json");
        assert_eq!(clear(app), Ok(()));

        let entry = checked(&[], FixtureResult::FailedAsIntended(String::new())).entry("INV-A01");
        assert_eq!(write(app, &[entry]), Ok(()));
        assert!(report.is_file());
        assert_eq!(clear(app), Ok(()));
        assert!(!report.exists());
    }

    #[test]
    fn the_report_is_a_json_array_of_id_result_cause() {
        let entries = [
            checked(&[], FixtureResult::FailedAsIntended(String::new())).entry("INV-A01"),
            checked(&["a fault"], FixtureResult::DidNotFail).entry("INV-A02"),
        ];
        let json = serde_json::to_string(&entries).expect("serialises");
        assert_eq!(
            json,
            r#"[{"id":"INV-A01","result":"PASS","cause":""},{"id":"INV-A02","result":"FAIL","cause":"tree: a fault; the fixture did not fail"}]"#
        );
    }
}
