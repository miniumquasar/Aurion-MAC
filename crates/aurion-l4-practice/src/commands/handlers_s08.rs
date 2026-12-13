//! The handlers of the S08 commands (D-158): fiscal years, the ledger policy, the lock
//! date, the year-end close and reopen, statutory periods, management slices,
//! the reopening of a reconciliation and the users of the vault. Each takes the
//! book from the session, the date and the time from the clock, calls the kernel
//! function it is named after and does no arithmetic. The role checks are
//! `l4.permissions`: `authorize` by command name before the handler, `authorize_act`
//! here, after the facts are read and before any write (D-170).

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::period::{
    self, FiscalYearId, FiscalYearList, LedgerPolicy, LockChange, LockReceipt, ManagementSliceId,
    ManagementSliceSpec, ManagementSliceView, PolicySource, StatutoryPeriodFilter,
    StatutoryPeriodId, StatutoryPeriodSpec, StatutoryPeriodState, StatutoryPeriodView,
    StatutoryTransition, FiscalYearSpec,
};
use aurion_l1_ledger::period::YearEndClosePreview;
use aurion_l1_ledger::posting::{CommitReceipt, CurrentDate};
use aurion_l2_subledger::matching::{self, ReconciliationStatus};

use super::args::{
    AddUserArgs, ApplyLedgerPolicyArgs, BuildYearEndCloseArgs, ChangePassphraseArgs, CloseYearArgs,
    CreateFiscalYearArgs, DefineManagementSliceArgs, DefineStatutoryPeriodArgs, DisableUserArgs,
    LedgerPolicyArgs, ListFiscalYearsArgs, ListManagementSlicesArgs, ListStatutoryPeriodsArgs,
    ListUsersArgs, RemoveKeySlotArgs, ReopenReconciliationArgs, ReopenYearArgs, SetLockDateArgs,
    SetRoleArgs, TransitionStatutoryPeriodArgs,
};
use super::handlers::{READERS, add};
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::{self, ActFacts, LockMove, Role, Session, UserView};

const OWNER: &[Role] = &[Role::Owner];
const REVIEWER_OR_OWNER: &[Role] = &[Role::Owner, Role::Reviewer];

fn create_fiscal_year(
    session: &mut Session,
    arguments: CreateFiscalYearArgs,
    clock: &dyn Clock,
) -> Result<FiscalYearId, CommandError> {
    let utc = clock.now();
    let book_id = session.book_id();
    let (ledger, actor) = session.parts();
    Ok(period::create_fiscal_year(
        ledger,
        &FiscalYearSpec {
            book_id,
            start: arguments.start,
            end: arguments.end,
            adjustment_period: arguments.adjustment_period,
            long_year: arguments.long_year,
        },
        actor,
        utc,
    )?)
}

fn list_fiscal_years(
    session: &mut Session,
    _arguments: ListFiscalYearsArgs,
    _clock: &dyn Clock,
) -> Result<FiscalYearList, CommandError> {
    Ok(period::list_fiscal_years(
        session.connection(),
        session.book_id(),
    )?)
}

fn ledger_policy(
    session: &mut Session,
    arguments: LedgerPolicyArgs,
    clock: &dyn Clock,
) -> Result<LedgerPolicy, CommandError> {
    let date = arguments.date.unwrap_or(clock.today().0);
    Ok(period::ledger_policy(
        session.connection(),
        session.book_id(),
        date,
    )?)
}

fn apply_ledger_policy(
    session: &mut Session,
    arguments: ApplyLedgerPolicyArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    let utc = clock.now();
    let book_id = session.book_id();
    let (ledger, actor) = session.parts();
    Ok(period::apply_ledger_policy(
        ledger,
        book_id,
        &arguments.policy,
        &PolicySource::Default,
        actor,
        utc,
    )?)
}

