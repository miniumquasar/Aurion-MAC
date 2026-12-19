//! Repository checks, run as `cargo xtask <check>`.
//!
//! `check-layers` (INV-A01), `check-no-net` (INV-A02), `check-no-float`
//! (INV-M01), `check-ui-money` (INV-A04), `check-human-actor` (INV-L13),
//! `check-frozen` and `check-all`, which runs them all and writes the
//! report that `aurion-cli selfcheck` reads. xtask reads the repository; it links no AURION crate.
#![forbid(unsafe_code)]

mod cartridge_pure;
mod frozen;
mod human_actor;
mod redacted_payload;
mod kernel_neutral;
mod layer_matrix;
mod layers;
mod no_float;
mod no_net;
mod paths;
mod report;
mod source_text;
mod test_keys;
mod tree_copy;
mod tree_hash;
mod ui_money;

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use cargo_metadata::{Metadata, MetadataCommand};

use crate::report::{Checked, FixtureResult};

const USAGE: &str = "usage: cargo xtask <check>

  check-layers [--metadata <path>]   crate graph against the layer matrix (INV-A01)
  check-no-net [--metadata <path>]   no network code (INV-A02)
  check-no-float                     no float in the money crate (INV-M01)
  check-ui-money                     no money arithmetic in the UI (INV-A04)
  check-human-actor                  one construction site of HumanActor (INV-L13)
  check-frozen                       FROZEN.lock matches the frozen files
  check-kernel-neutral               no L1 or L2 crate names a jurisdiction (INV-C11)
  check-cartridge-pure               cartridge crates do no input or output (INV-C09)
  check-frozen-modules               released rule modules match FROZEN.lock (INV-C05)
  check-test-keys                    a release build does not trust the test key (INV-C02)
  check-all                          all of them; writes target/aurion-checks.json
  perf [10000|100000|1000000]...     timed posting with equal results (AC33); writes target/aurion-perf.json

With --metadata, the dependency-graph part of the check reads the named
cargo metadata document in place of the live graph.";

/// The `cargo metadata` document of the live workspace.
fn live_metadata(app: &Path) -> Result<Metadata, String> {
    MetadataCommand::new()
        .manifest_path(app.join("Cargo.toml"))
        .other_options(vec!["--locked".to_owned()])
        .exec()
        .map_err(|error| format!("cargo metadata failed: {error}"))
}

/// A `cargo metadata` document read from a file.
fn metadata_file(path: &Path) -> Result<Metadata, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    MetadataCommand::parse(text).map_err(|error| format!("{}: {error}", path.display()))
}

/// The faults of the live workspace graph, or the reason it could not be
/// read as the only fault.
fn layer_faults(metadata: Result<Metadata, String>) -> Vec<String> {
    match metadata {
        Ok(metadata) => layers::graph_faults(&metadata),
        Err(error) => vec![error],
    }
}

/// The faults of the live workspace: its crate graph, then the scope rule of the review layer
/// (S14: `aurion-l5-review` holds only `close`; no proposal, matcher or model module).
fn live_layer_faults(app: &Path) -> Vec<String> {
    let mut faults = layer_faults(live_metadata(app));
    faults.extend(layers::scope_faults(app));
    faults
}

/// What a graph check found on its fixture document. The fixture fails as
/// intended only when a fault names `expected`.
fn graph_fixture(faults: Result<Vec<String>, String>, expected: &str) -> FixtureResult {
    match faults {
        Err(error) => FixtureResult::FailedOtherwise(error),
        Ok(faults) if faults.is_empty() => FixtureResult::DidNotFail,
        Ok(faults) => {
            let all = faults.join("; ");
            if faults.iter().any(|fault| fault.contains(expected)) {
                FixtureResult::FailedAsIntended(all)
            } else {
                FixtureResult::FailedOtherwise(all)
            }
        }
    }
}

/// Prints the result of a check that runs on one input and returns whether
/// it passed.
fn print_faults(check: &str, faults: &[String]) -> bool {
    for fault in faults {
        eprintln!("{check}: {fault}");
    }
    println!(
        "{check}: {}",
        if faults.is_empty() { "PASS" } else { "FAIL" }
    );
    faults.is_empty()
}

