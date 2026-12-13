//! The vault checks of S03: INV-V01 to INV-V07, written from the rows of
//! 07_INVARIANTS.md section 6.
//!
//! Each check works on a fresh vault that `create_vault` made with the fixed
//! inputs of D-173 (the `Bench` of the ledger checks) and calls the kernel
//! through `l4.commands.dispatch`. The cases that need a second process
//! (INV-V03, INV-V04) start `aurion-cli vault-child` and read what it prints
//! and how it ended. No check reads the system clock: the fixture clock moves
//! one second before each restore and each acceptance, so every staging name
//! and every replaced name is distinct (D-198).

use std::fs;
use std::path::{Path, PathBuf};

use aurion_l0_platform::crypto::Credential;
use aurion_l0_platform::path_rule::{self, LocationFacts, RuleData};
use aurion_l0_platform::vault_container::{self, FROZEN_LOCK, MigrationUnit, unit_hash};
use aurion_l0_platform::{FilePath, L0Error, PathRule, VaultPath, backup, lock};
use aurion_l1_ledger::audit::{self, ActorRef, AuditRange};
use aurion_l1_ledger::posting::TrialBalance;
use aurion_l4_practice::commands::vault::{
    BackupReceiptView, CloseReportView, NewVaultSession, ReplaceReceiptView, RestoreResult,
};
use aurion_l4_practice::commands::{
    CommandError, CommandName, CommandPayload, CommandRequest, Commands, KdfProfile,
};
use aurion_l4_practice::permissions::{self, Role, SessionView};
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::compose::{FixtureClock, TEST_PASSPHRASE};
use crate::harness::{Binding, Slice};
use crate::ledger_checks::Bench;
use crate::test_data::{J1, J2, J3};
use crate::vault_child::run_child;

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

/// The bindings of the S03 vault rows.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-V01",
        check: inv_v01,
    },
    Binding {
        id: "INV-V02",
        check: inv_v02,
    },
    Binding {
        id: "INV-V03",
        check: inv_v03,
    },
    Binding {
        id: "INV-V04",
        check: inv_v04,
    },
    Binding {
        id: "INV-V05",
        check: inv_v05,
    },
    Binding {
        id: "INV-V06",
        check: inv_v06,
    },
    Binding {
        id: "INV-V07",
        check: inv_v07,
    },
];

// ---- helpers -----------------------------------------------------------------

fn call<R: DeserializeOwned>(
    bench: &mut Bench,
    session: Option<&str>,
    command: CommandName,
    payload: Value,
) -> Result<R, CommandError> {
    bench
        .fresh
        .commands
        .dispatch(CommandRequest {
            session_id: session.map(str::to_owned),
            command,
            payload: CommandPayload(payload),
        })
        .result?
        .read()
}

/// The code of the refusal a call must end in.
fn refused<T: std::fmt::Debug>(
    what: &str,
    result: Result<T, CommandError>,
) -> Result<String, String> {
    match result {
        Ok(value) => Err(format!("{what} succeeded with {value:?}")),
        Err(error) => Ok(error.code().to_owned()),
    }
}

fn own_session(bench: &Bench) -> String {
    bench.fresh.session.session_id.clone()
}

