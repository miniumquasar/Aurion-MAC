//! `check-no-net` (INV-A02): no network code before S38.
//!
//! Four parts: the build graph of each supported desktop target against the
//! networking deny list (D-199); the `.rs` files of the AURION crates for
//! socket tokens; the Tauri capabilities for network permissions; the
//! content security policy for remote origins.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use cargo_metadata::{Metadata, MetadataCommand};
use serde_json::Value;

use crate::source_text::{classify_rust, code_only, line_of, next_visible, whole_words};

/// The targets AURION ships on (D-06, D-199).
pub const DESKTOP_TARGETS: [&str; 3] = [
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
];

/// The crates of one dependency graph with the features each has enabled.
pub type CrateFeatures = BTreeMap<String, BTreeSet<String>>;

/// Crates that are network code whatever their features.
const DENY: [&str; 9] = [
    "reqwest",
    "hyper",
    "ureq",
    "isahc",
    "curl",
    "surf",
    "socket2",
    "tungstenite",
    "async-std",
];

/// Crates that are network code only with their feature `net`.
const DENY_WITH_NET: [&str; 2] = ["tokio", "mio"];

/// The folder of `l0.egress`: the only place socket code may live (S39).
const EGRESS_FOLDER: &str = "crates/aurion-l0-platform/src/egress/";

/// Text that no `.rs` file outside `egress` may hold.
const SOCKET_TOKENS: [&str; 5] = [
    "std::net",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "ToSocketAddrs",
];

/// Plugin prefixes of the Tauri permissions that reach the network or
/// start programs.
const NETWORK_PERMISSIONS: [&str; 4] = ["http:", "shell:", "updater:", "websocket:"];

/// The faults of a set of crates against the networking deny list.
pub fn deny_faults(crates: &CrateFeatures) -> Vec<String> {
    let mut faults = Vec::new();
    for (name, features) in crates {
        if DENY.contains(&name.as_str()) {
            faults.push(format!("{name} is on the networking deny list"));
        } else if DENY_WITH_NET.contains(&name.as_str()) && features.contains("net") {
            faults.push(format!("{name} has its feature net enabled"));
        }
    }
    faults
}

/// Reads the output of
/// `cargo tree --prefix none --format "{p}|{f}"`: one crate per line, its
/// features after the bar.
pub fn crates_of_tree_output(output: &str) -> CrateFeatures {
    let mut crates = CrateFeatures::new();
    for line in output.lines() {
        let (package, features) = line.split_once('|').unwrap_or((line, ""));
        let Some(name) = package.split_whitespace().next() else {
            continue;
        };
        // A crate printed a second time ends with the mark `(*)`.
        let features = features.trim().trim_end_matches("(*)");
        let enabled = crates.entry(name.to_owned()).or_default();
        for feature in features.split(',').map(str::trim) {
            if !feature.is_empty() {
                enabled.insert(feature.to_owned());
            }
        }
    }
    crates
}

/// The crates a `cargo metadata` document names: its packages, with the
/// features of their resolve nodes, and every dependency they declare.
/// Used for the fixture only (D-199).
pub fn crates_of_metadata(metadata: &Metadata) -> CrateFeatures {
    let mut crates = CrateFeatures::new();
    for package in &metadata.packages {
        crates.entry(package.name.to_string()).or_default();
        for dependency in &package.dependencies {
            crates
                .entry(dependency.name.clone())
                .or_default()
                .extend(dependency.features.iter().cloned());
        }
    }
    if let Some(resolve) = &metadata.resolve {
        for node in &resolve.nodes {
            let package = metadata
                .packages
                .iter()
                .find(|package| package.id == node.id);
            if let Some(package) = package {
                crates
                    .entry(package.name.to_string())
                    .or_default()
                    .extend(node.features.iter().map(ToString::to_string));
            }
        }
    }
    crates
}

/// The socket tokens found in the text of one `.rs` file.
pub fn token_faults(file: &str, text: &str) -> Vec<String> {
    SOCKET_TOKENS
        .iter()
        .filter(|token| text.contains(**token))
        .map(|token| format!("{file} contains the token {token}"))
        .collect()
}

/// The network permissions one capability grants. A permission is an
/// identifier, or an object that holds one with its scope.
pub fn capability_faults(file: &str, capability: &Value) -> Vec<String> {
    let Some(permissions) = capability.get("permissions").and_then(Value::as_array) else {
        return vec![format!("{file} holds no list of permissions")];
    };
    let mut faults = Vec::new();
    // A capability for remote pages hands the command channel to an origin
    // outside the app.
    if capability
        .get("remote")
        .is_some_and(|remote| !remote.is_null())
    {
        faults.push(format!("{file} holds a capability for remote pages"));
    }
    for permission in permissions {
        let identifier = match permission {
            Value::String(identifier) => Some(identifier.as_str()),
            Value::Object(fields) => fields.get("identifier").and_then(Value::as_str),
            _ => None,
        };
        match identifier {
            None => faults.push(format!("{file} holds a permission with no identifier")),
            Some(identifier) => {
                if NETWORK_PERMISSIONS
                    .iter()
                    .any(|prefix| identifier.starts_with(prefix))
                {
                    faults.push(format!("{file} grants the permission {identifier}"));
                }
            }
        }
    }
    faults
}

