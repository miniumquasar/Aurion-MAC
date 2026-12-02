//! The scenarios of S13: `s13-two-vault-isolation` (two client vaults in one library, work in one
//! changes no byte of the other, the key of one opens nothing in the other),
//! `s13-attachment-verify` (every blob hash verifies after backup and restore) and
//! `s13-missing-blob` (a deleted, an altered and an unreferenced blob are each reported; only the
//! unreferenced one is removable, and only by the Owner). All go through `l4.commands.dispatch`;
//! the golden files are worked by hand (never from the program's output).

use std::path::{Path, PathBuf};

use aurion_l1_ledger::posting::{DateRange, DocumentView, PeriodSelector, TrialBalance};
use aurion_l2_subledger::documents::AttachmentLink;
use aurion_l4_practice::commands::vault::{BackupReceiptView, CloseReportView, RestoreResult};
use aurion_l4_practice::commands::{
    BlobCheckView, BlobRemovalView, CommandName, CommandPayload, CommandRequest,
};
use aurion_l4_practice::library::VaultEntry;
use aurion_l4_practice::permissions::SessionView;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::date;
use crate::compose::TEST_PASSPHRASE;
use crate::period_checks::Lab;
use crate::test_data::CH;

const BETA_PASSPHRASE: &str = "beta-pass-1";

/// A lab with JS posted (documents 1 to 3) and a clock that moves one second per step from
/// 2030-02-01T09:00:00Z, so no two closes share a snapshot name.
struct Run {
    lab: Lab,
    seconds: u32,
}

impl Run {
    fn new() -> Result<Run, String> {
        let mut lab = Lab::new(None)?;
        lab.js()?;
        Ok(Run { lab, seconds: 0 })
    }

    fn tick(&mut self) -> Result<(), String> {
        self.seconds += 1;
        let (minute, second) = (self.seconds / 60, self.seconds % 60);
        self.lab
            .at(&format!("2030-02-01T09:{minute:02}:{second:02}Z"))
    }

    fn send<R: DeserializeOwned>(
        &mut self,
        command: CommandName,
        arguments: Value,
    ) -> Result<R, String> {
        self.lab.send(command, &arguments)
    }

    fn code(&mut self, command: CommandName, arguments: Value) -> String {
        self.lab.outcome(command, &arguments)
    }

    fn root(&self) -> PathBuf {
        self.lab.fresh.directory().to_path_buf()
    }

    fn file(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let folder = self.root().join("files");
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let path = folder.join(name);
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }

    /// Attaches `path` to the posted document `document`: the link, or the refusal code.
    fn attach(
        &mut self,
        document: &str,
        path: &Path,
    ) -> Result<Result<AttachmentLink, String>, String> {
        let arguments = json!({
            "target": {"kind": "document", "id": document},
            "path": path.display().to_string(),
        });
        Ok(self
            .lab
            .fresh
            .dispatch::<Value, AttachmentLink>(CommandName::AttachFile, &arguments)
            .map_err(|error| error.code().to_owned()))
    }

    fn files_of(&mut self, document: &str) -> Result<Vec<String>, String> {
        let links: Vec<AttachmentLink> = self.send(
            CommandName::ListAttachments,
            json!({"target": {"kind": "document", "id": document}}),
        )?;
        let mut names: Vec<String> = links.into_iter().map(|link| link.file_name).collect();
        names.sort();
        Ok(names)
    }

    fn check(&mut self) -> Result<BlobCheckView, String> {
        self.send(CommandName::CheckAttachments, json!({}))
    }

    fn close(&mut self) -> Result<CloseReportView, String> {
        self.tick()?;
        let report: CloseReportView = self.send(CommandName::CloseVault, json!({}))?;
        self.tick()?;
        Ok(report)
    }

