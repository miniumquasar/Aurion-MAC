//! The handlers of the S01 and S02 commands that L4 owns.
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
    self, CommitReceipt, DocumentDates, DocumentFilter, DocumentView, DrillResult, Statement,
    TrialBalance,
};
use serde::{Deserialize, Serialize};

use aurion_l1_ledger::posting::ProvenanceFacts;
use aurion_l2_subledger::documents::{
    self, ContactView, DocumentPreview, TaxCodeView,
};
use aurion_l2_subledger::ids::{DraftId, MatchId};
use aurion_l2_subledger::matching::{
    self, ImportBatchResult, MatchCandidate, MatchWindow, ReconciliationStatus, StatementLineView,
};
use aurion_l2_subledger::open_items::{
    self, AgedBuckets, AgedList, AgedListQuery, AllocationReceipt, OpenItem,
};

use super::cartridge_tax::{determiner_for, determiner_with_calendar};
use super::args::{
    AgedListArgs, AllocateArgs, CodeStatementLineArgs, ConfirmMatchArgs, FinaliseReconciliationArgs,
    FindCandidatesArgs, ImportBankCsvArgs, ListReconciliationsArgs, ListStatementLinesArgs,
    SaveReconciliationArgs, UnmatchArgs, BalanceSheetArgs, DrillDownArgs, ListAccountsArgs,
    ListContactsArgs, ListDocumentsArgs, ListManualJournalDraftsArgs, ListOpenItemsArgs,
    ListTaxCodesArgs, PostDocumentArgs, PostManualJournalArgs, PreviewDocumentArgs,
    ProfitAndLossArgs, ReverseDocumentArgs, ReverseManualJournalArgs, SaveAccountArgs,
    SaveContactArgs, SaveDocumentDraftArgs, SaveManualJournalDraftArgs, SaveTaxCodeArgs,
    TrialBalanceArgs, UnallocateArgs, CashExitReceipt, ExitCashSchemeArgs,
};
use super::{
    Clock, CommandError, CommandHandler, CommandName, CommandOutcome, CommandPayload, CommandSpec,
    Commands, FeatureTag,
};
use crate::permissions::{self, ActFacts, Role, Session};

/// Every role may read.
pub(super) const READERS: &[Role] = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];

/// The roles that may write (enforced from S08).
pub(super) const WRITERS: &[Role] = &[Role::Owner, Role::Reviewer, Role::Preparer];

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
        dates: DocumentDates::on(arguments.date),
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

/// Whether any of `accounts` carries the restricted-equity flag, read through
/// `l1.chart.list_accounts` (D-170).
pub(super) fn touches_restricted(
    session: &Session,
    accounts: &[aurion_l1_ledger::chart::AccountId],
) -> Result<bool, CommandError> {
    let all = chart::list_accounts(session.connection(), &aurion_l1_ledger::chart::ChartFilter::default())?;
    Ok(accounts.iter().any(|id| {
        all.iter().any(|account| {
            account.account_id == *id
                && account
                    .flags
                    .contains(&aurion_l1_ledger::chart::AccountFlag::RestrictedEquity)
        })
    }))
}

/// The facts of a reversal: the `adjustment` flag and the accounts of the original.
fn reversal_facts(
    session: &Session,
    document: aurion_l1_ledger::posting::DocumentId,
    command: CommandName,
) -> Result<ActFacts, CommandError> {
    let mut facts = ActFacts::of(command);
    if let Some(original) = posting::posted_document(session.connection(), session.book_id(), document)? {
        facts.adjustment = original.intent.header.adjustment;
        let accounts: Vec<_> = original.intent.postings.iter().map(|line| line.account_id).collect();
        facts.restricted_equity = touches_restricted(session, &accounts)?;
    }
    Ok(facts)
}

