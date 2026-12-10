//! L1 `audit`: the append-only, SHA-256-chained event log with a gapless
//! sequence (D-46), and the actor and audit types it owns.
//!
//! `hash` is SHA-256 over the canonical JSON of `seq`, `utc`, `actor`,
//! `action`, `object_ref`, `payload_digest` and `prev_hash`; the first row's
//! `prev_hash` is 64 zeros. The UTC time is an input (D-182): L1 reads no
//! clock. Chain order is authoritative, never the time.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::canonical::{Canonical, ObjectBuilder};
use crate::ids::opaque_id;
use crate::{LedgerConnection, LedgerError, UtcTimestamp};

#[cfg(any(test, feature = "test-fixtures"))]
pub mod testing;

opaque_id!(
    /// The id of a user, issued by `l4.permissions`. Opaque to L1.
    UserId
);

/// An opaque copy of a session id. L1 carries it and never interprets it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionRef(String);

impl SessionRef {
    /// A copy of a session id.
    pub fn new(session_id: impl Into<String>) -> Self {
        SessionRef(session_id.into())
    }

    /// The session id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Proof that a human user in a session is acting. Only a `HumanActor` can
/// commit (D-45, INV-L13). It has one constructor, which only
/// `l4.permissions` calls (D-150).
#[derive(Debug, PartialEq, Eq)]
pub struct HumanActor {
    user_id: UserId,
    session_ref: SessionRef,
}

impl HumanActor {
    /// The one constructor. `cargo xtask check-human-actor` fails on any
    /// call or import of it outside `l4.permissions` and this module.
    #[doc(hidden)]
    pub fn from_session(user_id: UserId, session_ref: SessionRef) -> HumanActor {
        HumanActor {
            user_id,
            session_ref,
        }
    }

    /// The acting user.
    pub fn user_id(&self) -> UserId {
        self.user_id
    }

    /// The session the user acts in.
    pub fn session_ref(&self) -> &SessionRef {
        &self.session_ref
    }

    /// The actor as an audit row names it.
    pub fn actor_ref(&self) -> ActorRef {
        ActorRef::Human(self.user_id)
    }
}

/// Who an audit row names: a human user, or a registered non-human kind
/// (`system`, `proposer_rule`, `proposer_model`, `proposer_strategy`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ActorRef {
    /// A human user.
    Human(UserId),
    /// A non-human actor kind.
    NonHuman(String),
}

/// The canonical JSON form of an [`ActorRef`] (D-147), also its serde form.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActorForm {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_id: Option<UserId>,
}

const HUMAN_KIND: &str = "human";

impl ActorRef {
    fn form(&self) -> ActorForm {
        match self {
            ActorRef::Human(user_id) => ActorForm {
                kind: HUMAN_KIND.to_owned(),
                user_id: Some(*user_id),
            },
            ActorRef::NonHuman(kind) => ActorForm {
                kind: kind.clone(),
                user_id: None,
            },
        }
    }

    fn from_form(form: ActorForm) -> Option<ActorRef> {
        match (form.kind.as_str(), form.user_id) {
            (HUMAN_KIND, Some(user_id)) => Some(ActorRef::Human(user_id)),
            (HUMAN_KIND, None) | (_, Some(_)) => None,
            (_, None) => Some(ActorRef::NonHuman(form.kind)),
        }
    }

    /// `{"kind":"human","user_id":"<id>"}` or `{"kind":"<kind>"}`.
    pub(crate) fn canonical(&self) -> Canonical {
        match self {
            ActorRef::Human(user_id) => ObjectBuilder::new()
                .text("kind", HUMAN_KIND)
                .text("user_id", user_id.to_string())
                .build(),
            ActorRef::NonHuman(kind) => ObjectBuilder::new().text("kind", kind.clone()).build(),
        }
    }

    /// Reads the stored canonical text back. Text in any other form names
    /// no actor.
    fn from_canonical_text(text: &str) -> Option<ActorRef> {
        let form: ActorForm = serde_json::from_str(text).ok()?;
        let actor = ActorRef::from_form(form)?;
        (actor.canonical().to_text() == text).then_some(actor)
    }
}