/// Whether `source` may stand in `directive`. Everything not named here is
/// a remote origin or a loosening the network rule does not allow.
fn source_allowed(directive: &str, source: &str, development: bool) -> bool {
    match source {
        "'self'" | "'none'" | "ipc:" | "http://ipc.localhost" => true,
        "data:" => directive == "img-src",
        // The Vite development server and its reload connection (D-146).
        "http://localhost:5173" | "ws://localhost:5173" => development,
        "'unsafe-inline'" => development && matches!(directive, "script-src" | "style-src"),
        _ => false,
    }
}

/// The sources of a content security policy that the network rule does not
/// allow. `development` selects the rule of `devCsp`.
///
/// A policy with no `default-src` is a fault as well: a kind of request it
/// does not list could then reach any origin.
pub fn csp_faults(policy: &str, development: bool) -> Vec<String> {
    let mut faults = Vec::new();
    let mut has_default = false;
    for directive in policy.split(';') {
        let mut words = directive.split_whitespace();
        let Some(name) = words.next() else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        has_default |= name == "default-src";
        for source in words {
            if !source_allowed(&name, source, development) {
                faults.push(format!("{name} names the source {source}"));
            }
        }
    }
    if !has_default {
        faults.push("the policy has no default-src".to_owned());
    }
    faults
}

/// The crates cargo resolves for `target`, with their features: the build
/// graph of the whole workspace with all features and with normal, build
/// and development edges (D-199).
fn build_graph(app: &Path, target: &str) -> Result<CrateFeatures, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["tree", "--locked", "--workspace", "--all-features"])
        .args(["--target", target])
        .args(["--edges", "normal,build,dev"])
        .args(["--prefix", "none", "--format", "{p}|{f}"])
        .current_dir(app)
        .output()
        .map_err(|error| format!("cargo tree for {target} did not start: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stderr.lines().last().unwrap_or("no output");
        return Err(format!("cargo tree for {target} failed: {last}"));
    }
    Ok(crates_of_tree_output(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

/// Part one: no desktop target builds a crate of the deny list.
fn build_graph_faults(app: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    for target in DESKTOP_TARGETS {
        match build_graph(app, target) {
            Ok(crates) => {
                faults.extend(
                    deny_faults(&crates)
                        .into_iter()
                        .map(|fault| format!("{target}: {fault}")),
                );
            }
            Err(error) => faults.push(error),
        }
    }
    faults
}

/// Every file under `directory`, at any depth, in a fixed order.
fn files_under(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", directory.display()))?;
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, files)?;
        } else {
            files.push(path);
        }
    }
    files.sort();
    Ok(())
}

/// The ways Rust source pulls code in from a file that the token scan may
/// not reach: a `path` attribute on a module and the `include` macro,
/// under its own name or another (`use std::include as pull`).
/// `include_str!` and `include_bytes!` bring in data, not code.
pub fn inclusion_faults(file: &str, text: &str) -> Vec<String> {
    let code = code_only(&classify_rust(text));
    let mut faults = Vec::new();

    // `path = "..."` counts only inside an attribute: `#[path = ...]` and
    // `#[cfg_attr(unix, path = ...)]`. Elsewhere it is an ordinary name.
    let mut index = 0;
    while index < code.len() {
        let opens = code[index] == '#'
            && matches!(
                (code.get(index + 1), code.get(index + 2)),
                (Some('['), _) | (Some('!'), Some('['))
            );
        if !opens {
            index += 1;
            continue;
        }
        let mut depth = 0_usize;
        let mut end = index;
        while end < code.len() {
            match code[end] {
                '[' => depth += 1,
                ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            end += 1;
        }
        let attribute = &code[index..end.min(code.len())];
        for position in whole_words(attribute, "path") {
            let after = position + "path".len();
            let assigned = next_visible(attribute, after) == Some('=')
                && attribute[after..]
                    .iter()
                    .skip_while(|character| character.is_whitespace())
                    .nth(1)
                    != Some(&'=');
            if assigned {
                faults.push(format!(
                    "{file}:{} takes a module from another file with a path attribute",
                    line_of(&code, index + position)
                ));
            }
        }
        index = end.max(index + 1);
    }

    for index in whole_words(&code, "include") {
        faults.push(format!(
            "{file}:{} names the include macro, which pulls code in from another file",
            line_of(&code, index)
        ));
    }
    faults
}

/// The faults of the files of one AURION crate directory: a socket token
/// in any text file, whatever its extension, and in Rust source a way of
/// pulling code in from another file. `gen/` holds Tauri build output and
/// is not read (D-160).
fn crate_directory_faults(app: &Path, directory: &Path) -> Vec<String> {
    let mut files = Vec::new();
    if let Err(error) = files_under(directory, &mut files) {
        return vec![error];
    }
    let generated = directory.join("gen");
    let mut faults = Vec::new();
    for file in files {
        if file.starts_with(&generated) {
            continue;
        }
        let label = file
            .strip_prefix(app)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(error) => {
                faults.push(format!("{label}: {error}"));
                continue;
            }
        };
        // A file that is not text, an icon for example, holds no source.
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        // From S39 the one place that may hold socket code is the egress folder of L0.
        if !label.starts_with(EGRESS_FOLDER) {
            faults.extend(token_faults(&label, &text));
        }
        if file.extension().is_some_and(|extension| extension == "rs") {
            faults.extend(inclusion_faults(&label, &text));
        }
    }
    faults
}

