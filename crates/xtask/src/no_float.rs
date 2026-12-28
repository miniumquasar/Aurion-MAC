//! `check-no-float` (INV-M01): no float path in `aurion-money`.
//!
//! Two parts. Clippy runs on the crate, on the tree and on a temporary
//! copy with the float fixture appended to the crate root: the lints deny
//! float arithmetic and the float types. A scan of the crate's source text
//! then closes what a lint level cannot: a float literal handed to a
//! conversion, a float behind `cfg`, and an attribute that switches the
//! lints off.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::report::{Checked, FixtureResult};
use crate::source_text::{classify_rust, code_only, is_identifier, line_of, previous_visible};
use crate::tree_copy::TreeCopy;

/// The lint that the fixture must trip.
const FLOAT_LINT: &str = "clippy::float_arithmetic";

/// The float types. A name counts wherever it stands, also at the end of a
/// literal (`1_f64`) and of a method name (`to_f64`).
const FLOAT_TYPES: [&str; 2] = ["f32", "f64"];

/// Lints and lint groups that no attribute of the money crate may relax:
/// the float ban rests on them.
const GUARDED_LINTS: [&str; 7] = [
    "clippy::float_arithmetic",
    "clippy::disallowed_types",
    "clippy::disallowed_methods",
    "clippy::all",
    "clippy::style",
    "clippy::restriction",
    "warnings",
];

/// What a Clippy run on the copy means: the fixture counts as failing only
/// when Clippy exits non-zero and its output names the float lint (D-160).
pub fn fixture_result(clippy_passed: bool, output: &str) -> FixtureResult {
    if clippy_passed {
        FixtureResult::DidNotFail
    } else if output.contains(FLOAT_LINT) {
        FixtureResult::FailedAsIntended(format!("Clippy names {FLOAT_LINT}"))
    } else {
        FixtureResult::FailedOtherwise(summary(output))
    }
}

/// One line that says why a run failed: its first error line.
fn summary(output: &str) -> String {
    let lines = || {
        output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
    };
    lines()
        .find(|line| line.starts_with("error"))
        .or_else(|| lines().next_back())
        .unwrap_or("no output")
        .to_owned()
}

/// Whether a character is none, or neither part of an identifier nor of a
/// path: the edge of a whole name.
fn is_edge(character: Option<char>) -> bool {
    character.is_none_or(|character| !is_identifier(character) && character != ':')
}

/// The positions where `name` stands in `code` with `before` true of the
/// character before it and `after` true of the character after it.
fn names(
    code: &[char],
    name: &str,
    before: impl Fn(Option<char>) -> bool,
    after: impl Fn(Option<char>) -> bool,
) -> Vec<usize> {
    let name: Vec<char> = name.chars().collect();
    let mut positions = Vec::new();
    if code.len() < name.len() {
        return positions;
    }
    for start in 0..=code.len() - name.len() {
        let end = start + name.len();
        let previous = start.checked_sub(1).map(|index| code[index]);
        let next = code.get(end).copied();
        if code[start..end] == name[..] && before(previous) && after(next) {
            positions.push(start);
        }
    }
    positions
}

/// The positions of the float literals of `code`: `0.5`, `1.`, `2e3`.
fn float_literals(code: &[char]) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut index = 0;
    while index < code.len() {
        // A digit after one dot is a tuple field (`pair.0`); after two dots
        // it begins the end of a range (`..0.5`).
        let after_one_dot =
            index >= 1 && code[index - 1] == '.' && !(index >= 2 && code[index - 2] == '.');
        let starts_number = code[index].is_ascii_digit()
            && !after_one_dot
            && index
                .checked_sub(1)
                .is_none_or(|before| !is_identifier(code[before]));
        if !starts_number {
            index += 1;
            continue;
        }
        let start = index;
        // A literal in another base holds letters that are digits there.
        let other_base = code[index] == '0' && matches!(code.get(index + 1), Some('x' | 'o' | 'b'));
        while index < code.len() && (code[index].is_ascii_digit() || code[index] == '_') {
            index += 1;
        }
        let is_float = !other_base
            && match (code.get(index), code.get(index + 1), code.get(index + 2)) {
                // `0.5`, and `1.` with nothing of a method or a range after.
                (Some('.'), Some(after), _) => {
                    after.is_ascii_digit() || (!is_identifier(*after) && *after != '.')
                }
                (Some('.'), None, _) => true,
                // `2e3` and `2e-3`.
                (Some('e' | 'E'), Some(after), _) if after.is_ascii_digit() => true,
                (Some('e' | 'E'), Some('+' | '-'), Some(after)) => after.is_ascii_digit(),
                _ => false,
            };
        if is_float {
            positions.push(start);
        }
        // Past the rest of the literal: its suffix or its digits in
        // another base.
        while index < code.len() && is_identifier(code[index]) {
            index += 1;
        }
    }
    positions
}

