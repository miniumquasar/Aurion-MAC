//! `check-redacted-payload` (INV-R12): `RedactedPayload` has one construction site.
//!
//! The type is owned by `l0.egress`. Outside that module and outside test code, the only code that
//! may build one is `l5.proposal.redact` (`RedactedPayload::new` or a struct literal), once; the
//! defining module has exactly one function that returns one. `allowed_loopback_port` is set, outside
//! test code and the `aurion-cli` harness, only in the `matcher` of `aurion-l5-review`, where
//! `classify_with_model` lives (D-195). The scan reads the Rust files of every crate but xtask's
//! and skips comments, doc comments and strings.

use std::fs;
use std::path::{Path, PathBuf};

use crate::report::{Checked, FixtureResult};
use crate::source_text::{classify_rust, code_only, is_identifier, line_of, next_visible, whole_words};
use crate::tree_copy::TreeCopy;

/// The defining module of the payload.
const EGRESS_FILE: &str = "crates/aurion-l0-platform/src/egress.rs";
const EGRESS_DIR: &str = "crates/aurion-l0-platform/src/egress";
/// The one file that builds a payload.
const REDACT_SITE: &str = "crates/aurion-l5-review/src/proposal/redact.rs";
/// Where `allowed_loopback_port` may be set outside test code.
const MATCHER_FILE: &str = "crates/aurion-l5-review/src/matcher.rs";
const MATCHER_DIR: &str = "crates/aurion-l5-review/src/matcher";
/// The harness may set the port to drive the gate; it is test code of the product.
const HARNESS: &str = "crates/aurion-cli";
const FIXTURE_CRATE: &str = "crates/aurion-r12-fixture";
const GENERATED: &str = "crates/aurion-app/gen";
const FIXTURE_MANIFEST: &str = "[package]
name = \"aurion-r12-fixture\"
version = \"0.0.0\"
edition = \"2024\"
publish = false
";

/// The sites of one file, as lines counted from one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Sites {
    /// `RedactedPayload::new` and `RedactedPayload {` literals.
    pub constructions: Vec<usize>,
    /// `allowed_loopback_port:` field initialisers (a definition has `pub` before it).
    pub port_sets: Vec<usize>,
}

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

fn is_type_position(code: &[char], index: usize) -> bool {
    let Some(last) = code[..index]
        .iter()
        .rposition(|character| !character.is_whitespace())
    else {
        return false;
    };
    if code[last] == '>' && last > 0 && code[last - 1] == '-' {
        return true;
    }
    previous_word(code, index).is_some_and(|word| ["impl", "struct", "for"].contains(&word.as_str()))
}

/// The construction sites in the code of `text`.
pub fn sites(text: &str) -> Sites {
    let code = code_only(&classify_rust(text));
    let mut found = Sites::default();
    let word = "RedactedPayload";
    for index in whole_words(&code, word) {
        let after: String = code[index + word.len()..]
            .iter()
            .skip_while(|character| character.is_whitespace())
            .take(5)
            .collect();
        let literal = next_visible(&code, index + word.len()) == Some('{')
            && !is_type_position(&code, index);
        if after.starts_with("::new") || literal {
            found.constructions.push(line_of(&code, index));
        }
    }
    for index in whole_words(&code, "allowed_loopback_port") {
        if next_visible(&code, index + "allowed_loopback_port".len()) == Some(':')
            && previous_word(&code, index).as_deref() != Some("pub")
        {
            found.port_sets.push(line_of(&code, index));
        }
    }
    found
}

/// The number of `fn`s in `impl RedactedPayload { .. }` whose return type is `Self` or
/// `RedactedPayload`.
fn constructors_in_impl(text: &str) -> usize {
    let code = code_only(&classify_rust(text));
    let whole: String = code.iter().collect();
    let Some(start) = whole.find("impl RedactedPayload") else {
        return 0;
    };
    let Some(open) = whole[start..].find('{') else {
        return 0;
    };
    let mut depth = 0_usize;
    let mut end = whole.len();
    for (offset, character) in whole[start + open..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = start + open + offset;
                    break;
                }
            }
            _ => {}
        }
    }
    let body = &whole[start + open..end];
    body.split("fn ")
        .skip(1)
        .filter(|function| {
            let signature = function.split('{').next().unwrap_or("");
            signature
                .split("->")
                .nth(1)
                .is_some_and(|ret| ret.contains("Self") || ret.contains("RedactedPayload"))
        })
        .count()
}

fn label(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn is_test_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name == "tests.rs"
        || name == "testing.rs"
        || name.ends_with("_tests.rs")
        || path.components().any(|part| part.as_os_str() == "tests")
}

fn rust_files(directory: &Path, skipped: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("{}: {error}", directory.display()))?
            .path();
        if path.is_dir() {
            if path != skipped {
                rust_files(&path, skipped, files)?;
            }
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
        {
            files.push(path);
        }
    }
    files.sort();
    Ok(())
}

