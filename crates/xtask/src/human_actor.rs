//! `check-human-actor` (INV-L13): `HumanActor` is built in one place.
//!
//! `HumanActor` (L1 `audit`) has one constructor,
//! `HumanActor::from_session`, and L4 `permissions` is its one caller
//! (D-45, D-150). The scan reads the Rust files of every crate directory
//! but xtask's and skips comments, doc comments and strings, so the doc test
//! that shows a forged literal is no fault.

use std::fs;
use std::path::{Path, PathBuf};

use crate::no_net;
use crate::report::{Checked, FixtureResult};
use crate::source_text::{
    classify_rust, code_only, is_identifier, line_of, next_visible, whole_words,
};
use crate::tree_copy::TreeCopy;

/// The construction sites of `HumanActor` in the code of one file, as
/// lines counted from one, one entry per occurrence.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Sites {
    /// Every use of the identifier `from_session`: a call, an import, a
    /// definition.
    pub uses: Vec<usize>,
    /// Every `fn from_session`.
    pub definitions: Vec<usize>,
    /// Every `HumanActor {` that is a struct literal or a pattern.
    pub literals: Vec<usize>,
}

/// The one directory that may call `from_session`, and must, once.
const PERMISSIONS: &str = "crates/aurion-l4-practice/src/permissions";

/// The defining module of `HumanActor`: outside its test-only files it
/// names `from_session` only in its one definition and writes at most one
/// literal, the one inside that constructor.
const AUDIT: &str = "crates/aurion-l1-ledger/src/audit";

/// Tauri build output, the one folder inside `crates/` that is not read.
const GENERATED: &str = "crates/aurion-app/gen";

/// The test-only files of the defining module. Unit tests there may build
/// as many actors as they need.
const AUDIT_TEST_FILES: [&str; 2] = ["testing.rs", "tests.rs"];

/// Where the check puts the fixture in the copy of the tree.
const FIXTURE_CRATE: &str = "crates/aurion-l13-fixture";

/// The manifest of the synthetic crate. It is no workspace member: the
/// scan reads text and never builds it.
const FIXTURE_MANIFEST: &str = "[package]
name = \"aurion-l13-fixture\"
version = \"0.0.0\"
edition = \"2024\"
publish = false
";

/// The words before a `HumanActor {` that make it a type, not a literal:
/// the return type before a function body, an impl header, a definition.
const TYPE_POSITION: [&str; 3] = ["impl", "for", "struct"];

/// The word that ends just before `index`, white space skipped, if any.
fn previous_word(code: &[char], index: usize) -> Option<String> {
    let end = code[..index]
        .iter()
        .rposition(|character| !character.is_whitespace())?
        + 1;
    let start = code[..end]
        .iter()
        .rposition(|character| !is_identifier(*character))
        .map_or(0, |position| position + 1);
    (start < end).then(|| code[start..end].iter().collect())
}

/// Where the path that ends with the word at `index` begins, so that
/// `crate::audit::HumanActor` is read like `HumanActor`.
fn path_start(code: &[char], index: usize) -> usize {
    let mut start = index;
    loop {
        let Some(last) = code[..start]
            .iter()
            .rposition(|character| !character.is_whitespace())
        else {
            return start;
        };
        if last == 0 || code[last] != ':' || code[last - 1] != ':' {
            return start;
        }
        let colons = last - 1;
        let segment_end = code[..colons]
            .iter()
            .rposition(|character| !character.is_whitespace())
            .map_or(0, |position| position + 1);
        let segment_start = code[..segment_end]
            .iter()
            .rposition(|character| !is_identifier(*character))
            .map_or(0, |position| position + 1);
        // A leading `::` has no segment before it.
        start = if segment_start < segment_end {
            segment_start
        } else {
            colons
        };
    }
}

/// The position of the last character before `index` that is not white
/// space.
fn last_visible(code: &[char], index: usize) -> Option<usize> {
    code[..index]
        .iter()
        .rposition(|character| !character.is_whitespace())
}

