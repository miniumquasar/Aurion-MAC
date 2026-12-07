//! `l1.posting.with_unit`: the unit of work (D-98, S04).
//!
//! A unit opens one SQLite transaction, binds a SQLite authorizer to the
//! calling layer's table prefix and passes a [`UnitHandle`] to the body. Every
//! step of the body commits together or not at all. A write to another
//! layer's table prefix is refused by the authorizer and the unit returns
//! `UnitRefused` naming it (`ForeignTablePrefix`, INV-A05).
//!
//! A public write function of another layer that the body calls through the
//! handle (`commit`, `commit_reversal`, `append_audit`) re-binds the
//! authorizer to that layer for the duration of the call and restores the
//! caller's tag on return; code in the body itself is checked against the
//! unit's own tag.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::Connection;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

use super::{CommitReceipt, CommitRequest, ReversalRequest, commit_in, commit_reversal_in};
use crate::audit::{self, AuditEventDraft, AuditEventRef, HumanActor};
use crate::connection::Unit;
#[cfg(feature = "test-fixtures")]
use crate::fixtures::FaultPoint;
use crate::posting::IdempotencyKey;
use crate::{Blocker, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};

/// The layer a unit works for. The active tag selects the table prefix the
/// authorizer allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayerTag {
    /// L1 `l1_` tables.
    L1,
    /// L2 `l2_` tables.
    L2,
    /// L3 `l3_` tables.
    L3,
    /// L4 `l4_` tables.
    L4,
    /// L5 `l5_` tables.
    L5,
}

impl LayerTag {
    /// The table prefix of the layer.
    pub fn prefix(self) -> &'static str {
        match self {
            LayerTag::L1 => "l1_",
            LayerTag::L2 => "l2_",
            LayerTag::L3 => "l3_",
            LayerTag::L4 => "l4_",
            LayerTag::L5 => "l5_",
        }
    }

    fn code(self) -> u8 {
        match self {
            LayerTag::L1 => 1,
            LayerTag::L2 => 2,
            LayerTag::L3 => 3,
            LayerTag::L4 => 4,
            LayerTag::L5 => 5,
        }
    }
}

/// The prefix of the layer whose code is stored in the shared tag.
fn prefix_of(code: u8) -> &'static str {
    match code {
        1 => "l1_",
        2 => "l2_",
        3 => "l3_",
        4 => "l4_",
        _ => "l5_",
    }
}

/// The open transaction of one unit, the acting human and the unit's tag. It
/// is never serialised and never outlives the unit.
pub struct UnitHandle<'a, 'u> {
    unit: &'a mut Unit<'u>,
    actor: &'a HumanActor,
    tag: LayerTag,
    active: Arc<AtomicU8>,
    steps: u32,
}

impl UnitHandle<'_, '_> {
    /// The human the unit acts for.
    pub fn actor(&self) -> &HumanActor {
        self.actor
    }

    /// The layer the unit was opened for.
    pub fn tag(&self) -> LayerTag {
        self.tag
    }

    /// The connection, inside the open transaction. A write through it is
    /// checked against the table prefix of the unit's layer.
    pub fn sql(&self) -> &Connection {
        self.unit.connection
    }

    /// Marks the end of a step of the body. In test builds the fault point
    /// `unit.after_step(n)` fails here once, after step `n`.
    pub fn step_done(&mut self) -> Result<(), LedgerError> {
        self.steps += 1;
        #[cfg(feature = "test-fixtures")]
        self.unit
            .fault(FaultPoint::UnitAfterStep(self.steps))
            .map_err(|_| fault_refusal(format!("unit.after_step({})", self.steps)))?;
        Ok(())
    }

