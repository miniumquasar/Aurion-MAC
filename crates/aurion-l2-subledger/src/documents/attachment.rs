//! Attachment links (S13): a blob kept encrypted in the vault, linked to one draft or one
//! posted document.
//!
//! L2 names no L0 type: the blob is a `BlobKey`, the keyed-hash text that the L4 handler
//! converts from the L0 `BlobRef`. A link is a new insert-only row; a posted document's own
//! rows are never touched. A draft's links follow it when it posts, because the document is
//! found through the draft's `posted_document_id`.

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::posting::{DocumentId, LayerTag, UnitHandle, with_unit};
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::digest_of;
use crate::DocumentError;
use crate::ids::DraftId;
use crate::open_items::raw;

fn document_of(raw_id: i64) -> Result<DocumentId, LedgerError> {
    raw_id.to_string().parse()
}

/// The id of an attachment link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AttachmentId(i64);

impl AttachmentId {
    /// The id as stored.
    #[must_use]
    pub fn raw(self) -> i64 {
        self.0
    }

    /// The id of a stored row.
    #[must_use]
    pub fn from_row(raw: i64) -> Self {
        AttachmentId(raw)
    }
}

impl std::fmt::Display for AttachmentId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl std::str::FromStr for AttachmentId {
    type Err = LedgerError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        match text.parse::<i64>() {
            Ok(value) if digits && value >= 1 && !text.starts_with('0') => Ok(AttachmentId(value)),
            _ => Err(LedgerError::ShapeInvalid),
        }
    }
}

impl Serialize for AttachmentId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for AttachmentId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <String as Deserialize>::deserialize(deserializer)?;
        text.parse()
            .map_err(|_| serde::de::Error::custom("an id is decimal text from 1 upward"))
    }
}

/// The keyed-hash name of a blob: 64 lower-case hex characters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BlobKey(String);

impl BlobKey {
    /// A blob key from its text; `ShapeInvalid` unless it is 64 lower-case hex characters.
    pub fn new(text: &str) -> Result<Self, LedgerError> {
        let ok = text.len() == 64
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if ok {
            Ok(BlobKey(text.to_owned()))
        } else {
            Err(LedgerError::ShapeInvalid)
        }
    }

    /// The key as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What an attachment is linked to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum AttachmentTarget {
    /// A document draft.
    Draft(DraftId),
    /// A posted document.
    Document(DocumentId),
}

/// One link of a blob to a draft or a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentLink {
    /// The link.
    pub attachment_id: AttachmentId,
    /// The draft the file was attached to, if it was attached to a draft.
    pub draft_id: Option<DraftId>,
    /// The posted document, if it was attached to one.
    pub document_id: Option<DocumentId>,
    /// The blob.
    pub blob_key: BlobKey,
    /// The name the file had.
    pub file_name: String,
    /// The size of the file in bytes.
    pub byte_size: u64,
    /// When it was linked.
    pub linked_at: UtcTimestamp,
}

/// `l2.documents.link_attachment` inside the caller's unit: one new row and `ATTACHMENT_LINKED`.
/// The target must exist; the blob is not looked at (L0 holds it).
///
/// Errors: `ShapeInvalid` for an empty file name; `NotFound` for an unknown draft or document.
pub fn link_attachment_in(
    unit: &mut UnitHandle<'_, '_>,
    target: AttachmentTarget,
    blob_key: &BlobKey,
    file_name: &str,
    byte_size: u64,
    utc: UtcTimestamp,
) -> Result<AttachmentId, DocumentError> {
    if file_name.trim().is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let size = i64::try_from(byte_size).map_err(|_| LedgerError::ShapeInvalid)?;
    let (draft, document, object_ref) = match target {
        AttachmentTarget::Draft(id) => {
            let known: Option<i64> = unit
                .sql()
                .query_row(
                    "SELECT draft_id FROM l2_document_draft WHERE draft_id = ?1",
                    params![id.raw()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(LedgerError::from)?;
            known.ok_or(LedgerError::NotFound)?;
            (Some(id.raw()), None, format!("draft:{}", id.raw()))
        }
        AttachmentTarget::Document(id) => {
            let id_raw = raw(id)?;
            let known: Option<i64> = unit
                .sql()
                .query_row(
                    "SELECT document_id FROM l1_document WHERE document_id = ?1",
                    params![id_raw],
                    |row| row.get(0),
                )
                .optional()
                .map_err(LedgerError::from)?;
            known.ok_or(LedgerError::NotFound)?;
            (None, Some(id_raw), format!("document:{id_raw}"))
        }
    };
    unit.sql().execute(
        "INSERT INTO l2_attachment (draft_id, document_id, blob_key, file_name, byte_size, linked_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![draft, document, blob_key.as_str(), file_name, size, utc.to_string()],
    )?;
    let attachment = unit.sql().last_insert_rowid();
    let payload = json!({
        "attachment": attachment, "target": object_ref, "blob_key": blob_key.as_str(),
        "file_name": file_name, "byte_size": byte_size,
    });
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("ATTACHMENT_LINKED")?,
        object_ref: format!("attachment:{attachment}"),
        payload_digest: digest_of(&payload),
        utc,
    })?;
    Ok(AttachmentId::from_row(attachment))
}