fn vault_path(bench: &Bench) -> PathBuf {
    bench.fresh.vault_path()
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

fn stamp(bench: &Bench) -> String {
    bench
        .fresh
        .clock
        .instant()
        .to_string()
        .replace(['-', ':'], "")
}

fn open_args(path: &Path, credential: Value) -> Value {
    json!({"path": text(path), "credential": credential})
}

fn passphrase() -> Value {
    json!({"kind": "passphrase", "text": TEST_PASSPHRASE})
}

fn whole_range() -> Value {
    json!({"selector": {"range": {"start": "0001-01-01", "end": "9999-12-31"}}})
}

fn names_in(dir: &Path) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map_err(|error| format!("{}: {error}", dir.display()))?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

fn tail_hash(bench: &Bench, session: &str) -> Result<String, String> {
    let session = bench
        .fresh
        .commands
        .session(session)
        .ok_or("the session is not live")?;
    let chain = audit::verify_chain(session.connection(), &AuditRange::ALL)
        .map_err(|error| format!("the audit chain: {error}"))?;
    ensure!(
        chain.ok,
        "the audit chain is broken at {:?}",
        chain.first_bad_seq
    );
    Ok(chain.tail_hash)
}

fn whole_tb(bench: &mut Bench, session: &str) -> Result<TrialBalance, String> {
    call(
        bench,
        Some(session),
        CommandName::TrialBalance,
        whole_range(),
    )
    .map_err(|error| format!("the trial balance: {error}"))
}

/// The books of JS, posted, with the clock moved one second between posts.
fn post_js(bench: &mut Bench) -> Result<(), String> {
    for (journal, key) in [(&J1, "v-j1"), (&J2, "v-j2"), (&J3, "v-j3")] {
        bench.tick()?;
        bench.post(journal, key)?;
    }
    Ok(())
}

fn close(bench: &mut Bench, session: &str) -> Result<CloseReportView, String> {
    call(bench, Some(session), CommandName::CloseVault, json!({}))
        .map_err(|error| format!("closing: {error}"))
}

fn open_with(
    bench: &mut Bench,
    path: &Path,
    credential: Value,
) -> Result<SessionView, CommandError> {
    call(
        bench,
        None,
        CommandName::OpenVault,
        open_args(path, credential),
    )
}

fn restore(
    bench: &mut Bench,
    file: &str,
    destination: &Path,
) -> Result<RestoreResult, CommandError> {
    call(
        bench,
        None,
        CommandName::RestoreVault,
        json!({"backup": file, "destination": text(destination), "credential": passphrase()}),
    )
}

// ---- INV-V01 -----------------------------------------------------------------

/// INV-V01: backup, damage, restore; the balances match.
pub fn inv_v01(slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    post_js(&mut bench)?;
    let me = own_session(&bench);
    let test = vault_path(&bench);
    let root = bench.fresh.directory().to_path_buf();
    let t1 = whole_tb(&mut bench, &me)?;
    let h1 = tail_hash(&bench, &me)?;
    bench.tick()?;
    let b1: BackupReceiptView = call(
        &mut bench,
        Some(&me),
        CommandName::BackupVault,
        json!({"target": text(&root)}),
    )
    .map_err(|error| format!("backup B1: {error}"))?;
    close(&mut bench, &me)?;

    // Zero 4096 bytes inside ledger.db: open fails, nothing is opened.
    let ledger = test.join("ledger.db");
    let mut bytes = fs::read(&ledger).map_err(|e| format!("reading ledger.db: {e}"))?;
    ensure!(
        bytes.len() >= 8192,
        "ledger.db is only {} bytes",
        bytes.len()
    );
    bytes[4096..8192].fill(0);
    fs::write(&ledger, bytes).map_err(|e| format!("damaging ledger.db: {e}"))?;
    let damaged = refused(
        "open of the damaged vault",
        open_with(&mut bench, &test, passphrase()),
    )?;
    ensure!(
        damaged == "QuickCheckFailed",
        "the damaged vault opens with {damaged}, not QuickCheckFailed"
    );
    ensure!(
        lock::acquire(&VaultPath(test.clone())).is_ok(),
        "the failed open left the vault locked"
    );

    // Restore B1 with destination Test.aurion.
    bench.tick()?;
    let staging_name = format!("Test.aurion.restoring-{}", stamp(&bench));
    let restored =
        restore(&mut bench, &b1.path, &test).map_err(|e| format!("restore of B1: {e}"))?;
    ensure!(
        Path::new(&restored.staging_path) == root.join(&staging_name),
        "the staging directory is {}, not {staging_name}",
        restored.staging_path
    );
    ensure!(
        Path::new(&restored.destination) == test,
        "the destination is {}",
        restored.destination
    );
    ensure!(restored.verification.ok, "the backup does not verify");
    // The AR control check is due from S04 and the AP control check from S05:
    // each when the copy's schema holds the migration named for it (D-117).
    let mut due_checks = vec![
        "schema_version",
        "quick_check",
        "trial_balance_zero",
        "audit_chain",
    ];
    if Slice::parse("S04").is_some_and(|s04| slice >= s04) {
        due_checks.push("ar_control_equals_open_items");
    }
    if Slice::parse("S05").is_some_and(|s05| slice >= s05) {
        due_checks.push("ap_control_equals_open_items");
    }
    for due in due_checks {
        ensure!(
            restored
                .checks
                .iter()
                .any(|c| c.name == due && c.outcome == "passed"),
            "the check {due} did not pass"
        );
    }
    ensure!(
        fs::read(&ledger).map_err(|e| e.to_string())?.len() >= 8192,
        "the damaged Test.aurion was touched"
    );
    let copy = restored.session.session_id.clone();
    ensure!(
        whole_tb(&mut bench, &copy)? == t1,
        "the restored copy's trial balance differs from T1"
    );
    ensure!(
        tail_hash(&bench, &copy)? == h1,
        "the restored copy's audit tail differs from H1"
    );

    // Accept in the Owner session on the copy.
    bench.tick()?;
    let replaced_name = format!("Test.aurion.replaced-{}", stamp(&bench));
    let accepted: ReplaceReceiptView = call(
        &mut bench,
        Some(&copy),
        CommandName::AcceptRestore,
        json!({"live_passphrase": TEST_PASSPHRASE}),
    )
    .map_err(|error| format!("accept: {error}"))?;
    ensure!(
        accepted.replaced_path.as_deref().map(Path::new)
            == Some(root.join(&replaced_name).as_path()),
        "the replaced path is {:?}, not {replaced_name}",
        accepted.replaced_path
    );
    ensure!(
        root.join(&replaced_name).is_dir(),
        "the old vault is not kept"
    );
    ensure!(
        !root.join(&staging_name).exists(),
        "the staging directory is still there"
    );
    let after = refused(
        "a call in the accepted copy's session",
        call::<Value>(
            &mut bench,
            Some(&copy),
            CommandName::TrialBalance,
            json!({}),
        ),
    )?;
    ensure!(
        after == "NoSession",
        "a session remains after accept ({after})"
    );
    let reopened = open_with(&mut bench, &test, passphrase())
        .map_err(|e| format!("open after accept: {e}"))?;
    ensure!(
        whole_tb(&mut bench, &reopened.session_id)? == t1,
        "the vault after accept differs from T1"
    );
    close(&mut bench, &reopened.session_id)?;

    // One flipped byte in a copy of B1: HashMismatch, nothing unpacked.
    let mut flipped = fs::read(&b1.path).map_err(|e| format!("reading B1: {e}"))?;
    let middle = flipped.len() / 2;
    flipped[middle] ^= 1;
    let copy_of_b1 = root.join("B1-flipped.aurbak");
    fs::write(&copy_of_b1, flipped).map_err(|e| format!("writing the copy of B1: {e}"))?;
    let before = names_in(&root)?;
    bench.tick()?;
    let refusal = refused(
        "restore of the flipped copy",
        restore(&mut bench, &text(&copy_of_b1), &test),
    )?;
    ensure!(
        refusal == "HashMismatch",
        "the flipped copy is refused with {refusal}, not HashMismatch"
    );
    ensure!(
        names_in(&root)? == before,
        "the refused restore changed the directory"
    );

    // The fault between the two renames.
    bench.tick()?;
    let first =
        restore(&mut bench, &b1.path, &test).map_err(|e| format!("second restore of B1: {e}"))?;
    let first_staging = PathBuf::from(&first.staging_path);
    bench.tick()?;
    let swap_replaced = format!("Test.aurion.replaced-{}", stamp(&bench));
    backup::arm_restore_swap_fault();
    let failed = call::<Value>(
        &mut bench,
        Some(&first.session.session_id),
        CommandName::AcceptRestore,
        json!({"live_passphrase": TEST_PASSPHRASE}),
    );
    let error = failed.err().ok_or("the faulted accept succeeded")?;
    ensure!(
        error.code() == "ReplaceFailed",
        "the faulted accept ends with {}",
        error.code()
    );
    let named = error.to_string();
    ensure!(
        named.contains(&text(&first_staging))
            && named.contains(&swap_replaced)
            && named.contains(&text(&test)),
        "ReplaceFailed does not name every path: {named}"
    );
    ensure!(
        root.join(&swap_replaced).join("ledger.db").is_file(),
        "the old vault is not whole under its replaced name"
    );
    ensure!(
        first_staging.join("ledger.db").is_file(),
        "the staging directory is not whole"
    );
    let staged = open_with(&mut bench, &first_staging, passphrase())
        .map_err(|e| format!("the staging directory does not open: {e}"))?;
    ensure!(
        whole_tb(&mut bench, &staged.session_id)? == t1,
        "the staging directory's trial balance differs from T1"
    );
    close(&mut bench, &staged.session_id)?;

    // A fresh restore of B1 to Test.aurion, then accept.
    bench.tick()?;
    let fresh =
        restore(&mut bench, &b1.path, &test).map_err(|e| format!("third restore of B1: {e}"))?;
    bench.tick()?;
    call::<ReplaceReceiptView>(
        &mut bench,
        Some(&fresh.session.session_id),
        CommandName::AcceptRestore,
        json!({}),
    )
    .map_err(|e| format!("accept after the fault: {e}"))?;
    let recovered = open_with(&mut bench, &test, passphrase())
        .map_err(|e| format!("open after recovery: {e}"))?;
    ensure!(
        whole_tb(&mut bench, &recovered.session_id)? == t1,
        "the recovered vault differs from T1"
    );
    close(&mut bench, &recovered.session_id)?;

    // New.aurion, a path that does not exist.
    bench.tick()?;
    let new_path = root.join("New.aurion");
    let before_new = names_in(&root)?;
    let to_new = restore(&mut bench, &b1.path, &new_path)
        .map_err(|e| format!("restore to New.aurion: {e}"))?;
    bench.tick()?;
    let receipt: ReplaceReceiptView = call(
        &mut bench,
        Some(&to_new.session.session_id),
        CommandName::AcceptRestore,
        json!({}),
    )
    .map_err(|e| format!("accept to New.aurion: {e}"))?;
    ensure!(
        receipt.replaced_path.is_none(),
        "a replaced path exists for a destination that did not"
    );
    let added: Vec<String> = names_in(&root)?
        .into_iter()
        .filter(|n| !before_new.contains(n))
        .collect();
    ensure!(
        added == ["New.aurion"],
        "restoring to a new path added {added:?}"
    );
    let opened = open_with(&mut bench, &new_path, passphrase())
        .map_err(|e| format!("open of New.aurion: {e}"))?;
    ensure!(
        whole_tb(&mut bench, &opened.session_id)? == t1,
        "New.aurion differs from T1"
    );
    close(&mut bench, &opened.session_id)?;
    if from_s13(slice) {
        v01_attachment_hashes()?;
    }
    Ok(())
}

// ---- INV-V02 -----------------------------------------------------------------

/// INV-V02: a wrong key fails closed.
pub fn inv_v02(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let me = own_session(&bench);
    let test = vault_path(&bench);
    let recovery_key = bench.fresh.recovery_key.clone();
    bench.tick()?;
    close(&mut bench, &me)?;

    let wrong = refused(
        "open with a wrong passphrase",
        open_with(
            &mut bench,
            &test,
            json!({"kind": "passphrase", "text": "wrong-pass-1"}),
        ),
    )?;
    ensure!(
        wrong == "WrongKey",
        "a wrong passphrase gives {wrong}, not WrongKey"
    );
    ensure!(
        lock::acquire(&VaultPath(test.clone())).is_ok(),
        "the wrong key left the vault locked"
    );

    bench.tick()?;
    let by_recovery = open_with(
        &mut bench,
        &test,
        json!({"kind": "recovery_key", "text": recovery_key}),
    )
    .map_err(|e| format!("the recovery key does not open: {e}"))?;
    ensure!(
        by_recovery.user_id.to_string() == "1" && by_recovery.role == Role::Owner,
        "the recovery key opens as user {} role {:?}",
        by_recovery.user_id,
        by_recovery.role
    );
    let events = {
        let session = bench
            .fresh
            .commands
            .session(&by_recovery.session_id)
            .ok_or("no session")?;
        audit::list_events(session.connection(), &Default::default()).map_err(|e| e.to_string())?
    };
    let last = events.last().ok_or("no audit row")?;
    ensure!(
        last.action.as_str() == "VAULT_OPENED"
            && last.actor == ActorRef::Human(by_recovery.user_id),
        "the last row is {} by {:?}, not VAULT_OPENED by the Owner",
        last.action.as_str(),
        last.actor
    );
    bench.tick()?;
    close(&mut bench, &by_recovery.session_id)?;

    // Plain SQLite reads nothing; the account name is in neither file.
    let ledger = test.join("ledger.db");
    let plain = Connection::open(&ledger).map_err(|e| format!("plain open: {e}"))?;
    ensure!(
        plain
            .query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r
                .get::<_, i64>(0))
            .is_err(),
        "plain SQLite reads the ledger"
    );
    for member in ["ledger.db", "vault.json"] {
        let bytes = fs::read(test.join(member)).map_err(|e| format!("{member}: {e}"))?;
        ensure!(
            !bytes
                .windows(17)
                .any(|window| window == b"Retained earnings"),
            "{member} holds the text of an account name"
        );
    }

    // A SQLite below the floor: SqliteTooOld, nothing opened, the lock released.
    let path = VaultPath(test.clone());
    let guard = lock::acquire(&path).map_err(|e| format!("the lock: {e}"))?;
    let too_old = vault_container::open_with_version(
        &path,
        &Credential::Passphrase(TEST_PASSPHRASE.to_owned()),
        guard,
        "3.51.2",
    );
    ensure!(
        matches!(too_old, Err(L0Error::SqliteTooOld { .. })),
        "SQLite 3.51.2 gives {:?}, not SqliteTooOld",
        too_old.map(|_| ())
    );
    ensure!(
        lock::acquire(&path).is_ok(),
        "SqliteTooOld left the vault locked"
    );
    Ok(())
}

