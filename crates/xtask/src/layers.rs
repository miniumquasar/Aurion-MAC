//! `check-layers` (INV-A01): the crate graph against the allowed-dependency
//! matrix of 05_ARCHITECTURE.md section 3.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use cargo_metadata::Metadata;

/// The one source a crate outside the workspace may come from. A crate
/// from a git repository or another registry, like a local crate outside
/// the workspace, is read by no scan.
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// The row or column of the matrix that a workspace package belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Money,
    /// `aurion-sys-volume`: the one crate allowed `unsafe` code (owner
    /// decision of 2026-11-18); only L0, the app and the cli may use it.
    Sys,
    L0,
    L1,
    L2,
    CartApi,
    L3,
    Cart,
    L4,
    L5,
    L6,
    L7,
    Cli,
    App,
    Xtask,
}

/// The group of a workspace package, by its name. `None` for a name the
/// architecture does not list.
fn group_of(name: &str) -> Option<Group> {
    /// `aurion-cart-<id>` for the eight cartridges, and the US sales tax
    /// adapter, which counts as `cart-*`.
    const CARTRIDGES: [&str; 9] = [
        "aurion-cart-uk",
        "aurion-cart-ae",
        "aurion-cart-de",
        "aurion-cart-fr",
        "aurion-cart-eu",
        "aurion-cart-us",
        "aurion-cart-in",
        "aurion-cart-bd",
        "aurion-cart-us-sales",
    ];
    match name {
        "aurion-money" => Some(Group::Money),
        "aurion-sys-volume" => Some(Group::Sys),
        "aurion-l0-platform" => Some(Group::L0),
        "aurion-l1-ledger" => Some(Group::L1),
        "aurion-l2-subledger" => Some(Group::L2),
        "aurion-cartridge-api" => Some(Group::CartApi),
        "aurion-l3-jurisdiction" => Some(Group::L3),
        "aurion-l4-practice" => Some(Group::L4),
        "aurion-l5-review" => Some(Group::L5),
        "aurion-l6-readmodels" => Some(Group::L6),
        "aurion-l7-strategy" => Some(Group::L7),
        "aurion-cli" => Some(Group::Cli),
        "aurion-app" => Some(Group::App),
        "xtask" => Some(Group::Xtask),
        _ if CARTRIDGES.contains(&name) => Some(Group::Cart),
        _ => None,
    }
}

/// Whether a package of group `from` may depend on a package of group `to`.
fn allowed(from: Group, to: Group) -> bool {
    use Group::{App, Cart, CartApi, Cli, L0, L1, L2, L3, L4, L5, L6, L7, Money, Sys, Xtask};
    match from {
        Money | Sys | Xtask => false,
        L0 => matches!(to, Sys),
        L1 => matches!(to, Money | L0),
        L2 => matches!(to, Money | L1),
        CartApi => matches!(to, Money),
        Cart => matches!(to, Money | CartApi),
        L3 => matches!(to, Money | L0 | L1 | L2 | CartApi | Cart),
        L4 => matches!(to, Money | L0 | L1 | L2 | CartApi | L3),
        L5 => matches!(to, Money | L0 | L1 | L2 | CartApi | L3 | L4),
        L6 => matches!(to, Money | L0 | L1 | L2 | CartApi | L3 | L4 | L5),
        L7 => matches!(to, Money | L0 | L1 | L2 | CartApi | L3 | L4 | L5 | L6),
        // The app is the composition root: every column, the cli included.
        App => !matches!(to, App | Xtask),
        // Every column but its own.
        Cli => !matches!(to, Cli | App | Xtask),
    }
}

