//! The handlers of the S01 commands that L4 owns.
//!
//! Each handler deserialises its argument struct from the payload, takes
//! the book from the session (D-184) and the date and time from the clock
//! (D-182), calls the kernel function the command is named after, and
//! writes the kernel's result as the outcome. A handler holds no accounting
//! state and does no arithmetic on money.

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::{self, Account};
use aurion_l1_ledger::journal::{
    self, ManualJournalDraftId, ManualJournalDraftView, ManualJournalInput,
};
use aurion_l1_ledger::posting::{
    self, CommitReceipt, DocumentDates, DocumentFilter, DocumentView, TrialBalance,
};
use serde::{Deserialize, Serialize};

use super::args::{
    ListAccountsArgs, ListDocumentsArgs, ListManualJournalDraftsArgs, PostManualJournalArgs,
    ReverseManualJournalArgs, SaveAccountArgs, SaveManualJournalDraftArgs, TrialBalanceArgs,
};
use super::{
    Clock, CommandError, CommandHandler, CommandName, CommandOutcome, CommandPayload, CommandSpec,
    Commands, FeatureTag,
};
use crate::permissions::{Role, Session};

/// Every role may read.
const READERS: &[Role] = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];

/// The roles that may write (enforced from S08).
const WRITERS: &[Role] = &[Role::Owner, Role::Reviewer, Role::Preparer];

/// A handler made of one function over the session, the handler's own
/// argument struct and the clock.
struct LedgerHandler<A, R> {
    run: fn(&mut Session, A, &dyn Clock) -> Result<R, CommandError>,
}

impl<A, R> CommandHandler for LedgerHandler<A, R>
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
        let result = (self.run)(session, arguments, clock)?;
        CommandOutcome::of(&result)
    }
}

fn save_account(
    session: &mut Session,
    arguments: SaveAccountArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(chart::save_account(ledger, &arguments.account, actor, utc)?)
}

fn list_accounts(
    session: &mut Session,
    arguments: ListAccountsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<Account>, CommandError> {
    Ok(chart::list_accounts(
        session.connection(),
        &arguments.filter,
    )?)
}

fn save_manual_journal_draft(
    session: &mut Session,
    arguments: SaveManualJournalDraftArgs,
    _clock: &dyn Clock,
) -> Result<ManualJournalDraftId, CommandError> {
    let input = ManualJournalInput {
        book_id: session.book_id(),
        dates: DocumentDates {
            date: arguments.date,
        },
        adjustment: arguments.adjustment,
        lines: arguments.lines,
        narrative: arguments.narrative,
    };
    let (ledger, actor) = session.parts();
    Ok(journal::save_manual_journal_draft(
        ledger,
        &input,
        arguments.draft_id,
        actor,
    )?)
}

fn list_manual_journal_drafts(
    session: &mut Session,
    _arguments: ListManualJournalDraftsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<ManualJournalDraftView>, CommandError> {
    Ok(journal::list_manual_journal_drafts(
        session.connection(),
        session.book_id(),
    )?)
}

fn post_manual_journal(
    session: &mut Session,
    arguments: PostManualJournalArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let (today, utc) = (clock.today(), clock.now());
    let (ledger, actor) = session.parts();
    Ok(journal::post_manual_journal_draft(
        ledger,
        arguments.draft_id,
        today,
        actor,
        &arguments.idempotency_key,
        utc,
    )?)
}

fn reverse_manual_journal(
    session: &mut Session,
    arguments: ReverseManualJournalArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(journal::reverse_manual_journal(
        ledger,
        arguments.document_id,
        arguments.date,
        actor,
        &arguments.idempotency_key,
        utc,
    )?)
}

fn trial_balance(
    session: &mut Session,
    arguments: TrialBalanceArgs,
    _clock: &dyn Clock,
) -> Result<TrialBalance, CommandError> {
    Ok(posting::trial_balance(
        session.connection(),
        session.book_id(),
        &arguments.selector,
    )?)
}

fn list_documents(
    session: &mut Session,
    arguments: ListDocumentsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<DocumentView>, CommandError> {
    let filter = DocumentFilter {
        book_id: session.book_id(),
        document_type: arguments.document_type,
        journal_code: arguments.journal_code,
        range: arguments.range,
    };
    Ok(posting::list_documents(session.connection(), &filter)?)
}

/// Registers one offline command that runs in a session.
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
        .register(spec, Box::new(LedgerHandler { run }))
        .map(|_| ())
}

/// Registers every S01 handler of L4. When one of the commands already has
/// a handler nothing is registered.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    const OWNED: [CommandName; 8] = [
        CommandName::SaveAccount,
        CommandName::ListAccounts,
        CommandName::SaveManualJournalDraft,
        CommandName::ListManualJournalDrafts,
        CommandName::PostManualJournal,
        CommandName::ReverseManualJournal,
        CommandName::TrialBalance,
        CommandName::ListDocuments,
    ];
    if OWNED.iter().any(|name| commands.is_registered(*name)) {
        return Err(CommandError::DuplicateCommand);
    }
    add(commands, CommandName::SaveAccount, WRITERS, save_account)?;
    add(commands, CommandName::ListAccounts, READERS, list_accounts)?;
    add(
        commands,
        CommandName::SaveManualJournalDraft,
        WRITERS,
        save_manual_journal_draft,
    )?;
    add(
        commands,
        CommandName::ListManualJournalDrafts,
        READERS,
        list_manual_journal_drafts,
    )?;
    add(
        commands,
        CommandName::PostManualJournal,
        WRITERS,
        post_manual_journal,
    )?;
    add(
        commands,
        CommandName::ReverseManualJournal,
        WRITERS,
        reverse_manual_journal,
    )?;
    add(commands, CommandName::TrialBalance, READERS, trial_balance)?;
    add(
        commands,
        CommandName::ListDocuments,
        READERS,
        list_documents,
    )
}