// ---- INV-V03 -----------------------------------------------------------------

/// INV-V03: a second writer is refused. Process A is this one; process B is
/// `aurion-cli vault-child`.
pub fn inv_v03(slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let me = own_session(&bench);
    let test = vault_path(&bench);
    let root = bench.fresh.directory().to_path_buf();

    // Process C creates New.aurion and keeps the session; B is refused there.
    let new_path = root.join("New.aurion");
    let created: NewVaultSession = call(
        &mut bench,
        None,
        CommandName::CreateVault,
        json!({"path": text(&new_path), "name": "New", "base_currency": "GBP", "owner_name": "Owner",
               "setup_answers": {"multi_country": false, "multi_currency": false}, "passphrase": TEST_PASSPHRASE}),
    )
    .map_err(|e| format!("creating New.aurion: {e}"))?;
    let on_new = run_child(&["open", &text(&new_path)])?;
    ensure!(
        on_new.printed.starts_with("HeldBy"),
        "B on New.aurion printed {:?}, not HeldBy",
        on_new.printed
    );

    // B on Test.aurion: HeldBy, shown the holder read from lock.holder; B wrote nothing.
    let before = fs::read(test.join("ledger.db")).map_err(|e| e.to_string())?;
    let holder =
        fs::read_to_string(test.join("lock.holder")).map_err(|e| format!("lock.holder: {e}"))?;
    let on_test = run_child(&["open", &text(&test)])?;
    ensure!(
        on_test.printed.starts_with("HeldBy"),
        "B on Test.aurion printed {:?}",
        on_test.printed
    );
    ensure!(
        on_test.printed.contains(holder.trim()),
        "B was not shown the holder {holder:?}: {:?}",
        on_test.printed
    );
    ensure!(
        fs::read(test.join("ledger.db")).map_err(|e| e.to_string())? == before,
        "the refused B wrote to ledger.db"
    );

    // A commits J2; A closes; B opens and closes; A opens.
    bench.tick()?;
    bench.post(&J2, "v03-j2")?;
    bench.tick()?;
    close(&mut bench, &me)?;
    ensure!(
        !test.join("lock.holder").exists(),
        "A's close left lock.holder"
    );
    let b_open = run_child(&["open", &text(&test)])?;
    ensure!(
        b_open.printed == "OPENED",
        "B after A's close printed {:?}",
        b_open.printed
    );
    ensure!(
        !test.join("lock.holder").exists(),
        "B's close left lock.holder"
    );
    bench.tick()?;
    let again =
        open_with(&mut bench, &test, passphrase()).map_err(|e| format!("A opens again: {e}"))?;
    close(&mut bench, &again.session_id)?;
    close(&mut bench, &created.session.session_id)?;
    if from_s13(slice) {
        v03_close_snapshot_fault(&mut bench)?;
    }
    Ok(())
}

