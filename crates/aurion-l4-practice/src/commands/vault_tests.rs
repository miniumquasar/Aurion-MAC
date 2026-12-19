//! Tests of the vault commands through `dispatch`: INV-V01, V02, V05 and V07
//! (the vault-open cases) and the S03 cases of INV-L16. The cases that need
//! a second process (INV-V03, INV-V04) are scripts of `aurion-cli`.

use std::fs;
use std::path::{Path, PathBuf};

use aurion_l0_platform::lock;
use aurion_l0_platform::vault_container::{MigrationUnit, unit_hash};
use aurion_l0_platform::{HolderInfo, VaultPath};
use aurion_l1_ledger::audit::{
    ActorRef, AuditFilter, AuditRange, MasterDataReceipt, list_events, verify_chain,
};
use aurion_l1_ledger::posting::{CommitReceipt, TrialBalance};
use serde_json::{Value, json};

use super::vault::{
    BackupReceiptView, CloseReportView, NewVaultSession, ReplaceReceiptView, RestoreResult,
};
use super::*;
use crate::permissions::{self, SessionView};
use crate::testing::SharedClock;

const PASS: &str = "correct-pass-1";
const START: &str = "2030-01-01T09:00:00Z";

struct Env {
    dir: tempfile::TempDir,
    clock: SharedClock,
    commands: Commands,
}

fn commands_with(clock: &SharedClock, units: Vec<MigrationUnit>) -> Commands {
    let mut commands = Commands::new();
    commands.set_clock(Box::new(clock.clone()));
    commands.set_kdf_profile(KdfProfile::Floor);
    commands
        .register_migrations(units)
        .expect("registers the migrations");
    commands.register_audit_actions(permissions::registered_audit_action_specs());
    register_ledger_commands(&mut commands).expect("registers the ledger commands");
    commands
}

fn frozen_units() -> Vec<MigrationUnit> {
    let mut units = aurion_l1_ledger::migration_units();
    units.extend(migration_units());
    units
}

/// The highest migration number any layer registered (D-188).
fn highest_registered() -> u32 {
    frozen_units()
        .iter()
        .map(|unit| unit.number)
        .max()
        .expect("units")
}

fn env() -> Env {
    let clock = SharedClock::at(START);
    let commands = commands_with(&clock, frozen_units());
    Env {
        dir: tempfile::tempdir().expect("a directory"),
        clock,
        commands,
    }
}

impl Env {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn call<T: for<'de> serde::Deserialize<'de>>(
        &mut self,
        session: Option<&str>,
        command: CommandName,
        payload: Value,
    ) -> Result<T, CommandError> {
        let response = self.commands.dispatch(CommandRequest {
            session_id: session.map(str::to_owned),
            command,
            payload: CommandPayload(payload),
        });
        response
            .result
            .map(|outcome| outcome.read().expect("the result type"))
    }

    fn create(&mut self, name: &str) -> NewVaultSession {
        let path = self.path(name).display().to_string();
        self.call(
            None,
            CommandName::CreateVault,
            json!({"path": path, "name": "Test Books", "base_currency": "GBP", "owner_name": "Olive Owner",
                   "setup_answers": {"multi_country": false, "multi_currency": false}, "passphrase": PASS}),
        )
        .expect("creates the vault")
    }

    fn open(&mut self, name: &str, credential: Value) -> Result<SessionView, CommandError> {
        let path = self.path(name).display().to_string();
        self.call(
            None,
            CommandName::OpenVault,
            json!({"path": path, "credential": credential}),
        )
    }

    fn open_with_passphrase(&mut self, name: &str) -> SessionView {
        self.open(name, json!({"kind": "passphrase", "text": PASS}))
            .expect("opens")
    }

    fn close(&mut self, view: &SessionView) -> CloseReportView {
        self.call(Some(&view.session_id), CommandName::CloseVault, json!({}))
            .expect("closes")
    }

    fn run<T: for<'de> serde::Deserialize<'de>>(
        &mut self,
        view: &SessionView,
        command: CommandName,
        payload: Value,
    ) -> T {
        self.call(Some(&view.session_id), command, payload)
            .expect("runs")
    }

    /// JS: three accounts and two journals, posted.
    fn seed(&mut self, view: &SessionView) {
        for (code, name, kind) in [
            ("1010", "Cash", "asset"),
            ("3000", "Capital", "equity"),
            ("6000", "Rent", "expense"),
        ] {
            let _: MasterDataReceipt = self.run(
                view,
                CommandName::SaveAccount,
                json!({"account": {"code": code, "name": name, "type": kind, "active": true}}),
            );
        }
        let line = |account: &str, amount: &str| json!({"account_id": account, "amount": {"text": amount, "currency": "GBP"}});
        for (key, date, debit, credit, amount) in [
            ("j1", "2030-01-05", "1", "2", "5000.00"),
            ("j2", "2030-01-15", "3", "1", "1200.00"),
        ] {
            let negative = format!("-{amount}");
            let draft: String = self.run(
                view,
                CommandName::SaveManualJournalDraft,
                json!({"date": date, "adjustment": false, "narrative": key, "lines": [line(debit, amount), line(credit, &negative)]}),
            );
            let _: CommitReceipt = self.run(
                view,
                CommandName::PostManualJournal,
                json!({"draft_id": draft, "idempotency_key": key}),
            );
        }
    }

    fn trial_balance(&mut self, view: &SessionView) -> TrialBalance {
        self.run(
            view,
            CommandName::TrialBalance,
            json!({"selector": {"range": {"start": "0001-01-01", "end": "9999-12-31"}}}),
        )
    }

    fn tail(&mut self, view: &SessionView) -> String {
        let session = self
            .commands
            .session_mut(&view.session_id)
            .expect("the session");
        verify_chain(session.connection(), &AuditRange::ALL)
            .expect("verifies")
            .tail_hash
    }

    fn actions(&mut self, view: &SessionView) -> Vec<(String, String)> {
        let session = self
            .commands
            .session_mut(&view.session_id)
            .expect("the session");
        list_events(session.connection(), &AuditFilter::default())
            .expect("lists")
            .into_iter()
            .map(|event| (event.action.as_str().to_owned(), event.object_ref))
            .collect()
    }
}

fn error_code<T: std::fmt::Debug>(result: Result<T, CommandError>) -> String {
    result.expect_err("an error").code().to_owned()
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("lists")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// ---- create and open (INV-V02, INV-V03, INV-V07) -----------------------------

#[test]
fn creating_a_vault_writes_one_audit_row_and_returns_the_owner_session_holding_the_lock() {
    let mut env = env();
    let created = env.create("New.aurion");
    let view = created.session.clone();
    assert_eq!(
        (
            view.user_id.to_string().as_str(),
            view.role,
            view.book_id.to_string().as_str()
        ),
        ("1", Role::Owner, "1")
    );
    let groups: Vec<&str> = created.recovery_key.split('-').collect();
    assert_eq!(groups.len(), 16);
    assert!(groups.iter().all(|g| g.len() == 5));
    // Exactly one audit row, VAULT_CREATED, first in the chain; no VAULT_OPENED and no SCHEMA_MIGRATED.
    assert_eq!(
        env.actions(&view),
        [("VAULT_CREATED".to_owned(), "book:1".to_owned())]
    );
    // The schema version is the highest registered number, with no backup taken.
    let session = env.commands.session_mut(&view.session_id).unwrap();
    assert_eq!(
        session.vault().unwrap().schema_version,
        highest_registered()
    );
    assert_eq!(
        names_in(env.dir.path()),
        ["New.aurion"],
        "no backup beside the vault"
    );
    // INV-V03: the created vault holds its lock from creation.
    let held = lock::acquire(&VaultPath(env.path("New.aurion")));
    assert!(matches!(
        held,
        Err(aurion_l0_platform::L0Error::HeldBy(HolderInfo { .. }))
    ));
    let again = env.open("New.aurion", json!({"kind": "passphrase", "text": PASS}));
    assert_eq!(error_code(again), "HeldBy");
}

#[test]
fn the_vault_holds_one_owner_with_both_slots_bound_and_the_first_setup_answers() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    let session = env.commands.session_mut(&view.session_id).unwrap();
    let sql = session.connection().sqlite();
    let users: Vec<(i64, String, String, String)> = sql
        .prepare("SELECT user_id, name, role, state FROM l4_user")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        users,
        [(
            1,
            "Olive Owner".to_owned(),
            "owner".to_owned(),
            "active".to_owned()
        )]
    );
    let bound: Vec<(i64, String)> = sql
        .prepare("SELECT user_id, kind FROM l4_key_slot_binding ORDER BY slot_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(bound, [(1, "user".to_owned()), (1, "recovery".to_owned())]);
    let answers: (i64, String) = sql
        .query_row("SELECT version, value FROM l4_vault_setting_version WHERE setting_key = 'setup_answers'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(
        answers,
        (
            1,
            r#"{"multi_country":false,"multi_currency":false}"#.to_owned()
        )
    );
}