/// Where a reference type that ends with the path at `start` begins: the
/// `&`, `mut` and lifetimes of `&'a mut HumanActor` are read through.
fn reference_start(code: &[char], start: usize) -> usize {
    let mut start = start;
    loop {
        let Some(last) = last_visible(code, start) else {
            return start;
        };
        if code[last] == '&' {
            start = last;
            continue;
        }
        let word_start = code[..=last]
            .iter()
            .rposition(|character| !is_identifier(*character))
            .map_or(0, |position| position + 1);
        if word_start > last {
            return start;
        }
        let word: String = code[word_start..=last].iter().collect();
        if word == "mut" {
            start = word_start;
        } else if word_start > 0 && code[word_start - 1] == '\'' {
            start = word_start - 1;
        } else {
            return start;
        }
    }
}

/// For the `>` at `close`, the position of the `<` that opens it.
fn generics_open(code: &[char], close: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for index in (0..=close).rev() {
        match code[index] {
            // The `>` of an arrow inside the generics opens nothing.
            '>' if index > 0 && code[index - 1] == '-' => {}
            '>' => depth += 1,
            '<' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the `HumanActor` at `index` stands where a type is named.
fn is_type_position(code: &[char], index: usize) -> bool {
    let start = reference_start(code, path_start(code, index));
    let Some(last) = last_visible(code, start) else {
        return false;
    };
    if code[last] == '>' {
        if last > 0 && code[last - 1] == '-' {
            return true;
        }
        // `impl<'a> HumanActor {`: an impl header with its generics.
        return generics_open(code, last)
            .and_then(|open| previous_word(code, open))
            .is_some_and(|word| word == "impl");
    }
    previous_word(code, start).is_some_and(|word| TYPE_POSITION.contains(&word.as_str()))
}

/// The construction sites in the code of `text`.
pub fn sites(text: &str) -> Sites {
    let code = code_only(&classify_rust(text));
    let mut found = Sites::default();
    for index in whole_words(&code, "from_session") {
        let line = line_of(&code, index);
        found.uses.push(line);
        if previous_word(&code, index).as_deref() == Some("fn") {
            found.definitions.push(line);
        }
    }
    for index in whole_words(&code, "HumanActor") {
        if next_visible(&code, index + "HumanActor".len()) == Some('{')
            && !is_type_position(&code, index)
        {
            found.literals.push(line_of(&code, index));
        }
    }
    found
}

/// `path` relative to `root`, with `/` between its parts, as faults name it.
fn label(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether `path` names Rust source. The case of the extension is
/// ignored: on a file system that ignores case, `mod foo;` finds `foo.RS`.
fn is_rust_source(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
}

/// Every Rust source file under `directory`, at any depth, in a fixed
/// order, `skipped` left out. Every other folder is entered: rustc
/// compiles a module from a folder named `target` or `gen` like from any
/// other.
fn rust_files_under(
    directory: &Path,
    skipped: &Path,
    files: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let entries =
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", directory.display()))?;
        let path = entry.path();
        if path.is_dir() {
            if path != skipped {
                rust_files_under(&path, skipped, files)?;
            }
        } else if is_rust_source(&path) {
            files.push(path);
        }
    }
    files.sort();
    Ok(())
}

/// The directories under `root/crates`, whatever their names, in a fixed
/// order, xtask left out: it holds the scanned words as its own text.
fn crate_directories(root: &Path) -> Result<Vec<PathBuf>, String> {
    let crates = root.join("crates");
    if !crates.is_dir() {
        return Ok(Vec::new());
    }
    let entries =
        fs::read_dir(&crates).map_err(|error| format!("{}: {error}", crates.display()))?;
    let mut directories = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", crates.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != "xtask" && entry.path().is_dir() {
            directories.push(entry.path());
        }
    }
    directories.sort();
    Ok(directories)
}

/// The scanned Rust files of the tree with their labels. The one folder of
/// build output inside `crates/` is the Tauri output of `aurion-app`; the
/// workspace build folder `target/` lies outside `crates/`.
fn scanned_files(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let generated = root.join(GENERATED);
    let mut files = Vec::new();
    for directory in crate_directories(root)? {
        let mut found = Vec::new();
        rust_files_under(&directory, &generated, &mut found)?;
        files.extend(found.into_iter().map(|file| (label(root, &file), file)));
    }
    Ok(files)
}

/// A list of sites, `path:line` each, for a fault that names them all.
fn site_list(sites: &[String]) -> String {
    if sites.is_empty() {
        String::new()
    } else {
        format!(": {}", sites.join(", "))
    }
}

/// The faults of the tree rooted at `root`.
pub fn tree_faults(root: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    for target in [PERMISSIONS, AUDIT] {
        if !root.join(target).is_dir() {
            faults.push(format!("{target}/ is missing"));
        }
    }
    let files = match scanned_files(root) {
        Ok(files) => files,
        Err(error) => {
            faults.push(error);
            return faults;
        }
    };

    let mut permission_sites = Vec::new();
    // Outside the test-only files of `audit`: every use of `from_session`,
    // with whether it is the `fn` definition, and every literal.
    let mut audit_uses: Vec<(String, bool)> = Vec::new();
    let mut audit_literals = Vec::new();
    for (file, path) in files {
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                faults.push(format!("{file}: {error}"));
                continue;
            }
        };
        // The scan cannot see code that another file pulls in; no_net
        // refuses the same two forms for its own reason (INV-A02).
        faults.extend(
            no_net::inclusion_faults(&file, &text)
                .into_iter()
                .map(|fault| format!("{fault}, which this scan cannot read")),
        );
        let found = sites(&text);
        let relative = Path::new(&file);
        if relative.starts_with(PERMISSIONS) {
            permission_sites.extend(found.uses.iter().map(|line| format!("{file}:{line}")));
        } else if relative.starts_with(AUDIT) {
            let test_only = path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy().to_lowercase();
                AUDIT_TEST_FILES.contains(&name.as_str())
            });
            if !test_only {
                audit_uses.extend(
                    found
                        .uses
                        .iter()
                        .map(|line| (format!("{file}:{line}"), found.definitions.contains(line))),
                );
                audit_literals.extend(found.literals.iter().map(|line| format!("{file}:{line}")));
            }
        } else {
            let mut lines = found.uses.clone();
            lines.dedup();
            for line in lines {
                faults.push(format!(
                    "{file}:{line} uses from_session outside {PERMISSIONS}/ and {AUDIT}/"
                ));
            }
            let mut lines = found.literals.clone();
            lines.dedup();
            for line in lines {
                faults.push(format!(
                    "{file}:{line} writes a HumanActor {{ literal or pattern outside {PERMISSIONS}/ and {AUDIT}/"
                ));
            }
        }
    }
    if root.join(PERMISSIONS).is_dir() && permission_sites.len() != 1 {
        let count = if permission_sites.is_empty() {
            "no use".to_owned()
        } else {
            format!("{} uses", permission_sites.len())
        };
        faults.push(format!(
            "{PERMISSIONS}/ holds {count} of from_session, not exactly one construction site{}",
            site_list(&permission_sites)
        ));
    }
    // A wrapper, a function pointer or a second literal in `audit` would be
    // a second construction path that no other file names.
    let one_definition = matches!(audit_uses.as_slice(), [(_, true)]);
    if root.join(AUDIT).is_dir() && !one_definition {
        let definitions = audit_uses
            .iter()
            .filter(|(_, definition)| *definition)
            .count();
        let sites: Vec<String> = audit_uses.into_iter().map(|(site, _)| site).collect();
        faults.push(format!(
            "{AUDIT}/ outside testing.rs and tests.rs names from_session {} times with \
             {definitions} fn from_session definitions; it must name it once, in that \
             definition{}",
            sites.len(),
            site_list(&sites)
        ));
    }
    if audit_literals.len() > 1 {
        faults.push(format!(
            "{AUDIT}/ outside testing.rs and tests.rs holds {} HumanActor {{ literals, \
             at most one{}",
            audit_literals.len(),
            site_list(&audit_literals)
        ));
    }
    faults
}

