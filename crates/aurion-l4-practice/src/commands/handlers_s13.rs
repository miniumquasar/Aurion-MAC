//! The handlers of the S13 commands: attachments and the blob check. Each takes the open
//! vault from the session and calls the L0 blob functions and the L2 link functions; none
//! does arithmetic on money. `list_vaults` is a vault-lifecycle command and is routed in
//! `vault.rs`, because it needs no session.

use std::fs;
use std::path::PathBuf;

use aurion_l0_platform::vault_container::{self, BlobRef};
use aurion_l2_subledger::documents::{
    self, AttachmentId, AttachmentLink, AttachmentTarget, BlobKey,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::handlers::{READERS, WRITERS, add};
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::{self, Session};

/// The largest file an attachment may be, in bytes.
pub const ATTACHMENT_LIMIT_BYTES: u64 = 64 * 1024 * 1024;

/// `attach_file`: a file on this computer, and the draft or the document it goes with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachFileArgs {
    /// The draft or the posted document.
    pub target: AttachmentTarget,
    /// The path of the file to attach.
    pub path: String,
}

/// `open_attachment`: the link, and where to write the verified bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAttachmentArgs {
    /// The link.
    pub attachment_id: AttachmentId,
    /// A path that does not exist yet.
    pub save_to: String,
}

/// `list_attachments`: the draft or the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListAttachmentsArgs {
    /// The draft or the posted document.
    pub target: AttachmentTarget,
}

/// `check_attachments` takes no arguments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckAttachmentsArgs {}

/// `clean_unreferenced_blobs` takes no arguments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CleanBlobsArgs {}

/// A blob with a problem, and the files whose links name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BlobProblemView {
    /// The blob's keyed-hash name.
    pub blob_key: String,
    /// The names of the files attached under it.
    pub files: Vec<String>,
}

/// What a blob check found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BlobCheckView {
    /// How many referenced blobs are present and verify.
    pub present: u32,
    /// Referenced, and no file.
    pub missing: Vec<BlobProblemView>,
    /// Referenced, present, and does not decrypt or does not hash to its name.
    pub damaged: Vec<BlobProblemView>,
    /// Blob files no link names (a blob written whose link failed).
    pub unreferenced: Vec<String>,
}

/// What `clean_unreferenced_blobs` removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BlobRemovalView {
    /// The blob names removed.
    pub removed: Vec<String>,
}

/// What `open_attachment` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OpenedAttachmentView {
    /// The name the file had when it was attached.
    pub file_name: String,
    /// Its size in bytes.
    pub byte_size: u32,
    /// The path written.
    pub saved_to: String,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

fn l0(error: aurion_l0_platform::L0Error) -> CommandError {
    CommandError::Vault {
        code: error.code().to_owned(),
        detail: error.detail(),
    }
}

fn doc(error: aurion_l2_subledger::DocumentError) -> CommandError {
    CommandError::Other(error.code().to_owned())
}

fn blob_ref(key: &BlobKey) -> BlobRef {
    BlobRef(key.as_str().to_owned())
}

/// `l4.library.attach_file`: reads the file, writes its encrypted blob, then links it. A file
/// that cannot be read writes no blob and no link; a blob written whose link then fails stays
/// unreferenced, and only `clean_unreferenced_blobs` removes it.
fn attach_file(
    session: &mut Session,
    arguments: AttachFileArgs,
    clock: &dyn Clock,
) -> Result<AttachmentLink, CommandError> {
    let path = PathBuf::from(&arguments.path);
    let metadata = fs::metadata(&path).map_err(|_| other("FileUnreadable"))?;
    if !metadata.is_file() {
        return Err(other("FileUnreadable"));
    }
    if metadata.len() > ATTACHMENT_LIMIT_BYTES {
        return Err(other("FileTooLarge"));
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| other("FileUnreadable"))?;
    let bytes = fs::read(&path).map_err(|_| other("FileUnreadable"))?;
    let keep = session.vault().ok_or_else(|| other("NotAVault"))?;
    let blob = vault_container::put_blob(keep, &bytes).map_err(l0)?;
    let key = BlobKey::new(&blob.0)?;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let id = documents::link_attachment(
        ledger,
        arguments.target,
        &key,
        &file_name,
        u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        actor,
        utc,
    )
    .map_err(doc)?;
    documents::get_attachment(session.connection(), id).map_err(doc)
}