#[test]
fn a_created_vault_with_an_unknown_currency_or_a_refused_path_leaves_nothing() {
    let mut env = env();
    let path = env.path("Bad.aurion").display().to_string();
    let payload = |currency: &str, path: &str| {
        json!({"path": path, "name": "B", "base_currency": currency, "owner_name": "O",
               "setup_answers": {"multi_country": false, "multi_currency": false}, "passphrase": PASS})
    };
    let unknown: Result<NewVaultSession, _> =
        env.call(None, CommandName::CreateVault, payload("ZZZ", &path));
    assert_eq!(error_code(unknown), "UnknownCurrency");
    let sync = env.path("OneDrive - Firm");
    fs::create_dir(&sync).unwrap();
    let refused: Result<NewVaultSession, _> = env.call(
        None,
        CommandName::CreateVault,
        payload("GBP", &sync.join("Test.aurion").display().to_string()),
    );
    let error = refused.expect_err("refused");
    assert_eq!(
        (error.code(), error.to_string().as_str()),
        ("PathRefused", "PathRefused(SyncRootName)")
    );
    assert_eq!(names_in(env.dir.path()), ["OneDrive - Firm"]);
    assert_eq!(names_in(&sync), Vec::<String>::new());
}

#[test]
fn the_passphrase_and_the_recovery_key_open_the_vault_as_the_creating_owner() {
    let mut env = env();
    let created = env.create("Test.aurion");
    env.close(&created.session);
    let by_recovery = env
        .open(
            "Test.aurion",
            json!({"kind": "recovery_key", "text": created.recovery_key}),
        )
        .expect("opens");
    assert_eq!(
        (by_recovery.user_id.to_string().as_str(), by_recovery.role),
        ("1", Role::Owner)
    );
    // VAULT_OPENED names that user as the actor.
    let session = env.commands.session_mut(&by_recovery.session_id).unwrap();
    let opened = list_events(session.connection(), &AuditFilter::default()).unwrap();
    let last = opened.last().unwrap();
    assert_eq!(last.action.as_str(), "VAULT_OPENED");
    assert_eq!(last.actor, ActorRef::Human("1".parse().expect("a user id")));
    env.close(&by_recovery);
    let by_passphrase = env.open_with_passphrase("Test.aurion");
    assert_eq!(by_passphrase.role, Role::Owner);
}

#[test]
fn a_wrong_passphrase_opens_nothing_and_releases_the_lock() {
    let mut env = env();
    let created = env.create("Test.aurion");
    env.close(&created.session);
    let wrong = env.open(
        "Test.aurion",
        json!({"kind": "passphrase", "text": "wrong-pass-1"}),
    );
    assert_eq!(error_code(wrong), "WrongKey");
    assert!(
        lock::acquire(&VaultPath(env.path("Test.aurion"))).is_ok(),
        "the refused open released the vault lock"
    );
    // Nothing was opened: the next open with the right passphrase is the first session.
    assert_eq!(env.open_with_passphrase("Test.aurion").role, Role::Owner);
}

#[test]
fn closing_writes_vault_closed_removes_the_session_and_releases_the_lock() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    let report = env.close(&view);
    assert!(report.lock_released && report.snapshot_error.is_none());
    assert_eq!(
        error_code(env.call::<Value>(Some(&view.session_id), CommandName::TrialBalance, json!({}))),
        "NoSession"
    );
    let reopened = env.open_with_passphrase("Test.aurion");
    let actions: Vec<String> = env.actions(&reopened).into_iter().map(|(a, _)| a).collect();
    assert_eq!(actions, ["VAULT_CREATED", "VAULT_CLOSED", "VAULT_OPENED"]);
}