/// The positions of the attributes that relax a guarded lint: `allow(...)`
/// or `expect(...)` in an attribute, naming one of `GUARDED_LINTS`. White
/// space changes nothing for the compiler, so none is expected anywhere.
fn relaxing_attributes(code: &[char]) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for level in ["allow", "expect"] {
        for start in names(code, level, is_edge, is_edge) {
            // In an attribute the level follows `[`, or `,` or `(` inside
            // `cfg_attr`. A method call such as `.expect(` follows a dot.
            let in_attribute = matches!(previous_visible(code, start), Some('[' | ',' | '('));
            let after = start + level.len();
            let open = code[after..]
                .iter()
                .position(|character| !character.is_whitespace())
                .map(|offset| after + offset);
            let Some(open) = open.filter(|open| code[*open] == '(' && in_attribute) else {
                continue;
            };
            let close = code[open..]
                .iter()
                .position(|character| *character == ')')
                .map_or(code.len(), |offset| open + offset);
            let arguments: Vec<char> = code[open..close]
                .iter()
                .copied()
                .filter(|character| !character.is_whitespace())
                .collect();
            for lint in GUARDED_LINTS {
                if !names(&arguments, lint, is_edge, is_edge).is_empty() {
                    found.push((start, lint));
                }
            }
        }
    }
    found
}

/// Whether the character at `index` stands inside a hexadecimal literal,
/// where `f32` and `f64` are digits (`0x1f64`).
fn in_hex_literal(code: &[char], index: usize) -> bool {
    let start = code[..index]
        .iter()
        .rposition(|character| !is_identifier(*character))
        .map_or(0, |position| position + 1);
    code.get(start) == Some(&'0') && matches!(code.get(start + 1), Some('x' | 'X'))
}

/// The faults of one Rust source file of the money crate: a float literal,
/// the name of a float type, or an attribute that relaxes a lint the float
/// ban rests on. Comments and the text of strings are not read.
pub fn float_source_faults(file: &str, text: &str) -> Vec<String> {
    let code = code_only(&classify_rust(text));
    let mut faults = Vec::new();
    for float_type in FLOAT_TYPES {
        // `f64`, `1f64`, `1_f64`, `to_f64`, `from_f64_retain`: the name
        // with no letter before it and no letter or digit after it. A
        // longer word that merely holds these letters (`buf64`) is none.
        let no_letter = |previous: Option<char>| previous.is_none_or(|c| !c.is_ascii_alphabetic());
        let no_letter_or_digit =
            |next: Option<char>| next.is_none_or(|c| !c.is_ascii_alphanumeric());
        for index in names(&code, float_type, no_letter, no_letter_or_digit) {
            if in_hex_literal(&code, index) {
                continue;
            }
            faults.push(format!(
                "{file}:{} names the float type {float_type}",
                line_of(&code, index)
            ));
        }
    }
    for index in float_literals(&code) {
        faults.push(format!(
            "{file}:{} holds a float literal",
            line_of(&code, index)
        ));
    }
    for (index, lint) in relaxing_attributes(&code) {
        faults.push(format!(
            "{file}:{} relaxes the lint {lint}",
            line_of(&code, index)
        ));
    }
    faults
}

/// Every `.rs` file under `directory`, at any depth, in a fixed order.
pub(crate) fn rust_files(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", directory.display()))?;
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, files)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    files.sort();
    Ok(())
}