/// Prints the result of a check that runs on the tree and on its fixture
/// and returns whether it passed.
fn print_checked(check: &str, checked: &Checked) -> bool {
    let entry = checked.entry(check);
    match &checked.fixture {
        FixtureResult::FailedAsIntended(named) => {
            println!("{check}: the fixture fails as intended: {named}");
        }
        FixtureResult::DidNotFail | FixtureResult::FailedOtherwise(_) => {}
    }
    if !entry.cause.is_empty() {
        eprintln!("{check}: {}", entry.cause);
    }
    println!("{check}: {}", entry.result);
    entry.result == "PASS"
}

/// `check-all`: every check on the tree and on its fixture, and the report.
/// The exit code follows the entries written (D-160).
fn check_all(app: &Path) -> bool {
    if let Err(error) = report::clear(app) {
        eprintln!("check-all: the old report could not be removed: {error}");
        return false;
    }
    let fixtures = app.join("crates").join("xtask").join("fixtures");

    let layers = Checked {
        tree: live_layer_faults(app),
        fixture: graph_fixture(
            metadata_file(&fixtures.join("a01_upward_edge.json"))
                .map(|metadata| layers::graph_faults(&metadata)),
            "aurion-l1-ledger -> aurion-l2-subledger",
        ),
    };
    let no_net = Checked {
        tree: no_net::tree_faults(app),
        fixture: graph_fixture(
            metadata_file(&fixtures.join("a02_net_dep.json"))
                .map(|metadata| no_net::metadata_faults(&metadata)),
            "networking deny list",
        ),
    };
    let no_float = no_float::check(app);
    let ui_money = ui_money::check(app);
    let human_actor = human_actor::check(app);
    let redacted_payload = redacted_payload::check(app);
    // From S03: the frozen migrations (INV-V07), on the tree and on its two fixtures.
    let frozen = Checked {
        tree: frozen::tree_faults(app),
        fixture: frozen::fixture_result(app),
    };

    // From S09: the cartridge guards (INV-C11, INV-C09, INV-C05) and the
    // release-build check for the test key (INV-C02).
    let kernel_neutral = kernel_neutral::check(app, live_metadata(app));
    let cartridge_pure = cartridge_pure::check(app, live_metadata(app));
    let frozen_modules = Checked {
        tree: frozen::module_faults(app),
        fixture: frozen::module_fixture_result(),
    };
    let test_keys = test_keys::check(app);

    let entries = [
        layers.entry("INV-A01"),
        no_net.entry("INV-A02"),
        no_float.entry("INV-M01"),
        ui_money.entry("INV-A04"),
        human_actor.entry("INV-L13"),
        redacted_payload.entry("INV-R12"),
        frozen.entry("INV-V07"),
        kernel_neutral.entry("INV-C11"),
        cartridge_pure.entry("INV-C09"),
        frozen_modules.entry("INV-C05"),
        test_keys.entry("INV-C02"),
    ];
    for entry in &entries {
        if entry.cause.is_empty() {
            println!("{} {}", entry.id, entry.result);
        } else {
            println!("{} {}: {}", entry.id, entry.result, entry.cause);
        }
    }
    print_faults("check-frozen", &frozen.tree);

    if let Err(error) = report::write(app, &entries) {
        eprintln!("check-all: the report could not be written: {error}");
        return false;
    }
    println!("check-all: report written to target/aurion-checks.json");
    // F1 (AC31): the tree the report speaks for.
    match tree_hash::tree_hash(app).and_then(|(hash, files)| report::write_tree(app, &hash, files).map(|()| (hash, files))) {
        Ok((hash, files)) => println!("check-all: tree sha256 {hash} over {files} files, in target/aurion-checks-tree.json"),
        Err(error) => {
            eprintln!("check-all: the tree hash could not be written: {error}");
            return false;
        }
    }
    entries.iter().all(|entry| entry.result == "PASS")
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

    let app = match paths::app_dir().canonicalize() {
        Ok(app) => app,
        Err(error) => {
            eprintln!("xtask: the repository root was not found: {error}");
            return ExitCode::from(2);
        }
    };

    let passed = match arguments.as_slice() {
        ["check-layers"] => print_faults("check-layers", &live_layer_faults(&app)),
        ["check-layers", "--metadata", path] => print_faults(
            "check-layers",
            &layer_faults(metadata_file(Path::new(path))),
        ),
        ["check-no-net"] => print_faults("check-no-net", &no_net::tree_faults(&app)),
        ["check-no-net", "--metadata", path] => {
            let faults = match metadata_file(Path::new(path)) {
                Ok(metadata) => no_net::metadata_faults(&metadata),
                Err(error) => vec![error],
            };
            print_faults("check-no-net", &faults)
        }
        ["check-no-float"] => print_checked("check-no-float", &no_float::check(&app)),
        ["check-ui-money"] => print_checked("check-ui-money", &ui_money::check(&app)),
        ["check-human-actor"] => print_checked("check-human-actor", &human_actor::check(&app)),
        ["check-redacted-payload"] => print_checked(
            "check-redacted-payload",
            &redacted_payload::check(&app),
        ),
        ["check-frozen"] => print_checked(
            "check-frozen",
            &Checked {
                tree: frozen::tree_faults(&app),
                fixture: frozen::fixture_result(&app),
            },
        ),
        ["check-kernel-neutral"] => print_checked(
            "check-kernel-neutral",
            &kernel_neutral::check(&app, live_metadata(&app)),
        ),
        ["check-cartridge-pure"] => print_checked(
            "check-cartridge-pure",
            &cartridge_pure::check(&app, live_metadata(&app)),
        ),
        ["check-frozen-modules"] => print_checked(
            "check-frozen-modules",
            &Checked {
                tree: frozen::module_faults(&app),
                fixture: frozen::module_fixture_result(),
            },
        ),
        ["check-test-keys"] => print_checked("check-test-keys", &test_keys::check(&app)),
        ["check-all"] => check_all(&app),
        // F3 (AC33): a release build of aurion-cli posts the seeded journals; the report is
        // target/aurion-perf.json. xtask links no AURION crate, so it runs the cli.
        ["perf", scales @ ..] => {
            let scales = if scales.is_empty() { &["10000"][..] } else { scales };
            std::process::Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
                .current_dir(&app)
                .args(["run", "-q", "--release", "-p", "aurion-cli", "--features", "test-fixtures", "--", "perf"])
                .args(scales)
                .status()
                .is_ok_and(|status| status.success())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// The file-size ratchet (WP02 item 5): a source file over [`size_ratchet::LIMIT`] lines must be
/// listed in `size_baseline.txt` and may not grow past the count there.
#[cfg(test)]
mod size_ratchet {
    use std::path::{Path, PathBuf};

    pub const LIMIT: usize = 1500;

    fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !matches!(name.as_str(), "target" | "node_modules" | "dist" | "fixtures") {
                    sources(&path, found);
                }
            } else if [".rs", ".ts", ".tsx"].iter().any(|end| name.ends_with(end)) {
                found.push(path);
            }
        }
    }

    #[test]
    fn no_source_file_grows_past_its_baseline() {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let baseline = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("size_baseline.txt"))
            .unwrap_or_default();
        let mut found = Vec::new();
        sources(&app.join("crates"), &mut found);
        sources(&app.join("ui/src"), &mut found);
        let mut over = Vec::new();
        for path in found {
            let lines = std::fs::read_to_string(&path).map_or(0, |text| text.lines().count());
            let name = path.strip_prefix(&app).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            let allowed = baseline
                .lines()
                .find_map(|line| line.split_once(' ').filter(|(file, _)| *file == name).and_then(|(_, n)| n.parse().ok()))
                .unwrap_or(LIMIT);
            if lines > allowed {
                over.push(format!("{name} {lines} (allowed {allowed})"));
            }
        }
        assert!(over.is_empty(), "files past their size baseline:\n{}", over.join("\n"));
    }
}