#[test]
fn a_vault_whose_trail_is_shorter_or_other_than_its_last_close_here_is_refused() {
    let mut env = env();
    let dir = with_app_data(&mut env);
    let view = env.create("Test.aurion").session;
    env.close(&view);
    let anchors: Vec<PathBuf> = std::fs::read_dir(dir.join("audit-anchor")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(anchors.len(), 1);
    let file = &anchors[0];
    let reopened = env.open_with_passphrase("Test.aurion");
    env.close(&reopened);
    let written = std::fs::read_to_string(file).unwrap();
    // The tail cut: the anchored row is past the end of the trail.
    std::fs::write(file, r#"{"seq":999,"hash":"00"}"#).unwrap();
    assert_eq!(error_code(env.open("Test.aurion", json!({"kind": "passphrase", "text": PASS}))), "ChainCut");
    // The tail rewritten: the anchored row has another hash.
    let seq = written.split(['{', ',']).find_map(|part| part.strip_prefix(r#""seq":"#)).unwrap();
    std::fs::write(file, format!(r#"{{"seq":{seq},"hash":"{}"}}"#, "0".repeat(64))).unwrap();
    assert_eq!(error_code(env.open("Test.aurion", json!({"kind": "passphrase", "text": PASS}))), "ChainCut");
    // The anchor as written still opens the vault.
    std::fs::write(file, written).unwrap();
    env.open_with_passphrase("Test.aurion");
}

// ---- settings (INV-L16, S03 cases) --------------------------------------------

#[test]
fn saving_the_setup_answers_adds_a_version_and_a_policy_changed_row_and_history_is_insert_only() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.clock.advance(60);
    let receipt: MasterDataReceipt = env.run(
        &view,
        CommandName::SaveVaultSetting,
        json!({"change": {"kind": "setup_answers", "answers": {"multi_country": true, "multi_currency": false}}}),
    );
    assert_eq!(
        (receipt.object_ref.as_str(), receipt.version),
        ("setting:setup_answers", 2)
    );
    assert!(receipt.before_digest.is_some());
    let actions = env.actions(&view);
    assert_eq!(
        actions.last().unwrap(),
        &(
            "POLICY_CHANGED".to_owned(),
            "setting:setup_answers".to_owned()
        )
    );
    assert_eq!(actions.len(), 2, "VAULT_CREATED, then one POLICY_CHANGED");
    // Version rows are insert-only at storage level.
    let session = env.commands.session_mut(&view.session_id).unwrap();
    let sql = session.connection().sqlite();
    for statement in [
        "UPDATE l4_vault_setting_version SET value = 'x' WHERE version = 1",
        "DELETE FROM l4_vault_setting_version WHERE version = 1",
        "UPDATE l4_vault_setting_version SET value = 'x' WHERE version = 2",
        "DELETE FROM l4_vault_setting_version WHERE version = 2",
    ] {
        assert!(sql.execute(statement, []).is_err(), "{statement}");
    }
}

#[test]
fn a_key_outside_the_closed_list_or_a_value_outside_its_form_is_refused_and_writes_nothing() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    let before = env.actions(&view).len();
    let save = |env: &mut Env, key: &str, value: &str| {
        env.call::<MasterDataReceipt>(
            Some(&view.session_id),
            CommandName::SaveVaultSetting,
            json!({"change": {"kind": "setting", "key": key, "value": value}}),
        )
    };
    assert_eq!(
        error_code(save(&mut env, "favourite_colour", "blue")),
        "SettingUnknown"
    );
    assert_eq!(
        error_code(save(&mut env, "aged_buckets", "30,60")),
        "SettingInvalid"
    );
    assert_eq!(
        error_code(save(&mut env, "aged_buckets", "0, 30")),
        "SettingInvalid"
    );
    assert_eq!(
        error_code(save(&mut env, "match_window", "five")),
        "SettingInvalid"
    );
    assert_eq!(env.actions(&view).len(), before);
    let ok = save(&mut env, "aged_buckets", "0,30,60,90").expect("a stored form");
    assert_eq!(ok.version, 1);
}

// ---- backup, restore, accept (INV-V01, INV-V05) -------------------------------

fn tick(env: &Env) {
    env.clock.advance(1);
}

/// A backup into the test directory.
fn backup(env: &mut Env, view: &SessionView) -> BackupReceiptView {
    tick(env);
    let folder = env.dir.path().display().to_string();
    env.run(view, CommandName::BackupVault, json!({"target": folder}))
}

fn restore(env: &mut Env, file: &str, destination: &str) -> Result<RestoreResult, CommandError> {
    tick(env);
    env.call(
        None,
        CommandName::RestoreVault,
        json!({"backup": file, "destination": env.path(destination).display().to_string(),
               "credential": {"kind": "passphrase", "text": PASS}}),
    )
}

#[test]
fn a_backup_is_named_by_the_vault_and_the_stamp_has_no_cache_and_writes_backup_made() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    fs::write(env.path("Test.aurion/cache/cache.db"), "rebuildable").unwrap();
    let receipt = backup(&mut env, &view);
    assert_eq!(receipt.utc_stamp, "20300101T090001Z");
    assert!(
        receipt.path.ends_with("Test-20300101T090001Z.aurbak"),
        "{}",
        receipt.path
    );
    let verification = aurion_l0_platform::backup::verify_backup(&aurion_l0_platform::FilePath(
        PathBuf::from(&receipt.path),
    ))
    .unwrap();
    assert!(
        verification
            .members
            .iter()
            .all(|m| !m.member.starts_with("cache")),
        "no cache member (INV-V05)"
    );
    assert_eq!(verification.manifest_sha256, receipt.manifest_sha256);
    assert_eq!(env.actions(&view).last().unwrap().0, "BACKUP_MADE");
}

#[test]
fn deleting_the_cache_changes_no_posting_and_open_makes_it_again() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    let before = env.trial_balance(&view);
    env.close(&view);
    fs::create_dir_all(env.path("Test.aurion/cache")).unwrap();
    fs::remove_dir_all(env.path("Test.aurion/cache")).unwrap();
    let reopened = env.open_with_passphrase("Test.aurion");
    assert!(
        env.path("Test.aurion/cache").is_dir(),
        "cache/ is recreated"
    );
    assert_eq!(env.trial_balance(&reopened), before);
}

#[test]
fn damage_restore_and_accept_bring_the_books_back_and_keep_the_old_vault() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    let t1 = env.trial_balance(&view);
    let h1 = env.tail(&view);
    let b1 = backup(&mut env, &view);
    env.close(&view);

    // Zero 4096 bytes inside ledger.db: open fails, nothing opened.
    let ledger = env.path("Test.aurion/ledger.db");
    let mut bytes = fs::read(&ledger).unwrap();
    bytes[4096..8192].fill(0);
    fs::write(&ledger, bytes).unwrap();
    assert_eq!(
        error_code(env.open("Test.aurion", json!({"kind": "passphrase", "text": PASS}))),
        "QuickCheckFailed"
    );
    assert!(lock::acquire(&VaultPath(env.path("Test.aurion"))).is_ok());

    // Restore B1 with destination Test.aurion: the staging directory beside it.
    let restored = restore(&mut env, &b1.path, "Test.aurion").expect("restores");
    assert!(
        restored
            .staging_path
            .ends_with("Test.aurion.restoring-20300101T090002Z"),
        "{}",
        restored.staging_path
    );
    assert!(restored.verification.ok);
    assert!(
        restored
            .checks
            .iter()
            .any(|c| c.name == "trial_balance_zero" && c.outcome == "passed")
    );
    assert!(
        restored
            .checks
            .iter()
            .any(|c| c.name == "ar_control_equals_open_items" && c.outcome == "passed")
    );
    // The damaged Test.aurion is not touched; the copy holds T1 and tail H1.
    assert!(fs::read(&ledger).unwrap().len() >= 8192);
    let copy = restored.session.clone();
    assert_eq!(env.trial_balance(&copy), t1);
    assert_eq!(env.tail(&copy), h1);

    // Accept in the Owner session on the copy.
    tick(&env);
    let accepted: ReplaceReceiptView =
        env.run(&copy, CommandName::AcceptRestore, json!({"live_passphrase": PASS}));
    assert!(
        accepted
            .replaced_path
            .as_deref()
            .unwrap()
            .ends_with("Test.aurion.replaced-20300101T090003Z")
    );
    assert_eq!(
        error_code(env.call::<Value>(Some(&copy.session_id), CommandName::TrialBalance, json!({}))),
        "NoSession"
    );
    assert!(
        env.path("Test.aurion.replaced-20300101T090003Z").is_dir(),
        "the old vault is kept"
    );
    assert!(!env.path("Test.aurion.restoring-20300101T090002Z").exists());
    let reopened = env.open_with_passphrase("Test.aurion");
    assert_eq!(env.trial_balance(&reopened), t1);
    let actions: Vec<String> = env.actions(&reopened).into_iter().map(|(a, _)| a).collect();
    assert!(actions.contains(&"RESTORE_ACCEPTED".to_owned()));
}

#[test]
fn a_backup_with_one_flipped_byte_is_refused_before_anything_is_unpacked() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    let b1 = backup(&mut env, &view);
    env.close(&view);
    let mut bytes = fs::read(&b1.path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    let damaged = env.path("B1-damaged.aurbak");
    fs::write(&damaged, bytes).unwrap();
    let before = names_in(env.dir.path());
    let refused = restore(&mut env, &damaged.display().to_string(), "Test.aurion");
    assert_eq!(error_code(refused), "HashMismatch");
    assert_eq!(
        names_in(env.dir.path()),
        before,
        "nothing unpacked, nothing replaced"
    );
}

#[test]
fn a_fault_between_the_two_renames_leaves_both_directories_whole_and_a_fresh_restore_recovers() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    let t1 = env.trial_balance(&view);
    let b1 = backup(&mut env, &view);
    env.close(&view);

    let restored = restore(&mut env, &b1.path, "Test.aurion").expect("restores");
    tick(&env);
    aurion_l0_platform::backup::arm_restore_swap_fault();
    let failed: Result<ReplaceReceiptView, _> = env.call(
        Some(&restored.session.session_id),
        CommandName::AcceptRestore,
        json!({"live_passphrase": PASS}),
    );
    let error = failed.expect_err("the swap faults");
    assert_eq!(error.code(), "ReplaceFailed");
    let named = error.to_string();
    assert!(
        named.contains("Test.aurion.restoring-") && named.contains("Test.aurion.replaced-"),
        "{named}"
    );
    // The old vault is whole under its replaced name; the staging directory still opens and passes the checks.
    let replaced = format!("Test.aurion.replaced-{}", "20300101T090003Z");
    assert!(env.path(&replaced).is_dir() && !env.path("Test.aurion").exists());
    let staged = env
        .open(
            "Test.aurion.restoring-20300101T090002Z",
            json!({"kind": "passphrase", "text": PASS}),
        )
        .expect("opens");
    assert_eq!(env.trial_balance(&staged), t1);
    env.close(&staged);

    // A fresh restore to the same destination, then accept: the vault opens with T1.
    let again = restore(&mut env, &b1.path, "Test.aurion").expect("restores again");
    tick(&env);
    let accepted: ReplaceReceiptView =
        env.run(&again.session, CommandName::AcceptRestore, json!({"live_passphrase": PASS}));
    assert_eq!(
        accepted.replaced_path, None,
        "the destination did not exist"
    );
    let reopened = env.open_with_passphrase("Test.aurion");
    assert_eq!(env.trial_balance(&reopened), t1);
}

