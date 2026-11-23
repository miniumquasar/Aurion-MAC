//! Tracking categories and their values (S12): an analysis dimension whose
//! values tag lines. Each category and each value has a version history,
//! is archived and never deleted, and every save writes one
//! `MASTER_DATA_CHANGED` audit row with the before and after digests (INV-L16).
//! A category a user creates here is always an `Analysis` category.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::book_in;
use crate::audit::{self, AuditAction, AuditEventDraft, HumanActor, MasterDataReceipt};
use crate::canonical::{Canonical, ObjectBuilder};
use crate::ids::opaque_id;
use crate::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};

opaque_id!(
    /// The id of a tracking category.
    TrackingCategoryId
);
opaque_id!(
    /// The id of a tracking value.
    TrackingValueId
);

/// The input of `save_tracking`. Without an id the save creates a category or
/// a value; with one it adds a version to that category or value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrackingInput {
    /// A tracking category.
    Category {
        /// The category to change; absent to create one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        category_id: Option<TrackingCategoryId>,
        /// The category name, unique in the book.
        name: String,
        /// Whether the category accepts new values and codings.
        active: bool,
    },
    /// A value of a tracking category.
    Value {
        /// The value to change; absent to create one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value_id: Option<TrackingValueId>,
        /// The category the value belongs to; it never changes.
        category_id: TrackingCategoryId,
        /// The value name, unique in its category.
        name: String,
        /// Whether the value can be put on a line.
        active: bool,
    },
}

/// A tracking value as it is now: its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackingValue {
    /// The value's id.
    pub value_id: TrackingValueId,
    /// The value name, unique in its category.
    pub name: String,
    /// Whether the value can be put on a line.
    pub active: bool,
}

/// A tracking category as it is now, with its values in name order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackingCategory {
    /// The category's id.
    pub category_id: TrackingCategoryId,
    /// The category name, unique in the book.
    pub name: String,
    /// Whether the category accepts new values and codings.
    pub active: bool,
    /// The values, in name order.
    pub values: Vec<TrackingValue>,
}

/// The newest version of every category.
const CURRENT_CATEGORIES: &str = "SELECT category_id, version, name, active \
     FROM l1_tracking_category_version AS newest \
     WHERE version = (SELECT MAX(version) FROM l1_tracking_category_version \
                      WHERE category_id = newest.category_id)";

/// The newest version of every value, with its category.
const CURRENT_VALUES: &str = "SELECT value.value_id, newest.version, newest.name, newest.active, \
     value.category_id \
     FROM l1_tracking_value_version AS newest \
     JOIN l1_tracking_value AS value USING (value_id) \
     WHERE newest.version = (SELECT MAX(version) FROM l1_tracking_value_version \
                             WHERE value_id = newest.value_id)";

/// A stored version of a category or of a value, as it is digested.
struct Row {
    id: i64,
    version: i64,
    name: String,
    active: bool,
    category_id: Option<i64>,
}

impl Row {
    fn canonical(&self) -> Canonical {
        let builder = match self.category_id {
            None => ObjectBuilder::new().text("category_id", self.id.to_string()),
            Some(category_id) => ObjectBuilder::new()
                .text("value_id", self.id.to_string())
                .text("category_id", category_id.to_string()),
        };
        builder
            .integer("version", self.version)
            .text("name", self.name.clone())
            .flag("active", self.active)
            .build()
    }
}

fn current_category(connection: &Connection, id: i64) -> Result<Option<Row>, LedgerError> {
    Ok(connection
        .query_row(
            &format!("{CURRENT_CATEGORIES} AND category_id = ?1"),
            [id],
            |row| {
                Ok(Row {
                    id: row.get(0)?,
                    version: row.get(1)?,
                    name: row.get(2)?,
                    active: row.get(3)?,
                    category_id: None,
                })
            },
        )
        .optional()?)
}

fn current_value(connection: &Connection, id: i64) -> Result<Option<Row>, LedgerError> {
    Ok(connection
        .query_row(
            &format!("{CURRENT_VALUES} AND value.value_id = ?1"),
            [id],
            |row| {
                Ok(Row {
                    id: row.get(0)?,
                    version: row.get(1)?,
                    name: row.get(2)?,
                    active: row.get(3)?,
                    category_id: Some(row.get(4)?),
                })
            },
        )
        .optional()?)
}

