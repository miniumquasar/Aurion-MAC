//! The cartridge purity check (INV-C09): a cartridge crate (`aurion-cart-*`)
//! and `aurion-cartridge-api` do no input or output.
//!
//! Three parts: a dependency on the ledger or any other AURION crate but
//! `aurion-money` and `aurion-cartridge-api`; a dependency on a crate that
//! reads a clock, a random source or the network; and a source that names the
//! file system, the network, the system clock, a random source or a float.
//! Comments and the text of strings are not read.

use std::fs;
use std::path::Path;

use cargo_metadata::Metadata;

use crate::no_float::{float_source_faults, rust_files};
use crate::report::{Checked, FixtureResult, fixtures_verdict};
use crate::source_text::{classify_rust, code_only, line_of, whole_words};

/// The AURION crates a cartridge crate may depend on.
const ALLOWED_AURION: [&str; 2] = ["aurion-money", "aurion-cartridge-api"];

/// Crates that give a clock, a random source or the network.
const DENIED_CRATES: [&str; 9] = [
    "rand",
    "getrandom",
    "tokio",
    "reqwest",
    "ureq",
    "hyper",
    "mio",
    "socket2",
    "chrono",
];

/// Words that name a clock or a random source.
const DENIED_WORDS: [&str; 6] = [
    "SystemTime",
    "Instant",
    "getrandom",
    "rand",
    "thread_rng",
    "OsRng",
];

/// Whether a package is a cartridge crate or the cartridge API.
pub fn is_cartridge(package: &str) -> bool {
    package.starts_with("aurion-cart-") || package == "aurion-cartridge-api"
}

/// The faults of a list of `(package, dependency)` edges.
pub fn edge_faults(edges: &[(String, String)]) -> Vec<String> {
    let mut faults = Vec::new();
    for (from, to) in edges {
        if !is_cartridge(from) {
            continue;
        }
        if to.starts_with("aurion-") && !ALLOWED_AURION.contains(&to.as_str()) {
            faults.push(format!("{from} depends on {to}"));
        } else if DENIED_CRATES.contains(&to.as_str()) {
            faults.push(format!(
                "{from} depends on {to}, which gives a clock, a random source or the network"
            ));
        }
    }
    faults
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

/// The path `std::<module>` or the group `std::{ .. <module> .. }` in the
/// code, with white space ignored.
fn names_std_module(code: &[char], module: &str) -> Vec<usize> {
    let compact: Vec<(usize, char)> = code
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, character)| !character.is_whitespace())
        .collect();
    let text: String = compact.iter().map(|(_, character)| *character).collect();
    let mut found = Vec::new();
    let direct = format!("std::{module}");
    let mut from = 0;
    while let Some(offset) = text[from..].find(&direct) {
        let at = from + offset;
        let after = text[at + direct.len()..].chars().next();
        if after.is_none_or(|c| !(c.is_alphanumeric() || c == '_')) {
            found.push(compact[at].0);
        }
        from = at + direct.len();
    }
    let mut from = 0;
    while let Some(offset) = text[from..].find("std::{") {
        let open = from + offset;
        let Some(length) = text[open..].find('}') else {
            break;
        };
        let group = &text[open + 6..open + length];
        for item in group.split(',') {
            let name = item.split("::").next().unwrap_or("");
            if name == module {
                found.push(compact[open].0);
            }
        }
        from = open + length;
    }
    found
}

/// The faults of one Rust source file.
pub fn source_faults(file: &str, text: &str) -> Vec<String> {
    let code = code_only(&classify_rust(text));
    let mut faults = Vec::new();
    for (module, what) in [("fs", "the file system"), ("net", "the network")] {
        for index in names_std_module(&code, module) {
            faults.push(format!(
                "{file}:{} uses std::{module}, {what}",
                line_of(&code, index)
            ));
        }
    }
    for word in DENIED_WORDS {
        for index in whole_words(&code, word) {
            faults.push(format!(
                "{file}:{} names {word}, a clock or a random source",
                line_of(&code, index)
            ));
        }
    }
    faults.extend(float_source_faults(file, text));
    faults
}

/// The cartridge crates of the tree, by directory name.
fn cartridge_directories(app: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir(app.join("crates")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_cartridge(&name) {
                names.push(name);
            }
        }
    }
    names.sort();
    names
}