#[test]
fn a_restore_over_a_live_vault_with_later_entries_is_refused_and_the_copy_is_read_only() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    let b1 = backup(&mut env, &view);
    tick(&env);
    // A later entry in the live vault: the lock date moves forward.
    let _: Value = env.run(&view, CommandName::SetLockDate, json!({"date": "2029-12-31"}));
    env.close(&view);
    let restored = restore(&mut env, &b1.path, "Test.aurion").expect("restores");
    let copy = Some(restored.session.session_id.as_str());
    tick(&env);
    // The copy is for looking at: a write is refused in it.
    assert_eq!(
        error_code(env.call::<Value>(copy, CommandName::SetLockDate, json!({"date": "2029-12-31"}))),
        "RestoreCopyReadOnly"
    );
    for (args, code) in [
        (json!({}), "PassphraseRequired"),
        (json!({"live_passphrase": "not-the-pass"}), "WrongKey"),
        (json!({"live_passphrase": PASS}), "LiveVaultNewer"),
    ] {
        assert_eq!(error_code(env.call::<Value>(copy, CommandName::AcceptRestore, args)), code);
    }
    assert!(names_in(env.dir.path()).iter().all(|n| !n.contains(".replaced-")), "nothing was replaced");
}

#[test]
fn restoring_to_a_path_that_does_not_exist_makes_no_replaced_directory() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    let t1 = env.trial_balance(&view);
    let b1 = backup(&mut env, &view);
    env.close(&view);
    let restored = restore(&mut env, &b1.path, "New.aurion").expect("restores");
    tick(&env);
    let accepted: ReplaceReceiptView =
        env.run(&restored.session, CommandName::AcceptRestore, json!({}));
    assert_eq!(accepted.replaced_path, None);
    assert!(
        names_in(env.dir.path())
            .iter()
            .all(|n| !n.contains(".replaced-"))
    );
    let opened = env.open_with_passphrase("New.aurion");
    assert_eq!(env.trial_balance(&opened), t1);
}

#[test]
fn accepting_needs_a_restored_copy_a_session_and_an_unlocked_destination() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    // No session: refused before any handler.
    assert_eq!(
        error_code(env.call::<Value>(None, CommandName::AcceptRestore, json!({}))),
        "NoSession"
    );
    // A session that is no restored copy.
    assert_eq!(
        error_code(env.call::<Value>(
            Some(&view.session_id),
            CommandName::AcceptRestore,
            json!({})
        )),
        "NoRestorePending"
    );
    let b1 = backup(&mut env, &view);
    // The destination is open in this process, so a restore to it cannot be accepted.
    let restored = restore(&mut env, &b1.path, "Test.aurion").expect("restores");
    assert_eq!(
        error_code(env.call::<Value>(
            Some(&restored.session.session_id),
            CommandName::AcceptRestore,
            json!({})
        )),
        "VaultLocked"
    );
    assert!(env.path("Test.aurion").is_dir(), "nothing was renamed");
    assert!(
        env.commands
            .session_mut(&restored.session.session_id)
            .is_some(),
        "the copy stays open in its session"
    );
}

#[test]
fn a_user_who_is_not_the_owner_cannot_accept_a_restore() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    let b1 = backup(&mut env, &view);
    env.close(&view);
    // Make the copy's user a Viewer in the backup's own copy: restore, then edit the staged vault.
    let restored = restore(&mut env, &b1.path, "New.aurion").expect("restores");
    let session = env
        .commands
        .session_mut(&restored.session.session_id)
        .unwrap();
    session
        .connection()
        .sqlite()
        .execute(
            "INSERT INTO l4_user_version (user_id, version, name, role, state, audit_seq) \
             SELECT user_id, 2, name, 'viewer', state, NULL FROM l4_user_version WHERE version = 1",
            [],
        )
        .unwrap();
    env.close(&restored.session);
    let staged = env
        .open(
            "New.aurion.restoring-20300101T090002Z",
            json!({"kind": "passphrase", "text": PASS}),
        )
        .expect("opens");
    assert_eq!(staged.role, Role::Viewer);
    assert_eq!(
        error_code(env.call::<Value>(
            Some(&staged.session_id),
            CommandName::AcceptRestore,
            json!({})
        )),
        "RedLine"
    );
}

// ---- migrations (INV-V07, vault-open cases) -----------------------------------

fn fixture_unit(number: u32, sql: &str) -> MigrationUnit {
    let statements = vec![sql.to_owned()];
    MigrationUnit {
        owning_layer: "fixture".to_owned(),
        number,
        sha256: unit_hash(&statements),
        statements,
    }
}

#[test]
fn a_repeated_migration_number_is_refused_whatever_the_layer() {
    let clock = SharedClock::at(START);
    let mut commands = commands_with(&clock, frozen_units());
    let top = highest_registered();
    let again = commands.register_migrations(vec![fixture_unit(top, "CREATE TABLE x (a);")]);
    assert_eq!(again.expect_err("refused").code(), "DuplicateMigration");
    assert_eq!(
        commands.register_migrations(vec![fixture_unit(top + 1, "CREATE TABLE x (a);")]),
        Ok(top + 1)
    );
}

#[test]
fn a_vault_newer_than_the_app_is_refused_with_schema_newer_and_stays_unchanged() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.close(&view);
    let before = fs::read(env.path("Test.aurion/ledger.db")).unwrap();
    let mut older_app = commands_with(
        &env.clock,
        aurion_l1_ledger::migration_units()
            .into_iter()
            .filter(|unit| unit.number < highest_registered())
            .collect(),
    );
    let path = env.path("Test.aurion").display().to_string();
    let response = older_app.dispatch(CommandRequest {
        session_id: None,
        command: CommandName::OpenVault,
        payload: CommandPayload(
            json!({"path": path, "credential": {"kind": "passphrase", "text": PASS}}),
        ),
    });
    assert_eq!(response.result.expect_err("refused").code(), "SchemaNewer");
    assert_eq!(fs::read(env.path("Test.aurion/ledger.db")).unwrap(), before);
    assert!(lock::acquire(&VaultPath(env.path("Test.aurion"))).is_ok());
}

#[test]
fn an_older_vault_is_backed_up_then_migrated_in_one_transaction_and_a_fault_applies_nothing() {
    let mut env = env();
    let view = env.create("Test.aurion").session;
    env.close(&view);

    // The app now knows two more units, which are test fixtures and no entries of FROZEN.lock.
    let mut units = frozen_units();
    let top = highest_registered();
    units.push(fixture_unit(top + 1, "CREATE TABLE fixture_a (x INTEGER);"));
    units.push(fixture_unit(top + 2, "CREATE TABLE fixture_b (y INTEGER);"));
    let lock_text = format!(
        "{}{}",
        aurion_l0_platform::vault_container::FROZEN_LOCK,
        units[frozen_units().len()..]
            .iter()
            .map(|u| format!("{}  fixture/{}.sql\n", u.sha256, u.number))
            .collect::<String>()
    );
    let mut newer_app = commands_with(&env.clock, units);
    newer_app.set_frozen_lock(Some(lock_text));
    let path = env.path("Test.aurion").display().to_string();
    let open = |commands: &mut Commands| {
        commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::OpenVault,
            payload: CommandPayload(
                json!({"path": path, "credential": {"kind": "passphrase", "text": PASS}}),
            ),
        })
    };

    // The second pending unit faults: no migration is applied.
    newer_app.arm_migration_fault(Some(top + 2));
    env.clock.advance(1);
    let failed = open(&mut newer_app);
    assert_eq!(failed.result.expect_err("fails").code(), "MigrationFailed");
    let backups: Vec<String> = names_in(env.dir.path())
        .into_iter()
        .filter(|n| n.ends_with(".aurbak"))
        .collect();
    assert_eq!(
        backups.len(),
        1,
        "an automatic backup exists before any migration: {backups:?}"
    );

    // The clean run applies both in one transaction and writes SCHEMA_MIGRATED.
    newer_app.arm_migration_fault(None);
    env.clock.advance(1);
    let opened: SessionView = open(&mut newer_app)
        .result
        .expect("opens")
        .read()
        .expect("a view");
    let session = newer_app.session_mut(&opened.session_id).unwrap();
    assert_eq!(session.vault().unwrap().schema_version, top + 2);
    let tables: i64 = session
        .connection()
        .sqlite()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name IN ('fixture_a', 'fixture_b')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tables, 2);
    let events = list_events(session.connection(), &AuditFilter::default()).unwrap();
    let migrated: Vec<&str> = events
        .iter()
        .map(|e| e.action.as_str())
        .filter(|a| *a == "SCHEMA_MIGRATED")
        .collect();
    assert_eq!(migrated.len(), 1);
}