    fn open(
        &mut self,
        path: &Path,
        passphrase: &str,
    ) -> Result<Result<SessionView, String>, String> {
        self.tick()?;
        let response = self.lab.fresh.commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::OpenVault,
            payload: CommandPayload(json!({
                "path": path.display().to_string(),
                "credential": {"kind": "passphrase", "text": passphrase},
            })),
        });
        match response.result {
            Ok(outcome) => {
                let view: SessionView = outcome.read().map_err(|e| e.to_string())?;
                self.lab.fresh.session = view.clone();
                Ok(Ok(view))
            }
            Err(error) => Ok(Err(error.code().to_owned())),
        }
    }

    fn documents(&mut self) -> Result<usize, String> {
        let documents: Vec<DocumentView> = self.send(CommandName::ListDocuments, json!({}))?;
        Ok(documents.len())
    }

    /// The trial balance over all time: `{code: minor}` for each account with a balance, and
    /// the total. Both vaults of a script save CH in the same order, so ids match.
    fn trial_balance(&mut self) -> Result<(Value, String), String> {
        let selector = PeriodSelector::Range(DateRange {
            start: date("0001-01-01")?,
            end: date("9999-12-31")?,
        });
        let balance: TrialBalance = self.send(
            CommandName::TrialBalance,
            serde_json::to_value(json!({"selector": selector})).map_err(|e| e.to_string())?,
        )?;
        let mut rows = Map::new();
        for entry in CH {
            let id = self.lab.account(entry.code)?;
            if let Some(row) = balance.rows.iter().find(|row| row.account_id == id)
                && row.balance.minor != 0
            {
                rows.insert(entry.code.to_owned(), json!(row.balance.minor.to_string()));
            }
        }
        Ok((Value::Object(rows), balance.total.minor.to_string()))
    }

    fn summary(&mut self, document_ids: &[&str]) -> Result<Value, String> {
        let (rows, total) = self.trial_balance()?;
        let mut attachments = Map::new();
        for id in document_ids {
            let files = self.files_of(id)?;
            if !files.is_empty() {
                attachments.insert((*id).to_owned(), json!(files));
            }
        }
        let check = self.check()?;
        Ok(json!({
            "documents": self.documents()?,
            "trial_balance": rows,
            "total": total,
            "attachments": attachments,
            "present": check.present,
            "missing": check.missing.len(),
            "damaged": check.damaged.len(),
            "unreferenced": check.unreferenced.len(),
        }))
    }
}

/// The bytes of the files that make a vault what it is: `vault.json`, `ledger.db` and every blob.
fn fingerprint(vault: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut found = Vec::new();
    for name in ["vault.json", "ledger.db"] {
        let bytes = std::fs::read(vault.join(name)).map_err(|e| format!("{name}: {e}"))?;
        found.push((name.to_owned(), bytes));
    }
    let mut blobs: Vec<_> = std::fs::read_dir(vault.join("blobs"))
        .map_err(|e| format!("blobs: {e}"))?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    blobs.sort();
    for path in blobs {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = std::fs::read(&path).map_err(|e| format!("blob {name}: {e}"))?;
        found.push((format!("blobs/{name}"), bytes));
    }
    Ok(found)
}

fn blob_names(vault: &Path) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = std::fs::read_dir(vault.join("blobs"))
        .map_err(|e| format!("blobs: {e}"))?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

