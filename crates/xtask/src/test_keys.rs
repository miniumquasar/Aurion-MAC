//! The release-build check for `test-keys` (INV-C02, xtask part): a release
//! build never trusts the test pack signing key.
//!
//! The test key is RFC 8032 TEST 1, whose secret is public, so a build that
//! trusts it would trust a forged pack. A release build is made with
//! `--no-default-features`; this check resolves the workspace that way and
//! fails when any AURION crate has the feature `test-keys` enabled. The
//! fixture resolves the workspace with every feature on, which must fail.

use std::path::Path;

use cargo_metadata::{CargoOpt, Metadata, MetadataCommand};

use crate::report::{Checked, fixtures_verdict};

/// The feature the check guards.
const FEATURE: &str = "test-keys";

/// The workspace resolved with the given feature option.
fn resolved(app: &Path, option: CargoOpt) -> Result<Metadata, String> {
    MetadataCommand::new()
        .manifest_path(app.join("Cargo.toml"))
        .other_options(vec!["--locked".to_owned()])
        .features(option)
        .exec()
        .map_err(|error| format!("cargo metadata failed: {error}"))
}

/// The faults of a resolved workspace: every AURION crate that has
/// `test-keys` enabled.
pub fn feature_faults(metadata: &Metadata) -> Vec<String> {
    let Some(resolve) = &metadata.resolve else {
        return vec!["cargo metadata has no resolve section".to_owned()];
    };
    let mut faults = Vec::new();
    for node in &resolve.nodes {
        let Some(package) = metadata
            .packages
            .iter()
            .find(|package| package.id == node.id)
        else {
            continue;
        };
        let name = package.name.to_string();
        if name.starts_with("aurion-")
            && node
                .features
                .iter()
                .any(|feature| feature.as_str() == FEATURE)
        {
            faults.push(format!("{name} has the feature {FEATURE} enabled"));
        }
    }
    faults
}

/// The check: the release feature set of the tree, and the all-features set
/// as the fixture.
pub fn check(app: &Path) -> Checked {
    let tree = match resolved(app, CargoOpt::NoDefaultFeatures) {
        Ok(metadata) => feature_faults(&metadata),
        Err(error) => vec![error],
    };
    let fixture_faults = match resolved(app, CargoOpt::AllFeatures) {
        Ok(metadata) => feature_faults(&metadata),
        Err(error) => vec![error],
    };
    let fixture = fixtures_verdict(&[("all-features", &fixture_faults, FEATURE)]);
    Checked { tree, fixture }
}