/// The faults of the crate graph of `metadata`: every dependency between
/// two workspace packages that the matrix does not mark, and every unknown
/// AURION crate. Empty when the graph is allowed.
///
/// An edge is a dependency a workspace package declares on another
/// workspace package, of any kind: normal, build or development.
pub fn graph_faults(metadata: &Metadata) -> Vec<String> {
    let members = metadata.workspace_packages();
    let names: BTreeSet<String> = members
        .iter()
        .map(|package| package.name.to_string())
        .collect();

    let mut faults = Vec::new();
    for name in &names {
        if name.starts_with("aurion-") && group_of(name).is_none() {
            faults.push(format!("unknown AURION crate {name}"));
        }
    }
    // A crate of this repository that is no workspace member stands
    // outside the matrix and outside every scan of the AURION crates, so a
    // path dependency on one is a fault whatever its name.
    let mut outside = BTreeSet::new();
    for package in &members {
        let from = package.name.to_string();
        let mut seen = BTreeSet::new();
        for dependency in &package.dependencies {
            let to = dependency.name.clone();
            if !seen.insert(to.clone()) {
                continue;
            }
            if !names.contains(&to) {
                let source = dependency.source.as_ref().map(ToString::to_string);
                if dependency.path.is_some() {
                    faults.push(format!(
                        "{from} -> {to} is a path dependency on a crate outside the workspace"
                    ));
                    outside.insert(to);
                } else if let Some(source) = source.filter(|source| source != CRATES_IO) {
                    faults.push(format!(
                        "{from} -> {to} does not come from crates.io but from {source}"
                    ));
                    outside.insert(to);
                }
                continue;
            }
            let marked = match (group_of(&from), group_of(&to)) {
                (Some(from), Some(to)) => allowed(from, to),
                _ => false,
            };
            if !marked {
                faults.push(format!("{from} -> {to} is not an allowed dependency"));
            }
        }
    }
    // The same for a local crate that only the resolved package list shows.
    for package in &metadata.packages {
        let name = package.name.to_string();
        if names.contains(&name) || outside.contains(&name) {
            continue;
        }
        match package.source.as_ref().map(ToString::to_string) {
            None => faults.push(format!("{name} is a local crate outside the workspace")),
            Some(source) if source != CRATES_IO => faults.push(format!(
                "{name} does not come from crates.io but from {source}"
            )),
            Some(_) => {}
        }
    }
    faults
}

/// The module names the review layer may hold: `lib.rs`, `close`, and from S36 `proposal` and
/// `signoff`. `matcher` (S37) and the model adapter (S39) are added when their slices start.
const L5_ALLOWED: [&str; 9] = [
    "lib.rs",
    "close.rs",
    "close",
    "proposal.rs",
    "proposal",
    "signoff.rs",
    "matcher.rs",
    "matcher",
    "signoff",
];

/// The file or directory name stems no crate may have: matchers and models wait for later slices
/// (S37 and S39).
const FORBIDDEN_STEMS: [&str; 1] = ["model"];

/// The stems only the review layer may have (from S36): no other crate holds proposal code.
const L5_ONLY_STEMS: [&str; 2] = ["proposal", "matcher"];

/// The faults of the scope rule under `app`: `aurion-l5-review` holds only `close`, `proposal`
/// and `signoff`, no crate of the workspace has a module named for a matcher or a model, and no
/// crate but the review layer has one named for a proposal. Empty when the rule holds.
pub fn scope_faults(app: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    let crates = app.join("crates");
    let Ok(entries) = fs::read_dir(&crates) else {
        return vec![format!("{}: cannot be read", crates.display())];
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let src = entry.path().join("src");
        if name == "aurion-l5-review" {
            match fs::read_dir(&src) {
                Ok(files) => {
                    for file in files.flatten() {
                        let file_name = file.file_name().to_string_lossy().into_owned();
                        if !L5_ALLOWED.contains(&file_name.as_str()) {
                            faults.push(format!(
                                "aurion-l5-review holds {file_name}; only close, proposal and signoff are allowed"
                            ));
                        }
                    }
                }
                Err(error) => faults.push(format!("{}: {error}", src.display())),
            }
        }
        forbidden_names(&src, &name, &mut faults);
    }
    faults.sort();
    faults
}