// ---- INV-V04 -----------------------------------------------------------------

/// INV-V04: a crash in the middle of a commit leaves a consistent ledger.
pub fn inv_v04(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let me = own_session(&bench);
    let test = vault_path(&bench);
    bench.tick()?;
    bench.post(&J1, "v04-j1")?;
    let t1 = whole_tb(&mut bench, &me)?;
    let documents = bench.documents()?.len();
    let events = bench.events()?.len();
    // The draft of J2, saved before the crash.
    let draft = {
        let input = bench.journal(&J2)?;
        bench.save_draft(&input)?
    };
    bench.tick()?;
    close(&mut bench, &me)?;
    // The close, the killed child's own open and the reopen each write a row.
    let expected_rows = events + 3;

    let child = run_child(&["crash-commit", &text(&test), &draft.to_string(), "K1"])?;
    ensure!(
        child.killed,
        "the child was not killed at the fault point: {child:?}"
    );
    ensure!(
        child.printed.is_empty(),
        "the child printed {:?} after the fault point",
        child.printed
    );

    bench.tick()?;
    let reopened = open_with(&mut bench, &test, passphrase())
        .map_err(|e| format!("the open sequence after a crash: {e}"))?;
    let me = reopened.session_id.clone();
    // The bench's helpers read the attached session: it is the reopened one now.
    bench.fresh.session = reopened.clone();
    ensure!(
        bench.fresh.commands.session(&me).is_some(),
        "no session after the reopen"
    );
    ensure!(
        whole_tb(&mut bench, &me)? == t1,
        "the trial balance differs from T1 after the crash"
    );
    let listed: Vec<_> =
        call::<Vec<Value>>(&mut bench, Some(&me), CommandName::ListDocuments, json!({}))
            .map_err(|e| e.to_string())?;
    ensure!(
        listed.len() == documents,
        "{} documents after the crash, not {documents}",
        listed.len()
    );
    let after = {
        let session = bench.fresh.commands.session(&me).ok_or("no session")?;
        let rows = audit::list_events(session.connection(), &Default::default())
            .map_err(|e| e.to_string())?;
        let chain = audit::verify_chain(session.connection(), &AuditRange::ALL)
            .map_err(|e| e.to_string())?;
        ensure!(chain.ok, "the chain does not verify after the crash");
        rows
    };
    // The rows of the earlier acts, the close and two opens; nothing of J2.
    ensure!(
        after.iter().all(|row| row.object_ref != "document:2"),
        "an audit row names the document of the crashed commit"
    );
    ensure!(
        after.len() == expected_rows,
        "{} audit rows after the reopen, not {expected_rows}",
        after.len()
    );

    // The recommit with K1 yields one document with the next number.
    bench.tick()?;
    let receipt: Value = call(
        &mut bench,
        Some(&me),
        CommandName::PostManualJournal,
        json!({"draft_id": draft.to_string(), "idempotency_key": "K1"}),
    )
    .map_err(|e| format!("the recommit: {e}"))?;
    ensure!(
        receipt["journal_code"] == "GJ" && receipt["number"] == 2 && receipt["replayed"] == false,
        "the recommit gives {receipt}"
    );
    ensure!(
        bench.documents()?.len() == documents + 1,
        "the recommit did not add exactly one document"
    );
    close(&mut bench, &me)?;
    Ok(())
}

