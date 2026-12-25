//! L4 `permissions`: authenticate the user, build the only `HumanActor`,
//! and check every command before its handler runs (D-88).
//!
//! In S01 and S02 there is one built-in local user and `authenticate` takes
//! no credential. Key slots arrive in S03; further users and role
//! enforcement in S08.

use std::sync::atomic::{AtomicU64, Ordering};

use aurion_l0_platform::vault_container::VaultKeep;

use aurion_l1_ledger::audit::{AuditActionSpec, HumanActor, SessionRef, UserId};
use aurion_l1_ledger::chart::{self, BookSpec};
use aurion_l1_ledger::posting::BookId;
use aurion_l1_ledger::{LedgerConnection, LedgerError};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::commands::{CommandError, CommandName};

mod roles;
mod users;
mod egress_settings;
mod vault;

pub use self::roles::{ActFacts, LockMove, authorize_act, proposer_may, roles_of};
pub use self::users::{
    UserInput, UserState, UserView, add_user, change_passphrase, passphrase_checked, disable_user, list_users,
    remove_key_slot, set_role, use_floor_kdf,
};
pub(crate) use self::vault::digest_of;
pub use self::egress_settings::{
    EgressPrecondition, LOCAL_MODEL, LaterFeatures, LocalModelSetting, later_feature_on, REGIMES, US_TAX_PREPARER, UsConsent,
    egress_precondition, local_model_setting, regime_set,
};
pub use self::vault::{SetupAnswers, VaultSettingChange, save_vault_setting, vault_setting};
pub(crate) use self::vault::{
    authenticate_vault, bind_owner, creation_actor, record, record_as, store_first_setup_answers,
    write_vault_setting,
};

/// The id of the one built-in local user of S01 and S02.
const BUILT_IN_USER: &str = "1";

/// A user's role. Roles are enforced from S08; the built-in user is Owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Role {
    /// May do everything a human may do.
    Owner,
    /// May review and close.
    Reviewer,
    /// May prepare and post.
    Preparer,
    /// May read.
    Viewer,
}

/// An authenticated user at work on one ledger connection. It is held in
/// the session table of `l4.commands` and never sent on the channel
/// (D-175, D-184).
#[derive(Debug)]
pub struct Session {
    session_id: String,
    connection: LedgerConnection,
    user_id: UserId,
    role: Role,
    actor: HumanActor,
    book_id: BookId,
    /// What stays of the open vault (path, ids and the vault lock); absent
    /// for the development file of S01 and S02.
    vault: Option<VaultKeep>,
    /// How the vault's last closing snapshot went, read when the vault was opened (S14).
    last_close: CloseSnapshotRecord,
}

/// How the last closing snapshot of a vault went, as the application data folder recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseSnapshotRecord {
    /// Nothing recorded: the vault was never closed on this machine, or the record is gone.
    NoRecord,
    /// The last close wrote its snapshot.
    Succeeded,
    /// The last close did not; the text says why.
    Failed(String),
}

impl Session {
    /// How the vault's last closing snapshot went (S14: the month-end checklist reports it).
    pub fn last_close(&self) -> &CloseSnapshotRecord {
        &self.last_close
    }

    pub(crate) fn set_last_close(&mut self, record: CloseSnapshotRecord) {
        self.last_close = record;
    }

    /// The session's id.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The user.
    pub fn user_id(&self) -> UserId {
        self.user_id
    }

    /// The user's role.
    pub fn role(&self) -> Role {
        self.role
    }

    /// The one book of the connection.
    pub fn book_id(&self) -> BookId {
        self.book_id
    }

    /// The user as the kernel's write functions take it.
    pub fn actor(&self) -> &HumanActor {
        &self.actor
    }

    /// The ledger connection, for reading.
    pub fn connection(&self) -> &LedgerConnection {
        &self.connection
    }

    /// The ledger connection and the actor together, for a write function
    /// that takes both.
    pub fn parts(&mut self) -> (&mut LedgerConnection, &HumanActor) {
        (&mut self.connection, &self.actor)
    }

    /// The open vault's keep, when the session works on a vault.
    pub fn vault(&self) -> Option<&VaultKeep> {
        self.vault.as_ref()
    }

    /// Takes the session apart for `close_vault`: the connection and the
    /// keep that holds the vault lock.
    pub(crate) fn into_parts(self) -> (LedgerConnection, Option<VaultKeep>) {
        (self.connection, self.vault)
    }

    /// The channel form of the session.
    pub fn view(&self) -> SessionView {
        SessionView {
            session_id: self.session_id.clone(),
            user_id: self.user_id,
            role: self.role,
            book_id: self.book_id,
        }
    }
}