#[test]
fn only_the_vault_commands_are_routed_before_the_registry_and_each_has_its_pre_session_rule() {
    let mut env = env();
    // Each session command without a session is NoSession, whatever its payload.
    for command in [
        CommandName::CloseVault,
        CommandName::BackupVault,
        CommandName::AcceptRestore,
        CommandName::SaveVaultSetting,
    ] {
        assert_eq!(
            error_code(env.call::<Value>(None, command, json!({}))),
            "NoSession",
            "{command}"
        );
    }
    assert!(
        CommandName::ALL
            .iter()
            .all(|name| env.commands.is_registered(*name)
                || matches!(
                    name,
                    // Registered by `aurion-l5-review` (S14, D-149).
                    CommandName::Selfcheck
                    | CommandName::BuildChecklist
                    | CommandName::CloseMonth
                    | CommandName::ListQueue
                    | CommandName::ViewProposal
                    | CommandName::Approve
                    | CommandName::Reject
                    | CommandName::RebuildRuleIndex
                    | CommandName::ProposeFromRules
                    | CommandName::ProposeFromMatches
                    | CommandName::ListMatchProposals
                    | CommandName::ApproveMatch
                    | CommandName::BatchApprove
                    | CommandName::ReverseBatch
                    | CommandName::ClassifyWithModel
                    | CommandName::ComputeRatios
                    | CommandName::ActivityStatistics
                    | CommandName::RebuildReadModels
                    | CommandName::ComparePeriods
                    | CommandName::ChartSeries
                    | CommandName::CashFlowStatement
                    | CommandName::SaveSkill
                    | CommandName::ListSkills
                    | CommandName::ProposeFromSkills
                    | CommandName::SaveRecurringJournal
                    | CommandName::ListRecurringJournals
                    | CommandName::RunRecurringJournals
                    | CommandName::SaveBudget
                    | CommandName::BudgetAgainstActual
                    | CommandName::SaveAsset
                    | CommandName::SaveCapitalProject
                    | CommandName::ListCapitalProjects
                    | CommandName::SaveDriver
                    | CommandName::SaveForecast
                    | CommandName::ListForecasts
                    | CommandName::SaveScenario
                    | CommandName::ListScenarios
                    | CommandName::CompareScenarios
                    | CommandName::ForecastAccuracy
                    | CommandName::SaveFacility
                    | CommandName::SaveCovenant
                    | CommandName::TreasuryPosition
                    | CommandName::CommandCentre
                    | CommandName::SpendReview
                    | CommandName::SaveEarningsMap
                    | CommandName::EarningsQuality
                    | CommandName::BoardPack
                    | CommandName::SaveBoardCommentary
                    | CommandName::MarkBoardPackFinal
                    | CommandName::SaveValuation
                    | CommandName::ListValuations
                    | CommandName::ValuationRange
                    | CommandName::UnitEconomics
                    | CommandName::PricingMargins
                    | CommandName::RevenueBridge
                    | CommandName::SaveBenchmark
                    | CommandName::Benchmarks
                    | CommandName::TransferPricing
                    | CommandName::SaveTransferPricingPolicy
                    | CommandName::TransferPricingTest
                    | CommandName::ClientStatus | CommandName::SearchPostings
                    | CommandName::SealedLedger
                    | CommandName::ExportSealed
                    | CommandName::ReceiveSealed
                    | CommandName::AcknowledgeSealed
                    | CommandName::Consolidation
                    | CommandName::ExportEntityReturn
                    | CommandName::ImportEntityReturn
                    | CommandName::SaveConsolidation
                    | CommandName::ModelRegister
                    | CommandName::ReviewModel
                    | CommandName::Controls
                    | CommandName::SaveControl
                    | CommandName::RecordControlTest
                    | CommandName::CertifyControls
                    | CommandName::SaveLossRates
                    | CommandName::ExpectedCreditLoss
                    | CommandName::PrepareCreditProvision
                    | CommandName::ListAssets
                    | CommandName::PrepareDepreciation
                    | CommandName::SaveRevenueContract
                    | CommandName::ListRevenueContracts
                    | CommandName::PrepareRecognition
                    | CommandName::SaveFairValue
                    | CommandName::ListFairValues
                    | CommandName::PrepareRemeasurement
                    | CommandName::SaveDistributableMap
                    | CommandName::SaveShareholderReturn
                    | CommandName::ShareholderReturns
                    | CommandName::PrepareDividend
                    | CommandName::SaveDeal
                    | CommandName::Mergers
                    | CommandName::SaveRateBasis
                    | CommandName::MarketRisk
                    | CommandName::SaveSimulation
                    | CommandName::ListSimulations
                    | CommandName::RunSimulation
                    | CommandName::SaveCapitalStructure
                    | CommandName::CapitalStructure
                    | CommandName::ReturnsAndEva
                    | CommandName::SaveTaxComputation
                    | CommandName::TaxComputation
                    | CommandName::PrepareTaxJournal
                    | CommandName::FluxReview
                    | CommandName::SaveFluxExplanation
                    | CommandName::JournalAudit
                    | CommandName::ReviewAuditEntry
                ))
    );
}

// ---- S09: a vault created with a cartridge ----

fn tp_pack_file(dir: &Path) -> String {
    use aurion_l0_platform::updates::testing::PackBuilder;
    let chart = br#"{"accounts":[
        {"code":"1100","name":"Receivables","type":"asset"},
        {"code":"2200","name":"Output tax","type":"liability"},
        {"code":"3000","name":"Retained earnings","type":"equity"}]}"#;
    let rules = br#"{"rules":[{"rule_id":"rate.standard","versions":[
        {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
        {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"}]}]}"#;
    // A policy that allows an eighteen-month year, which the Default does not.
    let policy = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
        "lock_move_back_allowed":true,"back_posting_limit":"none","max_year_months":18,
        "long_year_exceptions":[]}"#;
    let numbering = br#"{"scheme":"continuous"}"#;
    PackBuilder::new("tp", "national", 1)
        .field("configuration_schema", json!({"keys": [{"key": "cash", "kind": "bool", "default": "false"}]}))
        .file("data/chart.json", "chart_template", chart)
        .file("data/rules.json", "rules", rules)
        .file("data/policy.json", "ledger_policy", policy)
        .file("data/numbering.json", "numbering", numbering)
        .write(dir, "incoming.aurpack")
        .0
        .to_string_lossy()
        .into_owned()
}