/// The source scan over every `.rs` file of the money crate, tests
/// included.
pub fn money_source_faults(app: &Path) -> Vec<String> {
    let directory = app.join("crates").join("aurion-money");
    let mut files = Vec::new();
    if let Err(error) = rust_files(&directory, &mut files) {
        return vec![error];
    }
    let mut faults = Vec::new();
    for file in files {
        let label = file
            .strip_prefix(app)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        match fs::read_to_string(&file) {
            Ok(text) => faults.extend(float_source_faults(&label, &text)),
            Err(error) => faults.push(format!("{label}: {error}")),
        }
    }
    faults
}

/// Runs `cargo clippy -p aurion-money -- -D warnings` in `root` and
/// returns whether it passed, with its output.
fn clippy(root: &Path, all_targets: bool) -> Result<(bool, String), String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["clippy", "-p", "aurion-money", "--locked"])
        .args(if all_targets {
            &["--all-targets"][..]
        } else {
            &[]
        })
        .args(["--", "-D", "warnings"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("cargo clippy did not start: {error}"))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok((output.status.success(), text))
}

/// Appends the fixture to the crate root of `aurion-money` in the copy and
/// runs Clippy there.
fn fixture_on_copy(app: &Path) -> Result<(bool, String), String> {
    let fixture = app
        .join("crates")
        .join("xtask")
        .join("fixtures")
        .join("m01_float.rs");
    let fixture_text =
        fs::read_to_string(&fixture).map_err(|error| format!("{}: {error}", fixture.display()))?;
    let copy =
        TreeCopy::of(app).map_err(|error| format!("the tree could not be copied: {error}"))?;
    let crate_root = copy
        .path()
        .join("crates")
        .join("aurion-money")
        .join("src")
        .join("lib.rs");
    let mut text = fs::read_to_string(&crate_root)
        .map_err(|error| format!("{}: {error}", crate_root.display()))?;
    text.push('\n');
    text.push_str(&fixture_text);
    fs::write(&crate_root, text).map_err(|error| format!("{}: {error}", crate_root.display()))?;
    clippy(copy.path(), false)
}

