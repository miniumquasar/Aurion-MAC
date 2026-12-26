//! The development-only pack tool (S09): assembles and signs the test packs of
//! 07_INVARIANTS.md section 3 (TP pack 1 and 2) and the tampered variants (a)
//! to (m) of INV-C02 with the public test key (RFC 8032 TEST 1). Compiled only
//! with `test-fixtures`; the key is not a secret, and a release build neither
//! contains this module nor trusts the key (`xtask check-test-keys`).
//!
//! `aurion-cli make-test-pack <name> <file>` writes one pack: `tp-1`, `tp-2`,
//! or `variant-a` to `variant-m`.

use std::path::Path;

use aurion_l0_platform::updates::testing::{PackBuilder, TEST_SECRET};
use serde_json::{Value, json};

/// The id of the national test cartridge.
pub const TP: &str = "tp";

const CHART: &[u8] = br#"{"accounts":[
    {"code":"1010","name":"Cash","type":"asset"},
    {"code":"1100","name":"Receivables","type":"asset"},
    {"code":"2000","name":"Payables","type":"liability"},
    {"code":"2200","name":"Tax","type":"liability"},
    {"code":"2210","name":"Deferred tax","type":"liability"},
    {"code":"3000","name":"Capital","type":"equity"},
    {"code":"3100","name":"Retained earnings","type":"equity"},
    {"code":"4000","name":"Sales","type":"income"},
    {"code":"5000","name":"Purchases","type":"expense"},
    {"code":"6000","name":"Rent","type":"expense"}]}"#;

/// The account codes of the TP chart template, in order.
pub const CHART_CODES: [&str; 10] = [
    "1010", "1100", "2000", "2200", "2210", "3000", "3100", "4000", "5000", "6000",
];

const ROLES: &[u8] = br#"{"entries":[
    {"role":"output_tax","account":"2200"},
    {"role":"input_tax","account":"2200"},
    {"role":"deferred_output_tax","account":"2210"},
    {"role":"deferred_input_tax","account":"2210"}]}"#;

/// TP pack 1: `rate.standard` V1 20 percent from 2030-01-01 and V2 5 percent
/// from 2030-07-01; `rate.reduced` V1 5 percent from 2030-01-01 and a
/// tombstone from 2030-10-01.
pub const RULES_1: &[u8] = br#"{"rules":[
    {"rule_id":"rate.standard","versions":[
      {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
      {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"}]},
    {"rule_id":"rate.reduced","versions":[
      {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.05"},"source":"TP"},
      {"version":2,"valid_from":"2030-10-01","tombstone":true,"source":"TP"}]}]}"#;

/// TP pack 2 adds V3 to `rate.standard`: 5 percent from 2030-04-01.
const RULES_2: &[u8] = br#"{"rules":[
    {"rule_id":"rate.standard","versions":[
      {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
      {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"},
      {"version":3,"valid_from":"2030-04-01","payload":{"rate":"0.05"},"source":"TP"}]},
    {"rule_id":"rate.reduced","versions":[
      {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.05"},"source":"TP"},
      {"version":2,"valid_from":"2030-10-01","tombstone":true,"source":"TP"}]}]}"#;

const POLICY: &[u8] = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
    "lock_move_back_allowed":true,"back_posting_limit":"none","max_year_months":12,
    "long_year_exceptions":[{"kind":"first_year","max_months":18}]}"#;

const NUMBERING: &[u8] = br#"{"scheme":"continuous"}"#;

const WATCH: &[u8] = br#"{"entries":[
    {"date":"2031-04-01","description":"A proposed change, not enacted","source":"TP-W"}]}"#;

/// The configuration the TP pack declares: `cash` (test data, a bool).
fn schema() -> Value {
    json!({"keys":[{"key":"cash","kind":"bool","default":"false"}]})
}

fn tp_pack(version: u64, rules: &[u8]) -> PackBuilder {
    tp_pack_policy(version, rules, POLICY)
}

/// A TP pack of `version` with `rules` and the ledger policy `policy`.
#[must_use]
pub fn tp_pack_policy(version: u64, rules: &[u8], policy: &[u8]) -> PackBuilder {
    PackBuilder::new(TP, "national", version)
        .field("obligations", json!(["vat_return"]))
        .field("configuration_schema", schema())
        .file("data/chart.json", "chart_template", CHART)
        .file("data/roles.json", "account_roles", ROLES)
        .file("data/rules.json", "rules", rules)
        .file("data/policy.json", "ledger_policy", policy)
        .file("data/numbering.json", "numbering", NUMBERING)
        .file("data/watch.json", "watch_list", WATCH)
}

/// TP pack 1.
#[must_use]
pub fn tp_pack_1() -> PackBuilder {
    tp_pack(1, RULES_1)
}

/// TP pack 2: pack 1 and the backdated version V3.
#[must_use]
pub fn tp_pack_2() -> PackBuilder {
    tp_pack(2, RULES_2)
}

/// The variants of INV-C02 with the refusal code each is expected to get.
pub const VARIANTS: [(char, &str); 13] = [
    ('a', "SignatureInvalid"),
    ('b', "SignatureInvalid"),
    ('c', "SignatureInvalid"),
    ('d', "HashMismatch"),
    ('e', "UnexpectedMember"),
    ('f', "UnexpectedMember"),
    ('g', "Unreadable"),
    ('h', "FormatNewer"),
    ('i', "UnknownModuleVersion"),
    ('j', "ContentInvalid"),
    ('k', "ContentInvalid"),
    ('l', "ContentInvalid"),
    ('m', "ContentInvalid"),
];

/// A tar of the named members in the given order.
fn tar_of(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, bytes) in members {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, name, *bytes)
            .expect("a member");
    }
    builder.into_inner().expect("a tar")
}