fn scanned_files(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let crates = root.join("crates");
    let mut out = Vec::new();
    if !crates.is_dir() {
        return Ok(out);
    }
    let generated = root.join(GENERATED);
    let mut directories: Vec<PathBuf> = fs::read_dir(&crates)
        .map_err(|error| format!("{}: {error}", crates.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && path.file_name().is_some_and(|name| name != "xtask"))
        .collect();
    directories.sort();
    for directory in directories {
        let mut found = Vec::new();
        rust_files(&directory, &generated, &mut found)?;
        out.extend(found.into_iter().map(|file| (label(root, &file), file)));
    }
    Ok(out)
}

/// The faults of the tree rooted at `root`.
pub fn tree_faults(root: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    if !root.join(EGRESS_FILE).is_file() {
        faults.push(format!("{EGRESS_FILE} is missing"));
    }
    let files = match scanned_files(root) {
        Ok(files) => files,
        Err(error) => {
            faults.push(error);
            return faults;
        }
    };
    let mut redact_sites = 0;
    for (file, path) in files {
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                faults.push(format!("{file}: {error}"));
                continue;
            }
        };
        let relative = Path::new(&file);
        let defining = file == EGRESS_FILE || relative.starts_with(EGRESS_DIR);
        if file == EGRESS_FILE {
            let count = constructors_in_impl(&text);
            if count != 1 {
                faults.push(format!(
                    "{EGRESS_FILE} has {count} functions that return a RedactedPayload, not exactly one"
                ));
            }
        }
        if defining || is_test_file(&path) {
            continue;
        }
        let found = sites(&text);
        if file == REDACT_SITE {
            redact_sites += found.constructions.len();
        } else {
            for line in &found.constructions {
                faults.push(format!(
                    "{file}:{line} builds a RedactedPayload outside {REDACT_SITE}"
                ));
            }
        }
        let port_allowed = file == MATCHER_FILE
            || relative.starts_with(MATCHER_DIR)
            || relative.starts_with(HARNESS);
        if !port_allowed {
            for line in &found.port_sets {
                faults.push(format!(
                    "{file}:{line} sets allowed_loopback_port outside l5.matcher.classify_with_model"
                ));
            }
        }
    }
    if root.join(REDACT_SITE).is_file() && redact_sites != 1 {
        faults.push(format!(
            "{REDACT_SITE} builds {redact_sites} RedactedPayloads, not exactly one"
        ));
    }
    faults
}

fn fixture_verdict(faults: Result<Vec<String>, String>, fixture: &str) -> FixtureResult {
    let faults = match faults {
        Err(error) => return FixtureResult::FailedOtherwise(error),
        Ok(faults) if faults.is_empty() => return FixtureResult::DidNotFail,
        Ok(faults) => faults,
    };
    let found = sites(fixture);
    let own: Vec<String> = found
        .constructions
        .iter()
        .chain(&found.port_sets)
        .map(|line| format!("{FIXTURE_CRATE}/src/lib.rs:{line} "))
        .collect();
    let named: Vec<String> = faults
        .iter()
        .filter(|fault| own.iter().any(|site| fault.starts_with(site.as_str())))
        .cloned()
        .collect();
    // The fixture holds both a forged payload and a stray port: both must be named.
    if named.len() >= 2 {
        FixtureResult::FailedAsIntended(named.join("; "))
    } else {
        FixtureResult::FailedOtherwise(faults.join("; "))
    }
}

fn scan_copy_with_fixture(app: &Path, fixture: &Path) -> Result<(String, Vec<String>), String> {
    let text =
        fs::read_to_string(fixture).map_err(|error| format!("{}: {error}", fixture.display()))?;
    let copy =
        TreeCopy::of(app).map_err(|error| format!("the tree could not be copied: {error}"))?;
    let crate_directory = copy.path().join(FIXTURE_CRATE);
    let source = crate_directory.join("src");
    fs::create_dir_all(&source)
        .and_then(|()| fs::write(crate_directory.join("Cargo.toml"), FIXTURE_MANIFEST))
        .and_then(|()| fs::write(source.join("lib.rs"), &text))
        .map_err(|error| format!("the fixture crate could not be written: {error}"))?;
    Ok((text, tree_faults(copy.path())))
}

/// Runs the check on the tree and on its committed fixture.
pub fn check(app: &Path) -> Checked {
    let tree = tree_faults(app);
    let fixture_path = app
        .join("crates")
        .join("xtask")
        .join("fixtures")
        .join("r12_redacted_payload.rs");
    let fixture = match scan_copy_with_fixture(app, &fixture_path) {
        Ok((text, faults)) => fixture_verdict(Ok(faults), &text),
        Err(error) => fixture_verdict(Err(error), ""),
    };
    Checked { tree, fixture }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_and_a_literal_are_constructions_and_a_type_is_not() {
        let found = sites(
            "fn a() -> RedactedPayload {\n    RedactedPayload::new(v)\n}\nfn b() { let p = RedactedPayload { body }; }\nimpl RedactedPayload {}\nstruct RedactedPayload {}\n",
        );
        assert_eq!(found.constructions, [2, 4]);
    }

    #[test]
    fn a_port_initialiser_is_a_set_and_a_definition_is_not() {
        let found = sites("pub struct R { pub allowed_loopback_port: Option<u16> }\nlet r = R { allowed_loopback_port: Some(1) };\n");
        assert_eq!(found.port_sets, [2]);
    }

    #[test]
    fn one_constructor_in_the_impl_is_counted() {
        let one = "impl RedactedPayload {\n pub fn new(a: u8) -> Self { Self {} }\n pub fn body(&self) -> &[u8] { &[] }\n}\n";
        assert_eq!(constructors_in_impl(one), 1);
        let two = "impl RedactedPayload {\n pub fn new() -> Self { Self {} }\n pub fn forged() -> RedactedPayload { x }\n}\n";
        assert_eq!(constructors_in_impl(two), 2);
    }

    #[test]
    fn the_committed_fixture_names_both_of_its_sites() {
        let text = include_str!("../fixtures/r12_redacted_payload.rs");
        let found = sites(text);
        assert_eq!(found.constructions.len(), 1);
        assert_eq!(found.port_sets.len(), 1);
    }
}