/// The source faults of every `.rs` file of the cartridge crates.
fn tree_source_faults(app: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    for name in cartridge_directories(app) {
        let mut files = Vec::new();
        if let Err(error) = rust_files(&app.join("crates").join(&name), &mut files) {
            faults.push(error);
            continue;
        }
        for file in files {
            let label = file
                .strip_prefix(app)
                .unwrap_or(&file)
                .display()
                .to_string();
            match fs::read_to_string(&file) {
                Ok(text) => faults.extend(source_faults(&label, &text)),
                Err(error) => faults.push(format!("{label}: {error}")),
            }
        }
    }
    faults
}

/// The check on the tree and on its fixtures: a cartridge crate that depends
/// on the ledger, and one each that uses the file system, the network, the
/// system clock, a random source and a float.
pub fn check(app: &Path, metadata: Result<Metadata, String>) -> Checked {
    let mut tree = match &metadata {
        Ok(metadata) => edge_faults(&metadata_edges(metadata)),
        Err(error) => vec![error.clone()],
    };
    tree.extend(tree_source_faults(app));

    let edge_fixture = edge_faults(&[(
        "aurion-cart-uk".to_owned(),
        "aurion-l1-ledger".to_owned(),
    )]);
    let fixtures_text = [
        ("uses-std-fs", "use std::fs;\nfn read() {}\n", "std::fs"),
        (
            "uses-std-net",
            "use std::net::TcpStream;\n",
            "std::net",
        ),
        (
            "uses-system-time",
            "fn now() { let _ = std::time::SystemTime::now(); }\n",
            "SystemTime",
        ),
        (
            "uses-a-random-source",
            "fn roll() -> u8 { let mut b = [0u8]; getrandom::fill(&mut b).ok(); b[0] }\n",
            "getrandom",
        ),
        ("uses-f64", "fn half(x: f64) -> f64 { x }\n", "f64"),
    ];
    let source_results: Vec<(&str, Vec<String>, &str)> = fixtures_text
        .iter()
        .map(|(name, text, expected)| {
            (
                *name,
                source_faults("crates/aurion-cart-fixture/src/lib.rs", text),
                *expected,
            )
        })
        .collect();
    let mut cases: Vec<(&str, &[String], &str)> =
        vec![("depends-on-l1", &edge_fixture, "aurion-l1-ledger")];
    for (name, faults, expected) in &source_results {
        cases.push((name, faults, expected));
    }
    let fixture: FixtureResult = fixtures_verdict(&cases);
    Checked { tree, fixture }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: &str, to: &str) -> (String, String) {
        (from.to_owned(), to.to_owned())
    }

    #[test]
    fn a_cartridge_may_depend_on_money_and_the_api_only() {
        assert!(
            edge_faults(&[
                edge("aurion-cart-uk", "aurion-money"),
                edge("aurion-cart-uk", "aurion-cartridge-api"),
                edge("aurion-cart-uk", "serde"),
                edge("aurion-l1-ledger", "aurion-money"),
            ])
            .is_empty()
        );
        let faults = edge_faults(&[
            edge("aurion-cart-uk", "aurion-l1-ledger"),
            edge("aurion-cartridge-api", "aurion-l0-platform"),
            edge("aurion-cart-uk", "getrandom"),
        ]);
        assert_eq!(faults.len(), 3, "{faults:?}");
    }

    #[test]
    fn std_fs_and_std_net_are_found_however_they_are_written() {
        for text in [
            "use std::fs;",
            "use std :: fs :: File;",
            "use std::{io, fs};",
            "let _ = std::fs::read(\"a\");",
            "use std::net::UdpSocket;",
            "use std::{net, io};",
        ] {
            assert!(!source_faults("f.rs", text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_name_that_only_starts_like_a_module_is_no_fault() {
        for text in ["use std::fmt;", "use std::fs_extra_like_name;", "let randomly = 1;"] {
            assert!(source_faults("f.rs", text).is_empty(), "{text}");
        }
    }

    #[test]
    fn clock_random_and_float_names_are_faults_but_comments_are_not_read() {
        for text in [
            "fn f() { let _ = SystemTime::now(); }",
            "fn f() { let _ = Instant::now(); }",
            "fn f() { thread_rng(); }",
            "fn f(x: f32) {}",
        ] {
            assert!(!source_faults("f.rs", text).is_empty(), "{text}");
        }
        assert!(source_faults("f.rs", "// std::fs and SystemTime and f64\nfn f() {}").is_empty());
    }
}
