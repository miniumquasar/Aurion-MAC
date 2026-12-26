//! The commands `build_checklist` and `close_month`. L5 registers them on the L4 registry
//! itself (D-149): their argument and result structs live here.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::period::{self, LockChange};
use aurion_l4_practice::commands::{
    Clock, CommandError, CommandHandler, CommandName, CommandOutcome, CommandPayload, CommandSpec,
    Commands, FeatureTag, close_facts,
};
use aurion_l4_practice::permissions::{CloseSnapshotRecord, Role, Session};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    Checklist, CloseError, CloseInputs, CloseMonth, PackRule, SnapshotStatus, build_checklist,
};

/// `build_checklist`: the month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BuildChecklistArgs {
    /// The month to check.
    pub month: CloseMonth,
}

/// `close_month`: the month, and the digest of the checklist the reviewer saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CloseMonthArgs {
    /// The month to close.
    pub month: CloseMonth,
    /// The digest of the checklist as it was shown.
    pub digest: String,
}

/// What `close_month` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MonthClosedView {
    /// The month.
    pub month: CloseMonth,
    /// The lock date now.
    #[ts(type = "string")]
    pub lock_date: Date,
    /// Whether this close moved the lock date; false when it was already at or after the month
    /// end.
    pub moved: bool,
    /// The digest the close was made on.
    pub digest: String,
}

fn closed(error: CloseError) -> CommandError {
    match error {
        CloseError::Ledger(error) => CommandError::Ledger(error),
        CloseError::Document(error) => CommandError::Other(error.code().to_owned()),
    }
}

/// The inputs of a checklist: the clock, and what L4 knows of this vault.
///
/// # Errors
/// The error of reading the close facts.
pub fn inputs_of(session: &Session, clock: &dyn Clock) -> Result<CloseInputs, CommandError> {
    let facts = close_facts(session)?;
    Ok(CloseInputs {
        now: clock.now(),
        backup_max_age_days: facts.backup_max_age_days,
        snapshot: match facts.last_close {
            CloseSnapshotRecord::NoRecord => SnapshotStatus::NoRecord,
            CloseSnapshotRecord::Succeeded => SnapshotStatus::Succeeded,
            CloseSnapshotRecord::Failed(why) => SnapshotStatus::Failed(why),
        },
        rules: facts
            .rules
            .into_iter()
            .map(|rule| PackRule {
                item_id: rule.item_id,
                kind: rule.kind,
                label_key: rule.label_key,
                params: rule.params,
            })
            .collect(),
        configuration: facts.configuration,
    })
}

pub(super) fn build(
    session: &mut Session,
    arguments: BuildChecklistArgs,
    clock: &dyn Clock,
) -> Result<Checklist, CommandError> {
    let inputs = inputs_of(session, clock)?;
    build_checklist(session.connection(), arguments.month, &inputs).map_err(closed)
}

/// `l5.close.close_month`: builds the checklist again, refuses with `ChecklistNotClear` while an
/// item fails and with `ChecklistChanged` when its digest is not the one the reviewer saw (nothing
/// is written in either case), then moves the lock date to the month end. A lock date already at
/// or after the month end stays where it is.
pub(super) fn close(
    session: &mut Session,
    arguments: CloseMonthArgs,
    clock: &dyn Clock,
) -> Result<MonthClosedView, CommandError> {
    let inputs = inputs_of(session, clock)?;
    let checklist =
        build_checklist(session.connection(), arguments.month, &inputs).map_err(closed)?;
    if !checklist.is_clear() {
        return Err(CommandError::Vault {
            code: "ChecklistNotClear".to_owned(),
            detail: checklist.failing().join(","),
        });
    }
    if checklist.digest != arguments.digest {
        return Err(CommandError::Vault {
            code: "ChecklistChanged".to_owned(),
            detail: checklist.digest,
        });
    }
    let end = arguments.month.last_day();
    let book_id = session.book_id();
    let current = period::list_fiscal_years(session.connection(), book_id)?.lock_date;
    let utc = clock.now();
    let (lock_date, moved) = match current {
        Some(lock) if lock >= end => (lock, false),
        _ => {
            let (ledger, actor) = session.parts();
            let receipt = period::set_lock_date(
                ledger,
                &LockChange {
                    book_id,
                    date: end,
                    reason: None,
                },
                actor,
                utc,
            )?;
            (receipt.new, true)
        }
    };
    Ok(MonthClosedView {
        month: arguments.month,
        lock_date,
        moved,
        digest: checklist.digest,
    })
}

struct Handler<A, R> {
    run: fn(&mut Session, A, &dyn Clock) -> Result<R, CommandError>,
}

impl<A, R> CommandHandler for Handler<A, R>
where
    A: for<'de> Deserialize<'de>,
    R: Serialize,
{
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &CommandPayload,
        clock: &dyn Clock,
    ) -> Result<CommandOutcome, CommandError> {
        let session = session.ok_or(CommandError::NoSession)?;
        let arguments: A = payload.read()?;
        CommandOutcome::of(&(self.run)(session, arguments, clock)?)
    }
}

fn add<A, R>(
    commands: &mut Commands,
    name: CommandName,
    roles: &'static [Role],
    run: fn(&mut Session, A, &dyn Clock) -> Result<R, CommandError>,
) -> Result<(), CommandError>
where
    A: for<'de> Deserialize<'de> + 'static,
    R: Serialize + 'static,
{
    let spec = CommandSpec {
        name,
        roles,
        feature_tag: FeatureTag::OfflineOk,
        pre_session: false,
    };
    commands
        .register(spec, Box::new(Handler { run }))
        .map(|_| ())
}

/// Registers `build_checklist` and `close_month` on the L4 registry. The composition root calls it
/// once, after `register_ledger_commands`.
pub fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::BuildChecklist,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        build,
    )?;
    add(
        commands,
        CommandName::CloseMonth,
        &[Role::Owner, Role::Reviewer],
        close,
    )
}