/// `path` with every `.` and `..` folded away, so that
/// `crate/../../other.rs` is not taken to lie inside `crate/`.
pub fn normalised(path: &Path) -> PathBuf {
    let mut folded = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                folded.pop();
            }
            other => folded.push(other),
        }
    }
    folded
}

/// Part two: no file of an AURION crate holds a socket token, and no
/// AURION crate is built from source outside its own directory. xtask,
/// with its fixtures, is not an AURION crate and holds these tokens as the
/// text of this scan (D-160).
fn source_faults(app: &Path) -> Vec<String> {
    let metadata = MetadataCommand::new()
        .manifest_path(app.join("Cargo.toml"))
        .no_deps()
        .other_options(vec!["--locked".to_owned()])
        .exec();
    let metadata = match metadata {
        Ok(metadata) => metadata,
        Err(error) => return vec![format!("cargo metadata failed: {error}")],
    };
    let mut faults = Vec::new();
    for package in metadata.workspace_packages() {
        if !package.name.to_string().starts_with("aurion-") {
            continue;
        }
        let Some(directory) = package.manifest_path.parent() else {
            continue;
        };
        for target in &package.targets {
            let source = normalised(target.src_path.as_std_path());
            if !source.starts_with(normalised(directory.as_std_path())) {
                faults.push(format!(
                    "{}: the target {} is built from {}, outside the crate directory",
                    package.name, target.name, target.src_path
                ));
            }
        }
        faults.extend(crate_directory_faults(app, directory.as_std_path()));
    }
    faults
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}

/// Part three: no capability file grants a network permission. Tauri reads
/// the capability files of the directory at any depth, by extension: JSON,
/// JSON5 and TOML. This check reads JSON, so a capability file in another
/// format is a fault; a file Tauri does not read is none.
fn capability_file_faults(app: &Path) -> Vec<String> {
    let directory = app.join("crates").join("aurion-app").join("capabilities");
    if !directory.is_dir() {
        return vec![format!("{} is missing", directory.display())];
    }
    let mut files = Vec::new();
    if let Err(error) = files_under(&directory, &mut files) {
        return vec![error];
    }
    let mut faults = Vec::new();
    let mut read = 0;
    for file in files {
        let label = file
            .strip_prefix(app)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let extension = file
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        match extension.as_str() {
            "json" => {
                read += 1;
                match read_json(&file) {
                    Ok(capability) => faults.extend(capability_faults(&label, &capability)),
                    Err(error) => faults.push(error),
                }
            }
            "json5" | "toml" => faults.push(format!(
                "{label} is a capability file this check cannot read; write it as JSON"
            )),
            _ => {}
        }
    }
    if read == 0 {
        faults.push(format!(
            "{} holds no JSON capability file",
            directory.display()
        ));
    }
    faults
}

/// The configuration files that Tauri would read beside `tauri.conf.json`:
/// a platform file (`tauri.macos.conf.json`) is merged over it, and the
/// JSON5 and TOML forms stand in for it. This check reads the one file, so
/// no other may exist.
pub fn other_configuration_faults(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|name| {
            let name = name.to_ascii_lowercase();
            name != "tauri.conf.json"
                && name.starts_with("tauri")
                && [".json", ".json5", ".toml"]
                    .iter()
                    .any(|extension| name.ends_with(extension))
        })
        .map(|name| format!("{name} is a second Tauri configuration file, which is not checked"))
        .collect()
}

