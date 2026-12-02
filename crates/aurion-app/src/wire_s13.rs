//! The wire forms of the S13 commands: the library, attachments and the blob check.
//!
//! Every id is text. A file size is a whole number of bytes that fits 32 bits (the largest
//! attachment is 64 MiB), so the UI never needs a big integer.

use aurion_l2_subledger::documents::{AttachmentId, AttachmentLink, AttachmentTarget};
use aurion_l2_subledger::ids::DraftId;
use aurion_l4_practice::commands::{AttachFileArgs, ListAttachmentsArgs, OpenAttachmentArgs};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::CommandFailure;
use crate::wire_bank::{counter, parse};

/// What a file is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AttachTargetKind {
    /// A document draft.
    Draft,
    /// A posted document.
    Document,
}

fn target_of(kind: AttachTargetKind, id: &str) -> Result<AttachmentTarget, CommandFailure> {
    Ok(match kind {
        AttachTargetKind::Draft => AttachmentTarget::Draft(parse::<DraftId>(id.trim())?),
        AttachTargetKind::Document => AttachmentTarget::Document(parse(id.trim())?),
    })
}

/// Attaches a file on this computer to a draft or a posted document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AttachFileRequest {
    /// A draft or a posted document.
    pub target_kind: AttachTargetKind,
    /// The id of the draft or the document.
    pub target_id: String,
    /// The path of the file.
    pub path: String,
}

impl AttachFileRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<AttachFileArgs, CommandFailure> {
        Ok(AttachFileArgs {
            target: target_of(self.target_kind, &self.target_id)?,
            path: self.path,
        })
    }
}

/// Verifies one attachment and writes its bytes to a path that does not exist yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct OpenAttachmentRequest {
    /// The attachment.
    pub attachment_id: String,
    /// Where to write the file.
    pub save_to: String,
}

impl OpenAttachmentRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<OpenAttachmentArgs, CommandFailure> {
        Ok(OpenAttachmentArgs {
            attachment_id: parse::<AttachmentId>(self.attachment_id.trim())?,
            save_to: self.save_to,
        })
    }
}

/// Lists the attachments of a draft or a posted document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListAttachmentsRequest {
    /// A draft or a posted document.
    pub target_kind: AttachTargetKind,
    /// The id of the draft or the document.
    pub target_id: String,
}

impl ListAttachmentsRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ListAttachmentsArgs, CommandFailure> {
        Ok(ListAttachmentsArgs {
            target: target_of(self.target_kind, &self.target_id)?,
        })
    }
}

/// The arguments of `list_vaults`, `check_attachments` and `clean_unreferenced_blobs`: none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct NoArgsRequest {}

/// One attachment link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AttachmentRecord {
    /// The link's id.
    pub attachment_id: String,
    /// The draft it was attached to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub draft_id: Option<String>,
    /// The posted document it was attached to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub document_id: Option<String>,
    /// The blob's keyed-hash name.
    pub blob_key: String,
    /// The name the file had.
    pub file_name: String,
    /// The size in bytes.
    pub byte_size: u32,
    /// When it was linked.
    pub linked_at: String,
}

impl TryFrom<AttachmentLink> for AttachmentRecord {
    type Error = CommandFailure;

    fn try_from(link: AttachmentLink) -> Result<Self, CommandFailure> {
        Ok(AttachmentRecord {
            attachment_id: link.attachment_id.to_string(),
            draft_id: link.draft_id.map(|id| id.to_string()),
            document_id: link.document_id.map(|id| id.to_string()),
            blob_key: link.blob_key.as_str().to_owned(),
            file_name: link.file_name,
            byte_size: counter(link.byte_size)?,
            linked_at: link.linked_at.to_string(),
        })
    }
}