impl Serialize for ActorRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.form().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ActorRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let form = ActorForm::deserialize(deserializer)?;
        ActorRef::from_form(form).ok_or_else(|| serde::de::Error::custom("not an actor"))
    }
}

/// The closed audit vocabulary (05 section 6). A new action needs a
/// blueprint change.
const CLOSED_ACTIONS: &[&str] = &[
    "VAULT_CREATED",
    "VAULT_OPENED",
    "VAULT_CLOSED",
    "BACKUP_MADE",
    "RESTORE_ACCEPTED",
    "DOCUMENT_POSTED",
    "DOCUMENT_REVERSED",
    "ALLOCATION_MADE",
    "ALLOCATION_REMOVED",
    "IMPORT_COMMITTED",
    "MATCH_MADE",
    "MATCH_REMOVED",
    "RECONCILIATION_FINALISED",
    "RECONCILIATION_REOPENED",
    "LOCK_DATE_MOVED",
    "YEAR_CLOSED",
    "YEAR_REOPENED",
    "STATUTORY_PERIOD_CHANGED",
    "RETURN_PREPARED",
    "PACK_PINNED",
    "POLICY_CHANGED",
    "USER_CHANGED",
    "MASTER_DATA_CHANGED",
    "PROPOSAL_CREATED",
    "PROPOSAL_DECIDED",
    "BATCH_APPROVED",
    "BATCH_REVERSED",
    "EGRESS_REFUSED",
    "EGRESS_SENT",
    "AIR_GAP_CHANGED",
    "ATTACHMENT_LINKED",
    "BLOBS_CLEANED",
    "AUDIT_EXPORTED",
    "SCHEMA_MIGRATED",
];

/// The codes L1 owns (D-189). Every other code is declared by the layer
/// that writes it and registered at start-up.
const OWN_ACTIONS: &[&str] = &[
    "DOCUMENT_POSTED",
    "DOCUMENT_REVERSED",
    "LOCK_DATE_MOVED",
    "YEAR_CLOSED",
    "YEAR_REOPENED",
    "STATUTORY_PERIOD_CHANGED",
    "POLICY_CHANGED",
    "MASTER_DATA_CHANGED",
];

/// The non-human actor kinds a layer may register.
const ACTOR_KINDS: &[&str] = &[
    "system",
    "proposer_rule",
    "proposer_model",
    "proposer_strategy",
];

/// A validated audit code from the closed vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AuditAction(String);

impl AuditAction {
    /// `DOCUMENT_POSTED`, owned by L1.
    pub const DOCUMENT_POSTED: &'static str = "DOCUMENT_POSTED";
    /// `DOCUMENT_REVERSED`, owned by L1.
    pub const DOCUMENT_REVERSED: &'static str = "DOCUMENT_REVERSED";
    /// `MASTER_DATA_CHANGED`, owned by L1.
    pub const MASTER_DATA_CHANGED: &'static str = "MASTER_DATA_CHANGED";

    /// The action with this code; `UnknownAction` for a code outside the
    /// closed vocabulary.
    pub fn new(code: &str) -> Result<AuditAction, LedgerError> {
        if CLOSED_ACTIONS.contains(&code) {
            Ok(AuditAction(code.to_owned()))
        } else {
            Err(LedgerError::UnknownAction)
        }
    }

    /// The code.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for AuditAction {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for AuditAction {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        AuditAction::new(&code).map_err(|_| serde::de::Error::custom("not an audit action"))
    }
}

/// One declaration of a higher layer: an audit code it writes, or a
/// non-human actor kind it acts as, with the declaring crate's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditActionSpec {
    /// An audit code.
    Action {
        /// The code, from the closed vocabulary.
        code: String,
        /// The crate that declares it.
        declared_by: String,
    },
    /// A non-human actor kind.
    ActorKind {
        /// The kind.
        kind: String,
        /// The crate that declares it.
        declared_by: String,
    },
}