// ---- INV-V05 -----------------------------------------------------------------

/// INV-V05: deleting the cache changes no posting.
pub fn inv_v05(slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    post_js(&mut bench)?;
    let me = own_session(&bench);
    let test = vault_path(&bench);
    let root = bench.fresh.directory().to_path_buf();
    let digest = bench.digest()?;
    let t1 = whole_tb(&mut bench, &me)?;
    fs::write(test.join("cache").join("cache.db"), "rebuildable")
        .map_err(|e| format!("cache: {e}"))?;
    bench.tick()?;
    let b1: BackupReceiptView = call(
        &mut bench,
        Some(&me),
        CommandName::BackupVault,
        json!({"target": text(&root)}),
    )
    .map_err(|e| format!("backup B1: {e}"))?;
    bench.tick()?;
    close(&mut bench, &me)?;
    fs::remove_dir_all(test.join("cache")).map_err(|e| format!("deleting cache/: {e}"))?;
    bench.tick()?;
    let reopened = open_with(&mut bench, &test, passphrase())
        .map_err(|e| format!("open without cache/: {e}"))?;
    ensure!(test.join("cache").is_dir(), "cache/ was not recreated");
    ensure!(
        bench.digest_of(&reopened.session_id)? == digest,
        "D changed after deleting cache/"
    );
    ensure!(
        whole_tb(&mut bench, &reopened.session_id)? == t1,
        "the trial balance changed after deleting cache/"
    );
    let verification = backup::verify_backup(&FilePath(PathBuf::from(&b1.path)))
        .map_err(|e| format!("listing the members of B1: {e}"))?;
    ensure!(
        verification
            .members
            .iter()
            .all(|m| !m.member.starts_with("cache")),
        "B1 has a cache member"
    );
    close(&mut bench, &reopened.session_id)?;
    if from_s13(slice) {
        v05_blobs_survive_cache_deletion()?;
    }
    Ok(())
}

impl Bench {
    /// The digest D of the ledger in the named session.
    fn digest_of(&self, session: &str) -> Result<String, String> {
        let session = self
            .fresh
            .commands
            .session(session)
            .ok_or("the session is not live")?;
        aurion_l1_ledger::fixtures::ledger_digest(session.connection())
            .map_err(|e| format!("the digest D: {e}"))
    }
}

// ---- INV-V06 -----------------------------------------------------------------

fn rule_of(result: Result<(), L0Error>) -> Result<Option<PathRule>, String> {
    match result {
        Ok(()) => Ok(None),
        Err(L0Error::PathRefused(rule)) => Ok(Some(rule)),
        Err(other) => Err(format!("an unexpected refusal: {other}")),
    }
}

/// INV-V06: a sync folder or network share is refused read-write.
pub fn inv_v06(_slice: Slice) -> Result<(), String> {
    let data = RuleData::standard();
    let home = PathBuf::from("/Users/test");
    let local = LocationFacts {
        macos: true,
        home: Some(home.clone()),
        ..LocationFacts::default()
    };
    let on = LocationFacts {
        icloud_desktop_documents_on: true,
        ..local.clone()
    };
    let smb = LocationFacts {
        fs_type_name: Some("smbfs".to_owned()),
        ..local.clone()
    };
    let at = |text: &str| VaultPath(PathBuf::from(text));
    let temp = tempfile::tempdir().map_err(|e| format!("a temporary directory: {e}"))?;
    let shared = temp.path().join("Clients/Shared");
    fs::create_dir_all(&shared).map_err(|e| e.to_string())?;
    fs::write(shared.join(".dropbox"), "").map_err(|e| e.to_string())?;

    let cases: Vec<(&str, Result<(), L0Error>, Option<PathRule>)> = vec![
        (
            "a1",
            path_rule::check(&at("\\\\server\\share\\Test.aurion"), &data, &local),
            Some(PathRule::NetworkVolume),
        ),
        (
            "a2",
            path_rule::check(&at("/Volumes/Share/Test.aurion"), &data, &smb),
            Some(PathRule::NetworkVolume),
        ),
        (
            "b1",
            path_rule::check(&at("Clients/OneDrive - Firm/Test.aurion"), &data, &local),
            Some(PathRule::SyncRootName),
        ),
        (
            "b2",
            path_rule::check(&at("Clients/Dropbox (Personal)/Test.aurion"), &data, &local),
            Some(PathRule::SyncRootName),
        ),
        (
            "b3",
            path_rule::check(&at("Clients/Google Drive/Test.aurion"), &data, &local),
            Some(PathRule::SyncRootName),
        ),
        (
            "b4",
            path_rule::check(&VaultPath(shared.join("Test.aurion")), &data, &local),
            Some(PathRule::SyncMarker),
        ),
        (
            "c1",
            path_rule::check(
                &at("/Users/test/Library/Mobile Documents/com~apple~CloudDocs/Test.aurion"),
                &data,
                &local,
            ),
            Some(PathRule::ICloudFolder),
        ),
        (
            "c2",
            path_rule::check(&at("/Users/test/Documents/Test.aurion"), &data, &on),
            Some(PathRule::ICloudFolder),
        ),
        (
            "d1",
            path_rule::check(&at("/Users/test/Documents/Test.aurion"), &data, &local),
            None,
        ),
        (
            "d2",
            path_rule::check(&at("Clients/MyDropbox/Test.aurion"), &data, &local),
            None,
        ),
    ];
    for (name, result, expected) in cases {
        let fired = rule_of(result)?;
        ensure!(
            fired == expected,
            "case {name} gives {fired:?}, not {expected:?}"
        );
    }
    // The list is data: a name added to it is refused.
    let mut extended = RuleData::standard();
    extended.sync_root_prefixes.push("SyncThing".to_owned());
    ensure!(
        rule_of(path_rule::check(
            &at("Clients/SyncThing/Test.aurion"),
            &extended,
            &local
        ))? == Some(PathRule::SyncRootName),
        "the fixture name is not refused"
    );

    // The refusal comes before the lock: creating in a sync folder writes nothing at all,
    // and a backup file may be written into such a folder.
    let mut bench = Bench::with_ch()?;
    post_js(&mut bench)?;
    let me = own_session(&bench);
    let sync = bench
        .fresh
        .directory()
        .join("Clients")
        .join("OneDrive - Firm");
    fs::create_dir_all(&sync).map_err(|e| e.to_string())?;
    let refusal = bench.fresh.commands.dispatch(CommandRequest {
        session_id: None,
        command: CommandName::CreateVault,
        payload: CommandPayload(
            json!({"path": text(&sync.join("Test.aurion")), "name": "X", "base_currency": "GBP",
            "owner_name": "O", "setup_answers": {"multi_country": false, "multi_currency": false},
            "passphrase": TEST_PASSPHRASE}),
        ),
    });
    let error = refusal
        .result
        .err()
        .ok_or("create in a sync folder succeeded")?;
    ensure!(
        error.to_string() == "PathRefused(SyncRootName)",
        "the refusal reads {error}"
    );
    ensure!(
        names_in(&sync)?.is_empty(),
        "the refused path left {:?} behind",
        names_in(&sync)?
    );
    bench.tick()?;
    let backup_made: BackupReceiptView = call(
        &mut bench,
        Some(&me),
        CommandName::BackupVault,
        json!({"target": text(&sync)}),
    )
    .map_err(|e| format!("a backup into a sync folder is refused: {e}"))?;
    ensure!(
        Path::new(&backup_made.path).is_file(),
        "the backup file is not there"
    );
    Ok(())
}