/// Where the shell takes its page from: bundled assets in a release, the
/// local Vite server in development, a page of the bundle in a window.
/// Never a remote origin (rule 12).
pub fn shell_faults(configuration: &Value) -> Vec<String> {
    fn urls(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::String(text) if text.contains(':') => found.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| urls(item, found)),
            Value::Object(fields) => fields.values().for_each(|item| urls(item, found)),
            _ => {}
        }
    }
    let mut faults = Vec::new();
    let build = &configuration["build"];

    let mut remote = Vec::new();
    urls(&build["frontendDist"], &mut remote);
    for url in remote {
        faults.push(format!(
            "build.frontendDist names the URL {url}; a release loads bundled assets"
        ));
    }
    match &build["devUrl"] {
        Value::Null => {}
        Value::String(url) if url == "http://localhost:5173" => {}
        other => faults.push(format!(
            "build.devUrl is {other}; development loads http://localhost:5173 only"
        )),
    }
    if let Some(windows) = configuration["app"]["windows"].as_array() {
        for window in windows {
            if !window["proxyUrl"].is_null() {
                faults.push("app.windows names a proxyUrl; a window uses no proxy".to_owned());
            }
            let url = &window["url"];
            let local = match url {
                Value::Null => true,
                Value::String(url) => !url.contains(':') && !url.starts_with("//"),
                _ => false,
            };
            if !local {
                faults.push(format!(
                    "app.windows names the url {url}; a window opens a page of the bundle"
                ));
            }
        }
    }
    faults
}

/// Part four: the release policy names no remote origin, the development
/// policy adds only the Vite development server and inline code, and no
/// capability written inside the configuration grants a network permission.
fn configuration_faults(app: &Path) -> Vec<String> {
    let path = app
        .join("crates")
        .join("aurion-app")
        .join("tauri.conf.json");
    if !path.is_file() {
        return vec![format!("{} is missing", path.display())];
    }
    let configuration = match read_json(&path) {
        Ok(configuration) => configuration,
        Err(error) => return vec![error],
    };
    let security = &configuration["app"]["security"];
    let mut faults = shell_faults(&configuration);

    // Any other configuration file in the directory would be read by Tauri
    // and by nothing here.
    let directory = app.join("crates").join("aurion-app");
    match fs::read_dir(&directory) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            faults.extend(other_configuration_faults(&names));
        }
        Err(error) => faults.push(format!("{}: {error}", directory.display())),
    }

    match security["csp"].as_str() {
        Some(policy) => faults.extend(
            csp_faults(policy, false)
                .into_iter()
                .map(|fault| format!("app.security.csp: {fault}")),
        ),
        None => faults.push("app.security.csp is not set as text".to_owned()),
    }
    match &security["devCsp"] {
        Value::Null => {}
        Value::String(policy) => faults.extend(
            csp_faults(policy, true)
                .into_iter()
                .map(|fault| format!("app.security.devCsp: {fault}")),
        ),
        _ => faults.push("app.security.devCsp is not set as text".to_owned()),
    }
    if let Some(capabilities) = security["capabilities"].as_array() {
        for capability in capabilities.iter().filter(|entry| entry.is_object()) {
            faults.extend(capability_faults("tauri.conf.json", capability));
        }
    }
    faults
}

/// A configuration that reaches the build without passing through
/// `tauri.conf.json`: Tauri merges the JSON of the environment variable
/// `TAURI_CONFIG` over the file, and `.cargo/config.toml` can set it for
/// every build.
pub fn cargo_config_faults(text: &str) -> Vec<String> {
    if text.contains("TAURI_CONFIG") {
        vec![".cargo/config.toml names TAURI_CONFIG, which changes the shell unchecked".to_owned()]
    } else {
        Vec::new()
    }
}

/// The same through the source of the shell: `generate_context!` reads
/// `tauri.conf.json` only when it is given no path.
pub fn context_faults(file: &str, text: &str) -> Vec<String> {
    let classified = classify_rust(text);
    let code = code_only(&classified);
    let mut faults = Vec::new();
    for index in whole_words(&code, "generate_context") {
        // What stands after the name, the text of a string included.
        let mut rest = classified[index + "generate_context".len()..]
            .iter()
            .map(|(character, _)| *character)
            .filter(|character| !character.is_whitespace());
        let has_argument = rest.next() == Some('!')
            && rest.next() == Some('(')
            && rest.next().is_some_and(|next| next != ')');
        if has_argument {
            faults.push(format!(
                "{file}:{} gives generate_context! a path; only tauri.conf.json is checked",
                line_of(&code, index)
            ));
        }
    }
    faults
}

/// Part four, continued: nothing else feeds a configuration to the build.
fn build_input_faults(app: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    let cargo_config = app.join(".cargo").join("config.toml");
    if let Ok(text) = fs::read_to_string(&cargo_config) {
        faults.extend(cargo_config_faults(&text));
    }
    let shell = app.join("crates").join("aurion-app");
    let mut files = Vec::new();
    if let Err(error) = files_under(&shell, &mut files) {
        return vec![error];
    }
    let generated = shell.join("gen");
    for file in files {
        let is_source = file.extension().is_some_and(|extension| extension == "rs");
        if !is_source || file.starts_with(&generated) {
            continue;
        }
        let label = file
            .strip_prefix(app)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if let Ok(text) = fs::read_to_string(&file) {
            faults.extend(context_faults(&label, &text));
        }
    }
    faults
}