fn post_manual_journal(
    session: &mut Session,
    arguments: PostManualJournalArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let (today, utc) = (clock.today(), clock.now());
    let draft = journal::unposted_manual_journal_draft(session.connection(), session.book_id(), arguments.draft_id)?;
    if let Some(draft) = draft {
        let accounts: Vec<_> = draft.input.lines.iter().map(|line| line.account_id).collect();
        let mut facts = ActFacts::of(CommandName::PostManualJournal);
        facts.adjustment = draft.input.adjustment;
        facts.restricted_equity = touches_restricted(session, &accounts)?;
        permissions::authorize_act(session, &facts)?;
    }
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
    let facts = reversal_facts(session, arguments.document_id, CommandName::ReverseManualJournal)?;
    permissions::authorize_act(session, &facts)?;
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

fn profit_and_loss(
    session: &mut Session,
    arguments: ProfitAndLossArgs,
    _clock: &dyn Clock,
) -> Result<Statement, CommandError> {
    Ok(posting::profit_and_loss(
        session.connection(),
        session.book_id(),
        &arguments.selector,
    )?)
}

fn balance_sheet(
    session: &mut Session,
    arguments: BalanceSheetArgs,
    _clock: &dyn Clock,
) -> Result<Statement, CommandError> {
    Ok(posting::balance_sheet(
        session.connection(),
        session.book_id(),
        arguments.as_at,
    )?)
}

fn drill_down(
    session: &mut Session,
    arguments: DrillDownArgs,
    _clock: &dyn Clock,
) -> Result<DrillResult, CommandError> {
    Ok(posting::drill_down(
        session.connection(),
        session.book_id(),
        &arguments.target,
    )?)
}


fn save_contact(
    session: &mut Session,
    arguments: SaveContactArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(documents::save_contact(
        ledger,
        &arguments.contact,
        actor,
        utc,
    )?)
}

fn list_contacts(
    session: &mut Session,
    _arguments: ListContactsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<ContactView>, CommandError> {
    Ok(documents::list_contacts(session.connection())?)
}

fn save_tax_code(
    session: &mut Session,
    arguments: SaveTaxCodeArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(documents::save_tax_code(
        ledger,
        &arguments.tax_code,
        actor,
        utc,
    )?)
}

fn list_tax_codes(
    session: &mut Session,
    _arguments: ListTaxCodesArgs,
    _clock: &dyn Clock,
) -> Result<Vec<TaxCodeView>, CommandError> {
    Ok(documents::list_tax_codes(session.connection())?)
}

fn record_fx_rate(
    session: &mut Session,
    arguments: super::args::RecordFxRateArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(aurion_l1_ledger::fx::record_rate(ledger, &arguments.rate, actor, utc)?)
}

fn list_fx_rates(
    session: &mut Session,
    _arguments: super::args::ListFxRatesArgs,
    _clock: &dyn Clock,
) -> Result<Vec<aurion_l1_ledger::fx::FxRate>, CommandError> {
    Ok(aurion_l1_ledger::fx::list_rates(session.connection())?)
}

fn save_document_draft(
    session: &mut Session,
    arguments: SaveDocumentDraftArgs,
    _clock: &dyn Clock,
) -> Result<DraftId, CommandError> {
    let (ledger, actor) = session.parts();
    Ok(documents::save_draft(ledger, &arguments.draft, actor)?)
}

fn preview_document(
    session: &mut Session,
    arguments: PreviewDocumentArgs,
    _clock: &dyn Clock,
) -> Result<DocumentPreview, CommandError> {
    let determiner = determiner_for(session)?;
    Ok(documents::preview_document(
        session.connection(),
        arguments.draft_id,
        &determiner,
    )?)
}

fn post_document(
    session: &mut Session,
    arguments: PostDocumentArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let (today, utc) = (clock.today(), clock.now());
    let determiner = determiner_with_calendar(session, clock, &[])?;
    if let Ok(built) = documents::build_intent(session.connection(), arguments.draft_id, &determiner) {
        let accounts: Vec<_> = built.intent.postings.iter().map(|line| line.account_id).collect();
        let mut facts = ActFacts::of(CommandName::PostDocument);
        facts.adjustment = built.intent.header.adjustment;
        facts.restricted_equity = touches_restricted(session, &accounts)?;
        permissions::authorize_act(session, &facts)?;
    }
    let (ledger, actor) = session.parts();
    let provenance = ProvenanceFacts::authored(actor, utc);
    Ok(documents::post(
        ledger,
        arguments.draft_id,
        &provenance,
        actor,
        &arguments.idempotency_key,
        utc,
        today,
        &determiner,
    )?)
}

fn reverse_document(
    session: &mut Session,
    arguments: ReverseDocumentArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let utc = clock.now();
    let dates: Vec<_> = arguments.date.into_iter().collect();
    let determiner = determiner_with_calendar(session, clock, &dates)?;
    let facts = reversal_facts(session, arguments.document_id, CommandName::ReverseDocument)?;
    permissions::authorize_act(session, &facts)?;
    let (ledger, actor) = session.parts();
    Ok(documents::reverse(
        ledger,
        arguments.document_id,
        arguments.date,
        actor,
        &arguments.idempotency_key,
        utc,
        &determiner,
    )?)
}

fn list_open_items(
    session: &mut Session,
    arguments: ListOpenItemsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<OpenItem>, CommandError> {
    Ok(open_items::list_open_items(
        session.connection(),
        &arguments.query,
    )?)
}

fn allocate(
    session: &mut Session,
    arguments: AllocateArgs,
    clock: &dyn Clock,
) -> Result<AllocationReceipt, CommandError> {
    let utc = clock.now();
    let determiner = determiner_with_calendar(session, clock, &[arguments.allocation.date])?;
    let (ledger, actor) = session.parts();
    Ok(open_items::allocate_with(
        ledger,
        &arguments.allocation,
        actor,
        &arguments.idempotency_key,
        utc,
        &determiner,
    )?)
}

/// `exit_cash_scheme` (AC23, HMRC VAT Notice 731 section 6): the guided exit from the cash
/// accounting scheme. On the last day of a VAT period it releases all outstanding deferred VAT
/// into that period's return, then sets the UK scheme to standard; a plain setting change away
/// from cash is refused by the cartridge.
fn exit_cash_scheme(
    session: &mut Session,
    arguments: ExitCashSchemeArgs,
    clock: &dyn Clock,
) -> Result<CashExitReceipt, CommandError> {
    let utc = clock.now();
    let exit_date: aurion_l1_ledger::Date = arguments.exit_date.parse().map_err(|_| CommandError::ShapeInvalid)?;
    let key = posting::IdempotencyKey::new(arguments.idempotency_key).map_err(|_| CommandError::ShapeInvalid)?;
    let current = super::cartridge_tax::configuration_of(session.connection().sqlite(), "uk")?;
    if current.0.get("vat.scheme").map(String::as_str) != Some("cash") {
        return Err(CommandError::Other("NotOnCashScheme".to_owned()));
    }
    let determiner = determiner_with_calendar(session, clock, &[exit_date])?;
    let (ledger, actor) = session.parts();
    let releases = open_items::exit_cash_scheme(ledger, &determiner, exit_date, actor, &key, utc)?;
    let setting = permissions::write_vault_setting(session, "cartridge.uk.vat.scheme".to_owned(), "standard".to_owned(), utc)?;
    Ok(CashExitReceipt {
        exit_date: exit_date.to_string(),
        releases: u32::try_from(releases).map_err(|_| CommandError::ShapeInvalid)?,
        audit_seq: u32::try_from(setting.audit_seq).map_err(|_| CommandError::ShapeInvalid)?,
    })
}

fn unallocate(
    session: &mut Session,
    arguments: UnallocateArgs,
    clock: &dyn Clock,
) -> Result<AllocationReceipt, CommandError> {
    let utc = clock.now();
    let determiner = determiner_with_calendar(session, clock, &[])?;
    let (ledger, actor) = session.parts();
    Ok(open_items::unallocate_with(
        ledger,
        arguments.allocation_id,
        actor,
        &arguments.idempotency_key,
        utc,
        &determiner,
    )?)
}

fn aged_list(
    session: &mut Session,
    arguments: AgedListArgs,
    _clock: &dyn Clock,
) -> Result<AgedList, CommandError> {
    // The buckets are the vault setting; the kernel is handed them (D-179).
    let stored = crate::permissions::vault_setting(session, "aged_buckets")?;
    let buckets = AgedBuckets::parse(stored.as_deref().unwrap_or(AgedBuckets::DEFAULT))?;
    let query = AgedListQuery {
        side: arguments.side,
        as_of: arguments.as_of,
        buckets,
        contact_id: arguments.contact_id,
    };
    Ok(open_items::aged_list(session.connection(), &query)?)
}

fn import_bank_csv(
    session: &mut Session,
    arguments: ImportBankCsvArgs,
    clock: &dyn Clock,
) -> Result<ImportBatchResult, CommandError> {
    crate::import::import_bank_csv(session, &arguments.import, clock.now())
}

fn import_exchange_batch(
    session: &mut Session,
    arguments: crate::exchange::ImportExchangeArgs,
    clock: &dyn Clock,
) -> Result<crate::exchange::ExchangeReceipt, CommandError> {
    crate::exchange::import_batch(session, &arguments, clock.now())
}

fn exchange_drafts(
    session: &mut Session,
    _: crate::exchange::ExchangeDraftsArgs,
    _: &dyn Clock,
) -> Result<crate::exchange::ExchangeDrafts, CommandError> {
    crate::exchange::drafts(session)
}

fn take_exchange_drafts(
    session: &mut Session,
    arguments: crate::exchange::TakeExchangeDraftsArgs,
    clock: &dyn Clock,
) -> Result<crate::exchange::TakenReceipt, CommandError> {
    crate::exchange::take(session, &arguments, clock.now())
}

fn list_statement_lines(
    session: &mut Session,
    arguments: ListStatementLinesArgs,
    _clock: &dyn Clock,
) -> Result<Vec<StatementLineView>, CommandError> {
    Ok(matching::list_statement_lines(
        session.connection(),
        &arguments.filter,
    )?)
}

fn code_statement_line(
    session: &mut Session,
    arguments: CodeStatementLineArgs,
    clock: &dyn Clock,
) -> Result<documents::CodingReceipt, CommandError> {
    let (today, utc) = (clock.today(), clock.now());
    let determiner = determiner_with_calendar(session, clock, &[])?;
    let mut facts = ActFacts::of(CommandName::CodeStatementLine);
    facts.restricted_equity = touches_restricted(session, &[arguments.coding.account_id])?;
    permissions::authorize_act(session, &facts)?;
    let (ledger, actor) = session.parts();
    let provenance = ProvenanceFacts::authored(actor, utc);
    Ok(documents::code_statement_line(
        ledger,
        &arguments.coding,
        &provenance,
        actor,
        &arguments.idempotency_key,
        utc,
        today,
        &determiner,
    )?)
}

fn find_candidates(
    session: &mut Session,
    arguments: FindCandidatesArgs,
    _clock: &dyn Clock,
) -> Result<Vec<MatchCandidate>, CommandError> {
    // The window is the vault setting; the kernel is handed it (D-179).
    let stored = crate::permissions::vault_setting(session, "match_window")?;
    let window = match stored {
        Some(text) => MatchWindow::from_setting(&text)
            .ok_or_else(|| CommandError::Other("SettingInvalid".to_owned()))?,
        None => MatchWindow::default(),
    };
    Ok(matching::find_candidates(
        session.connection(),
        arguments.line_id,
        window,
    )?)
}

fn confirm_match(
    session: &mut Session,
    arguments: ConfirmMatchArgs,
    clock: &dyn Clock,
) -> Result<MatchId, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(matching::confirm_match(ledger, &arguments.input, actor, utc)?)
}

fn unmatch(
    session: &mut Session,
    arguments: UnmatchArgs,
    clock: &dyn Clock,
) -> Result<MatchId, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(matching::unmatch(ledger, arguments.match_id, actor, utc)?)
}

fn save_reconciliation(
    session: &mut Session,
    arguments: SaveReconciliationArgs,
    _clock: &dyn Clock,
) -> Result<ReconciliationStatus, CommandError> {
    let (ledger, actor) = session.parts();
    Ok(matching::save_reconciliation(
        ledger,
        &arguments.reconciliation,
        actor,
    )?)
}

fn list_reconciliations(
    session: &mut Session,
    arguments: ListReconciliationsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<ReconciliationStatus>, CommandError> {
    Ok(matching::list_reconciliations(
        session.connection(),
        arguments.bank_account,
    )?)
}

fn finalise_reconciliation(
    session: &mut Session,
    arguments: FinaliseReconciliationArgs,
    clock: &dyn Clock,
) -> Result<ReconciliationStatus, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(matching::finalise_reconciliation(
        ledger,
        arguments.reconciliation_id,
        actor,
        utc,
    )?)
}

/// Registers one offline command that runs in a session.
pub(super) fn add<A, R>(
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

/// Registers every S01 and S02 handler of L4. When one of the commands already has
/// a handler nothing is registered.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    const OWNED: [CommandName; 54] = [
        CommandName::SaveAccount,
        CommandName::ListAccounts,
        CommandName::SaveManualJournalDraft,
        CommandName::ListManualJournalDrafts,
        CommandName::PostManualJournal,
        CommandName::ReverseManualJournal,
        CommandName::TrialBalance,
        CommandName::ListDocuments,
        CommandName::ProfitAndLoss,
        CommandName::BalanceSheet,
        CommandName::DrillDown,
        CommandName::SaveContact,
        CommandName::ListContacts,
        CommandName::SaveTaxCode,
        CommandName::ListTaxCodes,
        CommandName::RecordFxRate,
        CommandName::ListFxRates,
        CommandName::SaveDocumentDraft,
        CommandName::PreviewDocument,
        CommandName::PostDocument,
        CommandName::ReverseDocument,
        CommandName::ListOpenItems,
        CommandName::Allocate,
        CommandName::Unallocate,
        CommandName::AgedList,
        CommandName::ImportBankCsv,
        CommandName::ListStatementLines,
        CommandName::CodeStatementLine,
        CommandName::FindCandidates,
        CommandName::ConfirmMatch,
        CommandName::Unmatch,
        CommandName::SaveReconciliation,
        CommandName::ListReconciliations,
        CommandName::FinaliseReconciliation,
        CommandName::CreateFiscalYear,
        CommandName::ListFiscalYears,
        CommandName::LedgerPolicy,
        CommandName::ApplyLedgerPolicy,
        CommandName::SetLockDate,
        CommandName::BuildYearEndClose,
        CommandName::CloseYear,
        CommandName::ReopenYear,
        CommandName::DefineStatutoryPeriod,
        CommandName::ListStatutoryPeriods,
        CommandName::TransitionStatutoryPeriod,
        CommandName::DefineManagementSlice,
        CommandName::ListManagementSlices,
        CommandName::ReopenReconciliation,
        CommandName::AddUser,
        CommandName::ListUsers,
        CommandName::DisableUser,
        CommandName::SetRole,
        CommandName::ChangePassphrase,
        CommandName::RemoveKeySlot,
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
    )?;
    add(
        commands,
        CommandName::ProfitAndLoss,
        READERS,
        profit_and_loss,
    )?;
    add(commands, CommandName::BalanceSheet, READERS, balance_sheet)?;
    add(commands, CommandName::DrillDown, READERS, drill_down)?;
    add(commands, CommandName::SaveContact, WRITERS, save_contact)?;
    add(commands, CommandName::ListContacts, READERS, list_contacts)?;
    add(commands, CommandName::SaveTaxCode, WRITERS, save_tax_code)?;
    add(commands, CommandName::ListTaxCodes, READERS, list_tax_codes)?;
    add(commands, CommandName::RecordFxRate, WRITERS, record_fx_rate)?;
    add(commands, CommandName::ListFxRates, READERS, list_fx_rates)?;
    add(
        commands,
        CommandName::SaveDocumentDraft,
        WRITERS,
        save_document_draft,
    )?;
    add(
        commands,
        CommandName::PreviewDocument,
        READERS,
        preview_document,
    )?;
    add(commands, CommandName::PostDocument, WRITERS, post_document)?;
    add(
        commands,
        CommandName::ReverseDocument,
        WRITERS,
        reverse_document,
    )?;
    add(
        commands,
        CommandName::ListOpenItems,
        READERS,
        list_open_items,
    )?;
    add(commands, CommandName::Allocate, WRITERS, allocate)?;
    add(commands, CommandName::ExitCashScheme, &[Role::Owner], exit_cash_scheme)?;
    add(commands, CommandName::Unallocate, WRITERS, unallocate)?;
    add(commands, CommandName::AgedList, READERS, aged_list)?;
    add(commands, CommandName::ImportBankCsv, WRITERS, import_bank_csv)?;
    add(commands, CommandName::ImportExchangeBatch, WRITERS, import_exchange_batch)?;
    add(commands, CommandName::ExchangeDrafts, READERS, exchange_drafts)?;
    add(commands, CommandName::TakeExchangeDrafts, WRITERS, take_exchange_drafts)?;
    add(
        commands,
        CommandName::ListStatementLines,
        READERS,
        list_statement_lines,
    )?;
    add(
        commands,
        CommandName::CodeStatementLine,
        WRITERS,
        code_statement_line,
    )?;
    add(
        commands,
        CommandName::FindCandidates,
        READERS,
        find_candidates,
    )?;
    add(commands, CommandName::ConfirmMatch, WRITERS, confirm_match)?;
    add(commands, CommandName::Unmatch, WRITERS, unmatch)?;
    add(
        commands,
        CommandName::SaveReconciliation,
        WRITERS,
        save_reconciliation,
    )?;
    add(
        commands,
        CommandName::ListReconciliations,
        READERS,
        list_reconciliations,
    )?;
    add(
        commands,
        CommandName::FinaliseReconciliation,
        WRITERS,
        finalise_reconciliation,
    )?;
    super::handlers_s08::register(commands)?;
    super::handlers_s09::register(commands)?;
    super::handlers_s12::register(commands)?;
    super::handlers_s13::register(commands)?;
    super::handlers_fx::register(commands)?;
    super::handlers_group::register(commands)?;
    super::handlers_books::register(commands)?;
    super::handlers_s14::register(commands)?;
    super::handlers_s24::register(commands)
}