/// The audit codes and actor kinds registered on one connection.
#[derive(Debug, Default)]
pub struct ActionRegistry {
    actions: BTreeMap<String, String>,
    actor_kinds: BTreeMap<String, String>,
}

impl ActionRegistry {
    fn accepts_action(&self, action: &AuditAction) -> bool {
        OWN_ACTIONS.contains(&action.as_str()) || self.actions.contains_key(action.as_str())
    }

    fn accepts_actor(&self, actor: &ActorRef) -> bool {
        match actor {
            ActorRef::Human(_) => true,
            ActorRef::NonHuman(kind) => self.actor_kinds.contains_key(kind),
        }
    }
}

/// An audit row to be appended. The UTC time is injected by the L4 handler
/// from its clock (D-182).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEventDraft {
    /// The action.
    pub action: AuditAction,
    /// The object, as `<kind>:<id>` with the snake_case record kind.
    pub object_ref: String,
    /// SHA-256 of the canonical JSON of the record concerned, lowercase hex.
    pub payload_digest: String,
    /// The injected UTC time.
    pub utc: UtcTimestamp,
}

/// Where an appended row sits in the chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEventRef {
    /// The row's sequence number.
    pub seq: i64,
    /// The row's own hash.
    pub hash: String,
}

/// One row of the audit chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    /// The gapless sequence number, from 1.
    pub seq: i64,
    /// The injected UTC time.
    pub utc: UtcTimestamp,
    /// Who acted.
    pub actor: ActorRef,
    /// The action.
    pub action: AuditAction,
    /// The object, as `<kind>:<id>`.
    pub object_ref: String,
    /// The digest of the record concerned.
    pub payload_digest: String,
    /// The hash of the row before this one; 64 zeros for the first row.
    pub prev_hash: String,
    /// The row's own hash.
    pub hash: String,
}

/// Which rows `list_events` returns: every row when both fields are absent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditFilter {
    /// Only rows with one of these actions.
    pub actions: Option<Vec<AuditAction>>,
    /// Only rows about this object.
    pub object_ref: Option<String>,
}

/// A run of the chain: from `from_seq` to `to_seq`, both included; to the
/// tail when `to_seq` is absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditRange {
    /// The first sequence number of the run.
    pub from_seq: i64,
    /// The last sequence number of the run.
    pub to_seq: Option<i64>,
}

impl AuditRange {
    /// The whole chain.
    pub const ALL: AuditRange = AuditRange {
        from_seq: 1,
        to_seq: None,
    };
}

/// The result of verifying a run of the chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainVerification {
    /// Whether every row of the run verifies.
    pub ok: bool,
    /// The first sequence number that does not verify or is missing.
    pub first_bad_seq: Option<i64>,
    /// The hash of the last row that verifies; 64 zeros when there is none.
    pub tail_hash: String,
}

/// What a master-data save returns (D-102).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MasterDataReceipt {
    /// The record saved, as `<kind>:<id>`.
    pub object_ref: String,
    /// The version the save created, from 1.
    pub version: i64,
    /// The digest of the version before it; absent for version 1.
    pub before_digest: Option<String>,
    /// The digest of the version the save created.
    pub after_digest: String,
    /// The sequence number of the save's audit row.
    pub audit_seq: i64,
}

/// The `prev_hash` of the first row.
pub(crate) const ZERO_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// Whether `text` is 64 lowercase hex digits.
fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The hash of a row: SHA-256 over the canonical JSON of its seven fields.
fn event_hash(
    seq: i64,
    utc: UtcTimestamp,
    actor: &ActorRef,
    action: &str,
    object_ref: &str,
    payload_digest: &str,
    prev_hash: &str,
) -> String {
    ObjectBuilder::new()
        .integer("seq", seq)
        .text("utc", utc.to_string())
        .set("actor", actor.canonical())
        .text("action", action)
        .text("object_ref", object_ref)
        .text("payload_digest", payload_digest)
        .text("prev_hash", prev_hash)
        .build()
        .digest()
}