/// The pack as members: the manifest, the signature and the data files, each
/// replaceable, so a variant changes exactly one thing.
struct Members {
    manifest: Vec<u8>,
    signature: Option<Vec<u8>>,
    files: Vec<(String, Vec<u8>)>,
}

impl Members {
    fn of(builder: &PackBuilder) -> Members {
        let manifest = builder.manifest_bytes();
        let signature = Some(builder.sign(&manifest));
        let files = builder
            .files
            .iter()
            .map(|(path, _, bytes)| (path.clone(), bytes.clone()))
            .collect();
        Members {
            manifest,
            signature,
            files,
        }
    }

    fn tar(&self) -> Vec<u8> {
        let mut members: Vec<(&str, &[u8])> = vec![("manifest.json", &self.manifest)];
        if let Some(signature) = &self.signature {
            members.push(("manifest.sig", signature));
        }
        for (path, bytes) in &self.files {
            members.push((path, bytes));
        }
        tar_of(&members)
    }
}

/// The bytes of variant `letter`, `a` to `m`, of TP pack 1; `None` for any
/// other letter.
#[must_use]
pub fn variant(letter: char) -> Option<Vec<u8>> {
    variant_of(tp_pack_1(), letter)
}

/// The bytes of variant `letter`, `a` to `m`, of the pack `base`, whose second file is its
/// role map and which has no tracking categories; `None` for any other letter.
#[must_use]
pub fn variant_of(base: PackBuilder, letter: char) -> Option<Vec<u8>> {
    let bytes = match letter {
        // (a) the signature removed.
        'a' => {
            let mut members = Members::of(&base);
            members.signature = None;
            members.tar()
        }
        // (b) signed with a key outside the trusted set.
        'b' => {
            let mut other = base;
            other.secret = [9; 32];
            other.build()
        }
        // (c) one hash of the manifest edited after signing.
        'c' => {
            let mut members = Members::of(&base);
            let mut manifest = base.manifest_value();
            manifest["files"][0]["sha256"] = json!("0".repeat(64));
            members.manifest = serde_json::to_vec(&manifest).expect("a manifest");
            members.tar()
        }
        // (d) one data byte changed.
        'd' => {
            let mut members = Members::of(&base);
            members.files[0].1[3] ^= 1;
            members.tar()
        }
        // (e) a data file the manifest does not list.
        'e' => {
            let mut members = Members::of(&base);
            members
                .files
                .push(("data/extra.json".to_owned(), b"{}".to_vec()));
            members.tar()
        }
        // (f) the signature before the manifest.
        'f' => {
            let members = Members::of(&base);
            let signature = members.signature.clone().expect("a signature");
            let mut order: Vec<(&str, &[u8])> = vec![
                ("manifest.sig", &signature),
                ("manifest.json", &members.manifest),
            ];
            for (path, bytes) in &members.files {
                order.push((path, bytes));
            }
            tar_of(&order)
        }
        // (g) a tar cut inside a data file.
        'g' => {
            let bytes = Members::of(&base).tar();
            bytes[..bytes.len() / 2 + 100].to_vec()
        }
        // (h) a newer format version.
        'h' => base.field("format_version", json!(2)).build(),
        // (i) a module version this build does not know.
        'i' => base.field("module_version", json!(9)).build(),
        // (j) a data file that does not parse.
        'j' => base
            .file("data/extra.json", "numbering", b"not json")
            .build(),
        // (k) a role map naming an account the chart lacks.
        'k' => {
            let mut bad = base;
            bad.files[1].2 = br#"{"entries":[{"role":"output_tax","account":"9999"}]}"#.to_vec();
            bad.build()
        }
        // (l) a cycle among report lines.
        'l' => base
            .file(
                "data/maps.json",
                "report_maps",
                br#"{"maps":[{"return_id":"r","valid_from":"2030-01-01","boxes":[
                    {"id":"1","selector":"a","refs":["2"]},
                    {"id":"2","selector":"b","refs":["1"]}]}]}"#,
            )
            .build(),
        // (m) a tracking category with no kind.
        'm' => base
            .file(
                "data/tracking.json",
                "tracking_categories",
                br#"{"categories":[{"category_id":"c","values":["a"]}]}"#,
            )
            .build(),
        _ => return None,
    };
    Some(bytes)
}

