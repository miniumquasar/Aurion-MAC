//! `check-kernel-neutral` (INV-C11): no L1 or L2 crate names a jurisdiction
//! or a cartridge crate.
//!
//! Two parts: a dependency of an L1 or L2 package on a cartridge crate or on
//! the jurisdiction runtime, and an identifier in the code of an L1 or L2
//! crate that has the name of a jurisdiction as one of its parts (`uk_vat`,
//! `GbRate`). Comments and the text of strings are not read.

use std::fs;
use std::path::Path;

use cargo_metadata::Metadata;

use crate::no_float::rust_files;
use crate::report::{Checked, FixtureResult, fixtures_verdict};
use crate::source_text::{classify_rust, code_only, is_identifier, line_of};

/// The kernel crates the check covers.
const KERNEL_CRATES: [&str; 2] = ["aurion-l1-ledger", "aurion-l2-subledger"];

/// Words that name a jurisdiction when they stand as a whole part of an
/// identifier.
const JURISDICTION_PARTS: [&str; 22] = [
    "uk", "gb", "uae", "hmrc", "gst", "german", "germany", "ustva", "french", "france", "ca3", "eu", "oss", "vies", "usa", "texas", "ustx", "india", "indian", "gstr3b", "bangladesh", "mushak",
];

/// Whether a dependency name is a cartridge crate or the jurisdiction runtime.
fn names_cartridge(dependency: &str) -> bool {
    dependency.starts_with("aurion-cart") || dependency == "aurion-l3-jurisdiction"
}

/// The faults of a list of `(package, dependency)` edges: a kernel crate that
/// depends on a cartridge crate or on the jurisdiction runtime.
pub fn edge_faults(edges: &[(String, String)]) -> Vec<String> {
    edges
        .iter()
        .filter(|(from, to)| KERNEL_CRATES.contains(&from.as_str()) && names_cartridge(to))
        .map(|(from, to)| format!("{from} depends on {to}"))
        .collect()
}

/// Every dependency a workspace package declares, as `(package, dependency)`.
fn metadata_edges(metadata: &Metadata) -> Vec<(String, String)> {
    let mut edges = Vec::new();
    for package in metadata.workspace_packages() {
        for dependency in &package.dependencies {
            edges.push((package.name.to_string(), dependency.name.clone()));
        }
    }
    edges
}

/// The lowercase parts of an identifier: split at `_` and at a capital that
/// follows a lowercase letter or a digit.
fn parts(identifier: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for character in identifier.chars() {
        if character == '_' || character == '$' {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current).to_lowercase());
            }
            previous_lower = false;
            continue;
        }
        if character.is_uppercase() && previous_lower && !current.is_empty() {
            parts.push(std::mem::take(&mut current).to_lowercase());
        }
        previous_lower = character.is_lowercase() || character.is_ascii_digit();
        current.push(character);
    }
    if !current.is_empty() {
        parts.push(current.to_lowercase());
    }
    parts
}

/// The faults of one Rust source file: an identifier with the name of a
/// jurisdiction as one of its parts.
pub fn source_faults(file: &str, text: &str) -> Vec<String> {
    let code = code_only(&classify_rust(text));
    let mut faults = Vec::new();
    let mut start = 0;
    while start < code.len() {
        if !is_identifier(code[start]) {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < code.len() && is_identifier(code[end]) {
            end += 1;
        }
        let identifier: String = code[start..end].iter().collect();
        if let Some(part) = parts(&identifier)
            .into_iter()
            .find(|part| JURISDICTION_PARTS.contains(&part.as_str()))
        {
            faults.push(format!(
                "{file}:{} the identifier {identifier} names the jurisdiction {part}",
                line_of(&code, start)
            ));
        }
        start = end;
    }
    faults
}

/// The source faults of every `.rs` file of the kernel crates.
fn tree_source_faults(app: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    for krate in KERNEL_CRATES {
        let directory = app.join("crates").join(krate);
        let mut files = Vec::new();
        if let Err(error) = rust_files(&directory, &mut files) {
            faults.push(error);
            continue;
        }
        for file in files {
            let label = file
                .strip_prefix(app)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            match fs::read_to_string(&file) {
                Ok(text) => faults.extend(source_faults(&label, &text)),
                Err(error) => faults.push(format!("{label}: {error}")),
            }
        }
    }
    faults
}

/// The check on the tree and on its two fixtures: an L2 crate that depends on
/// `aurion-cart-uk`, and an L1 identifier `uk_vat`.
pub fn check(app: &Path, metadata: Result<Metadata, String>) -> Checked {
    let mut tree = match &metadata {
        Ok(metadata) => edge_faults(&metadata_edges(metadata)),
        Err(error) => vec![error.clone()],
    };
    tree.extend(tree_source_faults(app));

    let edge_fixture = edge_faults(&[(
        "aurion-l2-subledger".to_owned(),
        "aurion-cart-uk".to_owned(),
    )]);
    let source_fixture = source_faults(
        "crates/aurion-l1-ledger/src/fixture.rs",
        "pub fn uk_vat() -> u32 { 0 }\n",
    );
    let fixture: FixtureResult = fixtures_verdict(&[
        ("l2-depends-on-cart-uk", &edge_fixture, "aurion-cart-uk"),
        ("l1-identifier-uk_vat", &source_fixture, "uk_vat"),
    ]);
    Checked { tree, fixture }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: &str, to: &str) -> (String, String) {
        (from.to_owned(), to.to_owned())
    }

    #[test]
    fn a_kernel_crate_that_depends_on_a_cartridge_or_on_l3_is_a_fault() {
        let faults = edge_faults(&[
            edge("aurion-l2-subledger", "aurion-cart-uk"),
            edge("aurion-l1-ledger", "aurion-l3-jurisdiction"),
            edge("aurion-l2-subledger", "aurion-cartridge-api"),
        ]);
        assert_eq!(faults.len(), 3, "{faults:?}");
    }

    #[test]
    fn other_crates_and_other_dependencies_are_no_fault() {
        let faults = edge_faults(&[
            edge("aurion-l3-jurisdiction", "aurion-cart-uk"),
            edge("aurion-l2-subledger", "aurion-l1-ledger"),
            edge("aurion-l1-ledger", "aurion-money"),
        ]);
        assert!(faults.is_empty(), "{faults:?}");
    }

    #[test]
    fn an_identifier_with_a_jurisdiction_part_is_a_fault() {
        for text in [
            "fn uk_vat() {}",
            "struct GbRate;",
            "let hmrc = 1;",
            "const UAE_RATE: u32 = 1;",
            "fn gst() {}",
        ] {
            assert_eq!(source_faults("f.rs", text).len(), 1, "{text}");
        }
    }

    #[test]
    fn a_word_that_only_contains_the_letters_is_no_fault() {
        let text = "fn bucket() { let quick = 1; let ukulele_ = 2; let vat = 3; let guk = 4; }";
        assert!(source_faults("f.rs", text).is_empty());
    }

    #[test]
    fn comments_and_strings_are_not_read() {
        let text = "// the uk rate\nfn f() { let s = \"uk_vat\"; /* gb */ }";
        assert!(source_faults("f.rs", text).is_empty());
    }

    #[test]
    fn the_fault_names_the_file_and_the_line() {
        let faults = source_faults(
            "crates/aurion-l1-ledger/src/a.rs",
            "fn a() {}\nfn uk_vat() {}",
        );
        assert_eq!(faults.len(), 1);
        assert!(
            faults[0].starts_with("crates/aurion-l1-ledger/src/a.rs:2 "),
            "{faults:?}"
        );
    }
}
