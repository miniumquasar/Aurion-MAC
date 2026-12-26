//! L1 ledger kernel: `chart`, `journal`, `posting` and `audit` (S01).
//!
//! The public functions are the `l1.chart.*`, `l1.journal.*`,
//! `l1.posting.*` and `l1.audit.*` contract of the blueprint. Each takes the
//! [`LedgerConnection`] it works on; L1 never opens a file and reads no
//! clock. Before the unit of work of S04, every write function is a unit by
//! itself: it runs in one SQLite transaction and writes all of its rows or
//! none.
//!
//! Only a [`audit::HumanActor`] can commit (INV-L13). A non-human actor
//! value does not compile in its place:
//!
//! ```compile_fail
//! use aurion_l1_ledger::audit::ActorRef;
//! use aurion_l1_ledger::posting::{CommitRequest, IdempotencyKey, commit};
//! use aurion_l1_ledger::{LedgerConnection, UtcTimestamp};
//! fn post(ledger: &mut LedgerConnection, request: CommitRequest, key: &IdempotencyKey, utc: UtcTimestamp) {
//!     let system = ActorRef::NonHuman("system".to_owned());
//!     let _ = commit(ledger, request, &system, key, utc);
//! }
//! ```
//!
//! ```compile_fail
//! use aurion_l1_ledger::audit::ActorRef;
//! use aurion_l1_ledger::posting::{CommitRequest, IdempotencyKey, commit};
//! use aurion_l1_ledger::{LedgerConnection, UtcTimestamp};
//! fn post(ledger: &mut LedgerConnection, request: CommitRequest, key: &IdempotencyKey, utc: UtcTimestamp) {
//!     let proposer = ActorRef::NonHuman("proposer_rule".to_owned());
//!     let _ = commit(ledger, request, &proposer, key, utc);
//! }
//! ```
//!
//! ```compile_fail
//! use aurion_l1_ledger::audit::ActorRef;
//! use aurion_l1_ledger::posting::{CommitRequest, IdempotencyKey, commit};
//! use aurion_l1_ledger::{LedgerConnection, UtcTimestamp};
//! fn post(ledger: &mut LedgerConnection, request: CommitRequest, key: &IdempotencyKey, utc: UtcTimestamp) {
//!     let proposer = ActorRef::NonHuman("proposer_model".to_owned());
//!     let _ = commit(ledger, request, &proposer, key, utc);
//! }
//! ```
//!
//! ```compile_fail
//! use aurion_l1_ledger::audit::ActorRef;
//! use aurion_l1_ledger::posting::{CommitRequest, IdempotencyKey, commit};
//! use aurion_l1_ledger::{LedgerConnection, UtcTimestamp};
//! fn post(ledger: &mut LedgerConnection, request: CommitRequest, key: &IdempotencyKey, utc: UtcTimestamp) {
//!     let proposer = ActorRef::NonHuman("proposer_strategy".to_owned());
//!     let _ = commit(ledger, request, &proposer, key, utc);
//! }
//! ```
//!
//! With a `HumanActor` the same call compiles:
//!
//! ```
//! use aurion_l1_ledger::audit::HumanActor;
//! use aurion_l1_ledger::posting::{CommitRequest, IdempotencyKey, commit};
//! use aurion_l1_ledger::{LedgerConnection, UtcTimestamp};
//! fn post(ledger: &mut LedgerConnection, request: CommitRequest, actor: &HumanActor, key: &IdempotencyKey, utc: UtcTimestamp) {
//!     let _ = commit(ledger, request, actor, key, utc);
//! }
//! ```
//!
//! And a `HumanActor` cannot be written as a struct literal outside its
//! defining module:
//!
//! ```compile_fail
//! use aurion_l1_ledger::audit::{HumanActor, SessionRef, UserId};
//! fn forge(user_id: UserId, session_ref: SessionRef) -> HumanActor {
//!     HumanActor { user_id, session_ref }
//! }
//! ```
#![forbid(unsafe_code)]

pub mod audit;
pub mod books;
pub mod chart;
pub mod fx;
pub mod group;
pub mod journal;
pub mod period;
pub mod posting;

mod canonical;
mod connection;
mod dates;
mod error;
#[cfg(feature = "test-fixtures")]
pub mod fixtures;
mod ids;
#[cfg(test)]
mod testing;

pub use crate::connection::{
    LedgerConnection, LedgerRead, MIGRATIONS, Migration, OuterUnit, Recogniser, migration_units,
};
pub use crate::dates::{Date, UtcTimestamp};
pub use crate::error::{Blocker, LedgerError};