/// The number of snapshot files in each vault's folder, ascending.
fn snapshot_counts(app_data: &Path) -> Result<Vec<usize>, String> {
    let folder = app_data.join("snapshots");
    let mut counts = Vec::new();
    for entry in std::fs::read_dir(&folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .flatten()
    {
        counts.push(
            std::fs::read_dir(entry.path())
                .map_err(|e| e.to_string())?
                .flatten()
                .filter(|f| f.path().extension().is_some_and(|x| x == "aurbak"))
                .count(),
        );
    }
    counts.sort_unstable();
    Ok(counts)
}

// ---- s13-two-vault-isolation ----------------------------------------------------------------

pub(super) fn s13_two_vault_isolation(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s13-two-vault-isolation"));
    let mut run = Run::new()?;
    let a_path = run.lab.fresh.vault_path();
    let b_path = run.root().join("Beta.aurion");
    let mut clean = true;
    let mut note = |report: &CloseReportView| {
        clean &= report.lock_released && report.snapshot_error.is_none();
    };

    // Alpha: JS posted (documents 1 to 3) and a file attached to document 1.
    run.tick()?;
    let shared = run.file("shared.pdf", b"the same bytes in two vaults")?;
    let in_a = run.attach("1", &shared)??;
    note(&run.close()?);

    // Beta: created through the same command channel, CH in the same order, one journal.
    let _created: Value = {
        let response = run.lab.fresh.commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::CreateVault,
            payload: CommandPayload(json!({
                "path": b_path.display().to_string(), "name": "Beta Books", "base_currency": "GBP",
                "owner_name": "Beta Owner",
                "setup_answers": {"multi_country": false, "multi_currency": false},
                "passphrase": BETA_PASSPHRASE,
            })),
        });
        let created: Value = response
            .result
            .and_then(|outcome| outcome.read())
            .map_err(|e| format!("creating Beta: {e}"))?;
        run.lab.fresh.session =
            serde_json::from_value(created["session"].clone()).map_err(|e| e.to_string())?;
        created
    };
    for entry in CH {
        let _: Value = run.send(
            CommandName::SaveAccount,
            json!({"account": entry.input(None)}),
        )?;
    }
    run.tick()?;
    run.lab
        .journal("2030-02-01", "1010", "3000", "900.00", false)?
        .map_err(|code| format!("Beta's journal: {code}"))?;
    let in_b = run.attach("1", &shared)??;
    let only_b = run.file("beta-only.txt", b"belongs to Beta alone")?;
    run.attach("1", &only_b)??;
    note(&run.close()?);
    let beta_before = fingerprint(&b_path)?;

    // Work in Alpha: another journal, another file, a backup.
    run.open(&a_path, TEST_PASSPHRASE)??;
    run.lab
        .journal("2030-02-02", "5000", "1010", "300.00", false)?
        .map_err(|code| format!("Alpha's journal: {code}"))?;
    let only_a = run.file("alpha-only.txt", b"belongs to Alpha alone")?;
    run.attach("4", &only_a)??;
    run.tick()?;
    let backup_folder = run.root().join("backups");
    std::fs::create_dir_all(&backup_folder).map_err(|e| e.to_string())?;
    let _backup: BackupReceiptView = run.send(
        CommandName::BackupVault,
        json!({"target": backup_folder.display().to_string()}),
    )?;
    note(&run.close()?);
    actual.insert(
        "b_bytes_after_a_work_equal_b_bytes_before".to_owned(),
        json!(fingerprint(&b_path)? == beta_before),
    );

    // Alpha's key opens nothing in Beta.
    let wrong = run.open(&b_path, TEST_PASSPHRASE)?;
    actual.insert(
        "a_passphrase_on_b".to_owned(),
        json!(wrong.err().unwrap_or_else(|| "opened".to_owned())),
    );
    actual.insert(
        "b_bytes_after_wrong_key_equal".to_owned(),
        json!(fingerprint(&b_path)? == beta_before),
    );
    // Beta with its own key shows only its own documents and attachments.
    run.open(&b_path, BETA_PASSPHRASE)??;
    actual.insert("vault_b".to_owned(), run.summary(&["1"])?);
    let a_names_in_b = blob_names(&b_path)?
        .iter()
        .filter(|name| blob_names(&a_path).is_ok_and(|a| a.contains(name)))
        .count();
    note(&run.close()?);

    // Alpha again.
    run.open(&a_path, TEST_PASSPHRASE)??;
    actual.insert("vault_a".to_owned(), run.summary(&["1", "2", "3", "4"])?);
    note(&run.close()?);

    actual.insert(
        "same_file_same_blob_name_in_both_vaults".to_owned(),
        json!(in_a.blob_key == in_b.blob_key),
    );
    actual.insert(
        "blob_names_found_in_both_vaults".to_owned(),
        json!(a_names_in_b),
    );
    let listed: Vec<VaultEntry> = {
        let response = run.lab.fresh.commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::ListVaults,
            payload: CommandPayload(json!({})),
        });
        response
            .result
            .and_then(|outcome| outcome.read())
            .map_err(|e| format!("list_vaults: {e}"))?
    };
    actual.insert(
        "library".to_owned(),
        json!(
            listed
                .iter()
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>()
        ),
    );
    actual.insert(
        "snapshots_per_vault".to_owned(),
        json!(snapshot_counts(run.lab.fresh.app_data_dir())?),
    );
    actual.insert(
        "every_close_released_the_lock_without_a_snapshot_error".to_owned(),
        json!(clean),
    );
    Ok(())
}

