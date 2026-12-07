//! The handlers of the S14 commands that need L4's own facts: the audit-trail export, and the
//! facts the month-end checklist and close need that only L4 knows (the backup-age setting, the
//! pinned pack's checklist rules, the result of the last closing snapshot). `build_checklist` and
//! `close_month` are registered by `aurion-l5-review`, which reads those facts through
//! [`close_facts`].

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use aurion_l1_ledger::audit::{self, detached_sha256};
use aurion_l3_jurisdiction::book_data::ChecklistItem;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::handlers::add;
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::{self, CloseSnapshotRecord, Role, Session, vault_setting};

/// The vault setting that holds the backup age limit, in days.
pub const BACKUP_MAX_AGE_KEY: &str = "close.backup_max_age_days";
/// The PRODUCT default of the backup age limit, in days.
pub const BACKUP_MAX_AGE_DEFAULT_DAYS: i64 = 31;

/// `export_audit_trail`: where to write the trail. The detached SHA-256 goes beside it as
/// `<save_to>.sha256`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ExportAuditTrailArgs {
    /// A path that does not exist yet.
    pub save_to: String,
}

/// What `export_audit_trail` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditTrailExportView {
    /// The trail file.
    pub saved_to: String,
    /// The detached SHA-256 file.
    pub sha256_saved_to: String,
    /// How many audit rows the trail holds.
    pub row_count: u32,
    /// The hash of the last row.
    pub head_hash: String,
    /// The SHA-256 of the trail file.
    pub file_sha256: String,
}

/// What L4 knows that the month-end checklist needs and the ledger does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseFacts {
    /// The newest backup may be this many days old.
    pub backup_max_age_days: i64,
    /// How the last closing snapshot went.
    pub last_close: CloseSnapshotRecord,
    /// The checklist rules of the newest pin set.
    pub rules: Vec<ChecklistItem>,
}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

/// The facts for the checklist of `session`'s vault. Reads only.
pub fn close_facts(session: &Session) -> Result<CloseFacts, CommandError> {
    let backup_max_age_days = vault_setting(session, BACKUP_MAX_AGE_KEY)?
        .and_then(|text| text.parse::<i64>().ok())
        .filter(|days| *days >= 1)
        .unwrap_or(BACKUP_MAX_AGE_DEFAULT_DAYS);
    let rules = aurion_l3_jurisdiction::pin::pinned_checklist_rules(session.connection())
        .map_err(|_| other("Store"))?;
    Ok(CloseFacts {
        backup_max_age_days,
        last_close: session.last_close().clone(),
        rules,
    })
}

/// `l4.commands.export_audit_trail`: reads the whole chain through `l1.audit.export_trail`,
/// writes the trail and its detached SHA-256 to paths that do not exist yet, then records
/// `AUDIT_EXPORTED`. A chain that does not verify exports nothing. The new row is not in the
/// file it announces; the next export holds it.
fn export_audit_trail(
    session: &mut Session,
    arguments: ExportAuditTrailArgs,
    clock: &dyn Clock,
) -> Result<AuditTrailExportView, CommandError> {
    let keep = session.vault().ok_or_else(|| other("NotAVault"))?;
    let vault_id = keep.vault_id.clone();
    let schema_version = keep.schema_version;
    let utc = clock.now();
    let export = audit::export_trail(session.connection(), &vault_id, schema_version, utc)?;
    let text = export.to_jsonl()?;
    let target = PathBuf::from(&arguments.save_to);
    let sha_target = PathBuf::from(format!("{}.sha256", arguments.save_to));
    if target.exists() || sha_target.exists() {
        return Err(other("TargetExists"));
    }
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| other("TargetUnwritable"))?;
    let detached = detached_sha256(&text, &file_name);
    let file_sha256 = detached.chars().take(64).collect::<String>();
    let write_new = |path: &PathBuf, bytes: &str| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(bytes.as_bytes()))
    };
    if write_new(&target, &text).is_err() || write_new(&sha_target, &detached).is_err() {
        let _ = fs::remove_file(&target);
        let _ = fs::remove_file(&sha_target);
        return Err(other("TargetUnwritable"));
    }
    permissions::record(
        session,
        "AUDIT_EXPORTED",
        format!("audit_trail:{}", export.header.row_count),
        &json!({
            "row_count": export.header.row_count,
            "head_hash": export.header.head_hash,
            "file_sha256": file_sha256,
        }),
        utc,
    )?;
    Ok(AuditTrailExportView {
        saved_to: arguments.save_to,
        sha256_saved_to: sha_target.display().to_string(),
        row_count: u32::try_from(export.header.row_count).unwrap_or(u32::MAX),
        head_hash: export.header.head_hash,
        file_sha256,
    })
}

/// Registers the handlers of S14 that L4 owns.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::ExportAuditTrail,
        &[Role::Reviewer, Role::Owner],
        export_audit_trail,
    )
}