/// The faults of the live tree: all four parts.
pub fn tree_faults(app: &Path) -> Vec<String> {
    let mut faults = build_graph_faults(app);
    faults.extend(source_faults(app));
    faults.extend(capability_file_faults(app));
    faults.extend(configuration_faults(app));
    faults.extend(build_input_faults(app));
    faults
}

/// The faults of a `cargo metadata` document read in place of the live
/// build graphs: the dependency-graph part only.
pub fn metadata_faults(metadata: &Metadata) -> Vec<String> {
    deny_faults(&crates_of_metadata(metadata))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cargo_metadata::MetadataCommand;
    use serde_json::json;

    const RELEASE_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; object-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'none'";
    const DEVELOPMENT_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' http://localhost:5173; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost http://localhost:5173 ws://localhost:5173; object-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'none'";

    fn crates(entries: &[(&str, &[&str])]) -> CrateFeatures {
        entries
            .iter()
            .map(|(name, features)| {
                let features = features
                    .iter()
                    .map(|feature| (*feature).to_owned())
                    .collect();
                ((*name).to_owned(), features)
            })
            .collect()
    }

    #[test]
    fn the_desktop_build_graph_of_s00_is_clean() {
        let graph = crates(&[
            ("serde", &["derive", "std"]),
            ("tauri", &["default", "wry"]),
            (
                "tokio",
                &[
                    "bytes",
                    "default",
                    "fs",
                    "io-util",
                    "rt",
                    "rt-multi-thread",
                    "sync",
                ],
            ),
            ("http", &["default", "std"]),
        ]);
        assert_eq!(deny_faults(&graph), Vec::<String>::new());
    }

    #[test]
    fn every_crate_of_the_deny_list_is_a_fault() {
        for name in [
            "reqwest",
            "hyper",
            "ureq",
            "isahc",
            "curl",
            "surf",
            "socket2",
            "tungstenite",
            "async-std",
        ] {
            let faults = deny_faults(&crates(&[("serde", &[]), (name, &[])]));
            assert_eq!(faults.len(), 1, "{name}: {faults:?}");
            assert!(faults[0].contains(name), "{faults:?}");
        }
    }

    #[test]
    fn tokio_and_mio_are_faults_only_with_their_net_feature() {
        assert_eq!(
            deny_faults(&crates(&[("tokio", &["rt", "sync"])])),
            Vec::<String>::new()
        );
        assert_eq!(
            deny_faults(&crates(&[("mio", &["os-poll"])])),
            Vec::<String>::new()
        );
        let faults = deny_faults(&crates(&[("tokio", &["net", "rt"])]));
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(
            faults[0].contains("tokio") && faults[0].contains("net"),
            "{faults:?}"
        );
        let faults = deny_faults(&crates(&[("mio", &["net", "os-poll"])]));
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(
            faults[0].contains("mio") && faults[0].contains("net"),
            "{faults:?}"
        );
    }

    #[test]
    fn cargo_tree_output_gives_each_crate_with_its_features() {
        let output = "\
aurion-app v0.1.0 (/work/app/crates/aurion-app)|
tokio v1.54.1|bytes,default,fs,io-util,rt,rt-multi-thread,sync
serde v1.0.229|derive,std
serde_derive v1.0.229 (proc-macro)|default
serde v1.0.229|derive,std (*)
tokio v1.54.1|net (*)

xtask v0.1.0 (/work/app/crates/xtask)|
";
        let graph = crates_of_tree_output(output);
        assert_eq!(
            graph,
            crates(&[
                ("aurion-app", &[]),
                ("serde", &["derive", "std"]),
                ("serde_derive", &["default"]),
                (
                    "tokio",
                    &[
                        "bytes",
                        "default",
                        "fs",
                        "io-util",
                        "net",
                        "rt",
                        "rt-multi-thread",
                        "sync"
                    ]
                ),
                ("xtask", &[]),
            ])
        );
    }

    #[test]
    fn the_fixture_fails_and_names_the_networking_crate() {
        let fixture = include_str!("../fixtures/a02_net_dep.json");
        let metadata = MetadataCommand::parse(fixture).expect("the fixture is a metadata document");
        let faults = metadata_faults(&metadata);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("reqwest"), "{faults:?}");
    }

    #[test]
    fn a_metadata_document_gives_packages_resolved_features_and_declared_dependencies() {
        let document = json!({
            "packages": [{
                "name": "tokio", "version": "1.0.0",
                "id": "registry+https://github.com/rust-lang/crates.io-index#tokio@1.0.0",
                "license": null, "license_file": null, "description": null,
                "source": "registry+https://github.com/rust-lang/crates.io-index",
                "dependencies": [{
                    "name": "mio", "source": "registry+https://github.com/rust-lang/crates.io-index",
                    "req": "*", "kind": null, "rename": null, "optional": true,
                    "uses_default_features": false, "features": ["net", "os-poll"],
                    "target": null, "registry": null,
                }],
                "targets": [], "features": {},
                "manifest_path": "/fixture/tokio/Cargo.toml",
                "metadata": null, "publish": null, "authors": [], "categories": [],
                "keywords": [], "readme": null, "repository": null, "homepage": null,
                "documentation": null, "edition": "2021", "links": null, "default_run": null,
                "rust_version": null,
            }],
            "workspace_members": [], "workspace_default_members": [],
            "resolve": {"nodes": [{
                "id": "registry+https://github.com/rust-lang/crates.io-index#tokio@1.0.0",
                "dependencies": [], "deps": [], "features": ["rt", "sync"],
            }], "root": null},
            "target_directory": "/fixture/target", "build_directory": "/fixture/target",
            "version": 1, "workspace_root": "/fixture", "metadata": null,
        });
        let metadata = MetadataCommand::parse(document.to_string()).expect("a metadata document");
        assert_eq!(
            crates_of_metadata(&metadata),
            crates(&[("mio", &["net", "os-poll"]), ("tokio", &["rt", "sync"])])
        );
    }

    #[test]
    fn socket_tokens_are_found_in_source_text() {
        assert_eq!(
            token_faults("lib.rs", "pub fn add() {}\n"),
            Vec::<String>::new()
        );
        for token in [
            "std::net",
            "TcpStream",
            "TcpListener",
            "UdpSocket",
            "ToSocketAddrs",
        ] {
            let text = format!("fn open() {{\n    let _ = {token}::default();\n}}\n");
            let faults = token_faults("src/open.rs", &text);
            assert_eq!(faults.len(), 1, "{token}: {faults:?}");
            assert!(
                faults[0].contains(token) && faults[0].contains("src/open.rs"),
                "{faults:?}"
            );
        }
    }

    #[test]
    fn a_capability_grants_no_network_plugin_permission() {
        let allowed = json!({"identifier": "main", "windows": ["main"], "permissions": ["core:default", "core:window:default"]});
        assert_eq!(
            capability_faults("main.json", &allowed),
            Vec::<String>::new()
        );

        for permission in [
            "http:default",
            "shell:allow-open",
            "updater:default",
            "websocket:allow-connect",
        ] {
            let capability =
                json!({"identifier": "main", "permissions": ["core:default", permission]});
            let faults = capability_faults("main.json", &capability);
            assert_eq!(faults.len(), 1, "{permission}: {faults:?}");
            assert!(faults[0].contains(permission), "{faults:?}");
        }

        let scoped = json!({"identifier": "main", "permissions": [{"identifier": "http:default", "allow": [{"url": "https://example.com"}]}]});
        let faults = capability_faults("main.json", &scoped);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("http:default"), "{faults:?}");
    }

    #[test]
    fn a_capability_that_cannot_be_read_as_one_is_a_fault() {
        let no_list = json!({"identifier": "main"});
        assert_eq!(capability_faults("main.json", &no_list).len(), 1);
        let odd_entry = json!({"identifier": "main", "permissions": [42]});
        assert_eq!(capability_faults("main.json", &odd_entry).len(), 1);
    }

    #[test]
    fn the_s00_policies_have_no_remote_origin() {
        assert_eq!(csp_faults(RELEASE_CSP, false), Vec::<String>::new());
        assert_eq!(csp_faults(DEVELOPMENT_CSP, true), Vec::<String>::new());
    }

    #[test]
    fn the_release_policy_allows_no_other_source() {
        // The development policy is not acceptable as the release policy.
        assert!(!csp_faults(DEVELOPMENT_CSP, false).is_empty());
        for (directive, source) in [
            ("connect-src", "https://example.com"),
            ("script-src", "'unsafe-inline'"),
            ("script-src", "'unsafe-eval'"),
            ("script-src", "data:"),
            ("img-src", "https:"),
            ("default-src", "*"),
            ("connect-src", "http://localhost:5173"),
            ("font-src", "https://fonts.example"),
        ] {
            let policy = format!("default-src 'self'; {directive} 'self' {source}");
            let faults = csp_faults(&policy, false);
            assert_eq!(faults.len(), 1, "{policy}: {faults:?}");
            assert!(
                faults[0].contains(source) && faults[0].contains(directive),
                "{faults:?}"
            );
        }
        assert_eq!(
            csp_faults("default-src 'self'; img-src 'self' data:", false),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_development_policy_adds_only_the_vite_server_and_inline_code() {
        for (directive, source) in [
            ("connect-src", "http://localhost:5174"),
            ("connect-src", "ws://localhost:5174"),
            ("connect-src", "'unsafe-inline'"),
            ("img-src", "'unsafe-inline'"),
            ("script-src", "https://example.com"),
            ("script-src", "'unsafe-eval'"),
        ] {
            let policy = format!("default-src 'self'; {directive} 'self' {source}");
            let faults = csp_faults(&policy, true);
            assert_eq!(faults.len(), 1, "{policy}: {faults:?}");
            assert!(
                faults[0].contains(source) && faults[0].contains(directive),
                "{faults:?}"
            );
        }
    }

    #[test]
    fn a_policy_without_default_src_is_a_fault() {
        let faults = csp_faults("img-src 'self'", false);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("default-src"), "{faults:?}");
        assert_eq!(csp_faults("", false).len(), 1);
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn only_tauri_conf_json_may_configure_the_shell() {
        let usual = names(&["tauri.conf.json", "Cargo.toml", "build.rs", "icons", "src"]);
        assert_eq!(other_configuration_faults(&usual), Vec::<String>::new());
        for name in [
            "tauri.macos.conf.json",
            "tauri.windows.conf.json",
            "tauri.linux.conf.json",
            "tauri.conf.json5",
            "tauri.macos.conf.json5",
            "Tauri.toml",
            "Tauri.windows.toml",
            "TAURI.CONF.JSON5",
        ] {
            let faults = other_configuration_faults(&names(&["tauri.conf.json", name]));
            assert_eq!(faults.len(), 1, "{name}: {faults:?}");
            assert!(faults[0].contains(name), "{faults:?}");
        }
    }

    #[test]
    fn the_shell_loads_bundled_assets_and_the_local_development_server_only() {
        let s00 = json!({
            "build": {"frontendDist": "../../ui/dist", "devUrl": "http://localhost:5173"},
            "app": {"windows": [{"label": "main", "title": "AURION"}]},
        });
        assert_eq!(shell_faults(&s00), Vec::<String>::new());
        assert_eq!(shell_faults(&json!({})), Vec::<String>::new());
        // A window may open a page of the bundle.
        let page = json!({"app": {"windows": [{"url": "index.html"}]}});
        assert_eq!(shell_faults(&page), Vec::<String>::new());

        let cases = [
            (
                json!({"build": {"frontendDist": "https:evil.example"}}),
                "frontendDist",
            ),
            (
                json!({"app": {"windows": [{"proxyUrl": "http://proxy.example:8080"}]}}),
                "proxyUrl",
            ),
            (
                json!({"build": {"frontendDist": "https://evil.example/app"}}),
                "frontendDist",
            ),
            (
                json!({"build": {"frontendDist": ["https://evil.example/a.js"]}}),
                "frontendDist",
            ),
            (
                json!({"build": {"devUrl": "https://evil.example"}}),
                "devUrl",
            ),
            (
                json!({"build": {"devUrl": "http://localhost:3000"}}),
                "devUrl",
            ),
            (
                json!({"app": {"windows": [{"url": "https://evil.example/"}]}}),
                "url",
            ),
            (
                json!({"app": {"windows": [{"url": "//evil.example/"}]}}),
                "url",
            ),
            (
                json!({"app": {"windows": [{"url": "data:text/html,x"}]}}),
                "url",
            ),
        ];
        for (configuration, named) in cases {
            let faults = shell_faults(&configuration);
            assert_eq!(faults.len(), 1, "{configuration}: {faults:?}");
            assert!(faults[0].contains(named), "{faults:?}");
        }
    }

    #[test]
    fn a_target_path_with_parent_steps_is_judged_where_it_really_lies() {
        let inside = normalised(Path::new("/app/crates/aurion-money/src/./lib.rs"));
        assert!(inside.starts_with(normalised(Path::new("/app/crates/aurion-money"))));
        let outside = normalised(Path::new("/app/crates/aurion-money/../../netlib.rs"));
        assert_eq!(outside, Path::new("/app/netlib.rs"));
        assert!(!outside.starts_with(normalised(Path::new("/app/crates/aurion-money"))));
    }

    #[test]
    fn nothing_but_tauri_conf_json_feeds_a_configuration_to_the_build() {
        let usual = "[alias]\nxtask = \"run -p xtask --\"\n\n[env]\nTS_RS_EXPORT_DIR = 1\n";
        assert_eq!(cargo_config_faults(usual), Vec::<String>::new());
        assert_eq!(cargo_config_faults("[env]\nTAURI_CONFIG = '{}'\n").len(), 1);

        let usual = "fn main() { run(tauri::generate_context!()); }";
        assert_eq!(context_faults("src/main.rs", usual), Vec::<String>::new());
        let spaced = "fn main() { run(tauri::generate_context! ( )); }";
        assert_eq!(context_faults("src/main.rs", spaced), Vec::<String>::new());
        let other = "fn main() { run(tauri::generate_context!(\"other.json\")); }";
        assert_eq!(context_faults("src/main.rs", other).len(), 1);
    }

    #[test]
    fn a_capability_for_remote_pages_is_a_fault() {
        let remote = json!({
            "identifier": "main",
            "permissions": ["core:default"],
            "remote": {"urls": ["https://*.example.com"]},
        });
        let faults = capability_faults("main.json", &remote);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("remote"), "{faults:?}");
    }

    #[test]
    fn code_pulled_in_from_another_file_is_a_fault() {
        let data = r##"
            const IDS: &str = include_str!("../ids.txt");
            const ICON: &[u8] = include_bytes!("icon.png");
            fn f(path: &Path) -> bool { let mut path = path; path == other(path, 1) }
            fn g(p: &Path) -> String { format!("{path} has {n} rows", path = p.display(), n = 1) }
            #[derive(Debug)] struct S { path: PathBuf }
            // #[path = "x.rs"] in a comment, and "include!(x)" in a string:
            const TEXT: &str = "#[path = \"x.rs\"] include!(x)";
        "##;
        assert_eq!(inclusion_faults("src/lib.rs", data), Vec::<String>::new());
        for text in [
            "#[path = \"sock.txt\"]\npub mod sock;\n",
            "#[path=\"../x.rs\"] mod x;",
            "#[cfg_attr(unix, path = \"unix.rs\")] mod os;",
            "include!(\"sock.inc\");\n",
            "std::include! (\"a\");",
            "use std::include as pull;",
            "m!(include);",
        ] {
            let faults = inclusion_faults("src/lib.rs", text);
            assert_eq!(faults.len(), 1, "{text}: {faults:?}");
            assert!(faults[0].contains("src/lib.rs:1"), "{faults:?}");
        }
    }

    #[test]
    fn a_socket_token_is_found_in_any_text_file_of_a_crate() {
        let tree = crate::tree_copy::TreeCopy::fresh_directory().expect("a scratch tree");
        let root = tree.path();
        let krate = root.join("crates").join("aurion-money");
        for (file, text) in [
            ("src/lib.rs", "pub fn f() {}\n"),
            ("gen/schemas/acl.json", "TcpStream in build output"),
            ("README.md", "No sockets here.\n"),
        ] {
            let path = krate.join(file);
            fs::create_dir_all(path.parent().expect("a parent")).expect("directories");
            fs::write(path, text).expect("a file");
        }
        fs::write(krate.join("icon.bin"), [0xff_u8, 0xfe, 0x00, 0x80]).expect("a file");
        assert_eq!(crate_directory_faults(root, &krate), Vec::<String>::new());

        // Source hidden in a file that is not named `.rs`.
        fs::write(
            krate.join("src").join("sock.txt"),
            "use std::net::TcpStream;\n",
        )
        .expect("a file");
        let faults = crate_directory_faults(root, &krate);
        assert_eq!(faults.len(), 2, "{faults:?}");
        assert!(
            faults.iter().all(|fault| fault.contains("sock.txt")),
            "{faults:?}"
        );
    }

    #[test]
    fn capability_files_are_read_at_any_depth_and_other_formats_are_faults() {
        let tree = crate::tree_copy::TreeCopy::fresh_directory().expect("a scratch tree");
        let root = tree.path();
        let directory = root.join("crates").join("aurion-app").join("capabilities");
        assert_eq!(capability_file_faults(root).len(), 1, "a missing directory");

        fs::create_dir_all(directory.join("more")).expect("directories");
        assert_eq!(capability_file_faults(root).len(), 1, "no capability file");

        let main =
            r#"{"identifier": "main", "windows": ["main"], "permissions": ["core:default"]}"#;
        fs::write(directory.join("main.json"), main).expect("a file");
        // A file that Tauri does not read as a capability is no fault.
        fs::write(directory.join(".DS_Store"), [0_u8, 1, 2]).expect("a file");
        assert_eq!(capability_file_faults(root), Vec::<String>::new());

        let shell = r#"{"identifier": "more", "permissions": ["shell:allow-open"]}"#;
        fs::write(directory.join("more").join("extra.json"), shell).expect("a file");
        let faults = capability_file_faults(root);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains("shell:allow-open"), "{faults:?}");

        fs::write(directory.join("net.toml"), "identifier = \"net\"\n").expect("a file");
        fs::write(directory.join("net.json5"), "{}").expect("a file");
        assert_eq!(capability_file_faults(root).len(), 3);
    }
}