/// `l2.documents.link_attachment`: [`link_attachment_in`] in a unit of its own.
pub fn link_attachment(
    ledger: &mut LedgerConnection,
    target: AttachmentTarget,
    blob_key: &BlobKey,
    file_name: &str,
    byte_size: u64,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<AttachmentId, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        link_attachment_in(unit, target, blob_key, file_name, byte_size, utc)
    })
}

fn link_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<AttachmentLink> {
    let linked: String = row.get(6)?;
    let document = row
        .get::<_, Option<i64>>(2)?
        .map(document_of)
        .transpose()
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok(AttachmentLink {
        attachment_id: AttachmentId::from_row(row.get(0)?),
        draft_id: row.get::<_, Option<i64>>(1)?.map(DraftId::from_row),
        document_id: document,
        blob_key: BlobKey(row.get(3)?),
        file_name: row.get(4)?,
        byte_size: u64::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
        linked_at: linked.parse().map_err(|_| rusqlite::Error::InvalidQuery)?,
    })
}

const LINK_COLUMNS: &str =
    "attachment_id, draft_id, document_id, blob_key, file_name, byte_size, linked_at";

/// The links of a draft or a document, oldest first. A posted document also carries the links
/// of the draft it was posted from; a draft that has posted answers with its document's links
/// too.
pub fn list_attachments(
    ledger: &(impl LedgerRead + ?Sized),
    target: AttachmentTarget,
) -> Result<Vec<AttachmentLink>, DocumentError> {
    let (draft, document): (Option<i64>, Option<i64>) = match target {
        AttachmentTarget::Draft(id) => {
            let posted: Option<Option<i64>> = ledger
                .read_sql()
                .query_row(
                    "SELECT posted_document_id FROM l2_document_draft WHERE draft_id = ?1",
                    params![id.raw()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(LedgerError::from)?;
            (Some(id.raw()), posted.flatten())
        }
        AttachmentTarget::Document(id) => (None, Some(raw(id)?)),
    };
    let sql = format!(
        "SELECT {LINK_COLUMNS} FROM l2_attachment \
         WHERE (?1 IS NOT NULL AND draft_id = ?1) \
            OR (?2 IS NOT NULL AND document_id = ?2) \
            OR (?2 IS NOT NULL AND draft_id IN \
                (SELECT draft_id FROM l2_document_draft WHERE posted_document_id = ?2)) \
         ORDER BY attachment_id"
    );
    let mut statement = ledger.read_sql().prepare(&sql).map_err(LedgerError::from)?;
    let rows = statement
        .query_map(params![draft, document], link_of)
        .map_err(LedgerError::from)?;
    Ok(rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(LedgerError::from)?)
}

/// Every blob key any link names, once each and sorted: the referenced list that L0 takes to
/// check blobs and to refuse the removal of a referenced one.
pub fn referenced_blob_keys(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<BlobKey>, DocumentError> {
    let mut statement = ledger
        .read_sql()
        .prepare("SELECT DISTINCT blob_key FROM l2_attachment ORDER BY blob_key")
        .map_err(LedgerError::from)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(LedgerError::from)?;
    let keys = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(LedgerError::from)?;
    Ok(keys.into_iter().map(BlobKey).collect())
}

/// One link by its id. `NotFound` for an id no link has.
pub fn get_attachment(
    ledger: &(impl LedgerRead + ?Sized),
    id: AttachmentId,
) -> Result<AttachmentLink, DocumentError> {
    let sql = format!("SELECT {LINK_COLUMNS} FROM l2_attachment WHERE attachment_id = ?1");
    let found = ledger
        .read_sql()
        .query_row(&sql, params![id.raw()], link_of)
        .optional()
        .map_err(LedgerError::from)?;
    Ok(found.ok_or(LedgerError::NotFound)?)
}

/// Every link of the vault, oldest first: what a blob check needs to name the files of a
/// missing or damaged blob.
pub fn all_attachments(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<AttachmentLink>, DocumentError> {
    let sql = format!("SELECT {LINK_COLUMNS} FROM l2_attachment ORDER BY attachment_id");
    let mut statement = ledger.read_sql().prepare(&sql).map_err(LedgerError::from)?;
    let rows = statement.query_map([], link_of).map_err(LedgerError::from)?;
    Ok(rows.collect::<Result<Vec<_>, _>>().map_err(LedgerError::from)?)
}