fn list_attachments(
    session: &mut Session,
    arguments: ListAttachmentsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<AttachmentLink>, CommandError> {
    documents::list_attachments(session.connection(), arguments.target).map_err(doc)
}

/// `l4.library.open_attachment`: finds the link, reads the blob through the L0 check (a missing
/// or damaged blob is refused, never repaired) and writes the plain bytes to a path that does
/// not exist yet.
fn open_attachment(
    session: &mut Session,
    arguments: OpenAttachmentArgs,
    _clock: &dyn Clock,
) -> Result<OpenedAttachmentView, CommandError> {
    let link =
        documents::get_attachment(session.connection(), arguments.attachment_id).map_err(doc)?;
    let keep = session.vault().ok_or_else(|| other("NotAVault"))?;
    let bytes = vault_container::open_blob(keep, &blob_ref(&link.blob_key)).map_err(l0)?;
    let target = PathBuf::from(&arguments.save_to);
    if target.exists() {
        return Err(other("TargetExists"));
    }
    let written = {
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .and_then(|mut file| file.write_all(&bytes))
    };
    if written.is_err() {
        let _ = fs::remove_file(&target);
        return Err(other("TargetUnwritable"));
    }
    Ok(OpenedAttachmentView {
        file_name: link.file_name,
        byte_size: u32::try_from(link.byte_size).unwrap_or(u32::MAX),
        saved_to: arguments.save_to,
    })
}

/// The blob check of the open vault against every link.
fn check(session: &Session) -> Result<(BlobCheckView, Vec<BlobRef>, Vec<BlobRef>), CommandError> {
    let links = documents::all_attachments(session.connection()).map_err(doc)?;
    let keys = documents::referenced_blob_keys(session.connection()).map_err(doc)?;
    let referenced: Vec<BlobRef> = keys.iter().map(blob_ref).collect();
    let keep = session.vault().ok_or_else(|| other("NotAVault"))?;
    let report = vault_container::check_blobs(keep, &referenced).map_err(l0)?;
    let problem = |blob: &BlobRef| BlobProblemView {
        blob_key: blob.0.clone(),
        files: links
            .iter()
            .filter(|link| link.blob_key.as_str() == blob.0)
            .map(|link| link.file_name.clone())
            .collect(),
    };
    let view = BlobCheckView {
        present: count(report.present.len()),
        missing: report.missing.iter().map(problem).collect(),
        damaged: report.damaged.iter().map(problem).collect(),
        unreferenced: report.unreferenced.iter().map(|b| b.0.clone()).collect(),
    };
    Ok((view, referenced, report.unreferenced))
}

fn check_attachments(
    session: &mut Session,
    _arguments: CheckAttachmentsArgs,
    _clock: &dyn Clock,
) -> Result<BlobCheckView, CommandError> {
    Ok(check(session)?.0)
}

/// `l4.library.clean_unreferenced_blobs` (Owner only, by the role table): removes exactly the
/// blobs the check lists as unreferenced, and writes `BLOBS_CLEANED` when it removed any.
fn clean_unreferenced_blobs(
    session: &mut Session,
    _arguments: CleanBlobsArgs,
    clock: &dyn Clock,
) -> Result<BlobRemovalView, CommandError> {
    crate::registers::hold_removal(session, "attachments")?;
    let (_, referenced, unreferenced) = check(session)?;
    let keep = session.vault().ok_or_else(|| other("NotAVault"))?;
    let done = vault_container::remove_blobs(keep, &referenced, &unreferenced).map_err(l0)?;
    let removed: Vec<String> = done.removed.iter().map(|b| b.0.clone()).collect();
    if !removed.is_empty() {
        let book_id = session.book_id();
        permissions::record(
            session,
            "BLOBS_CLEANED",
            format!("book:{book_id}"),
            &json!({"removed": removed}),
            clock.now(),
        )?;
    }
    Ok(BlobRemovalView { removed })
}

/// Registers the handlers of S13 that run in a session.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::AttachFile, WRITERS, attach_file)?;
    add(
        commands,
        CommandName::OpenAttachment,
        READERS,
        open_attachment,
    )?;
    add(
        commands,
        CommandName::ListAttachments,
        READERS,
        list_attachments,
    )?;
    add(
        commands,
        CommandName::CheckAttachments,
        READERS,
        check_attachments,
    )?;
    add(
        commands,
        CommandName::CleanUnreferencedBlobs,
        &[crate::permissions::Role::Owner],
        clean_unreferenced_blobs,
    )
}