// ---- INV-V07 -----------------------------------------------------------------

fn fixture_unit(number: u32, sql: &str) -> MigrationUnit {
    let statements = vec![sql.to_owned()];
    MigrationUnit {
        owning_layer: "fixture".to_owned(),
        number,
        sha256: unit_hash(&statements),
        statements,
    }
}

/// INV-V07: schema migrations are frozen. The `xtask` part (the tree passes,
/// both fixtures fail) is the report entry that `check-all` writes; this is
/// the vault-open part.
pub fn inv_v07(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let me = own_session(&bench);
    let test = vault_path(&bench);
    let root = bench.fresh.directory().to_path_buf();

    // The vault made by create_vault: every unit applied, no backup, one row.
    let events = bench.events()?;
    ensure!(
        events.len() > 1 && events[0].action.as_str() == "VAULT_CREATED",
        "the first audit row is not VAULT_CREATED"
    );
    ensure!(
        events
            .iter()
            .all(|e| e.action.as_str() != "SCHEMA_MIGRATED"),
        "create_vault wrote SCHEMA_MIGRATED"
    );
    // The highest number registered by any layer (D-188).
    let highest = aurion_l1_ledger::migration_units()
        .into_iter()
        .chain(aurion_l4_practice::commands::migration_units())
        .chain(aurion_l5_review::migration_units())
        .map(|unit| unit.number)
        .max()
        .ok_or("no migration is registered")?;
    let version = bench
        .fresh
        .commands
        .session(&me)
        .and_then(|s| s.vault())
        .map(|k| k.schema_version);
    ensure!(
        version == Some(highest),
        "the created vault's schema version is {version:?}, not the highest registered number {highest}"
    );
    ensure!(
        names_in(&root)? == ["Test.aurion"],
        "create_vault took a backup: {:?}",
        names_in(&root)?
    );

    // A number registered twice is refused.
    let duplicate = bench
        .fresh
        .commands
        .register_migrations(vec![fixture_unit(highest, "CREATE TABLE d (a);")]);
    ensure!(
        duplicate.as_ref().err().map(CommandError::code) == Some("DuplicateMigration"),
        "a repeated number gives {duplicate:?}"
    );
    bench.tick()?;
    close(&mut bench, &me)?;

    // A vault newer than the app: SchemaNewer, unchanged.
    let clock = FixtureClock::new(bench.fresh.clock.instant());
    let mut older_app = Commands::new();
    older_app.set_clock(Box::new(clock.clone()));
    older_app.set_kdf_profile(KdfProfile::Floor);
    // An app that knows only the units below the highest one is older than the vault.
    older_app
        .register_migrations(
            aurion_l1_ledger::migration_units()
                .into_iter()
                .filter(|unit| unit.number < highest)
                .collect(),
        )
        .map_err(|e| e.to_string())?;
    older_app.register_audit_actions(permissions::registered_audit_action_specs());
    let before = fs::read(test.join("ledger.db")).map_err(|e| e.to_string())?;
    let response = older_app.dispatch(CommandRequest {
        session_id: None,
        command: CommandName::OpenVault,
        payload: CommandPayload(open_args(&test, passphrase())),
    });
    let code = response
        .result
        .err()
        .ok_or("an app older than the vault opened it")?
        .code()
        .to_owned();
    ensure!(
        code == "SchemaNewer",
        "a newer vault gives {code}, not SchemaNewer"
    );
    ensure!(
        fs::read(test.join("ledger.db")).map_err(|e| e.to_string())? == before,
        "the newer vault changed"
    );
    ensure!(
        lock::acquire(&VaultPath(test.clone())).is_ok(),
        "the refusal left the vault locked"
    );

    // An older vault: an automatic backup, then both units in one transaction; a fault applies none.
    let unit_a = fixture_unit(highest + 1, "CREATE TABLE fixture_a (x INTEGER);");
    let unit_b = fixture_unit(highest + 2, "CREATE TABLE fixture_b (y INTEGER);");
    let lock_text = format!(
        "{FROZEN_LOCK}{}",
        [&unit_a, &unit_b]
            .iter()
            .map(|u| format!("{}  fixture/{}.sql\n", u.sha256, u.number))
            .collect::<String>()
    );
    bench
        .fresh
        .commands
        .register_migrations(vec![unit_a, unit_b])
        .map_err(|e| e.to_string())?;
    bench.fresh.commands.set_frozen_lock(Some(lock_text));
    bench.fresh.commands.arm_migration_fault(Some(highest + 2));
    bench.tick()?;
    let failed = refused(
        "the faulted migration",
        open_with(&mut bench, &test, passphrase()),
    )?;
    ensure!(
        failed == "MigrationFailed",
        "the faulted migration gives {failed}, not MigrationFailed"
    );
    let backups: Vec<String> = names_in(&root)?
        .into_iter()
        .filter(|n| n.ends_with(".aurbak"))
        .collect();
    ensure!(
        backups.len() == 1,
        "an automatic backup should exist before any migration: {backups:?}"
    );
    bench.fresh.commands.arm_migration_fault(None);
    bench.tick()?;
    let migrated =
        open_with(&mut bench, &test, passphrase()).map_err(|e| format!("the clean run: {e}"))?;
    let session = bench
        .fresh
        .commands
        .session(&migrated.session_id)
        .ok_or("no session")?;
    ensure!(
        session.vault().map(|k| k.schema_version) == Some(highest + 2),
        "the migrated schema version is not {}",
        highest + 2
    );
    let tables: i64 = session
        .connection()
        .sqlite()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name IN ('fixture_a', 'fixture_b')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    ensure!(tables == 2, "the clean run applied {tables} of 2 units");
    let rows =
        audit::list_events(session.connection(), &Default::default()).map_err(|e| e.to_string())?;
    ensure!(
        rows.iter()
            .filter(|r| r.action.as_str() == "SCHEMA_MIGRATED")
            .count()
            == 1,
        "the clean run did not write one SCHEMA_MIGRATED row"
    );
    Ok(())
}