// ---- s13-attachment-verify ------------------------------------------------------------------

pub(super) fn s13_attachment_verify(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s13-attachment-verify"));
    let mut run = Run::new()?;
    let a_path = run.lab.fresh.vault_path();
    let binary: Vec<u8> = (0..1024_u32)
        .map(|n| u8::try_from(n % 256).unwrap_or(0))
        .collect();
    let files = [
        (
            "1",
            "a.txt",
            run.file("a.txt", b"alpha")?,
            b"alpha".to_vec(),
        ),
        ("1", "b.bin", run.file("b.bin", &binary)?, binary.clone()),
        ("2", "empty.txt", run.file("empty.txt", b"")?, Vec::new()),
    ];
    run.tick()?;
    let mut links = Vec::new();
    let mut attached = Vec::new();
    for (document, name, path, bytes) in &files {
        let link = run.attach(document, path)??;
        attached.push(json!({"document": document, "file": name, "size": bytes.len()}));
        links.push((link, bytes.clone()));
    }
    // The same bytes again, on another document: a new link and no new blob.
    let again = run.attach("2", &files[0].2)??;
    attached.push(json!({"document": "2", "file": "a.txt", "size": 5}));
    links.push((again, b"alpha".to_vec()));
    actual.insert("attached".to_owned(), json!(attached));
    actual.insert(
        "blobs_in_vault".to_owned(),
        json!(blob_names(&a_path)?.len()),
    );
    let check = run.check()?;
    actual.insert(
        "check_before_backup".to_owned(),
        json!({"present": check.present, "missing": check.missing.len(),
               "damaged": check.damaged.len(), "unreferenced": check.unreferenced.len()}),
    );

    // Backup: the blobs are members, and the backup verifies.
    run.tick()?;
    let backups = run.root().join("backups");
    std::fs::create_dir_all(&backups).map_err(|e| e.to_string())?;
    let backup: BackupReceiptView = run.send(
        CommandName::BackupVault,
        json!({"target": backups.display().to_string()}),
    )?;
    let verified = aurion_l0_platform::backup::verify_backup(&aurion_l0_platform::FilePath(
        PathBuf::from(&backup.path),
    ))
    .map_err(|e| format!("verifying the backup: {e}"))?;
    actual.insert(
        "backup".to_owned(),
        json!({
            "attachment_problems": backup.attachment_problems,
            "blob_members": verified.members.iter().filter(|m| m.member.starts_with("blobs/")).count(),
            "verifies": verified.ok,
        }),
    );
    run.close()?;

    // Restore into a new place, accept, open: every attachment reads back as the file it was.
    let destination = run.root().join("Restored.aurion");
    run.tick()?;
    let restored: RestoreResult = {
        let response = run.lab.fresh.commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::RestoreVault,
            payload: CommandPayload(json!({
                "backup": backup.path, "destination": destination.display().to_string(),
                "credential": {"kind": "passphrase", "text": TEST_PASSPHRASE},
            })),
        });
        response
            .result
            .and_then(|outcome| outcome.read())
            .map_err(|e| format!("restore: {e}"))?
    };
    actual.insert(
        "restore_attachment_hashes".to_owned(),
        json!(
            restored
                .checks
                .iter()
                .find(|c| c.name == "attachment_hashes")
                .map_or("absent", |c| c.outcome.as_str())
        ),
    );
    run.lab.fresh.session = restored.session.clone();
    run.tick()?;
    let _accepted: Value = run.send(CommandName::AcceptRestore, json!({}))?;
    run.open(&destination, TEST_PASSPHRASE)??;
    let mut equal = Vec::new();
    for (index, (link, bytes)) in links.iter().enumerate() {
        let out = run.root().join(format!("opened-{index}"));
        let _opened: Value = run.send(
            CommandName::OpenAttachment,
            json!({"attachment_id": link.attachment_id.to_string(), "save_to": out.display().to_string()}),
        )?;
        equal.push(std::fs::read(&out).map_err(|e| e.to_string())? == *bytes);
    }
    let check = run.check()?;
    actual.insert(
        "after_restore".to_owned(),
        json!({"present": check.present, "missing": check.missing.len(),
               "damaged": check.damaged.len(), "unreferenced": check.unreferenced.len(),
               "opened_equal_to_source": equal}),
    );

    // A blob damaged in the live vault: the next backup still verifies, says so, and its
    // restore is refused whole.
    let blob = blob_names(&destination)?
        .into_iter()
        .next()
        .ok_or("the restored vault has no blob")?;
    let blob_path = destination.join("blobs").join(&blob);
    let mut bytes = std::fs::read(&blob_path).map_err(|e| e.to_string())?;
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&blob_path, bytes).map_err(|e| e.to_string())?;
    run.tick()?;
    let flawed: BackupReceiptView = run.send(
        CommandName::BackupVault,
        json!({"target": backups.display().to_string()}),
    )?;
    actual.insert(
        "flawed_backup_attachment_problems".to_owned(),
        json!(flawed.attachment_problems),
    );
    run.close()?;
    run.tick()?;
    let refused = {
        let response = run.lab.fresh.commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::RestoreVault,
            payload: CommandPayload(json!({
                "backup": flawed.path, "destination": run.root().join("Flawed.aurion").display().to_string(),
                "credential": {"kind": "passphrase", "text": TEST_PASSPHRASE},
            })),
        });
        response
            .result
            .err()
            .map_or_else(|| "restored".to_owned(), |e| e.code().to_owned())
    };
    actual.insert("flawed_restore".to_owned(), json!(refused));
    let leftovers = std::fs::read_dir(run.root())
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Flawed"))
        .count();
    actual.insert("flawed_restore_leftovers".to_owned(), json!(leftovers));

    // A backup with one byte flipped is refused before anything is unpacked.
    let mut bytes = std::fs::read(&backup.path).map_err(|e| e.to_string())?;
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    let tampered = backups.join("tampered.aurbak");
    std::fs::write(&tampered, bytes).map_err(|e| e.to_string())?;
    run.tick()?;
    let response = run.lab.fresh.commands.dispatch(CommandRequest {
        session_id: None,
        command: CommandName::RestoreVault,
        payload: CommandPayload(json!({
            "backup": tampered.display().to_string(),
            "destination": run.root().join("Tampered.aurion").display().to_string(),
            "credential": {"kind": "passphrase", "text": TEST_PASSPHRASE},
        })),
    });
    actual.insert(
        "tampered_backup".to_owned(),
        json!(
            response
                .result
                .err()
                .map_or_else(|| "restored".to_owned(), |e| e.code().to_owned())
        ),
    );
    let _ = a_path;
    Ok(())
}