/// The bytes of the pack called `name`: `tp-1`, `tp-2` or `variant-a` to
/// `variant-m`.
#[must_use]
pub fn named(name: &str) -> Option<Vec<u8>> {
    match name {
        "tp-1" => Some(tp_pack_1().build()),
        "tp-2" => Some(tp_pack_2().build()),
        "uk-1" => Some(crate::uk_checks::uk_pack_bytes()),
        "uk-2" => Some(
            crate::uk_checks::uk_pack_builder()
                .field("module_version", serde_json::json!(2))
                .build(),
        ),
        other => {
            let letter = other.strip_prefix("variant-")?;
            let mut letters = letter.chars();
            let (first, rest) = (letters.next()?, letters.next());
            if rest.is_some() {
                return None;
            }
            variant(first)
        }
    }
}

/// Writes the pack `name` to `file`; the cause when there is no such pack or
/// the file cannot be written.
pub fn write_named(name: &str, file: &Path) -> Result<(), String> {
    let bytes = named(name).ok_or_else(|| {
        format!("no test pack is named {name:?}; use tp-1, tp-2, uk-1, uk-2 or variant-a to variant-m")
    })?;
    std::fs::write(file, bytes).map_err(|error| format!("{}: {error}", file.display()))
}

/// The secret key of the test pack key, so a script can sign its own pack.
pub const SECRET: [u8; 32] = TEST_SECRET;

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_l0_platform::updates::testing::trusted_for_tests;
    use aurion_l3_jurisdiction::{compiled_cartridges, verify::verify_pack_with_keys};

    fn code_of(bytes: &[u8]) -> String {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("pack.aurpack");
        std::fs::write(&path, bytes).expect("a file");
        let file = aurion_l0_platform::FilePath(path);
        match verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges()) {
            Ok(_) => "ok".to_owned(),
            Err(error) => error.code().to_owned(),
        }
    }

    #[test]
    fn both_valid_packs_load() {
        assert_eq!(code_of(&named("tp-1").expect("tp-1")), "ok");
        assert_eq!(code_of(&named("tp-2").expect("tp-2")), "ok");
    }

    #[test]
    fn every_variant_gets_its_code() {
        for (letter, code) in VARIANTS {
            let bytes = variant(letter).expect("a variant");
            assert_eq!(code_of(&bytes), code, "variant {letter}");
        }
        assert_eq!(variant('n'), None);
        assert_eq!(named("variant-ab"), None);
    }
}