// ---- S13 cases ------------------------------------------------------------------------------

/// Whether the S13 cases of INV-V01, INV-V03 and INV-V05 run for `slice`.
fn from_s13(slice: Slice) -> bool {
    Slice::parse("S13").is_some_and(|first| slice >= first)
}

/// Writes a small file beside the vault and attaches it to the posted document `document`.
fn attach_file(
    bench: &mut Bench,
    session: &str,
    document: &str,
    name: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let folder = bench.fresh.directory().join("files");
    fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let path = folder.join(name);
    fs::write(&path, bytes).map_err(|e| format!("{name}: {e}"))?;
    let _: Value = call(
        bench,
        Some(session),
        CommandName::AttachFile,
        json!({"target": {"kind": "document", "id": document}, "path": text(&path)}),
    )
    .map_err(|e| format!("attaching {name}: {e}"))?;
    Ok(())
}

/// INV-V01 from S13, the attachment-hash check: a backup carries the blobs, and the restored
/// copy passes the check `attachment_hashes`. A blob damaged in the vault is reported by the
/// next backup, and the restore of that backup is refused whole with `HashMismatch` and
/// leaves no staging directory.
fn v01_attachment_hashes() -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    post_js(&mut bench)?;
    let me = own_session(&bench);
    let test = vault_path(&bench);
    let root = bench.fresh.directory().to_path_buf();
    attach_file(&mut bench, &me, "1", "one.pdf", b"first attachment")?;
    attach_file(&mut bench, &me, "2", "two.pdf", b"second attachment")?;
    bench.tick()?;
    let b1: BackupReceiptView = call(&mut bench, Some(&me), CommandName::BackupVault, json!({"target": text(&root)}))
        .map_err(|e| format!("backup B1: {e}"))?;
    ensure!(b1.attachment_problems == 0, "B1 reports {} attachment problems", b1.attachment_problems);
    let verification = backup::verify_backup(&FilePath(PathBuf::from(&b1.path)))
        .map_err(|e| format!("verifying B1: {e}"))?;
    ensure!(
        verification.members.iter().filter(|m| m.member.starts_with("blobs/")).count() == 2,
        "B1 does not carry the two blobs"
    );
    close(&mut bench, &me)?;

    bench.tick()?;
    let restored = restore(&mut bench, &b1.path, &root.join("Copy.aurion"))
        .map_err(|e| format!("restore of B1: {e}"))?;
    ensure!(
        restored
            .checks
            .iter()
            .any(|c| c.name == "attachment_hashes" && c.outcome == "passed"),
        "the check attachment_hashes did not pass on the restored copy"
    );
    bench.tick()?;
    close(&mut bench, &restored.session.session_id)?;

    // One blob is damaged in the vault; the next backup says so and its restore is refused.
    let blobs = test.join("blobs");
    let victim = names_in(&blobs)?.into_iter().next().ok_or("the vault has no blob")?;
    let mut bytes = fs::read(blobs.join(&victim)).map_err(|e| e.to_string())?;
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(blobs.join(&victim), bytes).map_err(|e| e.to_string())?;
    bench.tick()?;
    let again = open_with(&mut bench, &test, passphrase()).map_err(|e| format!("reopening: {e}"))?;
    bench.tick()?;
    let b2: BackupReceiptView = call(
        &mut bench,
        Some(&again.session_id),
        CommandName::BackupVault,
        json!({"target": text(&root)}),
    )
    .map_err(|e| format!("backup B2: {e}"))?;
    ensure!(b2.attachment_problems == 1, "B2 reports {} attachment problems, not 1", b2.attachment_problems);
    close(&mut bench, &again.session_id)?;
    bench.tick()?;
    let refused = refused(
        "restore of the backup with a damaged blob",
        restore(&mut bench, &b2.path, &root.join("Flawed.aurion")),
    )?;
    ensure!(refused == "HashMismatch", "the restore was refused with {refused}, not HashMismatch");
    ensure!(
        !names_in(&root)?.iter().any(|n| n.starts_with("Flawed")),
        "the refused restore left a directory behind"
    );
    Ok(())
}