// ---- s13-missing-blob -----------------------------------------------------------------------

pub(super) fn s13_missing_blob(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s13-missing-blob"));
    let mut run = Run::new()?;
    let vault = run.lab.fresh.vault_path();
    run.lab.add_users()?;
    run.tick()?;
    let (kept_file, gone_file) = (
        run.file("kept.pdf", b"kept")?,
        run.file("gone.pdf", b"gone")?,
    );
    let (hurt_file, stray_file) = (
        run.file("hurt.pdf", b"hurt")?,
        run.file("stray.pdf", b"stray")?,
    );
    let _kept = run.attach("1", &kept_file)??;
    let gone = run.attach("1", &gone_file)??;
    let hurt = run.attach("2", &hurt_file)??;
    // A link that fails after its blob was written leaves the blob unreferenced.
    let stray = run.attach("99", &stray_file)?;
    actual.insert(
        "stray_link".to_owned(),
        json!(stray.err().unwrap_or_else(|| "linked".to_owned())),
    );

    let blobs = vault.join("blobs");
    std::fs::remove_file(blobs.join(gone.blob_key.as_str())).map_err(|e| e.to_string())?;
    let mut bytes = std::fs::read(blobs.join(hurt.blob_key.as_str())).map_err(|e| e.to_string())?;
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(blobs.join(hurt.blob_key.as_str()), bytes).map_err(|e| e.to_string())?;

    let check = run.check()?;
    actual.insert(
        "check".to_owned(),
        json!({
            "present": check.present,
            "missing": check.missing.iter().map(|p| p.files.clone()).collect::<Vec<_>>(),
            "damaged": check.damaged.iter().map(|p| p.files.clone()).collect::<Vec<_>>(),
            "unreferenced": check.unreferenced.len(),
        }),
    );
    let mut written = 0;
    let mut codes = Map::new();
    for (label, link) in [("open_missing", &gone), ("open_damaged", &hurt)] {
        let out = run.root().join(format!("out-{label}"));
        let code = run.code(
            CommandName::OpenAttachment,
            json!({"attachment_id": link.attachment_id.to_string(), "save_to": out.display().to_string()}),
        );
        written += usize::from(out.exists());
        codes.insert(label.to_owned(), json!(code));
    }
    for (key, value) in codes {
        actual.insert(key, value);
    }
    actual.insert("files_written_by_refused_opens".to_owned(), json!(written));
    run.tick()?;
    let backups = run.root().join("backups");
    std::fs::create_dir_all(&backups).map_err(|e| e.to_string())?;
    let backup: BackupReceiptView = run.send(
        CommandName::BackupVault,
        json!({"target": backups.display().to_string()}),
    )?;
    actual.insert(
        "backup_attachment_problems".to_owned(),
        json!(backup.attachment_problems),
    );

    // Only the Owner removes: a Viewer cannot attach, a Preparer and a Reviewer cannot clean.
    let mut refusals = Map::new();
    for (who, label) in [
        ("V", "viewer_attach"),
        ("P", "preparer_clean"),
        ("R", "reviewer_clean"),
    ] {
        run.tick()?;
        run.lab.switch(who)?;
        run.tick()?;
        let code = if who == "V" {
            run.code(
                CommandName::AttachFile,
                json!({"target": {"kind": "document", "id": "1"}, "path": kept_file.display().to_string()}),
            )
        } else {
            run.code(CommandName::CleanUnreferencedBlobs, json!({}))
        };
        refusals.insert(label.to_owned(), json!(code));
    }
    for (key, value) in refusals {
        actual.insert(key, value);
    }
    actual.insert(
        "unreferenced_after_the_refusals".to_owned(),
        json!(run.check()?.unreferenced.len()),
    );
    run.tick()?;
    run.lab.switch("O")?;
    run.tick()?;
    let cleaned: BlobRemovalView = run.send(CommandName::CleanUnreferencedBlobs, json!({}))?;
    actual.insert("cleaned_by_owner".to_owned(), json!(cleaned.removed.len()));
    let after = run.check()?;
    actual.insert(
        "after_clean".to_owned(),
        json!({"present": after.present, "missing": after.missing.len(),
               "damaged": after.damaged.len(), "unreferenced": after.unreferenced.len()}),
    );
    let blobs_cleaned = run
        .lab
        .audit_actions()?
        .iter()
        .filter(|(_, action)| action == "BLOBS_CLEANED")
        .count();
    actual.insert("blobs_cleaned_audit_rows".to_owned(), json!(blobs_cleaned));
    let again: BlobRemovalView = run.send(CommandName::CleanUnreferencedBlobs, json!({}))?;
    actual.insert(
        "second_clean_removes".to_owned(),
        json!(again.removed.len()),
    );
    Ok(())
}
