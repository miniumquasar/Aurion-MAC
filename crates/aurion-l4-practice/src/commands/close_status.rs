//! The result of a vault's last closing snapshot, kept beside the snapshots (S14, DEC-2).
//!
//! The snapshot is written after the vault is closed, so its failure cannot be written into the
//! vault. L4 keeps one small file per vault in the application data folder; the next open reads
//! it into the session, and the month-end checklist reads it from there. It is a convenience of
//! the host: a file that is missing or unreadable means "no record", never a failure.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::permissions::CloseSnapshotRecord;

#[derive(Serialize, Deserialize)]
struct StatusFile {
    state: String,
    #[serde(default)]
    detail: String,
}

fn file_of(app_data: &Path, vault_id: &str) -> PathBuf {
    app_data
        .join("snapshot-status")
        .join(format!("{vault_id}.json"))
}

/// What the last close of the vault recorded.
pub(crate) fn read(app_data: &Path, vault_id: &str) -> CloseSnapshotRecord {
    let Ok(text) = fs::read_to_string(file_of(app_data, vault_id)) else {
        return CloseSnapshotRecord::NoRecord;
    };
    match serde_json::from_str::<StatusFile>(&text) {
        Ok(file) if file.state == "succeeded" => CloseSnapshotRecord::Succeeded,
        Ok(file) if file.state == "failed" => CloseSnapshotRecord::Failed(file.detail),
        _ => CloseSnapshotRecord::NoRecord,
    }
}

/// Records the result of a close: `None` for a snapshot that was written, the failure text
/// otherwise. A write that fails is ignored.
pub(crate) fn write(app_data: &Path, vault_id: &str, snapshot_error: Option<&str>) {
    let file = file_of(app_data, vault_id);
    let status = match snapshot_error {
        None => StatusFile {
            state: "succeeded".to_owned(),
            detail: String::new(),
        },
        Some(detail) => StatusFile {
            state: "failed".to_owned(),
            detail: detail.to_owned(),
        },
    };
    let Ok(text) = serde_json::to_string(&status) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let partial = file.with_extension("json.partial");
    if fs::write(&partial, text).is_ok() && fs::rename(&partial, &file).is_err() {
        let _ = fs::remove_file(&partial);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_file_is_no_record() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path(), "v1"), CloseSnapshotRecord::NoRecord);
    }

    #[test]
    fn a_failure_and_a_success_are_read_back_and_the_newest_wins() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "v1", Some("disk full"));
        assert_eq!(
            read(dir.path(), "v1"),
            CloseSnapshotRecord::Failed("disk full".to_owned())
        );
        write(dir.path(), "v1", None);
        assert_eq!(read(dir.path(), "v1"), CloseSnapshotRecord::Succeeded);
        assert_eq!(read(dir.path(), "v2"), CloseSnapshotRecord::NoRecord);
    }

    #[test]
    fn an_unreadable_file_is_no_record() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "v1", None);
        fs::write(file_of(dir.path(), "v1"), "{ not json").unwrap();
        assert_eq!(read(dir.path(), "v1"), CloseSnapshotRecord::NoRecord);
    }
}