    /// Runs `call` with the authorizer bound to `tag`, then restores the
    /// caller's tag.
    fn as_layer<T>(&mut self, tag: LayerTag, call: impl FnOnce(&mut Unit<'_>) -> T) -> T {
        let before = self.active.swap(tag.code(), Ordering::SeqCst);
        let value = call(self.unit);
        self.active.store(before, Ordering::SeqCst);
        value
    }

    /// Runs `call` as the layer `tag`: while it runs, the authorizer admits the tables of `tag`
    /// and no others, then the caller's tag is restored (S36). A higher layer uses it to call a
    /// lower layer's `_in` function in the same unit, so one approval can post a document (L2
    /// tables) and move a proposal (L5 tables) together or not at all. Each side still writes
    /// only its own prefix (INV-A05).
    pub fn with_layer<T>(
        &mut self,
        tag: LayerTag,
        call: impl FnOnce(&mut UnitHandle<'_, '_>) -> T,
    ) -> T {
        let before = self.active.swap(tag.code(), Ordering::SeqCst);
        let value = call(self);
        self.active.store(before, Ordering::SeqCst);
        value
    }

    /// `l1.posting.commit` inside this unit: pipeline steps 5 to 7. It
    /// writes `l1_` rows whatever the unit's own layer.
    pub fn commit(
        &mut self,
        request: &CommitRequest,
        key: &IdempotencyKey,
        utc: UtcTimestamp,
    ) -> Result<CommitReceipt, LedgerError> {
        let actor = self.actor;
        self.as_layer(LayerTag::L1, |unit| {
            commit_in(unit, &request.intent, &request.provenance, actor, key, utc)
        })
    }

    /// `l1.posting.commit_reversal` inside this unit.
    pub fn commit_reversal(
        &mut self,
        request: &ReversalRequest,
        key: &IdempotencyKey,
        utc: UtcTimestamp,
    ) -> Result<CommitReceipt, LedgerError> {
        let actor = self.actor;
        self.as_layer(LayerTag::L1, |unit| {
            commit_reversal_in(unit, request, actor, key, utc)
        })
    }

    /// `l1.period.apply_ledger_policy` inside this unit (D-194): the pin-set
    /// unit of L3 applies a pack's policy with the pin. It writes `l1_` rows
    /// and a `POLICY_CHANGED` audit row, whatever the unit's own layer.
    ///
    /// Errors: `RelaxationRefused`, which rolls the whole unit back.
    pub fn apply_ledger_policy(
        &mut self,
        book: crate::posting::BookId,
        policy: &crate::period::LedgerPolicy,
        source: &crate::period::PolicySource,
        utc: UtcTimestamp,
    ) -> Result<crate::audit::MasterDataReceipt, LedgerError> {
        let actor = self.actor;
        self.as_layer(LayerTag::L1, |unit| {
            crate::period::apply_ledger_policy_in(unit, book, policy, source, actor, utc)
        })
    }

    /// `l1.journal.set_numbering_scheme` inside this unit: the one caller is
    /// `l3.rate_tables.pin_pack_set`, covered by its `PACK_PINNED` row.
    pub fn set_numbering_scheme(
        &mut self,
        book: crate::posting::BookId,
        scheme: crate::journal::NumberingScheme,
        valid_from: crate::Date,
    ) -> Result<(), LedgerError> {
        self.as_layer(LayerTag::L1, |unit| {
            crate::journal::set_numbering_scheme(unit.connection, book, scheme, valid_from)
        })
    }

    /// `l1.period.prepare_statutory_period` inside this unit (S11): the one caller is
    /// `l3.report_maps.prepare_return`. It moves an Open period to Prepared and writes
    /// `STATUTORY_PERIOD_CHANGED`, whatever the unit's own layer.
    ///
    /// Errors: `NotFound`; `TransitionNotAllowed` unless the period is Open.
    pub fn prepare_statutory_period(
        &mut self,
        statutory_period_id: crate::period::StatutoryPeriodId,
        utc: UtcTimestamp,
    ) -> Result<(), LedgerError> {
        let actor = self.actor;
        self.as_layer(LayerTag::L1, |unit| {
            crate::period::prepare_statutory_period_in(unit, statutory_period_id, actor, utc)
        })
    }

    /// `l1.audit.append` inside this unit, as the unit's human.
    pub fn append_audit(&mut self, draft: &AuditEventDraft) -> Result<AuditEventRef, LedgerError> {
        let actor = self.actor.actor_ref();
        self.as_layer(LayerTag::L1, |unit| {
            audit::append_in(unit.connection, unit.registry, draft, &actor)
        })
    }
}

impl LedgerRead for UnitHandle<'_, '_> {
    fn read_sql(&self) -> &Connection {
        self.sql()
    }
}

/// A fixture fault inside a unit is a refusal that names the fault point as the
/// blocker (INV-L17).
#[cfg(feature = "test-fixtures")]
fn fault_refusal(point: String) -> LedgerError {
    LedgerError::UnitRefused(vec![Blocker {
        object_ref: point,
        code: "FaultInjected".to_owned(),
    }])
}

/// The authorizer: a write to a table whose name does not begin with the
/// active layer's prefix is denied, and the table is remembered so that the
/// unit can name it. SQLite's own tables and every read are allowed.
fn authorize(
    context: AuthContext<'_>,
    active: &AtomicU8,
    refused: &Mutex<Vec<String>>,
) -> Authorization {
    let table = match context.action {
        AuthAction::Insert { table_name }
        | AuthAction::Delete { table_name }
        | AuthAction::Update { table_name, .. } => table_name,
        _ => return Authorization::Allow,
    };
    if table.starts_with("sqlite_") || table.starts_with(prefix_of(active.load(Ordering::SeqCst))) {
        return Authorization::Allow;
    }
    refused
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(table.to_owned());
    Authorization::Deny
}

/// `l1.posting.with_unit`: runs `body` in one SQLite transaction for the
/// human `actor` and the layer `tag`. The body's steps commit together or not
/// at all; an error from the body rolls everything back.
///
/// Errors: the body's error as it is; `UnitRefused` naming each table when
/// code in the body wrote to another layer's prefix (every blocker has the
/// code `ForeignTablePrefix`); in test builds the fault points
/// `unit.after_step(n)` and `unit.final`.
pub fn with_unit<T, E: From<LedgerError>>(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    tag: LayerTag,
    body: impl FnOnce(&mut UnitHandle<'_, '_>) -> Result<T, E>,
) -> Result<T, E> {
    let active = Arc::new(AtomicU8::new(tag.code()));
    let refused = Arc::new(Mutex::new(Vec::<String>::new()));
    {
        let (active, refused) = (Arc::clone(&active), Arc::clone(&refused));
        ledger
            .connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                authorize(context, &active, &refused)
            }))
            .map_err(LedgerError::from)?;
    }
    // An error of the body that is not an L1 error is carried out of the
    // transaction here, and the transaction is rolled back by a marker error.
    let mut carried: Option<E> = None;
    let outcome = ledger.unit(|unit| {
        let mut handle = UnitHandle {
            unit,
            actor,
            tag,
            active: Arc::clone(&active),
            steps: 0,
        };
        let value = match body(&mut handle) {
            Ok(value) => value,
            Err(error) => {
                carried = Some(error);
                return Err(LedgerError::ShapeInvalid);
            }
        };
        #[cfg(feature = "test-fixtures")]
        handle
            .unit
            .fault(FaultPoint::UnitFinal)
            .map_err(|_| fault_refusal("unit.final".to_owned()))?;
        Ok(value)
    });
    // The authorizer belongs to the unit only.
    let _ = ledger
        .connection
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    outcome.map_err(|error| {
        let tables = std::mem::take(&mut *refused.lock().unwrap_or_else(PoisonError::into_inner));
        if tables.is_empty() {
            carried.take().unwrap_or_else(|| E::from(error))
        } else {
            E::from(LedgerError::UnitRefused(
                tables
                    .into_iter()
                    .map(|table| Blocker {
                        object_ref: table,
                        code: LedgerError::ForeignTablePrefix.code().to_owned(),
                    })
                    .collect(),
            ))
        }
    })
}