/// Runs the check on the tree and on the copy.
pub fn check(app: &Path) -> Checked {
    // The tree is linted with its tests; the fixture run is the command of
    // the blueprint, on the library alone.
    let mut tree = match clippy(app, true) {
        Ok((true, _)) => Vec::new(),
        Ok((false, output)) => vec![format!(
            "Clippy fails on aurion-money: {}",
            summary(&output)
        )],
        Err(error) => vec![error],
    };
    tree.extend(money_source_faults(app));
    let fixture = match fixture_on_copy(app) {
        Ok((passed, output)) => fixture_result(passed, &output),
        Err(error) => FixtureResult::FailedOtherwise(error),
    };
    Checked { tree, fixture }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLOAT_OUTPUT: &str = "error: floating-point arithmetic detected\n  --> crates/aurion-money/src/lib.rs:52:39\n   = note: `#[deny(clippy::float_arithmetic)]` on by default\n";

    fn count(text: &str) -> usize {
        float_source_faults("src/lib.rs", text).len()
    }

    #[test]
    fn the_fixture_fails_as_intended_only_for_the_float_lint() {
        assert!(matches!(
            fixture_result(false, FLOAT_OUTPUT),
            FixtureResult::FailedAsIntended(_)
        ));
    }

    #[test]
    fn a_clean_run_on_the_copy_means_the_fixture_did_not_fail() {
        assert_eq!(fixture_result(true, "Finished"), FixtureResult::DidNotFail);
        // A lint name in the output of a passing run changes nothing.
        assert_eq!(
            fixture_result(true, FLOAT_OUTPUT),
            FixtureResult::DidNotFail
        );
    }

    #[test]
    fn any_other_failure_does_not_count() {
        let output = "error[E0432]: unresolved import `rust_decimal`\n";
        match fixture_result(false, output) {
            FixtureResult::FailedOtherwise(cause) => assert!(cause.contains("unresolved import")),
            other => panic!("expected another failure, got {other:?}"),
        }
    }

    #[test]
    fn whole_number_code_holds_no_float() {
        let text = r##"
            // 0.5 and f64 in a comment
            /* 1.5e3 */
            const TEXT: &str = "1.5 as f64";
            const RAW: &str = r#"2.5"#;
            const POINT: char = '.';
            pub fn f<'a>(x: i64, pair: &'a ((i64, i64), i64)) -> i64 {
                let nested = pair.0.1 + pair.0 .0;
                let hex = 0x1e5 + 0b1010 + 0o17 + 0x1f64 + 0x7f32;
                let ten = 10_i64.pow(2) + 1_000_000;
                let range: i64 = (0..=5).sum::<i64>() + (1..3).sum::<i64>();
                x + nested + hex + ten + range + 3.max(4) + buf64 + half32 + af32x
            }
            #[allow(dead_code)]
            fn g() -> &'static str { value.expect("clippy::float_arithmetic") }
        "##;
        assert_eq!(
            float_source_faults("src/lib.rs", text),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_float_literal_is_a_fault() {
        for text in [
            "let x = 0.1;",
            "let x = 1.;",
            "let x = 2.5e3;",
            "let x = 1e5;",
            "let x = 1E-5;",
            "let x = 1_000.000_1;",
            "let d = Decimal::try_from(0.25);",
            "let y = core::ops::Mul::mul(0.1, 2.0);",
            "let d = Decimal::try_from((..0.1).end);",
            "let r = (0..0.1).end;",
            "let r = (..=1e5).end;",
        ] {
            assert!(count(text) >= 1, "{text}");
        }
    }

    #[test]
    fn the_name_of_a_float_type_is_a_fault_wherever_it_stands() {
        for text in [
            "fn f(x: f64) {}",
            "type Real = f32;",
            "let x = 1f64;",
            "let x = 1_f64;",
            "let x = y as f32;",
            "let d = Decimal::from_f64_retain(y);",
            "let y = d.to_f64();",
            "let s = duration.as_secs_f64();",
            "#[cfg(feature = \"fl\")] fn h(x: f64) {}",
        ] {
            assert!(count(text) >= 1, "{text}");
        }
    }

    #[test]
    fn an_attribute_that_switches_a_guarded_lint_off_is_a_fault() {
        for text in [
            "#[allow(clippy::float_arithmetic)] fn g() {}",
            "#![allow(clippy::disallowed_types)]",
            "#[allow(dead_code, clippy::disallowed_methods)] fn g() {}",
            "#[cfg_attr(test, allow(clippy::float_arithmetic))] fn g() {}",
            "#[expect(warnings)] fn g() {}",
            "#[allow(clippy::all)] fn g() {}",
            "#[allow(clippy::restriction)] fn g() {}",
            "#[allow (clippy::float_arithmetic)] fn g() {}",
            "#[allow(clippy :: float_arithmetic)] fn g() {}",
            "#[expect  ( clippy :: disallowed_types )] fn g() {}",
            "#[allow(\n    clippy::style\n)] fn g() {}",
        ] {
            assert_eq!(count(text), 1, "{text}");
        }
        for text in [
            "#[allow(dead_code)] fn g() {}",
            "#[allow(clippy::allow_attributes)] fn g() {}",
            "#[allow(unused_warnings_like)] fn g() {}",
            "let v = value.expect(\"warnings\");",
            "#[deny(clippy::float_arithmetic)] fn g() {}",
        ] {
            assert_eq!(count(text), 0, "{text}");
        }
    }

    #[test]
    fn a_fault_names_its_file_and_line() {
        let faults = float_source_faults(
            "crates/aurion-money/src/a.rs",
            "fn a() {}\nfn b() { let x = 0.5; }\n",
        );
        assert_eq!(
            faults,
            ["crates/aurion-money/src/a.rs:2 holds a float literal"]
        );
    }

    #[test]
    fn the_money_crate_of_this_tree_passes_the_source_scan() {
        let app = crate::paths::app_dir();
        assert_eq!(money_source_faults(&app), Vec::<String>::new());
    }
}