/// What the scan of the copy found, read against the fixture text: the
/// fixture fails as intended only when a fault names one of its own sites.
pub fn fixture_verdict(faults: Result<Vec<String>, String>, fixture: &str) -> FixtureResult {
    let faults = match faults {
        Err(error) => return FixtureResult::FailedOtherwise(error),
        Ok(faults) if faults.is_empty() => return FixtureResult::DidNotFail,
        Ok(faults) => faults,
    };
    let found = sites(fixture);
    let own: Vec<String> = found
        .uses
        .iter()
        .chain(&found.literals)
        .map(|line| format!("{FIXTURE_CRATE}/src/lib.rs:{line} "))
        .collect();
    let named: Vec<String> = faults
        .iter()
        .filter(|fault| own.iter().any(|site| fault.starts_with(site.as_str())))
        .cloned()
        .collect();
    if named.is_empty() {
        FixtureResult::FailedOtherwise(faults.join("; "))
    } else {
        FixtureResult::FailedAsIntended(named.join("; "))
    }
}

/// Copies the tree, adds the synthetic crate made from `fixture` and scans
/// the copy. Returns the fixture text with the faults.
fn scan_copy_with_fixture(app: &Path, fixture: &Path) -> Result<(String, Vec<String>), String> {
    let text =
        fs::read_to_string(fixture).map_err(|error| format!("{}: {error}", fixture.display()))?;
    let copy =
        TreeCopy::of(app).map_err(|error| format!("the tree could not be copied: {error}"))?;
    let crate_directory = copy.path().join(FIXTURE_CRATE);
    let source = crate_directory.join("src");
    let written = fs::create_dir_all(&source)
        .and_then(|()| fs::write(crate_directory.join("Cargo.toml"), FIXTURE_MANIFEST))
        .and_then(|()| fs::write(source.join("lib.rs"), &text));
    written.map_err(|error| {
        format!(
            "the fixture crate could not be written to {}: {error}",
            crate_directory.display()
        )
    })?;
    Ok((text, tree_faults(copy.path())))
}