#[test]
fn a_vault_created_with_a_cartridge_has_its_chart_policy_and_pin_set() {
    let mut env = env();
    let store = tempfile::tempdir().expect("a store");
    env.commands.set_pack_store(store.path().to_path_buf());
    env.commands
        .trust_keys_for_tests(aurion_l0_platform::updates::testing::trusted_for_tests());
    let incoming = tempfile::tempdir().expect("an incoming folder");
    let pack = tp_pack_file(incoming.path());
    // Installing needs no vault: it changes no pin and no vault.
    env.call::<Value>(None, CommandName::InstallPack, json!({"path": pack}))
        .expect("installed before any vault exists");

    let path = env.path("Cartridge.aurion").display().to_string();
    let created: NewVaultSession = env
        .call(
            None,
            CommandName::CreateVault,
            json!({"path": path, "name": "Test Books", "base_currency": "GBP", "owner_name": "Olive Owner",
                   "setup_answers": {"multi_country": false, "multi_currency": false},
                   "passphrase": PASS, "cartridge_id": "tp"}),
        )
        .expect("creates the vault with a cartridge");
    let session = created.session.session_id;

    // The chart equals the template (INV-C07).
    let accounts: Value = env
        .call(Some(&session), CommandName::ListAccounts, json!({"filter": {}}))
        .expect("accounts");
    let mut codes: Vec<String> = accounts
        .as_array()
        .expect("a list")
        .iter()
        .map(|account| account["code"].as_str().expect("a code").to_owned())
        .collect();
    codes.sort();
    assert_eq!(codes, ["1100", "2200", "3000"]);

    // The pin set holds the pack, and two dates give two version ids.
    let before: Value = env
        .call(
            Some(&session),
            CommandName::RuleInForce,
            json!({"rule_ids": ["rate.standard"], "date": "2030-06-30"}),
        )
        .expect("in force");
    let after: Value = env
        .call(
            Some(&session),
            CommandName::RuleInForce,
            json!({"rule_ids": ["rate.standard"], "date": "2030-07-01"}),
        )
        .expect("in force");
    assert_eq!(before["versions"][0]["version"], 1);
    assert_eq!(after["versions"][0]["version"], 2);

    // The pack's policy was written at creation: an eighteen-month year is
    // accepted, which the Default policy refuses (YearTooLong).
    let year: Result<Value, CommandError> = env.call(
        Some(&session),
        CommandName::CreateFiscalYear,
        json!({"start": "2030-01-01", "end": "2031-06-30", "adjustment_period": false}),
    );
    assert!(year.is_ok(), "{year:?}");
    // A cartridge setting is checked against the pinned pack's schema (S09).
    let saved: Value = env
        .call(
            Some(&session),
            CommandName::SaveVaultSetting,
            json!({"change": {"kind": "cartridge_setting", "cartridge_id": "tp", "key": "cash", "value": "true"}}),
        )
        .expect("a valid setting is saved");
    assert_eq!(saved["object_ref"], "setting:cartridge.tp.cash");
    for (key, value) in [("cash", "maybe"), ("nothing", "x")] {
        let error = env
            .call::<Value>(
                Some(&session),
                CommandName::SaveVaultSetting,
                json!({"change": {"kind": "cartridge_setting", "cartridge_id": "tp", "key": key, "value": value}}),
            )
            .expect_err("refused");
        assert_eq!(error.code(), "ConfigurationInvalid", "{key}={value}");
    }
    env.call::<Value>(Some(&session), CommandName::CloseVault, json!({})).expect("closes");
}

#[test]
fn creating_a_vault_with_a_cartridge_that_is_not_installed_makes_nothing() {
    let mut env = env();
    let store = tempfile::tempdir().expect("a store");
    env.commands.set_pack_store(store.path().to_path_buf());
    let path = env.path("Missing.aurion");
    let error = env
        .call::<NewVaultSession>(
            None,
            CommandName::CreateVault,
            json!({"path": path.display().to_string(), "name": "Test Books", "base_currency": "GBP",
                   "owner_name": "Olive Owner",
                   "setup_answers": {"multi_country": false, "multi_currency": false},
                   "passphrase": PASS, "cartridge_id": "tp"}),
        )
        .expect_err("no such pack");
    assert_eq!(error.code(), "PackNotInstalled");
    assert!(!path.exists(), "nothing was created on disk");
}

// ---- S13: the library, the closing snapshot and attachments ----------------------------

use super::handlers_s13::{BlobCheckView, BlobRemovalView, OpenedAttachmentView};
use crate::library::VaultEntry;
use aurion_l2_subledger::documents::AttachmentLink;

fn with_app_data(env: &mut Env) -> PathBuf {
    let dir = env.path("appdata");
    env.commands.set_app_data_dir(dir.clone());
    dir
}

fn attach(env: &mut Env, view: &SessionView, document: &str, file: &Path) -> Result<AttachmentLink, CommandError> {
    env.call(
        Some(&view.session_id),
        CommandName::AttachFile,
        json!({"target": {"kind": "document", "id": document}, "path": file.display().to_string()}),
    )
}

fn check_blobs(env: &mut Env, view: &SessionView) -> BlobCheckView {
    env.run(view, CommandName::CheckAttachments, json!({}))
}