/// The channel form of a [`Session`] (D-175, D-184).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionView {
    /// The session's id.
    pub session_id: String,
    /// The user.
    #[ts(type = "string")]
    pub user_id: UserId,
    /// The user's role.
    pub role: Role,
    /// The vault's one book.
    #[ts(type = "string")]
    pub book_id: BookId,
}

/// What `authorize` returns: the command it allowed, and for whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Authorization {
    /// The command.
    pub command: CommandName,
    /// The user.
    pub user_id: UserId,
    /// The user's role.
    pub role: Role,
}

/// The ids of the sessions of this process: `session-1`, `session-2`, ...
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

fn built_in_user() -> Result<UserId, LedgerError> {
    BUILT_IN_USER.parse()
}

/// The built-in user acting in the session named `session_id`. This is the
/// one construction site of `HumanActor` (D-45, D-150).
fn built_in_actor(session_id: &str) -> Result<HumanActor, LedgerError> {
    Ok(actor_of(built_in_user()?, session_id))
}

/// The user acting in the session named `session_id`, for the built-in user
/// of S01 and S02 and for the user a key slot authenticates from S03. The
/// one call of `HumanActor::from_session` in L4 (D-45, D-150).
fn actor_of(user_id: UserId, session_id: &str) -> HumanActor {
    HumanActor::from_session(user_id, SessionRef::new(session_id))
}

/// The audit codes and non-human actor kinds that L4 declares. The
/// composition root registers them through `l1.audit.register_actions` at
/// start-up (D-189). L4 writes no audit code of its own before S03.
pub fn audit_action_specs() -> Vec<AuditActionSpec> {
    [
        "VAULT_CREATED",
        "VAULT_OPENED",
        "VAULT_CLOSED",
        "BACKUP_MADE",
        "RESTORE_ACCEPTED",
        "SCHEMA_MIGRATED",
        "USER_CHANGED",
        "BLOBS_CLEANED",
        "AUDIT_EXPORTED",
        "AIR_GAP_CHANGED",
        "EGRESS_SENT",
        "EGRESS_REFUSED",
    ]
    .iter()
    .map(|code| AuditActionSpec::Action {
        code: (*code).to_owned(),
        declared_by: "aurion-l4-practice".to_owned(),
    })
    .collect()
}

/// Every audit code a layer below the composition root declares: the codes of L4
/// and of L2. The composition root registers them in one call at start-up (D-189).
pub fn registered_audit_action_specs() -> Vec<AuditActionSpec> {
    audit_action_specs()
        .into_iter()
        .chain(aurion_l2_subledger::audit_action_specs())
        .chain(aurion_l3_jurisdiction::audit_action_specs())
        .collect()
}

/// Creates the one entity and book of a new development file as the
/// built-in user, through `l1.chart.create_book`. The composition root
/// calls it once on a new file (S01 and S02); from S03 the `create_vault`
/// handler creates the book inside the creation act.
///
/// Errors: those of `l1.chart.create_book`.
pub fn create_development_book(
    ledger: &mut LedgerConnection,
    spec: &BookSpec,
) -> Result<BookId, LedgerError> {
    let actor = built_in_actor("book-creation")?;
    chart::create_book(ledger, spec, &actor)
}

/// `l4.permissions.authenticate`: in S01 and S02 it takes no credential and
/// returns the session of the built-in user. It reads the one book of the
/// connection and sets `Session.book_id` (D-184).
///
/// Errors: `NotFound` when the connection holds no book.
pub fn authenticate(ledger: LedgerConnection) -> Result<Session, CommandError> {
    let book = chart::book(&ledger)?;
    let session_id = format!("session-{}", NEXT_SESSION.fetch_add(1, Ordering::Relaxed));
    let actor = built_in_actor(&session_id)?;
    Ok(Session {
        session_id,
        connection: ledger,
        user_id: actor.user_id(),
        role: Role::Owner,
        actor,
        book_id: book.book_id,
        vault: None,
        last_close: CloseSnapshotRecord::NoRecord,
    })
}

/// `l4.permissions.authorize`: from S08 the command name is checked against the
/// least restrictive roles that name allows (§9), and a Disabled user is refused
/// (`UserDisabled`). A breach is `RedLine` and the handler never runs. The rows
/// that depend on the arguments are `authorize_act`.
pub fn authorize(session: &Session, command: CommandName) -> Result<Authorization, CommandError> {
    if users::state_of(session.connection().sqlite(), session.user_id()) == UserState::Disabled {
        return Err(CommandError::UserDisabled);
    }
    if !roles::permits(session, roles_of(command)) {
        return Err(CommandError::RedLine);
    }
    Ok(Authorization {
        command,
        user_id: session.user_id,
        role: session.role,
    })
}

#[cfg(test)]
mod tests;