/// Pushes a fault for every file or directory under `dir` whose name starts with a forbidden stem
/// (a proposal stem is forbidden outside the review layer only).
fn forbidden_names(dir: &Path, crate_name: &str, faults: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name().to_string_lossy().to_lowercase();
        let outside_l5 = crate_name != "aurion-l5-review";
        if FORBIDDEN_STEMS
            .iter()
            .chain(L5_ONLY_STEMS.iter().filter(|_| outside_l5))
            .any(|stem| file_name.starts_with(stem))
        {
            faults.push(format!(
                "{crate_name} has {file_name}: no matcher or model code before S37 and S39, and proposal code only in the review layer"
            ));
        }
        if entry.path().is_dir() {
            forbidden_names(&entry.path(), crate_name, faults);
        }
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    fn tree(files: &[&str]) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "aurion-scope-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        for file in files {
            let path = root.join("crates").join(file);
            fs::create_dir_all(path.parent().expect("a parent")).expect("makes dirs");
            fs::write(path, "").expect("writes");
        }
        root
    }

    #[test]
    fn an_l5_with_only_close_passes() {
        let root = tree(&[
            "aurion-l5-review/src/lib.rs",
            "aurion-l5-review/src/close.rs",
            "aurion-l5-review/src/close/items.rs",
            "aurion-l5-review/src/proposal.rs",
            "aurion-l5-review/src/proposal/state.rs",
            "aurion-l5-review/src/signoff.rs",
            "aurion-l4-practice/src/lib.rs",
        ]);
        assert_eq!(scope_faults(&root), Vec::<String>::new());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_model_in_the_review_layer_is_still_a_fault() {
        let root = tree(&[
            "aurion-l5-review/src/lib.rs",
            "aurion-l5-review/src/model.rs",
        ]);
        let faults = scope_faults(&root);
        assert_eq!(faults.len(), 2, "{faults:?}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn another_l5_module_is_a_fault() {
        let root = tree(&[
            "aurion-l5-review/src/lib.rs",
            "aurion-l5-review/src/queue.rs",
        ]);
        let faults = scope_faults(&root);
        assert_eq!(faults.len(), 1);
        assert!(faults[0].contains("queue.rs"), "{faults:?}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_proposal_matcher_or_model_module_anywhere_is_a_fault() {
        let root = tree(&[
            "aurion-l5-review/src/lib.rs",
            "aurion-l4-practice/src/proposal.rs",
            "aurion-l2-subledger/src/deep/Matcher/mod.rs",
            "aurion-l6-readmodels/src/model.rs",
        ]);
        let faults = scope_faults(&root);
        assert_eq!(faults.len(), 3, "{faults:?}");
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cargo_metadata::MetadataCommand;
    use serde_json::{Value, json};

    /// The matrix as the architecture file prints it: one row per group,
    /// one mark per column in the order of `COLUMNS`.
    const COLUMNS: [Group; 12] = [
        Group::Money,
        Group::L0,
        Group::L1,
        Group::L2,
        Group::CartApi,
        Group::L3,
        Group::Cart,
        Group::L4,
        Group::L5,
        Group::L6,
        Group::L7,
        Group::Cli,
    ];
    const ROWS: [(Group, &str); 14] = [
        (Group::Money, "............"),
        (Group::L0, "............"),
        (Group::L1, "YY.........."),
        (Group::L2, "Y.Y........."),
        (Group::CartApi, "Y..........."),
        (Group::Cart, "Y...Y......."),
        (Group::L3, "YYYYY.Y....."),
        (Group::L4, "YYYYYY......"),
        (Group::L5, "YYYYYY.Y...."),
        (Group::L6, "YYYYYY.YY..."),
        (Group::L7, "YYYYYY.YYY.."),
        (Group::App, "YYYYYYYYYYYY"),
        (Group::Cli, "YYYYYYYYYYY."),
        (Group::Xtask, "............"),
    ];

    fn package(name: &str, dependencies: &[(&str, Option<&str>)]) -> Value {
        let dependencies: Vec<Value> = dependencies
            .iter()
            .map(|(dependency, kind)| {
                json!({
                    "name": dependency, "source": null, "req": "*", "kind": kind,
                    "rename": null, "optional": false, "uses_default_features": true,
                    "features": [], "target": null, "registry": null,
                    "path": format!("/fixture/crates/{dependency}"),
                })
            })
            .collect();
        json!({
            "name": name, "version": "0.1.0",
            "id": format!("path+file:///fixture/crates/{name}#0.1.0"),
            "license": null, "license_file": null, "description": null, "source": null,
            "dependencies": dependencies,
            "targets": [], "features": {},
            "manifest_path": format!("/fixture/crates/{name}/Cargo.toml"),
            "metadata": null, "publish": [], "authors": [], "categories": [], "keywords": [],
            "readme": null, "repository": null, "homepage": null, "documentation": null,
            "edition": "2024", "links": null, "default_run": null, "rust_version": "1.99.1",
        })
    }

    /// A document in which every package is a workspace member.
    fn document(packages: &[Value]) -> Metadata {
        let all: Vec<&str> = packages
            .iter()
            .filter_map(|package| package["name"].as_str())
            .collect();
        document_of(packages, &all)
    }

    #[test]
    fn a_local_crate_outside_the_workspace_is_a_fault() {
        // An upward crate, kept out of the workspace and used by path.
        let metadata = document_of(
            &[
                package("aurion-money", &[("aurion-l4-practice", None)]),
                package("aurion-l4-practice", &[]),
            ],
            &["aurion-money"],
        );
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(
            faults[0].contains("aurion-money -> aurion-l4-practice")
                && faults[0].contains("outside the workspace"),
            "{faults:?}"
        );

        // Whatever the crate is called.
        let metadata = document_of(
            &[
                package("aurion-money", &[("netkit", None)]),
                package("netkit", &[]),
            ],
            &["aurion-money"],
        );
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("aurion-money -> netkit"), "{faults:?}");

        // And when only the package list shows it.
        let metadata = document_of(
            &[package("aurion-money", &[]), package("netkit", &[])],
            &["aurion-money"],
        );
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("netkit"), "{faults:?}");
    }

    #[test]
    fn a_crate_from_a_git_repository_is_a_fault() {
        let git = "git+file:///work/gitnet#0123456789abcdef";
        let mut money = package("aurion-money", &[("gitnet", None)]);
        money["dependencies"][0]["source"] = json!(git);
        money["dependencies"][0]["path"] = Value::Null;
        let mut gitnet = package("gitnet", &[]);
        gitnet["source"] = json!(git);
        gitnet["id"] = json!(format!("{git}#gitnet@0.1.0"));

        let metadata = document_of(&[money, gitnet.clone()], &["aurion-money"]);
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("aurion-money -> gitnet"), "{faults:?}");

        // And when it is reached only through another crate.
        let metadata = document_of(&[package("aurion-money", &[]), gitnet], &["aurion-money"]);
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("gitnet"), "{faults:?}");
    }

    #[test]
    fn a_registry_crate_is_no_part_of_the_layer_graph() {
        let registry = "registry+https://github.com/rust-lang/crates.io-index";
        let mut money = package("aurion-money", &[("serde", None)]);
        money["dependencies"][0]["source"] = json!(registry);
        money["dependencies"][0]["path"] = Value::Null;
        let mut serde = package("serde", &[]);
        serde["source"] = json!(registry);
        serde["id"] = json!(format!("{registry}#serde@1.0.0"));
        let metadata = document_of(&[money, serde], &["aurion-money"]);
        assert_eq!(graph_faults(&metadata), Vec::<String>::new());
    }

    /// A document whose workspace members are the packages named.
    fn document_of(packages: &[Value], members: &[&str]) -> Metadata {
        let ids: Vec<Value> = packages
            .iter()
            .filter(|package| members.contains(&package["name"].as_str().unwrap_or_default()))
            .map(|package| package["id"].clone())
            .collect();
        let document = json!({
            "packages": packages, "workspace_members": ids, "workspace_default_members": ids,
            "resolve": null, "target_directory": "/fixture/target",
            "build_directory": "/fixture/target", "version": 1,
            "workspace_root": "/fixture", "metadata": null,
        });
        MetadataCommand::parse(document.to_string()).expect("a cargo metadata document")
    }

    #[test]
    fn the_matrix_marks_exactly_the_cells_of_the_architecture_file() {
        for (from, marks) in ROWS {
            for (to, mark) in COLUMNS.iter().zip(marks.chars()) {
                assert_eq!(allowed(from, *to), mark == 'Y', "{from:?} -> {to:?}");
            }
            // No column exists for the app or for xtask: nothing depends on them.
            assert!(!allowed(from, Group::App), "{from:?} -> App");
            assert!(!allowed(from, Group::Xtask), "{from:?} -> Xtask");
        }
    }

    #[test]
    fn only_l0_the_app_and_the_cli_may_use_the_unsafe_crate() {
        for from in [Group::L0, Group::App, Group::Cli] {
            assert!(allowed(from, Group::Sys), "{from:?} -> Sys");
        }
        for from in [
            Group::Money,
            Group::L1,
            Group::L2,
            Group::CartApi,
            Group::L3,
            Group::Cart,
            Group::L4,
            Group::L5,
            Group::L6,
            Group::L7,
            Group::Xtask,
        ] {
            assert!(!allowed(from, Group::Sys), "{from:?} -> Sys");
        }
        assert!(!allowed(Group::Sys, Group::L0), "Sys -> L0");
        assert!(!allowed(Group::Sys, Group::Money), "Sys -> Money");
    }

    #[test]
    fn every_crate_of_the_architecture_file_has_its_group() {
        let named = [
            ("aurion-money", Group::Money),
            ("aurion-sys-volume", Group::Sys),
            ("aurion-l0-platform", Group::L0),
            ("aurion-l1-ledger", Group::L1),
            ("aurion-l2-subledger", Group::L2),
            ("aurion-cartridge-api", Group::CartApi),
            ("aurion-l3-jurisdiction", Group::L3),
            ("aurion-cart-uk", Group::Cart),
            ("aurion-cart-ae", Group::Cart),
            ("aurion-cart-de", Group::Cart),
            ("aurion-cart-fr", Group::Cart),
            ("aurion-cart-eu", Group::Cart),
            ("aurion-cart-us", Group::Cart),
            ("aurion-cart-in", Group::Cart),
            ("aurion-cart-bd", Group::Cart),
            ("aurion-cart-us-sales", Group::Cart),
            ("aurion-l4-practice", Group::L4),
            ("aurion-l5-review", Group::L5),
            ("aurion-l6-readmodels", Group::L6),
            ("aurion-l7-strategy", Group::L7),
            ("aurion-cli", Group::Cli),
            ("aurion-app", Group::App),
            ("xtask", Group::Xtask),
        ];
        for (name, group) in named {
            assert_eq!(group_of(name), Some(group), "{name}");
        }
        for unknown in [
            "aurion-mystery",
            "aurion-cart-zz",
            "aurion-l1",
            "serde",
            "aurion-cartridge",
        ] {
            assert_eq!(group_of(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn the_s00_graph_is_allowed() {
        let metadata = document(&[
            package("aurion-money", &[]),
            package("aurion-cli", &[("aurion-money", None)]),
            package(
                "aurion-app",
                &[("aurion-cli", None), ("aurion-money", None)],
            ),
            package("xtask", &[]),
        ]);
        assert_eq!(graph_faults(&metadata), Vec::<String>::new());
    }

    #[test]
    fn the_fixture_fails_and_names_the_edge() {
        let fixture = include_str!("../fixtures/a01_upward_edge.json");
        let metadata = MetadataCommand::parse(fixture).expect("the fixture is a metadata document");
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(
            faults[0].contains("aurion-l1-ledger -> aurion-l2-subledger"),
            "{faults:?}"
        );
    }

    #[test]
    fn an_upward_development_or_build_dependency_is_a_fault_too() {
        for kind in ["dev", "build"] {
            let metadata = document(&[
                package("aurion-money", &[("aurion-cli", Some(kind))]),
                package("aurion-cli", &[]),
            ]);
            let faults = graph_faults(&metadata);
            assert_eq!(faults.len(), 1, "{kind}: {faults:?}");
            assert!(
                faults[0].contains("aurion-money -> aurion-cli"),
                "{faults:?}"
            );
        }
    }

    #[test]
    fn an_unknown_aurion_crate_fails() {
        let metadata = document(&[package("aurion-money", &[]), package("aurion-mystery", &[])]);
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("aurion-mystery"), "{faults:?}");
    }

    #[test]
    fn a_dependency_on_an_unlisted_workspace_package_is_an_unmarked_edge() {
        let metadata = document(&[
            package("aurion-money", &[("helpers", None)]),
            package("helpers", &[]),
        ]);
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("aurion-money -> helpers"), "{faults:?}");
    }

    #[test]
    fn xtask_links_no_aurion_crate() {
        let metadata = document(&[
            package("aurion-money", &[]),
            package("xtask", &[("aurion-money", None)]),
        ]);
        let faults = graph_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("xtask -> aurion-money"), "{faults:?}");
    }
}