/// A stored row, as text. A row that cannot be read back as an event does
/// not verify.
struct StoredRow {
    seq: i64,
    utc: String,
    actor: String,
    action: String,
    object_ref: String,
    payload_digest: String,
    prev_hash: String,
    hash: String,
}

const ROW_COLUMNS: &str = "seq, utc, actor, action, object_ref, payload_digest, prev_hash, hash";

impl StoredRow {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredRow> {
        Ok(StoredRow {
            seq: row.get(0)?,
            utc: row.get(1)?,
            actor: row.get(2)?,
            action: row.get(3)?,
            object_ref: row.get(4)?,
            payload_digest: row.get(5)?,
            prev_hash: row.get(6)?,
            hash: row.get(7)?,
        })
    }

    /// The row as an event, when every field has its canonical form and the
    /// stored hash is the hash of the fields.
    fn verified(&self) -> Option<AuditEvent> {
        let utc: UtcTimestamp = self.utc.parse().ok()?;
        let actor = ActorRef::from_canonical_text(&self.actor)?;
        let action = AuditAction::new(&self.action).ok()?;
        let hash = event_hash(
            self.seq,
            utc,
            &actor,
            &self.action,
            &self.object_ref,
            &self.payload_digest,
            &self.prev_hash,
        );
        (hash == self.hash).then(|| AuditEvent {
            seq: self.seq,
            utc,
            actor,
            action,
            object_ref: self.object_ref.clone(),
            payload_digest: self.payload_digest.clone(),
            prev_hash: self.prev_hash.clone(),
            hash: self.hash.clone(),
        })
    }
}

/// `l1.audit.register_actions`: records the audit codes and non-human actor
/// kinds that a higher layer declares. The composition root calls it at
/// start-up. All of `specs` is recorded or none of it.
///
/// Errors: `UnknownAction` for a code outside the closed vocabulary or a
/// kind outside the actor-kind list; `DuplicateAction` for a code that L1
/// owns, or a code or kind that is already registered or repeated.
pub fn register_actions(
    ledger: &mut LedgerConnection,
    specs: &[AuditActionSpec],
) -> Result<(), LedgerError> {
    let mut actions = ledger.registry.actions.clone();
    let mut actor_kinds = ledger.registry.actor_kinds.clone();
    for spec in specs {
        match spec {
            AuditActionSpec::Action { code, declared_by } => {
                AuditAction::new(code)?;
                if OWN_ACTIONS.contains(&code.as_str())
                    || actions.insert(code.clone(), declared_by.clone()).is_some()
                {
                    return Err(LedgerError::DuplicateAction);
                }
            }
            AuditActionSpec::ActorKind { kind, declared_by } => {
                if !ACTOR_KINDS.contains(&kind.as_str()) {
                    return Err(LedgerError::UnknownAction);
                }
                if actor_kinds
                    .insert(kind.clone(), declared_by.clone())
                    .is_some()
                {
                    return Err(LedgerError::DuplicateAction);
                }
            }
        }
    }
    ledger.registry.actions = actions;
    ledger.registry.actor_kinds = actor_kinds;
    Ok(())
}

/// `l1.audit.append`: appends one row to the chain, in a transaction of its
/// own.
///
/// Errors: `UnknownAction` for a code or non-human kind that is neither
/// L1's own nor registered; `ShapeInvalid` for an empty object or a payload
/// digest that is not 64 lowercase hex digits; `ChainBroken` when the tail
/// row does not verify. Nothing is written on an error.
pub fn append(
    ledger: &mut LedgerConnection,
    draft: &AuditEventDraft,
    actor: &ActorRef,
) -> Result<AuditEventRef, LedgerError> {
    let transaction = ledger.connection.transaction()?;
    let appended = append_in(&transaction, &ledger.registry, draft, actor)?;
    transaction.commit()?;
    Ok(appended)
}