/// Runs the check on `app` and on a copy of it that holds `fixture` as a
/// synthetic crate.
pub fn check_with(app: &Path, fixture: &Path) -> Checked {
    let tree = tree_faults(app);
    let fixture = match scan_copy_with_fixture(app, fixture) {
        Ok((text, faults)) => fixture_verdict(Ok(faults), &text),
        Err(error) => fixture_verdict(Err(error), ""),
    };
    Checked { tree, fixture }
}

/// Runs the check on the tree and on its committed fixture.
pub fn check(app: &Path) -> Checked {
    check_with(app, &fixture_path(app))
}

/// The committed fixture.
fn fixture_path(app: &Path) -> PathBuf {
    app.join("crates")
        .join("xtask")
        .join("fixtures")
        .join("l13_human_actor.rs")
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUDIT: &str = "crates/aurion-l1-ledger/src/audit/mod.rs";
    const PERMISSIONS: &str = "crates/aurion-l4-practice/src/permissions/mod.rs";

    const DEFINITION: &str = "\
pub struct HumanActor {
    user_id: UserId,
}

impl HumanActor {
    #[doc(hidden)]
    pub fn from_session(user_id: UserId) -> HumanActor {
        HumanActor { user_id }
    }
}
";

    const CALL: &str = "\
use aurion_l1_ledger::audit::{HumanActor, UserId};