fn a_file(env: &Env, name: &str, text: &str) -> PathBuf {
    let path = env.dir.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn the_library_lists_the_vaults_that_were_created_or_opened_and_needs_no_session() {
    let mut env = env();
    let dir = with_app_data(&mut env);
    let a = env.create("A.aurion").session;
    env.close(&a);
    tick(&env);
    let b = env.create("B.aurion").session;
    env.close(&b);
    tick(&env);
    let listed: Vec<VaultEntry> = env.call(None, CommandName::ListVaults, json!({})).expect("lists");
    assert_eq!(
        listed.iter().map(|e| e.path.rsplit('/').next().unwrap()).collect::<Vec<_>>(),
        ["B.aurion", "A.aurion"],
        "newest first"
    );
    assert_eq!(listed[0].name, "Test Books");
    // Opening A moves it to the front.
    let a = env.open_with_passphrase("A.aurion");
    env.close(&a);
    let listed: Vec<VaultEntry> = env.call(None, CommandName::ListVaults, json!({})).expect("lists");
    assert!(listed[0].path.ends_with("A.aurion"));
    assert_eq!(listed.len(), 2);
    assert!(dir.join("library.json").is_file());
}

#[test]
fn a_host_with_no_application_data_folder_has_an_empty_library_and_writes_no_snapshot() {
    let mut env = env();
    let view = env.create("A.aurion").session;
    let report = env.close(&view);
    assert!(report.lock_released && report.snapshot_error.is_none());
    let listed: Vec<VaultEntry> = env.call(None, CommandName::ListVaults, json!({})).expect("lists");
    assert!(listed.is_empty());
    assert!(!env.path("appdata").exists());
}

#[test]
fn close_writes_a_snapshot_that_verifies_and_keeps_the_last_ten() {
    let mut env = env();
    let dir = with_app_data(&mut env);
    let mut view = env.create("A.aurion").session;
    env.seed(&view);
    for _ in 0..11 {
        let report = env.close(&view);
        assert!(report.lock_released);
        assert_eq!(report.snapshot_error, None);
        tick(&env);
        view = env.open_with_passphrase("A.aurion");
        tick(&env);
    }
    env.close(&view);
    let vault_dirs: Vec<PathBuf> = fs::read_dir(dir.join("snapshots"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(vault_dirs.len(), 1, "one folder per vault id");
    let snapshots = names_in(&vault_dirs[0]);
    assert_eq!(snapshots.len(), 10, "{snapshots:?}");
    let newest = vault_dirs[0].join(snapshots.last().unwrap());
    let verified =
        aurion_l0_platform::backup::verify_backup(&aurion_l0_platform::FilePath(newest)).unwrap();
    assert!(verified.ok);
}

#[test]
fn a_failed_snapshot_is_reported_the_lock_is_released_and_the_books_are_unchanged() {
    let mut env = env();
    with_app_data(&mut env);
    let view = env.create("A.aurion").session;
    env.seed(&view);
    let before = env.trial_balance(&view);
    aurion_l0_platform::vault_container::arm_close_snapshot_fault();
    let report = env.close(&view);
    assert!(report.lock_released);
    assert!(
        report
            .snapshot_error
            .as_deref()
            .is_some_and(|e| e.contains("close.snapshot")),
        "{report:?}"
    );
    tick(&env);
    let reopened = env.open_with_passphrase("A.aurion");
    assert_eq!(env.trial_balance(&reopened), before);
}

#[test]
fn a_file_is_attached_listed_opened_and_verified() {
    let mut env = env();
    let view = env.create("A.aurion").session;
    env.seed(&view);
    let file = a_file(&env, "invoice-77.pdf", "%PDF-1.7 invoice 77");
    let link = attach(&mut env, &view, "1", &file).expect("attaches");
    assert_eq!(link.file_name, "invoice-77.pdf");
    assert_eq!(link.byte_size, 19);
    // The same bytes attached again are one blob and two links.
    let again = attach(&mut env, &view, "2", &file).expect("attaches");
    assert_eq!(link.blob_key, again.blob_key);
    assert_eq!(names_in(&env.path("A.aurion/blobs")).len(), 1);
    let listed: Vec<AttachmentLink> = env.run(
        &view,
        CommandName::ListAttachments,
        json!({"target": {"kind": "document", "id": "1"}}),
    );
    assert_eq!(listed.len(), 1);
    let out = env.path("opened.pdf");
    let opened: OpenedAttachmentView = env.run(
        &view,
        CommandName::OpenAttachment,
        json!({"attachment_id": link.attachment_id.to_string(), "save_to": out.display().to_string()}),
    );
    assert_eq!(opened.byte_size, 19);
    assert_eq!(fs::read_to_string(&out).unwrap(), "%PDF-1.7 invoice 77");
    // A path that exists is never overwritten.
    let refused: Result<OpenedAttachmentView, _> = env.call(
        Some(&view.session_id),
        CommandName::OpenAttachment,
        json!({"attachment_id": link.attachment_id.to_string(), "save_to": out.display().to_string()}),
    );
    assert_eq!(error_code(refused), "TargetExists");
    let check = check_blobs(&mut env, &view);
    assert_eq!((check.present, check.missing.len(), check.damaged.len(), check.unreferenced.len()), (1, 0, 0, 0));
    assert_eq!(
        env.actions(&view).iter().filter(|(a, _)| a == "ATTACHMENT_LINKED").count(),
        2
    );
}

#[test]
fn an_unreadable_file_or_an_unknown_target_attaches_nothing_to_a_document() {
    let mut env = env();
    let view = env.create("A.aurion").session;
    env.seed(&view);
    let gone = env.path("nothing.pdf");
    assert_eq!(error_code(attach(&mut env, &view, "1", &gone)), "FileUnreadable");
    assert!(names_in(&env.path("A.aurion/blobs")).is_empty(), "no blob, no link");
    // A link that fails after the blob was written leaves the blob unreferenced.
    let file = a_file(&env, "stray.pdf", "stray");
    assert_eq!(error_code(attach(&mut env, &view, "99", &file)), "NotFound");
    let check = check_blobs(&mut env, &view);
    assert_eq!((check.present, check.unreferenced.len()), (0, 1));
}

#[test]
fn a_missing_a_damaged_and_an_unreferenced_blob_are_reported_and_only_the_last_is_removed() {
    let mut env = env();
    let view = env.create("A.aurion").session;
    env.seed(&view);
    let (kept_file, gone_file) = (a_file(&env, "kept.pdf", "kept"), a_file(&env, "gone.pdf", "gone"));
    let (hurt_file, stray_file) = (a_file(&env, "hurt.pdf", "hurt"), a_file(&env, "stray.pdf", "stray"));
    let kept = attach(&mut env, &view, "1", &kept_file).expect("attaches");
    let gone = attach(&mut env, &view, "1", &gone_file).expect("attaches");
    let hurt = attach(&mut env, &view, "2", &hurt_file).expect("attaches");
    assert_eq!(error_code(attach(&mut env, &view, "99", &stray_file)), "NotFound");
    let blobs = env.path("A.aurion/blobs");
    fs::remove_file(blobs.join(gone.blob_key.as_str())).unwrap();
    let mut bytes = fs::read(blobs.join(hurt.blob_key.as_str())).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(blobs.join(hurt.blob_key.as_str()), bytes).unwrap();

    let check = check_blobs(&mut env, &view);
    assert_eq!(check.present, 1);
    assert_eq!(check.missing.iter().map(|p| p.files.clone()).collect::<Vec<_>>(), [vec!["gone.pdf"]]);
    assert_eq!(check.damaged.iter().map(|p| p.files.clone()).collect::<Vec<_>>(), [vec!["hurt.pdf"]]);
    assert_eq!(check.unreferenced.len(), 1);
    // Opening a damaged or a missing attachment is refused, never repaired.
    for (link, code) in [(&gone, "BlobMissing"), (&hurt, "BlobDamaged")] {
        let out = env.path(&format!("out-{code}"));
        let refused: Result<OpenedAttachmentView, _> = env.call(
            Some(&view.session_id),
            CommandName::OpenAttachment,
            json!({"attachment_id": link.attachment_id.to_string(), "save_to": out.display().to_string()}),
        );
        assert_eq!(error_code(refused), code);
        assert!(!out.exists());
    }
    // The Owner removes the unreferenced blob and nothing else.
    let cleaned: BlobRemovalView = env.run(&view, CommandName::CleanUnreferencedBlobs, json!({}));
    assert_eq!(cleaned.removed, check.unreferenced);
    let after = check_blobs(&mut env, &view);
    assert_eq!((after.present, after.missing.len(), after.damaged.len(), after.unreferenced.len()), (1, 1, 1, 0));
    assert!(blobs.join(kept.blob_key.as_str()).is_file());
    assert_eq!(
        env.actions(&view).iter().filter(|(a, _)| a == "BLOBS_CLEANED").count(),
        1
    );
    // A second clean has nothing to remove and writes nothing.
    let again: BlobRemovalView = env.run(&view, CommandName::CleanUnreferencedBlobs, json!({}));
    assert!(again.removed.is_empty());
    assert_eq!(
        env.actions(&view).iter().filter(|(a, _)| a == "BLOBS_CLEANED").count(),
        1
    );
}

#[test]
fn only_an_owner_may_remove_unreferenced_blobs() {
    use crate::permissions::roles_of;
    assert_eq!(roles_of(CommandName::CleanUnreferencedBlobs), &[crate::permissions::Role::Owner]);
}

#[test]
fn a_backup_carries_the_blobs_and_a_restore_checks_their_hashes() {
    let mut env = env();
    let view = env.create("A.aurion").session;
    env.seed(&view);
    let (one, two) = (a_file(&env, "one.pdf", "one"), a_file(&env, "two.pdf", "two"));
    attach(&mut env, &view, "1", &one).expect("attaches");
    attach(&mut env, &view, "2", &two).expect("attaches");
    let good = backup(&mut env, &view);
    assert_eq!(good.attachment_problems, 0);
    // One blob goes missing; the next backup says so and still carries the rest.
    let victim = names_in(&env.path("A.aurion/blobs")).remove(0);
    let keep_copy = fs::read(env.path("A.aurion/blobs").join(&victim)).unwrap();
    fs::remove_file(env.path("A.aurion/blobs").join(&victim)).unwrap();
    let flawed = backup(&mut env, &view);
    assert_eq!(flawed.attachment_problems, 1);
    fs::write(env.path("A.aurion/blobs").join(&victim), keep_copy).unwrap();
    env.close(&view);

    // The good backup restores, and its check row says the hashes passed.
    let restored = restore(&mut env, &good.path, "Restored.aurion").expect("restores");
    let hashes = restored
        .checks
        .iter()
        .find(|c| c.name == "attachment_hashes")
        .expect("the row");
    assert_eq!(hashes.outcome, "passed");
    env.close(&restored.session);
    // The flawed backup is refused: its copy fails the attachment-hash check.
    let refused = restore(&mut env, &flawed.path, "Flawed.aurion");
    assert_eq!(error_code(refused), "HashMismatch");
}

#[test]
fn two_vaults_in_one_library_share_no_blob_and_neither_key_opens_the_other() {
    let mut env = env();
    let a = env.create("A.aurion").session;
    env.seed(&a);
    let file = a_file(&env, "same.pdf", "the same bytes");
    let in_a = attach(&mut env, &a, "1", &file).expect("attaches");
    env.close(&a);
    let b = env.create("B.aurion").session;
    env.seed(&b);
    let in_b = attach(&mut env, &b, "1", &file).expect("attaches");
    assert_ne!(in_a.blob_key, in_b.blob_key, "a blob name is keyed per vault");
    assert_eq!(check_blobs(&mut env, &b).present, 1);
    env.close(&b);
}

// ---- S14: the result of the last closing snapshot reaches the next session ----

#[test]
fn the_result_of_the_last_closing_snapshot_is_read_into_the_next_session() {
    use crate::permissions::CloseSnapshotRecord;
    let mut env = env();
    with_app_data(&mut env);
    let first = env.create("A.aurion").session;
    env.close(&first);
    tick(&env);
    let second = env.open_with_passphrase("A.aurion");
    assert_eq!(
        env.commands.sessions[&second.session_id].last_close(),
        &CloseSnapshotRecord::Succeeded
    );
    aurion_l0_platform::vault_container::arm_close_snapshot_fault();
    env.close(&second);
    tick(&env);
    let third = env.open_with_passphrase("A.aurion");
    assert!(matches!(
        env.commands.sessions[&third.session_id].last_close(),
        CloseSnapshotRecord::Failed(why) if why.contains("close.snapshot")
    ));
    env.close(&third);
    tick(&env);
    let fourth = env.open_with_passphrase("A.aurion");
    assert_eq!(
        env.commands.sessions[&fourth.session_id].last_close(),
        &CloseSnapshotRecord::Succeeded,
        "a good close replaces the failure"
    );
}

#[test]
fn export_audit_trail_writes_a_verifiable_file_and_a_detached_digest_and_records_it() {
    use super::handlers_s14::AuditTrailExportView;
    let mut env = env();
    let view = env.create("A.aurion").session;
    env.seed(&view);
    let out = env.path("trail.jsonl");
    let first: AuditTrailExportView = env.run(
        &view,
        CommandName::ExportAuditTrail,
        json!({"save_to": out.display().to_string()}),
    );
    let text = fs::read_to_string(&out).unwrap();
    let detached = fs::read_to_string(env.path("trail.jsonl.sha256")).unwrap();
    assert!(detached.ends_with("  trail.jsonl\n"), "{detached:?}");
    assert!(detached.starts_with(&first.file_sha256));
    let verified = aurion_l1_ledger::audit::verify_trail_text(&text, &detached);
    assert!(verified.ok(), "{verified:?}");
    assert_eq!(i64::from(first.row_count), text.lines().count() as i64 - 1);
    // The export is recorded, after the file was written: the file does not hold its own row.
    let actions = env.actions(&view);
    assert_eq!(
        actions.last().map(|(action, _)| action.as_str()),
        Some("AUDIT_EXPORTED")
    );
    assert!(!text.contains("AUDIT_EXPORTED"));
    // A path that exists is never overwritten, and nothing more is recorded.
    let again: Result<AuditTrailExportView, _> = env.call(
        Some(&view.session_id),
        CommandName::ExportAuditTrail,
        json!({"save_to": out.display().to_string()}),
    );
    assert_eq!(error_code(again), "TargetExists");
    assert_eq!(env.actions(&view).len(), actions.len());
    // The next export holds the row of the first.
    let second_out = env.path("trail2.jsonl");
    let second: AuditTrailExportView = env.run(
        &view,
        CommandName::ExportAuditTrail,
        json!({"save_to": second_out.display().to_string()}),
    );
    assert_eq!(second.row_count, first.row_count + 1);
    assert!(fs::read_to_string(&second_out).unwrap().contains("AUDIT_EXPORTED"));
}

#[test]
fn the_backup_age_setting_takes_whole_days_and_the_facts_read_it() {
    use super::handlers_s14::{BACKUP_MAX_AGE_DEFAULT_DAYS, close_facts};
    let mut env = env();
    let view = env.create("A.aurion").session;
    let save = |env: &mut Env, value: &str| {
        env.call::<MasterDataReceipt>(
            Some(&view.session_id),
            CommandName::SaveVaultSetting,
            json!({"change": {"kind": "setting", "key": "close.backup_max_age_days", "value": value}}),
        )
    };
    for bad in ["0", "-3", "012", "3651", "x", "", "7.5"] {
        assert_eq!(error_code(save(&mut env, bad)), "SettingInvalid", "{bad:?}");
    }
    assert_eq!(
        close_facts(&env.commands.sessions[&view.session_id])
            .unwrap()
            .backup_max_age_days,
        BACKUP_MAX_AGE_DEFAULT_DAYS
    );
    save(&mut env, "14").expect("saves");
    assert_eq!(
        close_facts(&env.commands.sessions[&view.session_id])
            .unwrap()
            .backup_max_age_days,
        14
    );
}

// ---- H2: the licence ----------------------------------------------------------------------

#[test]
fn an_ended_trial_or_licence_leaves_the_books_read_only_and_a_licence_reopens_them() {
    use crate::licensing::LicenceView;
    use aurion_l0_platform::licence::{self, Licence, TEST_LICENCE_KEY};
    // RFC 8032 section 7.1, TEST 1: the public secret of the development licence key.
    const SECRET: [u8; 32] = [
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c,
        0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae,
        0x7f, 0x60,
    ];
    let key = |serial: u32, start: &str| {
        let start = licence::day_of(start).unwrap();
        let held = Licence { serial, term_months: 12, issued: start, start, machine: [0; 5], holder: "Ledger & Co".to_owned() };
        licence::write_key(&held.payload(TEST_LICENCE_KEY), &SECRET)
    };
    licence::trust_for_tests(TEST_LICENCE_KEY, aurion_l0_platform::crypto::TEST_PUBLIC_KEY);
    let lock_at = |env: &mut Env, view: &SessionView, date: &str| {
        env.call::<Value>(Some(&view.session_id), CommandName::SetLockDate, json!({"date": date}))
    };

    // Unlicensed: a vault is writable for 30 days from its creation, then read-only; a new vault
    // starts its own trial (owner decision, 2026-12-13).
    let mut trial = env();
    with_app_data(&mut trial);
    let books = trial.create("Trial.aurion").session;
    lock_at(&mut trial, &books, "2029-06-30").expect("day 1 of the trial");
    trial.clock.advance(29 * 86_400);
    lock_at(&mut trial, &books, "2029-09-30").expect("day 30 of the trial");
    trial.clock.advance(86_400);
    assert_eq!(error_code(lock_at(&mut trial, &books, "2029-12-31")), "LicenceTrialEnded");
    let _ = trial.trial_balance(&books);
    let fresh = trial.create("Fresh.aurion").session;
    lock_at(&mut trial, &fresh, "2029-12-31").expect("a new vault has its own trial");

    let mut env = env();
    let dir = with_app_data(&mut env);
    let view = env.create("Test.aurion").session;
    env.seed(&view);
    let lock = |env: &mut Env| env.call::<Value>(Some(&view.session_id), CommandName::SetLockDate, json!({"date": "2029-12-31"}));
    let enter = |env: &mut Env, text: String| -> LicenceView { env.call(None, CommandName::EnterLicence, json!({"text": text})).expect("enters") };

    // The 2028 term and its grace have passed by 2030-01-01: no write, but reading and backup run.
    let entered = enter(&mut env, key(1, "2028-01-01"));
    assert_eq!((entered.state.as_str(), entered.holder.as_deref()), ("read_only", Some("Ledger & Co")));
    assert_eq!(error_code(lock(&mut env)), "LicenceReadOnly");
    let _ = env.trial_balance(&view);
    let _ = backup(&mut env, &view);

    // The renewal starts the day after; its own grace keeps the books open today.
    assert_eq!(enter(&mut env, key(2, "2029-01-01")).state, "grace");
    lock(&mut env).expect("writes again");
    // A revocation file of the renewal's serial closes them again.
    let revocation = licence::write_key(&licence::revocation_payload(TEST_LICENCE_KEY, &[2]), &SECRET);
    assert_eq!(enter(&mut env, revocation).state, "read_only");
    assert_eq!(error_code(lock(&mut env)), "LicenceReadOnly");
    assert!(dir.join("licence.json").is_file());
}