/// Appends one row inside the caller's transaction.
pub(crate) fn append_in(
    connection: &Connection,
    registry: &ActionRegistry,
    draft: &AuditEventDraft,
    actor: &ActorRef,
) -> Result<AuditEventRef, LedgerError> {
    if !registry.accepts_action(&draft.action) || !registry.accepts_actor(actor) {
        return Err(LedgerError::UnknownAction);
    }
    if draft.object_ref.is_empty() || !is_digest(&draft.payload_digest) {
        return Err(LedgerError::ShapeInvalid);
    }

    let tail = connection
        .query_row(
            &format!("SELECT {ROW_COLUMNS} FROM l1_audit_event ORDER BY seq DESC LIMIT 1"),
            [],
            StoredRow::read,
        )
        .optional()?;
    let (seq, prev_hash) = match tail {
        None => (1, ZERO_HASH.to_owned()),
        Some(row) => {
            let event = row.verified().ok_or(LedgerError::ChainBroken)?;
            let next = event.seq.checked_add(1).ok_or(LedgerError::ChainBroken)?;
            (next, event.hash)
        }
    };

    let hash = event_hash(
        seq,
        draft.utc,
        actor,
        draft.action.as_str(),
        &draft.object_ref,
        &draft.payload_digest,
        &prev_hash,
    );
    connection.execute(
        "INSERT INTO l1_audit_event \
         (seq, utc, actor, action, object_ref, payload_digest, prev_hash, hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![
            seq,
            draft.utc.to_string(),
            actor.canonical().to_text(),
            draft.action.as_str(),
            draft.object_ref,
            draft.payload_digest,
            prev_hash,
            hash,
        ],
    )?;
    Ok(AuditEventRef { seq, hash })
}

/// `l1.audit.list_events`: the rows that match `filter`, in chain order.
///
/// A stored row that cannot be read back as an event is `ChainBroken`.
pub fn list_events(
    ledger: &LedgerConnection,
    filter: &AuditFilter,
) -> Result<Vec<AuditEvent>, LedgerError> {
    let mut sql = format!("SELECT {ROW_COLUMNS} FROM l1_audit_event WHERE 1 = 1");
    let mut values: Vec<String> = Vec::new();
    if let Some(actions) = &filter.actions {
        if actions.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; actions.len()].join(", ");
        sql.push_str(&format!(" AND action IN ({marks})"));
        values.extend(actions.iter().map(|action| action.as_str().to_owned()));
    }
    if let Some(object_ref) = &filter.object_ref {
        sql.push_str(" AND object_ref = ?");
        values.push(object_ref.clone());
    }
    sql.push_str(" ORDER BY seq");

    let mut statement = ledger.connection.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(values.iter()), StoredRow::read)?;
    let mut events = Vec::new();
    for row in rows {
        events.push(row?.verified().ok_or(LedgerError::ChainBroken)?);
    }
    Ok(events)
}

/// Which rows `list_page` returns: every bound that is absent is not applied.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditPageQuery {
    /// Only rows at or after this time.
    pub from_utc: Option<UtcTimestamp>,
    /// Only rows at or before this time.
    pub to_utc: Option<UtcTimestamp>,
    /// Only rows with this action code.
    pub action: Option<String>,
    /// Only rows by this actor.
    pub actor: Option<ActorRef>,
    /// Only rows before this sequence number.
    pub before_seq: Option<i64>,
    /// At most this many rows.
    pub limit: u32,
}