fn set_lock_date(
    session: &mut Session,
    arguments: SetLockDateArgs,
    clock: &dyn Clock,
) -> Result<LockReceipt, CommandError> {
    let utc = clock.now();
    let book_id = session.book_id();
    // The direction of the move is read before any write (D-170).
    let current = period::list_fiscal_years(session.connection(), book_id)?.lock_date;
    let mut facts = ActFacts::of(CommandName::SetLockDate);
    let back = current.is_some_and(|lock| arguments.date < lock);
    facts.lock_move = Some(if back { LockMove::Back } else { LockMove::Forward });
    permissions::authorize_act(session, &facts)?;
    // Moving back opens a locked period: the person re-enters their own passphrase.
    let checked = match (back, arguments.passphrase.as_deref()) {
        (true, Some(passphrase)) => Some(permissions::passphrase_checked(session, passphrase)?),
        _ => None,
    };
    let change = LockChange {
        book_id,
        date: arguments.date,
        reason: arguments.reason,
    };
    let (ledger, actor) = session.parts();
    Ok(match &checked {
        Some(checked) => period::move_lock_date_back(ledger, &change, actor, utc, checked)?,
        None => period::set_lock_date(ledger, &change, actor, utc)?,
    })
}

fn build_year_end_close(
    session: &mut Session,
    arguments: BuildYearEndCloseArgs,
    _clock: &dyn Clock,
) -> Result<YearEndClosePreview, CommandError> {
    Ok(period::preview_year_end_close(
        session.connection(),
        arguments.fiscal_year_id,
        None,
    )?)
}

fn close_year(
    session: &mut Session,
    arguments: CloseYearArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let (today, utc) = (clock.today(), clock.now());
    let (ledger, actor) = session.parts();
    Ok(period::close_year(
        ledger,
        arguments.fiscal_year_id,
        None,
        actor,
        &arguments.idempotency_key,
        utc,
        CurrentDate(today.0),
    )?)
}

fn reopen_year(
    session: &mut Session,
    arguments: ReopenYearArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(period::reopen_year(
        ledger,
        arguments.fiscal_year_id,
        &arguments.reason,
        actor,
        &arguments.idempotency_key,
        utc,
    )?)
}

fn define_statutory_period(
    session: &mut Session,
    arguments: DefineStatutoryPeriodArgs,
    clock: &dyn Clock,
) -> Result<StatutoryPeriodId, CommandError> {
    let utc = clock.now();
    let book_id = session.book_id();
    let (ledger, actor) = session.parts();
    Ok(period::define_statutory_period(
        ledger,
        &StatutoryPeriodSpec {
            book_id,
            obligation: arguments.obligation,
            code: arguments.code,
            start: arguments.start,
            end: arguments.end,
        },
        actor,
        utc,
    )?)
}

fn list_statutory_periods(
    session: &mut Session,
    arguments: ListStatutoryPeriodsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<StatutoryPeriodView>, CommandError> {
    Ok(period::list_statutory_periods(
        session.connection(),
        &StatutoryPeriodFilter {
            book_id: session.book_id(),
            obligation: arguments.obligation,
            containing: arguments.containing,
            state: arguments.state,
        },
    )?)
}

fn transition_statutory_period(
    session: &mut Session,
    arguments: TransitionStatutoryPeriodArgs,
    clock: &dyn Clock,
) -> Result<StatutoryPeriodState, CommandError> {
    let utc = clock.now();
    let book_id = session.book_id();
    // The from state is read before any write (D-170).
    let from = period::list_statutory_periods(
        session.connection(),
        &StatutoryPeriodFilter {
            book_id,
            obligation: None,
            containing: None,
            state: None,
        },
    )?
    .into_iter()
    .find(|view| view.statutory_period_id == arguments.statutory_period_id)
    .map(|view| view.state);
    if let Some(from) = from {
        let mut facts = ActFacts::of(CommandName::TransitionStatutoryPeriod);
        facts.statutory_transition = Some((from, arguments.to));
        permissions::authorize_act(session, &facts)?;
    }
    if arguments.to == StatutoryPeriodState::Finalised {
        crate::engagement::hold_finalise(session, arguments.statutory_period_id)?;
        crate::registers::hold_risks(session, "tax_returns", clock.today().0)?;
    }
    let (ledger, actor) = session.parts();
    Ok(period::transition_statutory_period(
        ledger,
        &StatutoryTransition {
            statutory_period_id: arguments.statutory_period_id,
            to: arguments.to,
            reason: arguments.reason,
        },
        actor,
        utc,
    )?)
}

fn define_management_slice(
    session: &mut Session,
    arguments: DefineManagementSliceArgs,
    clock: &dyn Clock,
) -> Result<ManagementSliceId, CommandError> {
    let utc = clock.now();
    let book_id = session.book_id();
    let (ledger, actor) = session.parts();
    Ok(period::define_management_slice(
        ledger,
        &ManagementSliceSpec {
            book_id,
            name: arguments.name,
            start: arguments.start,
            end: arguments.end,
        },
        actor,
        utc,
    )?)
}

fn list_management_slices(
    session: &mut Session,
    _arguments: ListManagementSlicesArgs,
    _clock: &dyn Clock,
) -> Result<Vec<ManagementSliceView>, CommandError> {
    Ok(period::list_management_slices(
        session.connection(),
        session.book_id(),
    )?)
}

fn reopen_reconciliation(
    session: &mut Session,
    arguments: ReopenReconciliationArgs,
    clock: &dyn Clock,
) -> Result<ReconciliationStatus, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(matching::reopen_reconciliation(
        ledger,
        arguments.reconciliation_id,
        &arguments.reason,
        actor,
        utc,
    )?)
}

