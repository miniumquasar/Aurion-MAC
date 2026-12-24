//! The head of a vault's audit chain, kept outside the vault (WP02 item 4).
//!
//! Each close writes the sequence number and hash of the vault's last audit row to one small file
//! per vault in the application data folder. The next open on this computer refuses a vault whose
//! row at that number is missing or has another hash: its tail was cut or rewritten. An accepted
//! restore writes the restored copy's head. The file is named by the vault id and its folder, so
//! a restored copy elsewhere, which keeps the id, has its own. A missing or unreadable file means no record, never a
//! refusal, so a vault brought from another computer opens.
//!
//! When the host names a Keychain service (the desktop app on macOS), the head is also kept there,
//! under the file's name, and read from there first: editing or deleting the file then hides nothing,
//! since only the app can change its own Keychain item without the person being asked.

use std::fs;
use std::path::{Path, PathBuf};

use aurion_l1_ledger::LedgerConnection;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
struct Anchor {
    seq: i64,
    hash: String,
}

fn name_of(vault_id: &str, folder: &Path) -> String {
    use sha2::{Digest, Sha256};
    let place: String = Sha256::digest(folder.as_os_str().as_encoded_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{vault_id}-{place}")
}

fn file_of(app_data: &Path, name: &str) -> PathBuf {
    app_data.join("audit-anchor").join(format!("{name}.json"))
}

fn head(ledger: &LedgerConnection) -> Option<Anchor> {
    ledger
        .sqlite()
        .query_row(
            "SELECT seq, hash FROM l1_audit_event ORDER BY seq DESC LIMIT 1",
            [],
            |row| Ok(Anchor { seq: row.get(0)?, hash: row.get(1)? }),
        )
        .ok()
}

/// Whether the vault still holds the row the last close on this computer recorded.
pub(crate) fn holds(
    app_data: &Path,
    keychain: Option<&str>,
    vault_id: &str,
    folder: &Path,
    ledger: &LedgerConnection,
) -> bool {
    let name = name_of(vault_id, folder);
    let Some(anchor) = keychain
        .and_then(|service| aurion_l0_platform::keychain::read(service, &name))
        .or_else(|| fs::read(file_of(app_data, &name)).ok())
        .and_then(|bytes| serde_json::from_slice::<Anchor>(&bytes).ok())
    else {
        return true;
    };
    ledger
        .sqlite()
        .query_row(
            "SELECT hash FROM l1_audit_event WHERE seq = ?1",
            [anchor.seq],
            |row| row.get::<_, String>(0),
        )
        .is_ok_and(|hash| hash == anchor.hash)
}

/// Records the vault's last audit row. A write that fails is ignored: the anchor is a check of
/// the host, and the vault is already safe on disk.
pub(crate) fn write(
    app_data: &Path,
    keychain: Option<&str>,
    vault_id: &str,
    folder: &Path,
    ledger: &LedgerConnection,
) {
    let Some(text) = head(ledger).and_then(|anchor| serde_json::to_string(&anchor).ok()) else {
        return;
    };
    let name = name_of(vault_id, folder);
    if let Some(service) = keychain {
        aurion_l0_platform::keychain::write(service, &name, text.as_bytes());
    }
    let file = file_of(app_data, &name);
    if let Some(parent) = file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let partial = file.with_extension("json.partial");
    if fs::write(&partial, text).is_ok() && fs::rename(&partial, &file).is_err() {
        let _ = fs::remove_file(&partial);
    }
}