/// `l1.chart.save_tracking`: inserts a new version row of a tracking category
/// or value, creating it when the input names none, and writes one
/// `MASTER_DATA_CHANGED` audit row with the before and after digests, in one
/// transaction. `utc` is the time injected by the L4 handler (D-182).
///
/// Errors: `NameTaken` when another category of the book has the name, or
/// another value of the category; `ShapeInvalid` for a name that is empty or
/// has white space around it, for a value that names another category than
/// its own, and for a new active value under an archived category; `NotFound`
/// for an unknown category or value or a connection without a book. Nothing is
/// saved on an error: no version row and no audit row.
pub fn save_tracking(
    ledger: &mut LedgerConnection,
    input: &TrackingInput,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, LedgerError> {
    let name = match input {
        TrackingInput::Category { name, .. } | TrackingInput::Value { name, .. } => name,
    };
    if name.is_empty() || name.trim() != name {
        return Err(LedgerError::ShapeInvalid);
    }
    let transaction = ledger.connection.transaction()?;
    let book = book_in(&transaction)?.ok_or(LedgerError::NotFound)?;

    let (object_ref, version, before, after) = match input {
        TrackingInput::Category {
            category_id,
            name,
            active,
        } => {
            let before = match category_id {
                None => None,
                Some(id) => Some(current_category(&transaction, id.0)?.ok_or(LedgerError::NotFound)?),
            };
            let own_id = before.as_ref().map_or(0, |row| row.id);
            let taken: bool = transaction.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM ({CURRENT_CATEGORIES}) \
                     WHERE name = ?1 AND category_id <> ?2)"
                ),
                params![name, own_id],
                |row| row.get(0),
            )?;
            if taken {
                return Err(LedgerError::NameTaken);
            }
            let (id, version) = match &before {
                Some(row) => (row.id, row.version + 1),
                None => {
                    transaction.execute(
                        "INSERT INTO l1_tracking_category (book_id) VALUES (?1)",
                        [book.book_id.0],
                    )?;
                    (transaction.last_insert_rowid(), 1)
                }
            };
            transaction.execute(
                "INSERT INTO l1_tracking_category_version (category_id, version, name, active) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, version, name, active],
            )?;
            let after = Row {
                id,
                version,
                name: name.clone(),
                active: *active,
                category_id: None,
            };
            (format!("tracking_category:{id}"), version, before, after)
        }
        TrackingInput::Value {
            value_id,
            category_id,
            name,
            active,
        } => {
            let category = current_category(&transaction, category_id.0)?
                .ok_or(LedgerError::NotFound)?;
            let before = match value_id {
                None => None,
                Some(id) => Some(current_value(&transaction, id.0)?.ok_or(LedgerError::NotFound)?),
            };
            if before
                .as_ref()
                .is_some_and(|row| row.category_id != Some(category.id))
            {
                return Err(LedgerError::ShapeInvalid);
            }
            if before.is_none() && *active && !category.active {
                return Err(LedgerError::ShapeInvalid);
            }
            let own_id = before.as_ref().map_or(0, |row| row.id);
            let taken: bool = transaction.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM ({CURRENT_VALUES}) \
                     WHERE name = ?1 AND value_id <> ?2 AND category_id = ?3)"
                ),
                params![name, own_id, category.id],
                |row| row.get(0),
            )?;
            if taken {
                return Err(LedgerError::NameTaken);
            }
            let (id, version) = match &before {
                Some(row) => (row.id, row.version + 1),
                None => {
                    transaction.execute(
                        "INSERT INTO l1_tracking_value (category_id) VALUES (?1)",
                        [category.id],
                    )?;
                    (transaction.last_insert_rowid(), 1)
                }
            };
            transaction.execute(
                "INSERT INTO l1_tracking_value_version (value_id, version, name, active) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, version, name, active],
            )?;
            let after = Row {
                id,
                version,
                name: name.clone(),
                active: *active,
                category_id: Some(category.id),
            };
            (format!("tracking_value:{id}"), version, before, after)
        }
    };

    let before_digest = before.map(|row| row.canonical().digest());
    let after_digest = after.canonical().digest();
    let payload_digest = ObjectBuilder::new()
        .text("after_digest", after_digest.clone())
        .optional_text("before_digest", before_digest.clone())
        .build()
        .digest();
    let appended = audit::append_in(
        &transaction,
        &ledger.registry,
        &AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: object_ref.clone(),
            payload_digest,
            utc,
        },
        &actor.actor_ref(),
    )?;
    transaction.commit()?;
    Ok(MasterDataReceipt {
        object_ref,
        version,
        before_digest,
        after_digest,
        audit_seq: appended.seq,
    })
}

/// `l1.chart.list_tracking`: every category as its newest version, in name
/// order, each with its values as their newest versions, in name order.
pub fn list_tracking(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<TrackingCategory>, LedgerError> {
    let connection = ledger.read_sql();
    let mut categories: Vec<(i64, TrackingCategory)> = Vec::new();
    {
        let mut statement =
            connection.prepare(&format!("{CURRENT_CATEGORIES} ORDER BY name, category_id"))?;
        let rows = statement.query_map([], |row| {
            let id: i64 = row.get(0)?;
            Ok((
                id,
                TrackingCategory {
                    category_id: TrackingCategoryId(id),
                    name: row.get(2)?,
                    active: row.get(3)?,
                    values: Vec::new(),
                },
            ))
        })?;
        for row in rows {
            categories.push(row?);
        }
    }
    let mut statement =
        connection.prepare(&format!("{CURRENT_VALUES} ORDER BY newest.name, value.value_id"))?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(4)?,
            TrackingValue {
                value_id: TrackingValueId(row.get(0)?),
                name: row.get(2)?,
                active: row.get(3)?,
            },
        ))
    })?;
    for row in rows {
        let (category_id, value) = row?;
        if let Some((_, category)) = categories.iter_mut().find(|(id, _)| *id == category_id) {
            category.values.push(value);
        }
    }
    Ok(categories.into_iter().map(|(_, category)| category).collect())
}