fn built_in_actor() -> Result<HumanActor, Error> {
    Ok(HumanActor::from_session(UserId(1)))
}
";

    /// A scratch tree with the defining module and the one call.
    fn good_tree() -> TreeCopy {
        let tree = TreeCopy::fresh_directory().expect("a scratch tree");
        write(&tree, AUDIT, DEFINITION);
        write(&tree, PERMISSIONS, CALL);
        tree
    }

    fn write(tree: &TreeCopy, file: &str, text: &str) {
        let path = tree.path().join(file);
        fs::create_dir_all(path.parent().expect("a parent")).expect("directories");
        fs::write(path, text).expect("a file");
    }

    fn one_fault(tree: &TreeCopy, names: &str) -> String {
        let faults = tree_faults(tree.path());
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains(names), "{faults:?}");
        faults[0].clone()
    }

    #[test]
    fn a_call_an_import_and_a_definition_are_uses() {
        let found = sites(DEFINITION);
        assert_eq!(found.uses, [7]);
        assert_eq!(found.definitions, [7]);
        assert_eq!(found.literals, [8]);

        let found = sites(CALL);
        assert_eq!(found.uses, [4]);
        assert_eq!(found.definitions, Vec::<usize>::new());
        assert_eq!(found.literals, Vec::<usize>::new());

        let found = sites("use aurion_l1_ledger::audit::HumanActor::from_session;\n");
        assert_eq!(found.uses, [1]);
        let found = sites("let make = HumanActor::r#from_session;\nlet a = from_session (x);\n");
        assert_eq!(found.uses, [1, 2]);
        let found = sites("fn from_session_like() {}\nlet a = my_from_session();\n");
        assert_eq!(found.uses, Vec::<usize>::new());
    }

    #[test]
    fn a_struct_literal_and_a_pattern_are_literals() {
        for text in [
            "let a = HumanActor { user_id, session_ref };",
            "let a = HumanActor{ user_id };",
            "let a = audit::HumanActor { user_id };",
            "let a = crate::audit::HumanActor {\n    user_id };",
            "let HumanActor { user_id, .. } = actor;",
            "match actor { HumanActor { .. } => {} }",
            "let a = HumanActor /* why */ { user_id };",
            "let a = &audit::HumanActor { user_id };",
            "let a = &mut HumanActor { user_id };",
            "let v: Vec<u8> = f(); let a = HumanActor { user_id };",
        ] {
            assert_eq!(sites(text).literals, [1], "{text}");
        }
    }

    #[test]
    fn a_type_position_is_no_literal() {
        for text in [
            "fn make() -> HumanActor {\n    todo!()\n}",
            "fn make() -> audit::HumanActor { todo!() }",
            "impl HumanActor {\n}",
            "impl crate::audit::HumanActor { }",
            "impl From<Session> for HumanActor {\n}",
            "impl<T> Clone for HumanActor { }",
            "pub struct HumanActor {\n    user_id: UserId,\n}",
            "fn f(actor: &HumanActor) -> Result<HumanActor, E> { todo!() }",
            "let actors: Vec<HumanActor> = Vec::new();",
            "fn actor(&self) -> &HumanActor {\n    &self.actor\n}",
            "fn actor(&mut self) -> &mut HumanActor { &mut self.actor }",
            "fn actor<'a>(&'a self) -> &'a HumanActor { &self.actor }",
            "fn actor<'a>(&'a mut self) -> &'a mut audit::HumanActor { todo!() }",
            "impl<'a> HumanActor {\n}",
            "impl<T: Into<UserId>> crate::audit::HumanActor { }",
            "impl From<&Session> for &HumanActor { }",
        ] {
            assert_eq!(sites(text).literals, Vec::<usize>::new(), "{text}");
        }
    }

    #[test]
    fn comments_doc_comments_and_strings_are_not_code() {
        let text = r#"
// HumanActor::from_session(user_id, session_ref)
/* HumanActor { user_id } */
/// HumanActor::from_session(user_id, session_ref)
//! ```compile_fail
//! HumanActor { user_id, session_ref }
//! ```
const A: &str = "HumanActor::from_session(x)";
const B: &str = r"HumanActor { user_id }";
"#;
        assert_eq!(sites(text), Sites::default());
    }

    #[test]
    fn the_good_tree_passes() {
        let tree = good_tree();
        assert_eq!(tree_faults(tree.path()), Vec::<String>::new());
    }

    #[test]
    fn other_uses_inside_the_two_directories_are_allowed() {
        let tree = good_tree();
        write(
            &tree,
            "crates/aurion-l1-ledger/src/audit/testing.rs",
            "pub(crate) fn test_actor() -> HumanActor {\n    HumanActor::from_session(UserId(1))\n}\n",
        );
        write(
            &tree,
            "crates/aurion-l4-practice/src/permissions/session.rs",
            "fn rebuild(a: HumanActor) { let HumanActor { .. } = a; }\n",
        );
        assert_eq!(tree_faults(tree.path()), Vec::<String>::new());
    }

    #[test]
    fn a_use_of_from_session_elsewhere_is_a_fault_that_names_the_site() {
        for (file, text) in [
            (
                "crates/aurion-cli/src/main.rs",
                "fn main() {\n    let _ = HumanActor::from_session(UserId(1));\n}\n",
            ),
            (
                "crates/aurion-app/src/main.rs",
                "\nuse aurion_l1_ledger::audit::HumanActor::from_session;\n",
            ),
            (
                "crates/aurion-l1-ledger/src/posting.rs",
                "\nfn f() { HumanActor::from_session(UserId(1)); }\n",
            ),
            (
                "crates/aurion-l4-practice/src/commands/mod.rs",
                "\nfn f() { HumanActor::from_session(UserId(1)); }\n",
            ),
            (
                "crates/aurion-l4-practice/tests/forge.rs",
                "\nfn f() { HumanActor::from_session(UserId(1)); }\n",
            ),
            (
                "crates/aurion-l1-ledger/benches/b.rs",
                "\nfn f() { HumanActor::from_session(UserId(1)); }\n",
            ),
            (
                "crates/aurion-l1-ledger/examples/e.rs",
                "\nfn f() { HumanActor::from_session(UserId(1)); }\n",
            ),
            (
                "crates/aurion-l1-ledger/build.rs",
                "\nfn main() { from_session(); }\n",
            ),
        ] {
            let tree = good_tree();
            write(&tree, file, text);
            let fault = one_fault(&tree, &format!("{file}:2"));
            assert!(fault.contains("from_session"), "{fault}");
        }
    }

    #[test]
    fn a_struct_literal_elsewhere_is_a_fault_that_names_the_site() {
        let tree = good_tree();
        let file = "crates/aurion-cli/src/forge.rs";
        write(
            &tree,
            file,
            "fn forge(user_id: UserId) -> HumanActor {\n    HumanActor { user_id }\n}\n",
        );
        let fault = one_fault(&tree, &format!("{file}:2"));
        assert!(fault.contains("HumanActor {"), "{fault}");

        let tree = good_tree();
        write(
            &tree,
            file,
            "fn read(actor: HumanActor) {\n    let HumanActor { .. } = actor;\n}\n",
        );
        one_fault(&tree, &format!("{file}:2"));
    }

    #[test]
    fn a_type_position_elsewhere_is_no_fault() {
        let tree = good_tree();
        write(
            &tree,
            "crates/aurion-l1-ledger/src/posting.rs",
            "\
use crate::audit::HumanActor;
fn actor_of(session: &Session) -> HumanActor {
    session.actor()
}
impl From<Session> for HumanActor {
}
// HumanActor { user_id } is not code here.
",
        );
        assert_eq!(tree_faults(tree.path()), Vec::<String>::new());
    }

    #[test]
    fn build_output_and_xtask_are_not_scanned() {
        let tree = good_tree();
        let forged = "fn f() { HumanActor::from_session(UserId(1)); }\n";
        write(&tree, "target/debug/build/out.rs", forged);
        write(&tree, "crates/aurion-app/gen/schemas/out.rs", forged);
        write(&tree, "crates/xtask/src/human_actor.rs", forged);
        write(&tree, "crates/xtask/fixtures/l13_human_actor.rs", forged);
        write(&tree, "crates/aurion-cli/src/notes.txt", forged);
        assert_eq!(tree_faults(tree.path()), Vec::<String>::new());
    }

    #[test]
    fn a_folder_named_like_build_output_is_still_scanned() {
        let forged = "\nfn f() { HumanActor::from_session(UserId(1)); }\n";
        for file in [
            "crates/aurion-l4-practice/src/commands/target/mod.rs",
            "crates/aurion-l1-ledger/target/out.rs",
            "crates/aurion-cli/gen/x.rs",
            "crates/aurion-l1-ledger/src/gen/x.rs",
        ] {
            let tree = good_tree();
            write(&tree, file, forged);
            one_fault(&tree, &format!("{file}:2"));
        }
    }

    #[test]
    fn an_extension_in_another_case_is_rust_source() {
        for file in [
            "crates/aurion-cli/src/foo.RS",
            "crates/aurion-cli/src/bar.Rs",
        ] {
            let tree = good_tree();
            write(
                &tree,
                file,
                "\nfn f() { HumanActor::from_session(UserId(1)); }\n",
            );
            one_fault(&tree, &format!("{file}:2"));
        }
    }

    #[test]
    fn a_crate_of_any_name_is_scanned() {
        let tree = good_tree();
        let file = "crates/ledger-tools/src/lib.rs";
        write(
            &tree,
            file,
            "\nfn f() { HumanActor::from_session(UserId(1)); }\n",
        );
        one_fault(&tree, &format!("{file}:2"));
    }

    #[test]
    fn the_defining_module_has_one_construction_path() {
        for (file, text, names) in [
            (
                "crates/aurion-l1-ledger/src/audit/make.rs",
                "\npub const MAKE: fn(UserId) -> HumanActor = HumanActor::from_session;\n",
                "crates/aurion-l1-ledger/src/audit/make.rs:2",
            ),
            (
                "crates/aurion-l1-ledger/src/audit/wrap.rs",
                "\npub fn wrap(u: UserId) -> HumanActor { HumanActor::from_session(u) }\n",
                "crates/aurion-l1-ledger/src/audit/wrap.rs:2",
            ),
            (
                "crates/aurion-l1-ledger/src/audit/from.rs",
                "impl From<UserId> for HumanActor {\n    fn from(user_id: UserId) -> Self {\n        HumanActor { user_id }\n    }\n}\n",
                "crates/aurion-l1-ledger/src/audit/from.rs:3",
            ),
        ] {
            let tree = good_tree();
            write(&tree, file, text);
            let fault = one_fault(&tree, names);
            assert!(
                fault.contains("crates/aurion-l1-ledger/src/audit/"),
                "{fault}"
            );
        }

        // The test-only files may build actors as they need.
        let tree = good_tree();
        let tests = "fn a() -> HumanActor { HumanActor::from_session(UserId(1)) }\n\
                     fn b(user_id: UserId) -> HumanActor { HumanActor { user_id } }\n";
        write(&tree, "crates/aurion-l1-ledger/src/audit/testing.rs", tests);
        write(&tree, "crates/aurion-l1-ledger/src/audit/tests.rs", tests);
        assert_eq!(tree_faults(tree.path()), Vec::<String>::new());
    }

    #[test]
    fn permissions_must_hold_exactly_one_site() {
        let tree = TreeCopy::fresh_directory().expect("a scratch tree");
        write(&tree, AUDIT, DEFINITION);
        write(
            &tree,
            PERMISSIONS,
            "use aurion_l1_ledger::audit::HumanActor;\n",
        );
        let fault = one_fault(&tree, "crates/aurion-l4-practice/src/permissions/");
        assert!(fault.contains("no "), "{fault}");

        let tree = good_tree();
        write(
            &tree,
            "crates/aurion-l4-practice/src/permissions/second.rs",
            "\nfn again() -> HumanActor { HumanActor::from_session(UserId(2)) }\n",
        );
        let fault = one_fault(&tree, "crates/aurion-l4-practice/src/permissions/");
        assert!(fault.contains(&format!("{PERMISSIONS}:4")), "{fault}");
        assert!(
            fault.contains("crates/aurion-l4-practice/src/permissions/second.rs:2"),
            "{fault}"
        );
    }

    #[test]
    fn the_defining_module_must_define_from_session_once() {
        let tree = TreeCopy::fresh_directory().expect("a scratch tree");
        write(&tree, AUDIT, "pub struct HumanActor;\n");
        write(&tree, PERMISSIONS, CALL);
        let fault = one_fault(&tree, "crates/aurion-l1-ledger/src/audit/");
        assert!(fault.contains("fn from_session"), "{fault}");

        let tree = good_tree();
        write(
            &tree,
            "crates/aurion-l1-ledger/src/audit/again.rs",
            "impl HumanActor {\n    pub fn from_session() -> HumanActor { todo!() }\n}\n",
        );
        let fault = one_fault(&tree, "crates/aurion-l1-ledger/src/audit/");
        assert!(fault.contains(&format!("{AUDIT}:7")), "{fault}");
        assert!(
            fault.contains("crates/aurion-l1-ledger/src/audit/again.rs:2"),
            "{fault}"
        );
    }

    #[test]
    fn a_missing_target_is_a_fault_that_names_the_path() {
        let tree = TreeCopy::fresh_directory().expect("a scratch tree");
        let faults = tree_faults(tree.path());
        assert_eq!(faults.len(), 2, "{faults:?}");
        assert!(
            faults[0].contains("crates/aurion-l4-practice/src/permissions")
                && faults[0].contains("missing"),
            "{faults:?}"
        );
        assert!(
            faults[1].contains("crates/aurion-l1-ledger/src/audit")
                && faults[1].contains("missing"),
            "{faults:?}"
        );

        write(&tree, AUDIT, DEFINITION);
        one_fault(&tree, "crates/aurion-l4-practice/src/permissions");
    }

    #[test]
    fn code_pulled_in_from_another_file_is_a_fault() {
        for text in [
            "#[path = \"../../../xtask/fixtures/l13_human_actor.rs\"]\nmod forged;\n",
            "include!(\"forged.rs\");\n",
        ] {
            let tree = good_tree();
            write(&tree, "crates/aurion-cli/src/lib.rs", text);
            one_fault(&tree, "crates/aurion-cli/src/lib.rs:1");
        }
    }

    #[test]
    fn the_fixture_fails_only_for_its_own_site() {
        let fixture = include_str!("../fixtures/l13_human_actor.rs");
        let own = "crates/aurion-l13-fixture/src/lib.rs:4 uses from_session".to_owned();
        match fixture_verdict(Ok(vec![own.clone()]), fixture) {
            FixtureResult::FailedAsIntended(named) => assert!(named.contains(&own), "{named}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            fixture_verdict(Ok(Vec::new()), fixture),
            FixtureResult::DidNotFail
        );
        let elsewhere = "crates/aurion-cli/src/main.rs:4 uses from_session".to_owned();
        assert!(matches!(
            fixture_verdict(Ok(vec![elsewhere]), fixture),
            FixtureResult::FailedOtherwise(_)
        ));
        let other_line = "crates/aurion-l13-fixture/src/lib.rs:1 uses from_session".to_owned();
        assert!(matches!(
            fixture_verdict(Ok(vec![other_line]), fixture),
            FixtureResult::FailedOtherwise(_)
        ));
        assert_eq!(
            fixture_verdict(Err("no copy".to_owned()), fixture),
            FixtureResult::FailedOtherwise("no copy".to_owned())
        );
    }

    #[test]
    fn the_check_passes_on_a_good_tree_with_the_committed_fixture() {
        let tree = good_tree();
        let fixture = tree.path().join("fixture.rs");
        fs::write(&fixture, include_str!("../fixtures/l13_human_actor.rs")).expect("a file");
        let checked = check_with(tree.path(), &fixture);
        assert_eq!(checked.tree, Vec::<String>::new());
        match &checked.fixture {
            FixtureResult::FailedAsIntended(named) => assert!(
                named.contains("crates/aurion-l13-fixture/src/lib.rs:4"),
                "{named}"
            ),
            other => panic!("{other:?}"),
        }
        assert_eq!(checked.entry("INV-L13").result, "PASS");
        assert!(
            !tree.path().join("crates/aurion-l13-fixture").exists(),
            "the synthetic crate is added to the copy only"
        );
    }

    #[test]
    fn a_fixture_that_does_not_fail_gives_fail() {
        let tree = good_tree();
        let fixture = tree.path().join("fixture.rs");
        fs::write(&fixture, "pub fn honest() {}\n").expect("a file");
        let checked = check_with(tree.path(), &fixture);
        assert_eq!(checked.fixture, FixtureResult::DidNotFail);
        assert_eq!(checked.entry("INV-L13").result, "FAIL");

        let missing = tree.path().join("no-such-fixture.rs");
        let checked = check_with(tree.path(), &missing);
        assert!(matches!(checked.fixture, FixtureResult::FailedOtherwise(_)));
        assert_eq!(checked.entry("INV-L13").result, "FAIL");
    }

    #[test]
    fn the_live_tree_passes() {
        let app = crate::paths::app_dir();
        assert_eq!(tree_faults(&app), Vec::<String>::new());
        assert!(fixture_path(&app).is_file());
    }
}
