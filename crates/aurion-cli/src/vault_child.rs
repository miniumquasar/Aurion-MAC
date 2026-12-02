//! The second process of INV-V03 and INV-V04.
//!
//! `aurion-cli vault-child open <vault>` opens the vault and closes it
//! again, or prints why it could not. `aurion-cli vault-child crash-commit
//! <vault> <draft id> <key>` opens the vault, arms the crash at the fault
//! point `commit.before_audit` and posts a draft: the process dies inside
//! the commit's open transaction, as a kill would end it. The parent that
//! started the child reads what it printed and how it ended.
//!
//! A child works with the fixed inputs of D-173 (the test passphrase) and a
//! fixture clock; it reads no system clock.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::fixtures::FaultPoint;
use aurion_l4_practice::commands::{CommandName, CommandPayload, CommandRequest, KdfProfile};
use aurion_l4_practice::permissions::SessionView;
use serde_json::json;

use crate::compose::{FixtureClock, TEST_PASSPHRASE, vault_commands};
use crate::paths;

/// The instant a child's fixture clock stands at.
const CHILD_CLOCK: &str = "2030-12-31T09:00:00Z";

/// What a parent learns from a finished child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildOutcome {
    /// The line the child printed (empty when it died first).
    pub printed: String,
    /// The child ended with exit code 0.
    pub exited_zero: bool,
    /// The child was ended by a signal (an abort, a kill) and gave no exit code.
    pub killed: bool,
}

/// The `aurion-cli` binary: this process when it is `aurion-cli`, else the
/// one beside the test binaries of a `cargo test` run.
fn child_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|error| format!("this program's path: {error}"))?;
    let name = format!("aurion-cli{}", std::env::consts::EXE_SUFFIX);
    if exe.file_name().is_some_and(|n| n.to_string_lossy() == name) {
        return Ok(exe);
    }
    let beside = exe
        .parent()
        .and_then(Path::parent)
        .map(|dir| dir.join(&name));
    match beside {
        Some(path) if path.is_file() => Ok(path),
        _ => Err(format!(
            "the aurion-cli binary is not at {} (build it with cargo build)",
            name
        )),
    }
}

/// Runs `aurion-cli vault-child <arguments>` as a second process and waits.
pub fn run_child(arguments: &[&str]) -> Result<ChildOutcome, String> {
    let output = Command::new(child_exe()?)
        .arg("vault-child")
        .args(arguments)
        .output()
        .map_err(|error| format!("the child process cannot be started: {error}"))?;
    Ok(ChildOutcome {
        printed: String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        exited_zero: output.status.success(),
        killed: output.status.code().is_none(),
    })
}

/// The entry of `aurion-cli vault-child ...`: the arguments after the word.
pub fn run(arguments: &[&str], stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    match work(arguments, stdout) {
        Ok(()) => 0,
        Err(message) => {
            let _ = writeln!(stderr, "vault-child: {message}");
            1
        }
    }
}

fn work(arguments: &[&str], stdout: &mut dyn Write) -> Result<(), String> {
    let start: UtcTimestamp = CHILD_CLOCK
        .parse()
        .map_err(|error| format!("{CHILD_CLOCK}: {error}"))?;
    let mut commands = vault_commands(
        Box::new(FixtureClock::new(start)),
        KdfProfile::Floor,
        &paths::app_dir(),
    )?;
    let open = |commands: &mut aurion_l4_practice::commands::Commands, path: &str| {
        commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::OpenVault,
            payload: CommandPayload(json!({"path": path, "credential": {"kind": "passphrase", "text": TEST_PASSPHRASE}})),
        })
    };
    match arguments {
        ["open", path] => {
            match open(&mut commands, path).result {
                Err(error) => {
                    let _ = writeln!(stdout, "{}: {error}", error.code());
                }
                Ok(outcome) => {
                    let view: SessionView = outcome.read().map_err(|error| error.to_string())?;
                    let closed = commands.dispatch(CommandRequest {
                        session_id: Some(view.session_id),
                        command: CommandName::CloseVault,
                        payload: CommandPayload(json!({})),
                    });
                    closed.result.map_err(|error| format!("closing: {error}"))?;
                    let _ = writeln!(stdout, "OPENED");
                }
            }
            Ok(())
        }
        ["close-faulted", path, app_data] => {
            // S13, INV-V03: this process closes the vault with a fault injected at the fault
            // point `close.snapshot`, and prints what the close reported.
            commands.set_app_data_dir(PathBuf::from(app_data));
            let outcome = open(&mut commands, path)
                .result
                .map_err(|error| format!("opening: {error}"))?;
            let view: SessionView = outcome.read().map_err(|error| error.to_string())?;
            aurion_l0_platform::vault_container::arm_close_snapshot_fault();
            let closed = commands.dispatch(CommandRequest {
                session_id: Some(view.session_id),
                command: CommandName::CloseVault,
                payload: CommandPayload(json!({})),
            });
            let report: aurion_l4_practice::commands::vault::CloseReportView = closed
                .result
                .map_err(|error| format!("closing: {error}"))?
                .read()
                .map_err(|error| error.to_string())?;
            let _ = writeln!(
                stdout,
                "CLOSED lock_released={} snapshot_error={}",
                report.lock_released,
                if report.snapshot_error.is_some() { "yes" } else { "no" }
            );
            Ok(())
        }
        ["crash-commit", path, draft_id, key] => {
            let outcome = open(&mut commands, path)
                .result
                .map_err(|error| format!("opening: {error}"))?;
            let view: SessionView = outcome.read().map_err(|error| error.to_string())?;
            let session = commands.session_mut(&view.session_id).ok_or("no session")?;
            let (ledger, _actor) = session.parts();
            ledger.arm_crash(FaultPoint::CommitBeforeAudit);
            let _ = commands.dispatch(CommandRequest {
                session_id: Some(view.session_id),
                command: CommandName::PostManualJournal,
                payload: CommandPayload(json!({"draft_id": draft_id, "idempotency_key": key})),
            });
            // Not reached: the process dies at the fault point.
            let _ = writeln!(stdout, "RETURNED");
            Ok(())
        }
        _ => Err(
            "usage: vault-child open <vault> | close-faulted <vault> <app data> | crash-commit <vault> <draft id> <key>".to_owned(),
        ),
    }
}

/// Tests that start a child process or take a vault lock again after
/// releasing it hold this guard: a child forked while another test's vault is
/// open shares that vault's lock descriptor until it executes, so a lock just
/// released could look held. `aurion-cli selfcheck` runs its rows one after
/// the other and has no such race.
#[cfg(test)]
pub(crate) fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