/// INV-V03 from S13: B closes with a fault injected at `close.snapshot`. B's close leaves the
/// committed data unchanged, and its `CloseReport` carries the snapshot error with
/// `lock_released` true. B is a second process.
fn v03_close_snapshot_fault(bench: &mut Bench) -> Result<(), String> {
    let test = vault_path(bench);
    let root = bench.fresh.directory().to_path_buf();
    bench.tick()?;
    let opened = open_with(bench, &test, passphrase()).map_err(|e| format!("opening before B: {e}"))?;
    let before = whole_tb(bench, &opened.session_id)?;
    bench.tick()?;
    close(bench, &opened.session_id)?;
    let data = root.join("child-app-data");
    let outcome = run_child(&["close-faulted", &text(&test), &text(&data)])?;
    ensure!(
        outcome.printed == "CLOSED lock_released=true snapshot_error=yes",
        "B's faulted close printed {:?}",
        outcome.printed
    );
    ensure!(outcome.exited_zero, "B did not end cleanly");
    ensure!(!test.join("lock.holder").exists(), "B's faulted close left lock.holder");
    ensure!(!data.join("snapshots").exists(), "a faulted snapshot wrote a file");
    bench.tick()?;
    let after = open_with(bench, &test, passphrase()).map_err(|e| format!("opening after B: {e}"))?;
    ensure!(
        whole_tb(bench, &after.session_id)? == before,
        "B's faulted close changed committed data"
    );
    bench.tick()?;
    close(bench, &after.session_id)?;
    Ok(())
}

/// INV-V05 from S13: deleting `cache/` leaves the blobs where they are: an attachment still
/// verifies, and B1 has the blob member and no `cache/` member.
fn v05_blobs_survive_cache_deletion() -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    post_js(&mut bench)?;
    let me = own_session(&bench);
    let test = vault_path(&bench);
    let root = bench.fresh.directory().to_path_buf();
    attach_file(&mut bench, &me, "1", "kept.pdf", b"kept through a cache deletion")?;
    fs::write(test.join("cache").join("cache.db"), "rebuildable").map_err(|e| format!("cache: {e}"))?;
    bench.tick()?;
    let b1: BackupReceiptView = call(&mut bench, Some(&me), CommandName::BackupVault, json!({"target": text(&root)}))
        .map_err(|e| format!("backup B1: {e}"))?;
    bench.tick()?;
    close(&mut bench, &me)?;
    fs::remove_dir_all(test.join("cache")).map_err(|e| format!("deleting cache/: {e}"))?;
    bench.tick()?;
    let reopened = open_with(&mut bench, &test, passphrase()).map_err(|e| format!("open: {e}"))?;
    let check: aurion_l4_practice::commands::BlobCheckView = call(
        &mut bench,
        Some(&reopened.session_id),
        CommandName::CheckAttachments,
        json!({}),
    )
    .map_err(|e| format!("check: {e}"))?;
    ensure!(
        (check.present, check.missing.len(), check.damaged.len(), check.unreferenced.len()) == (1, 0, 0, 0),
        "the blob did not survive deleting cache/: {check:?}"
    );
    let verification = backup::verify_backup(&FilePath(PathBuf::from(&b1.path)))
        .map_err(|e| format!("listing the members of B1: {e}"))?;
    ensure!(
        verification.members.iter().any(|m| m.member.starts_with("blobs/"))
            && verification.members.iter().all(|m| !m.member.starts_with("cache")),
        "B1 must have its blob and no cache member"
    );
    close(&mut bench, &reopened.session_id)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::vault_child::one_at_a_time;

    fn slice() -> Slice {
        Slice::parse("S03").expect("a slice")
    }

    #[test]
    fn inv_v01_passes() {
        let _serial = one_at_a_time();
        inv_v01(slice()).expect("INV-V01");
        inv_v01(Slice::parse("S05").expect("a slice")).expect("INV-V01 with the AR and AP checks");
    }

    #[test]
    fn the_s13_cases_of_the_vault_rows_pass() {
        let _serial = one_at_a_time();
        let s13 = Slice::parse("S13").expect("a slice");
        inv_v01(s13).expect("INV-V01 with the attachment-hash check");
        inv_v03(s13).expect("INV-V03 with the faulted closing snapshot");
        inv_v05(s13).expect("INV-V05 with a blob");
    }

    #[test]
    fn the_s13_cases_do_nothing_before_s13() {
        assert!(!from_s13(Slice::parse("S12").expect("a slice")));
        assert!(from_s13(Slice::parse("S13").expect("a slice")));
    }

    #[test]
    fn inv_v02_passes() {
        let _serial = one_at_a_time();
        inv_v02(slice()).expect("INV-V02");
    }

    #[test]
    fn inv_v03_passes() {
        let _serial = one_at_a_time();
        inv_v03(slice()).expect("INV-V03");
    }

    #[test]
    fn inv_v04_passes() {
        let _serial = one_at_a_time();
        inv_v04(slice()).expect("INV-V04");
    }

    #[test]
    fn inv_v05_passes() {
        let _serial = one_at_a_time();
        inv_v05(slice()).expect("INV-V05");
    }

    #[test]
    fn inv_v06_passes() {
        let _serial = one_at_a_time();
        inv_v06(slice()).expect("INV-V06");
    }

    #[test]
    fn inv_v07_passes() {
        let _serial = one_at_a_time();
        inv_v07(slice()).expect("INV-V07");
    }
}