/// `l1.audit.list_page`: the rows that match `query`, newest first, at most `query.limit`.
///
/// A stored row that cannot be read back as an event is `ChainBroken`.
pub fn list_page(
    ledger: &LedgerConnection,
    query: &AuditPageQuery,
) -> Result<Vec<AuditEvent>, LedgerError> {
    let mut statement = ledger.connection.prepare(&format!(
        "SELECT {ROW_COLUMNS} FROM l1_audit_event \
         WHERE (?1 IS NULL OR utc >= ?1) AND (?2 IS NULL OR utc <= ?2) \
         AND (?3 IS NULL OR action = ?3) AND (?4 IS NULL OR actor = ?4) \
         AND (?5 IS NULL OR seq < ?5) ORDER BY seq DESC LIMIT ?6"
    ))?;
    let rows = statement.query_map(
        rusqlite::params![
            query.from_utc.map(|utc| utc.to_string()),
            query.to_utc.map(|utc| utc.to_string()),
            query.action,
            query.actor.as_ref().map(|actor| actor.canonical().to_text()),
            query.before_seq,
            query.limit,
        ],
        StoredRow::read,
    )?;
    let mut events = Vec::new();
    for row in rows {
        events.push(row?.verified().ok_or(LedgerError::ChainBroken)?);
    }
    Ok(events)
}

/// `l1.audit.facets`: the distinct action codes and the distinct actors of the chain, each in
/// stored text order. A stored actor that cannot be read back is `ChainBroken`.
pub fn facets(ledger: &LedgerConnection) -> Result<(Vec<String>, Vec<ActorRef>), LedgerError> {
    let texts = |sql: &str| -> Result<Vec<String>, LedgerError> {
        let mut statement = ledger.connection.prepare(sql)?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    };
    let actions = texts("SELECT DISTINCT action FROM l1_audit_event ORDER BY action")?;
    let actors = texts("SELECT DISTINCT actor FROM l1_audit_event ORDER BY actor")?
        .iter()
        .map(|text| ActorRef::from_canonical_text(text).ok_or(LedgerError::ChainBroken))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((actions, actors))
}

/// `l1.audit.verify_chain`: recomputes a run of the chain. A row fails when
/// its sequence number is not the one after the row before it, when its
/// `prev_hash` is not that row's hash, or when its own hash is not the hash
/// of its fields. The result names the first such sequence number.
pub fn verify_chain(
    ledger: &LedgerConnection,
    range: &AuditRange,
) -> Result<ChainVerification, LedgerError> {
    let from_seq = range.from_seq.max(1);
    let connection = &ledger.connection;

    // What the first row of the run must chain to.
    let mut expected_prev = if from_seq == 1 {
        Some(ZERO_HASH.to_owned())
    } else {
        connection
            .query_row(
                "SELECT hash FROM l1_audit_event WHERE seq = ?1",
                [from_seq - 1],
                |row| row.get::<_, String>(0),
            )
            .optional()?
    };
    let mut tail_hash = ZERO_HASH.to_owned();
    let mut expected_seq = from_seq;

    let mut statement = connection.prepare(&format!(
        "SELECT {ROW_COLUMNS} FROM l1_audit_event \
         WHERE seq >= ?1 AND (?2 IS NULL OR seq <= ?2) ORDER BY seq"
    ))?;
    let rows = statement.query_map(rusqlite::params![from_seq, range.to_seq], StoredRow::read)?;
    for row in rows {
        let row = row?;
        let broken = |seq: i64, tail_hash: &str| ChainVerification {
            ok: false,
            first_bad_seq: Some(seq),
            tail_hash: tail_hash.to_owned(),
        };
        if row.seq != expected_seq {
            return Ok(broken(expected_seq, &tail_hash));
        }
        let chained = expected_prev.as_deref() == Some(row.prev_hash.as_str());
        let Some(event) = row.verified().filter(|_| chained) else {
            return Ok(broken(row.seq, &tail_hash));
        };
        tail_hash = event.hash.clone();
        expected_prev = Some(event.hash);
        expected_seq = match row.seq.checked_add(1) {
            Some(next) => next,
            None => break,
        };
    }
    Ok(ChainVerification {
        ok: true,
        first_bad_seq: None,
        tail_hash,
    })
}

mod reason;
pub use self::reason::Reason;

mod trail;
pub use self::trail::{
    AuditTrailExport, AuditTrailHeader, TRAIL_FORMAT, TrailProblem, TrailVerification,
    detached_sha256, export_trail, verify_events, verify_trail_text,
};

#[cfg(test)]
mod tests;