fn add_user(
    session: &mut Session,
    arguments: AddUserArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    permissions::add_user(
        session,
        &arguments.user,
        &arguments.owner_passphrase,
        clock.now(),
    )
}

fn list_users(
    session: &mut Session,
    _arguments: ListUsersArgs,
    _clock: &dyn Clock,
) -> Result<Vec<UserView>, CommandError> {
    permissions::list_users(session)
}

fn disable_user(
    session: &mut Session,
    arguments: DisableUserArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    permissions::disable_user(session, arguments.user_id, clock.now())
}

fn set_role(
    session: &mut Session,
    arguments: SetRoleArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    permissions::set_role(session, arguments.user_id, arguments.role, clock.now())
}

fn remove_key_slot(
    session: &mut Session,
    arguments: RemoveKeySlotArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    permissions::remove_key_slot(session, arguments.user_id, clock.now())
}

fn change_passphrase(
    session: &mut Session,
    arguments: ChangePassphraseArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    permissions::change_passphrase(session, &arguments.current, &arguments.new, clock.now())
}

/// Registers the S08 handlers. Every role set here is also the table of
/// `l4.permissions.roles_of`, which `authorize` applies.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::CreateFiscalYear, OWNER, create_fiscal_year)?;
    add(commands, CommandName::ListFiscalYears, READERS, list_fiscal_years)?;
    add(commands, CommandName::LedgerPolicy, READERS, ledger_policy)?;
    add(commands, CommandName::ApplyLedgerPolicy, OWNER, apply_ledger_policy)?;
    add(commands, CommandName::SetLockDate, REVIEWER_OR_OWNER, set_lock_date)?;
    add(commands, CommandName::BuildYearEndClose, READERS, build_year_end_close)?;
    add(commands, CommandName::CloseYear, REVIEWER_OR_OWNER, close_year)?;
    add(commands, CommandName::ReopenYear, OWNER, reopen_year)?;
    add(commands, CommandName::DefineStatutoryPeriod, OWNER, define_statutory_period)?;
    add(commands, CommandName::ListStatutoryPeriods, READERS, list_statutory_periods)?;
    add(
        commands,
        CommandName::TransitionStatutoryPeriod,
        REVIEWER_OR_OWNER,
        transition_statutory_period,
    )?;
    add(commands, CommandName::DefineManagementSlice, OWNER, define_management_slice)?;
    add(commands, CommandName::ListManagementSlices, READERS, list_management_slices)?;
    add(
        commands,
        CommandName::ReopenReconciliation,
        REVIEWER_OR_OWNER,
        reopen_reconciliation,
    )?;
    add(commands, CommandName::AddUser, OWNER, add_user)?;
    add(commands, CommandName::ListUsers, READERS, list_users)?;
    add(commands, CommandName::DisableUser, OWNER, disable_user)?;
    add(commands, CommandName::SetRole, OWNER, set_role)?;
    add(commands, CommandName::RemoveKeySlot, OWNER, remove_key_slot)?;
    add(commands, CommandName::ChangePassphrase, READERS, change_passphrase)?;
    Ok(())
}
