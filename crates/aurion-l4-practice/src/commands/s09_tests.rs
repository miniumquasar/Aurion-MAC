//! Tests of the S09 commands through `dispatch`: load a signed pack, list the
//! stored packs, pin a set, read the version in force on a date, and the
//! refusals. The packs are signed with the public test key (RFC 8032 TEST 1)
//! through the test key set, never through a `test-keys` build.

use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};
use aurion_l3_jurisdiction::registry::TP_ID;
use serde_json::{Value, json};

use super::*;
use crate::permissions;
use crate::testing::{FixedClock, TestFile};

const CHART: &[u8] = br#"{"accounts":[{"code":"2200","name":"Output tax","type":"liability"}]}"#;
const RULES: &[u8] = br#"{"rules":[{"rule_id":"rate.standard","versions":[
    {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
    {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"}]}]}"#;
const WATCH: &[u8] = br#"{"entries":[{"date":"2031-04-01","description":"A proposed change","source":"TP-W"}]}"#;

/// A pack file of TP with the rule versions above.
fn write_pack(dir: &std::path::Path, version: u64) -> String {
    let file = PackBuilder::new(TP_ID, "national", version)
        .field("obligations", json!(["tp.return"]))
        .field(
            "configuration_schema",
            json!({"keys":[{"key":"cash","kind":"bool","default":"false"}]}),
        )
        .file("data/chart.json", "chart_template", CHART)
        .file("data/rules.json", "rules", RULES)
        .file("data/watch.json", "watch_list", WATCH)
        .write(dir, &format!("incoming-{version}.aurpack"));
    file.0.to_string_lossy().into_owned()
}

struct Bench {
    commands: Commands,
    session: String,
    incoming: tempfile::TempDir,
    _store: tempfile::TempDir,
    _file: TestFile,
}

fn bench() -> Bench {
    let file = TestFile::new();
    let mut ledger = file.ledger_with_book();
    for (_, _, sql) in aurion_l3_jurisdiction::MIGRATIONS {
        ledger.sqlite().execute_batch(sql).expect("an L3 migration");
    }
    aurion_l1_ledger::audit::register_actions(&mut ledger, &aurion_l3_jurisdiction::audit_action_specs())
        .expect("registers PACK_PINNED");
    let mut commands = Commands::new();
    commands.set_clock(Box::new(FixedClock::at("2030-02-01T09:00:00Z")));
    super::handlers_s09::register(&mut commands).expect("registers");
    let store = tempfile::tempdir().expect("a store");
    commands.set_pack_store(store.path().to_path_buf());
    commands.trust_keys_for_tests(trusted_for_tests());
    let view = commands.attach_session(permissions::authenticate(ledger).expect("authenticates"));
    Bench {
        commands,
        session: view.session_id,
        incoming: tempfile::tempdir().expect("an incoming folder"),
        _store: store,
        _file: file,
    }
}

impl Bench {
    fn call(&mut self, command: CommandName, payload: Value) -> Result<Value, String> {
        let response = self.commands.dispatch(CommandRequest {
            session_id: Some(self.session.clone()),
            command,
            payload: CommandPayload(payload),
        });
        response
            .result
            .map(|outcome| outcome.0)
            .map_err(|error| error.code().to_owned())
    }
}

#[test]
fn an_owner_installs_pins_and_reads_the_version_in_force_on_two_dates() {
    let mut b = bench();
    let path = write_pack(b.incoming.path(), 1);
    let installed = b.call(CommandName::InstallPack, json!({"path": path})).expect("installed");
    assert_eq!(installed["cartridge_id"], "tp");

    let listed = b.call(CommandName::ListPacks, json!({})).expect("listed");
    assert_eq!(listed.as_array().expect("a list").len(), 1);

    let receipt = b
        .call(
            CommandName::PinPackSet,
            json!({"packs": [{"cartridge_id": "tp", "pack_version": 1}]}),
        )
        .expect("pinned");
    assert_eq!(receipt["pin_set_id"], 1);

    // The done-when of S09: two different rule version ids from one pack.
    let before = b
        .call(
            CommandName::RuleInForce,
            json!({"rule_ids": ["rate.standard"], "date": "2030-06-30"}),
        )
        .expect("in force");
    let after = b
        .call(
            CommandName::RuleInForce,
            json!({"rule_ids": ["rate.standard"], "date": "2030-07-01"}),
        )
        .expect("in force");
    assert_eq!(before["versions"][0]["version"], 1);
    assert_eq!(after["versions"][0]["version"], 2);
    assert_ne!(before["versions"][0]["version"], after["versions"][0]["version"]);
    assert_eq!(before["versions"][0]["pack_version"], after["versions"][0]["pack_version"]);

    let versions = b
        .call(CommandName::ListRuleVersions, json!({"rule_id": "rate.standard"}))
        .expect("versions");
    assert_eq!(versions["versions"].as_array().expect("a list").len(), 2);

    let info = b
        .call(CommandName::PackInfo, json!({"cartridge_id": "tp", "pack_version": 1}))
        .expect("info");
    assert_eq!(info["obligations"], json!(["tp.return"]));
    assert_eq!(info["configuration_keys"], json!(["cash"]));
    assert_eq!(info["watch_list"][0]["source"], "TP-W");

    let drift = b
        .call(CommandName::DriftReport, json!({"previous_pin_set": "1", "current_pin_set": "1"}))
        .expect("drift");
    assert_eq!(drift["documents"], json!([]));
}

#[test]
fn a_tampered_pack_is_refused_with_its_code_and_nothing_is_stored() {
    let mut b = bench();
    let path = write_pack(b.incoming.path(), 1);
    let mut bytes = std::fs::read(&path).expect("a pack");
    // A byte inside the rules file: the manifest still lists the old hash.
    let at = bytes
        .windows(14)
        .position(|window| window == b"\"rate.standard")
        .expect("the rules text is in the tar");
    bytes[at + 2] ^= 1;
    std::fs::write(&path, &bytes).expect("rewritten");
    let error = b.call(CommandName::InstallPack, json!({"path": path})).expect_err("refused");
    assert_eq!(error, "HashMismatch");
    let listed = b.call(CommandName::ListPacks, json!({})).expect("listed");
    assert_eq!(listed, json!([]));
}

#[test]
fn installing_the_same_pack_version_twice_and_reading_before_a_pin_are_refused() {
    let mut b = bench();
    let path = write_pack(b.incoming.path(), 1);
    b.call(CommandName::InstallPack, json!({"path": path.clone()})).expect("installed");
    let again = b.call(CommandName::InstallPack, json!({"path": path})).expect_err("a repeat");
    assert_eq!(again, "PackVersionExists");
    let none = b
        .call(
            CommandName::RuleInForce,
            json!({"rule_ids": ["rate.standard"], "date": "2030-06-30"}),
        )
        .expect_err("no pin set yet");
    assert_eq!(none, "NoPinSet");
}

#[test]
fn no_rule_in_force_is_reported_not_substituted() {
    let mut b = bench();
    let path = write_pack(b.incoming.path(), 1);
    b.call(CommandName::InstallPack, json!({"path": path})).expect("installed");
    b.call(
        CommandName::PinPackSet,
        json!({"packs": [{"cartridge_id": "tp", "pack_version": 1}]}),
    )
    .expect("pinned");
    let error = b
        .call(
            CommandName::RuleInForce,
            json!({"rule_ids": ["rate.standard"], "date": "2029-12-31"}),
        )
        .expect_err("before the first version");
    assert_eq!(error, "NoRuleInForce");
}

#[test]
fn the_statutory_calendar_needs_a_pin_set_and_a_real_day_and_invents_no_period() {
    let mut b = bench();
    let path = write_pack(b.incoming.path(), 1);
    b.call(CommandName::InstallPack, json!({"path": path})).expect("installed");
    let day = json!({"date": "2030-06-30"});
    let none = b.call(CommandName::StatutoryCalendar, day.clone()).expect_err("no pin set yet");
    assert_eq!(none, "NoPinSet");
    b.call(
        CommandName::PinPackSet,
        json!({"packs": [{"cartridge_id": "tp", "pack_version": 1}]}),
    )
    .expect("pinned");
    let bad = b
        .call(CommandName::StatutoryCalendar, json!({"date": "2030-02-30"}))
        .expect_err("no such day");
    assert_eq!(bad, "ShapeInvalid");
    // The test cartridge declares no calendar: the list is empty, not made up.
    assert_eq!(b.call(CommandName::StatutoryCalendar, day).expect("read"), json!([]));
}

#[test]
fn only_the_owner_installs_and_pins_and_every_user_reads() {
    use crate::permissions::{Role, roles_of};
    // The drift report is an Owner act from S10: it reads every posted document (S10).
    for command in [
        CommandName::InstallPack,
        CommandName::PinPackSet,
        CommandName::DriftReport,
    ] {
        assert_eq!(roles_of(command), &[Role::Owner], "{command}");
    }
    for command in [
        CommandName::DocumentTax,
        CommandName::ReproduceDocument,
        CommandName::ListPacks,
        CommandName::RuleInForce,
        CommandName::ListRuleVersions,
        CommandName::StatutoryCalendar,
        CommandName::PackInfo,
    ] {
        assert_eq!(
            roles_of(command),
            &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
            "{command}"
        );
    }
}
