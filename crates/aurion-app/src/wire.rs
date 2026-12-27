//! The wire enums of the command channel (D-149): `CommandArgs`, one variant
//! per `CommandName`, and `CommandResult`, one variant per result type.
//!
//! The UI sends `{"command":"<name>","args":{...}}` and receives
//! `{"result":"<name>","value":...}`. This module converts each variant to
//! the argument struct of the handler's crate and reads each outcome back as
//! the kernel's result type. Every id, amount and date is text on the wire,
//! and every amount the UI shows is written here, so the UI does no
//! arithmetic on money (INV-A04). Small counters are `u32`: ts-rs binds a
//! wider integer to `bigint`, while JSON carries a plain number.
//!
//! The TypeScript forms in `ui/src/generated/` are written by the `ts-rs`
//! export tests that `cargo test` runs; they are never written by hand.

use std::collections::BTreeSet;

use aurion_cli::compose::DEVELOPMENT_CURRENCY;
use aurion_l1_ledger::Date;
use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::TrackingCategory;
use aurion_l4_practice::commands::{
    AuditLogView, AuditTrailExportView, BlobCheckView, BlobRemovalView, ExportAuditTrailArgs,
    ListAuditEventsArgs, OpenedAttachmentView,
};
use aurion_l5_review::close::{BuildChecklistArgs, Checklist, CloseMonthArgs, MonthClosedView};
use aurion_l5_review::proposal::Colour;
use aurion_l4_practice::import_opening::OpeningImportResult;
use aurion_l4_practice::library::VaultEntry;
use aurion_l4_practice::exchange::{ExchangeDrafts, ExchangeReceipt, ImportExchangeArgs, TakeExchangeDraftsArgs, TakenReceipt};
use aurion_l4_practice::licensing::{EnterLicenceArgs, LicenceView};
use aurion_l1_ledger::chart::{Account, AccountId, AccountInput};
use aurion_l1_ledger::journal::{LineInput, ManualJournalDraftId, ManualJournalDraftView};
use aurion_l1_ledger::posting::{
    self, CommitReceipt, DateRange, DocumentId, DocumentView, DrillResult, DrillTarget,
    IdempotencyKey, PeriodSelector, Statement, StatementCellRef, TrialBalance,
};
use aurion_l2_subledger::documents::{CodingReceipt, ContactView, DocumentPreview, TaxCodeView};
use aurion_l1_ledger::period::{
    FiscalYearId, FiscalYearList, LedgerPolicy, LockReceipt, ManagementSliceId, ManagementSliceView,
    StatutoryPeriodId, StatutoryPeriodState, StatutoryPeriodView, YearEndClosePreview,
};
use aurion_l4_practice::permissions::UserView;
use aurion_l2_subledger::ids::{DraftId, MatchId};
use aurion_l2_subledger::matching::{
    ImportBatchResult, MatchCandidate, ReconciliationStatus, StatementLineView,
};
use aurion_l2_subledger::open_items::{AgedList, AllocationReceipt, OpenItem};
use aurion_l4_practice::commands::args::{
    BalanceSheetArgs, DrillDownArgs, ListAccountsArgs, ListDocumentsArgs,
    ListManualJournalDraftsArgs, PostManualJournalArgs, ProfitAndLossArgs,
    ReverseManualJournalArgs, SaveAccountArgs, SaveManualJournalDraftArgs, TrialBalanceArgs,
};
use aurion_l4_practice::commands::vault::{
    AcceptRestoreArgs, BackupReceiptView, BackupVaultArgs, CloseReportView, CloseVaultArgs,
    CreateVaultArgs, NewVaultSession, OpenVaultArgs, ReplaceReceiptView, RestoreResult,
    RestoreVaultArgs, SaveVaultSettingArgs,
};
use aurion_l4_practice::commands::{
    CommandName, CommandOutcome, CommandPayload, CommandRequest, DriftReportArgs, DriftReportView,
    DocumentTaxArgs, DocumentTaxView, InstallPackArgs, ListPacksArgs, ListRuleVersionsArgs,
    PackInfoArgs, PackInfoView, PackView, PinPackSetArgs, PinReceiptView, ReproduceView,
    CalendarPeriodView, StatutoryCalendarArgs, CheckPartyIdentifierArgs, PartyIdentifierView,
    ReturnArgs, ReturnDraftView, WriteVatHandoffArgs, CheckVatHandoffArgs, VatHandoffView, ListRegistersArgs, AccountantChecklistArgs,
    RuleInForceArgs, RuleVersionListView, RuleVersionSetView, SelfcheckReport, SelfcheckRequest,
};
use aurion_l4_practice::permissions::SessionView;
use aurion_money::MoneyText;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire_chart::{account_type_in, account_type_out, class_in, class_out, flag_in, flag_out};
use crate::wire_bank::{
    CandidateRecord, CodeStatementLineRequest, CodingReceiptRecord, ConfirmMatchRequest,
    FinaliseReconciliationRequest, FindCandidatesRequest, ImportBankCsvRequest, ImportResultRecord,
    ListReconciliationsRequest, ListStatementLinesRequest, MatchReceiptRecord, ReconciliationRecord,
    SaveReconciliationRequest, BankLineRecord, UnmatchRequest,
};
use crate::wire_s13::{
    AttachFileRequest, AttachmentRecord, ListAttachmentsRequest, NoArgsRequest, OpenAttachmentRequest,
};
use crate::wire_s12::{
    ImportOpeningBalancesRequest, ListTrackingRequest, OpeningImportRecord, SaveTrackingRequest,
    TrackingCategoryRecord,
};
use crate::wire_period::{
    AddUserRequest, ApplyLedgerPolicyRequest, BuildYearEndCloseRequest, ChangePassphraseRequest,
    ClosePreviewRecord, CloseYearRequest, CreateFiscalYearRequest, CreatedRecord,
    DefineManagementSliceRequest, DefineStatutoryPeriodRequest, DisableUserRequest,
    FiscalYearListRecord, LedgerPolicyRecord, LedgerPolicyRequest, ListFiscalYearsRequest,
    ListManagementSlicesRequest, ListStatutoryPeriodsRequest, ListUsersRequest, LockReceiptRecord,
    ManagementSliceRecord, RemoveKeySlotRequest, ReopenReconciliationRequest, ReopenYearRequest,
    SetLockDateRequest, SetRoleRequest, StatutoryPeriodRecord, StatutoryStateRecord,
    TransitionStatutoryPeriodRequest, UserRecord,
};
use crate::wire_documents::{
    AgedListRecord, AgedListRequest, AllocateRequest, AllocationReceiptRecord, ContactRecord,
    ListContactsRequest, ListOpenItemsRequest, ListTaxCodesRequest, OpenItemRecord,
    PostDocumentRequest, PreviewDocumentRequest, PreviewRecord, ReverseDocumentRequest,
    SaveContactRequest, SaveDocumentDraftRequest, SaveTaxCodeRequest, TaxCodeRecord,
    UnallocateRequest,
};

/// The error the UI receives: the code of the blueprint, such as
/// `Unbalanced` or `ShapeInvalid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CommandFailure {
    /// The error code.
    pub code: String,
    /// What a vault refusal names: the path rule that fired, the holder of
    /// a vault that is open elsewhere, the paths as they now are after a
    /// failed replace. Absent for every other code, and then not written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
}

impl CommandFailure {
    /// The failure with this code.
    pub fn new(code: &str) -> Self {
        CommandFailure {
            code: code.to_owned(),
            detail: None,
        }
    }

    /// The failure with this code and what it names.
    pub fn with_detail(code: &str, detail: &str) -> Self {
        CommandFailure {
            code: code.to_owned(),
            detail: Some(detail.to_owned()),
        }
    }

    /// The arguments or the outcome do not have the shape of the wire type.
    pub fn shape_invalid() -> Self {
        CommandFailure::new("ShapeInvalid")
    }
}

/// One call on the channel, as the UI sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "command", content = "args", rename_all = "snake_case")]
#[ts(export)]
pub enum CommandArgs {
    /// Runs the invariant registry.
    Selfcheck(SelfcheckRequest),
    /// Creates, edits or deactivates an account.
    SaveAccount(SaveAccountRequest),
    /// Lists every account.
    ListAccounts(ListAccountsRequest),
    /// Saves a manual-journal draft.
    SaveManualJournalDraft(SaveDraftRequest),
    /// Lists the unposted drafts.
    ListManualJournalDrafts(ListDraftsRequest),
    /// Posts a draft.
    PostManualJournal(PostJournalRequest),
    /// Reverses a posted manual journal.
    ReverseManualJournal(ReverseJournalRequest),
    /// Reads the trial balance for a range of dates.
    TrialBalance(TrialBalanceRequest),
    /// Lists every posted document.
    ListDocuments(ListDocumentsRequest),
    /// Reads the profit and loss for a range of dates.
    ProfitAndLoss(ProfitAndLossRequest),
    /// Reads the balance sheet as at a date.
    BalanceSheet(BalanceSheetRequest),
    /// Opens a report cell, a trial-balance cell or a document to its
    /// postings.
    DrillDown(DrillDownRequest),
    /// Creates a vault (pre-session).
    CreateVault(CreateVaultArgs),
    /// Opens a vault (pre-session).
    OpenVault(OpenVaultArgs),
    /// Closes the vault.
    CloseVault(CloseVaultArgs),
    /// Writes a backup file.
    BackupVault(BackupVaultArgs),
    /// Restores a backup into a staging directory (pre-session).
    RestoreVault(RestoreVaultArgs),
    /// Accepts the restored copy.
    AcceptRestore(AcceptRestoreArgs),
    /// Saves a vault setting.
    SaveVaultSetting(SaveVaultSettingArgs),
    /// Creates or edits a contact.
    SaveContact(SaveContactRequest),
    /// Lists the contacts.
    ListContacts(ListContactsRequest),
    /// Creates or edits a manual tax code.
    SaveTaxCode(SaveTaxCodeRequest),
    /// Lists the manual tax codes.
    ListTaxCodes(ListTaxCodesRequest),
    RecordFxRate(crate::wire_fx::RecordFxRateRequest),
    ListFxRates(NoArgsRequest),
    PostFxRealisation(crate::wire_fx::PostFxRealisationRequest),
    PostRevaluation(crate::wire_fx::PostRevaluationRequest),
    EnableSecondBook(crate::wire_group::EnableSecondBookRequest),
    SecondBooks(NoArgsRequest),
    LaterFeatures(NoArgsRequest),
    DeclareGroupBook(NoArgsRequest),
    GroupStatus(NoArgsRequest),
    PostElimination(crate::wire_group::PostEliminationRequest),
    /// Saves a sales-invoice draft.
    SaveDocumentDraft(SaveDocumentDraftRequest),
    /// Previews the tax and totals of a draft.
    PreviewDocument(PreviewDocumentRequest),
    /// Posts a draft.
    PostDocument(PostDocumentRequest),
    /// Reverses a posted document.
    ReverseDocument(ReverseDocumentRequest),
    /// Lists the open items of a side.
    ListOpenItems(ListOpenItemsRequest),
    /// Allocates part of a receipt or payment to an invoice or bill.
    Allocate(AllocateRequest),
    /// Cancels an allocation.
    Unallocate(UnallocateRequest),
    /// Reads an aged list.
    AgedList(AgedListRequest),
    /// Reads a bank CSV under a column mapping.
    ImportBankCsv(ImportBankCsvRequest),
    /// Lists the statement lines of a bank account.
    ListStatementLines(ListStatementLinesRequest),
    /// Codes a statement line into a bank spend or receipt and matches it.
    CodeStatementLine(CodeStatementLineRequest),
    /// Lists the candidates for a statement line.
    FindCandidates(FindCandidatesRequest),
    /// Confirms a match.
    ConfirmMatch(ConfirmMatchRequest),
    /// Cancels a match.
    Unmatch(UnmatchRequest),
    /// Saves a Draft reconciliation.
    SaveReconciliation(SaveReconciliationRequest),
    /// Lists the reconciliations of a bank account.
    ListReconciliations(ListReconciliationsRequest),
    /// Finalises a reconciliation.
    FinaliseReconciliation(FinaliseReconciliationRequest),
    /// The wire form of `createfiscalyear`.
    CreateFiscalYear(CreateFiscalYearRequest),
    /// The wire form of `listfiscalyears`.
    ListFiscalYears(ListFiscalYearsRequest),
    /// The wire form of `ledgerpolicy`.
    LedgerPolicy(LedgerPolicyRequest),
    /// The wire form of `applyledgerpolicy`.
    ApplyLedgerPolicy(ApplyLedgerPolicyRequest),
    /// Loads a signed cartridge pack from disk.
    InstallPack(InstallPackArgs),
    /// Replaces the pinned pack set as a whole.
    PinPackSet(PinPackSetArgs),
    /// The documents a pin-set change would re-price.
    DriftReport(DriftReportArgs),
    /// Lists the stored packs.
    ListPacks(ListPacksArgs),
    /// The rule versions in force on a date.
    RuleInForce(RuleInForceArgs),
    /// Every version of one rule.
    ListRuleVersions(ListRuleVersionsArgs),
    /// A pack's obligations, keys and watch list.
    PackInfo(PackInfoArgs),
    StatutoryCalendar(StatutoryCalendarArgs),
    CheckPartyIdentifier(CheckPartyIdentifierArgs),
    /// The tax components and proof fields of a posted document.
    DocumentTax(DocumentTaxArgs),
    /// A posted document recomputed from what it stored.
    ReproduceDocument(DocumentTaxArgs),
    /// The live return draft of a statutory period.
    GetReturnDraft(ReturnArgs),
    /// Builds the return draft of a statutory period and marks it Prepared.
    PrepareReturn(ReturnArgs),
    /// AC24: writes the handoff file of a prepared return; it files nothing.
    WriteVatHandoff(WriteVatHandoffArgs),
    /// AC24: checks the file a filing product gave back.
    CheckVatHandoff(CheckVatHandoffArgs),
    /// E2 to E4: the practice registers.
    ListRegisters(ListRegistersArgs),
    /// G: the accountant's checklist page.
    AccountantChecklist(AccountantChecklistArgs),
    /// G: records a decision.
    RecordDecision(aurion_l4_practice::checklist::RecordDecisionArgs),
    /// Creates or changes a tracking category or value.
    SaveTracking(SaveTrackingRequest),
    /// Lists the tracking categories with their values.
    ListTracking(ListTrackingRequest),
    /// Reads an opening trial balance CSV; a Commit posts it in journal OB.
    ImportOpeningBalances(ImportOpeningBalancesRequest),
    /// Lists the client vaults of the library; needs no session.
    ListVaults(NoArgsRequest),
    /// The licence of this installation; needs no session.
    LicenceStatus(NoArgsRequest),
    /// Enters a licence key or a revocation file's text; needs no session.
    EnterLicence(EnterLicenceArgs),
    /// Checks an OmniFinance `aurion.v1` batch and stores its bank transactions as drafts.
    ImportExchangeBatch(ImportExchangeArgs),
    /// The OmniFinance mappings, the last batch and the drafts awaiting a person.
    ExchangeDrafts(NoArgsRequest),
    /// Takes OmniFinance drafts into their bank statement.
    TakeExchangeDrafts(TakeExchangeDraftsArgs),
    /// Encrypts a file into the vault and links it to a draft or a document.
    AttachFile(AttachFileRequest),
    /// Verifies one attachment and writes its bytes to a new file.
    OpenAttachment(OpenAttachmentRequest),
    /// Lists the attachments of a draft or a document.
    ListAttachments(ListAttachmentsRequest),
    /// Reports present, missing, damaged and unreferenced blobs.
    CheckAttachments(NoArgsRequest),
    /// Removes the unreferenced blobs (Owner only).
    CleanUnreferencedBlobs(NoArgsRequest),
    /// Builds the month-end checklist of a month from stored data.
    BuildChecklist(BuildChecklistArgs),
    /// Closes a month when no checklist item fails, by moving the lock date to its end.
    CloseMonth(CloseMonthArgs),
    /// Writes the audit trail to a new file with a detached SHA-256.
    ExportAuditTrail(ExportAuditTrailArgs),
    /// Lists the pending classification proposals.
    ListQueue(aurion_l5_review::proposal::ListQueueArgs),
    /// Shows one proposal with its source line.
    ViewProposal(aurion_l5_review::proposal::ViewProposalArgs),
    /// Approves a proposal, unchanged or edited, and posts it.
    Approve(aurion_l5_review::proposal::ApproveArgs),
    /// Rejects a proposal with a reason.
    Reject(aurion_l5_review::proposal::RejectArgs),
    /// Reports the rules the earlier human approvals support.
    RebuildRuleIndex(aurion_l5_review::proposal::RebuildRuleIndexArgs),
    /// Makes rule proposals for bank lines nobody has coded.
    ProposeFromRules(aurion_l5_review::proposal::ProposeFromRulesArgs),
    /// Makes match proposals for statement lines with one candidate posting.
    ProposeFromMatches(aurion_l5_review::matcher::ProposeFromMatchesArgs),
    /// Lists the match proposals.
    ListMatchProposals(aurion_l5_review::matcher::ListMatchProposalsArgs),
    /// Confirms the match a match proposal names.
    ApproveMatch(aurion_l5_review::matcher::ApproveMatchArgs),
    /// Releases a set of Blue proposals in one act.
    BatchApprove(aurion_l5_review::proposal::BatchApproveArgs),
    /// Reverses every document of a batch in one act.
    ReverseBatch(aurion_l5_review::proposal::ReverseBatchArgs),
    /// Switches the air-gap On or Off.
    SetAirGap(aurion_l4_practice::commands::SetAirGapArgs),
    /// Reports the air-gap state and which features need the network.
    AirGapState(aurion_l4_practice::commands::AirGapStateArgs),
    /// Adds a remote destination to the egress allow-list.
    AddDestination(aurion_l4_practice::commands::AddDestinationArgs),
    /// Lists the egress allow-list.
    AllowList(aurion_l4_practice::commands::AllowListArgs),
    /// Classifies uncoded bank lines with the local model.
    ClassifyWithModel(aurion_l5_review::matcher::ClassifyWithModelArgs),
    /// Computes the v1 ratios of a period in plain language.
    ComputeRatios(aurion_l6_readmodels::commands::PeriodArgs),
    /// Counts the documents and proposals of a period.
    ActivityStatistics(aurion_l6_readmodels::commands::PeriodArgs),
    /// Empties the cache and builds the read models again.
    RebuildReadModels(aurion_l6_readmodels::commands::RebuildArgs),
    /// Compares one statement over periods.
    ComparePeriods(aurion_l6_readmodels::compare::ComparisonSpec),
    /// The points of a trend or comparison chart.
    ChartSeries(aurion_l6_readmodels::charts::ChartSpec),
    /// The cash flow statement of a period.
    CashFlowStatement(aurion_l6_readmodels::commands::PeriodArgs),
    /// Saves a treatment skill as a new version.
    SaveSkill(aurion_l5_review::matcher::SaveSkillArgs),
    /// Lists the latest version of each treatment skill.
    ListSkills(aurion_l5_review::matcher::ListSkillsArgs),
    /// Reports what the treatment skills cover and, unless a dry run, makes their proposals.
    ProposeFromSkills(aurion_l5_review::matcher::ProposeFromSkillsArgs),
    /// Saves a recurring journal as a new version.
    SaveRecurringJournal(SaveRecurringJournalRequest),
    /// Lists the latest version of each recurring journal.
    ListRecurringJournals(aurion_l5_review::matcher::ListRecurringJournalsArgs),
    /// Reports the recurring journals that are due and, unless a dry run, makes their drafts.
    RunRecurringJournals(aurion_l5_review::matcher::RunRecurringJournalsArgs),
    /// Lists one page of the audit chain, newest first.
    ListAuditEvents(ListAuditEventsArgs),
    /// Saves the months of one account in the budget of a fiscal year.
    SaveBudget(aurion_l5_review::matcher::SaveBudgetArgs),
    /// Sets the budget of a fiscal year against the profit and loss.
    BudgetAgainstActual(aurion_l5_review::matcher::BudgetAgainstActualArgs),
    /// Saves a fixed asset as a new version.
    SaveAsset(aurion_l5_review::matcher::SaveAssetArgs),
    /// Lists the latest version of each fixed asset, with the schedule of one.
    ListAssets(aurion_l5_review::matcher::ListAssetsArgs),
    /// Reports the depreciation that is due and, unless a dry run, makes its drafts.
    PrepareDepreciation(aurion_l5_review::matcher::PrepareDepreciationArgs),
    /// Sets each account's amount in one period against another.
    FluxReview(aurion_l5_review::matcher::FluxReviewArgs),
    /// Saves the explanation of one account's movement between two periods.
    SaveFluxExplanation(aurion_l5_review::matcher::SaveFluxExplanationArgs),
    /// Runs the continuous audit tests over the journals of a range of dates.
    JournalAudit(aurion_l5_review::matcher::JournalAuditArgs),
    /// Marks a held journal as reviewed, with a reason.
    ReviewAuditEntry(aurion_l5_review::matcher::ReviewAuditEntryArgs),
    /// Saves the loss rates of the aged buckets as a new version.
    SaveLossRates(aurion_l5_review::matcher::SaveLossRatesArgs),
    /// Works out the expected credit loss on the open receivables as at a date.
    ExpectedCreditLoss(aurion_l5_review::matcher::ExpectedCreditLossArgs),
    /// Reports the provision that is due and, unless a dry run, makes its draft.
    PrepareCreditProvision(aurion_l5_review::matcher::PrepareCreditProvisionArgs),
    /// Saves a capital project as a new version.
    SaveCapitalProject(aurion_l5_review::matcher::SaveCapitalProjectArgs),
    /// Lists the latest version of each capital project, appraised, with the ranking.
    ListCapitalProjects(aurion_l5_review::matcher::ListCapitalProjectsArgs),
    /// Saves a driver as a new version.
    SaveDriver(aurion_l5_review::matcher::SaveDriverArgs),
    /// Saves a rolling forecast as a new version.
    SaveForecast(aurion_l5_review::matcher::SaveForecastArgs),
    /// Lists the current drivers and the current forecasts, each projected.
    ListForecasts(aurion_l5_review::matcher::ListForecastsArgs),
    /// Saves a scenario on a forecast version as a new version.
    SaveScenario(aurion_l5_review::matcher::SaveScenarioArgs),
    /// Lists the forecast versions, the current drivers and the current scenarios.
    ListScenarios(aurion_l5_review::matcher::ListScenariosArgs),
    /// Sets scenarios of one forecast version beside their base.
    CompareScenarios(aurion_l5_review::matcher::CompareScenariosArgs),
    /// Sets a forecast version against the actuals of its months that have ended.
    ForecastAccuracy(aurion_l5_review::matcher::ForecastAccuracyArgs),
    /// Saves a borrowing facility as a new version.
    SaveFacility(aurion_l5_review::matcher::SaveFacilityArgs),
    /// Saves a covenant as a new version.
    SaveCovenant(aurion_l5_review::matcher::SaveCovenantArgs),
    /// The cash, the undrawn facilities and the covenants as at a date.
    TreasuryPosition(aurion_l6_readmodels::treasury::TreasuryPositionArgs),
    /// Saves a revenue contract as a new version.
    SaveRevenueContract(aurion_l5_review::matcher::SaveRevenueContractArgs),
    /// Lists the latest version of each revenue contract, with the schedule of one.
    ListRevenueContracts(aurion_l5_review::matcher::ListRevenueContractsArgs),
    /// Reports the revenue recognition that is due and, unless a dry run, makes its drafts.
    PrepareRecognition(aurion_l5_review::matcher::PrepareRecognitionArgs),
    /// Saves the capital structure assumptions as a new version.
    SaveCapitalStructure(aurion_l5_review::matcher::SaveCapitalStructureArgs),
    /// The debt, the equity and the weighted cost of capital as at a date.
    CapitalStructure(aurion_l5_review::matcher::CapitalStructureArgs),
    /// The return on invested capital and the economic profit of a period.
    ReturnsAndEva(aurion_l5_review::matcher::ReturnsArgs),
    /// Saves a year's corporate tax computation as a new version.
    SaveTaxComputation(aurion_l5_review::matcher::SaveTaxComputationArgs),
    /// A year's corporate tax computation, worked out against the books.
    TaxComputation(aurion_l5_review::matcher::TaxComputationArgs),
    /// Reports the tax journal that is due and, unless a dry run, makes its draft.
    PrepareTaxJournal(aurion_l5_review::matcher::PrepareTaxJournalArgs),
    /// What needs a person today: cash, the results, the close checks and the work waiting.
    CommandCentre(aurion_l6_readmodels::command_centre::CommandCentreArgs),
    /// The money going out that needs a person: uncoded lines, missing receipts, unusual spends.
    SpendReview(aurion_l6_readmodels::spend::SpendReviewArgs),
    /// Saves the accounts mapped to the earnings quality inputs as a new version.
    SaveEarningsMap(aurion_l5_review::matcher::SaveEarningsMapArgs),
    /// The Altman Z'' score and the Beneish M-score of a fiscal year.
    EarningsQuality(aurion_l6_readmodels::earnings_quality::EarningsQualityArgs),
    /// One month's board pack: its commentary versions, the figures being read by the screen.
    BoardPack(aurion_l5_review::matcher::BoardPackArgs),
    /// Saves a month's board pack commentary as a new draft version.
    SaveBoardCommentary(aurion_l5_review::matcher::SaveBoardCommentaryArgs),
    /// Marks the latest version of a month's board pack commentary final.
    MarkBoardPackFinal(aurion_l5_review::matcher::MarkBoardPackFinalArgs),
    /// Saves a valuation's assumptions as a new version.
    SaveValuation(aurion_l5_review::matcher::SaveValuationArgs),
    /// The current valuations and the forecast versions a valuation may read.
    ListValuations(aurion_l5_review::matcher::ListValuationsArgs),
    /// The value range of a valuation by method, with its assumptions.
    ValuationRange(aurion_l6_readmodels::valuation::ValuationRangeArgs),
    /// The saved models of every kind, each with its version, owner and review standing.
    ModelRegister(aurion_l5_review::matcher::ModelRegisterArgs),
    /// Records a person's review of the current version of a saved model.
    ReviewModel(aurion_l5_review::matcher::ReviewModelArgs),
    /// The controls in the period that holds a month, their tests and the month's certification.
    Controls(aurion_l5_review::matcher::ControlsArgs),
    /// Saves a control as a new version.
    SaveControl(aurion_l5_review::matcher::SaveControlArgs),
    /// Records a test of a control for a month.
    RecordControlTest(aurion_l5_review::matcher::RecordControlTestArgs),
    /// Records the Owner's certification of a month's controls.
    CertifyControls(aurion_l5_review::matcher::CertifyControlsArgs),
    /// Revenue, gross margin and contribution by tracking value over a range of dates.
    UnitEconomics(aurion_l6_readmodels::unit_economics::UnitEconomicsArgs),
    /// Saves a fair value measurement as a new version.
    SaveFairValue(aurion_l5_review::matcher::SaveFairValueArgs),
    /// Lists the latest version of each fair value measurement, with its difference.
    ListFairValues(aurion_l5_review::matcher::ListFairValuesArgs),
    /// Reports a measurement's remeasurement and, unless a dry run, makes its draft.
    PrepareRemeasurement(aurion_l5_review::matcher::PrepareRemeasurementArgs),
    /// Saves the distributable reserves map as a new version.
    SaveDistributableMap(aurion_l5_review::matcher::SaveDistributableMapArgs),
    /// Saves a dividend or buy-back proposal as a new version.
    SaveShareholderReturn(aurion_l5_review::matcher::SaveShareholderReturnArgs),
    /// The distributable reserves as at a date, and every proposal with its check.
    ShareholderReturns(aurion_l5_review::matcher::ShareholderReturnsArgs),
    /// Checks a dividend proposal and, unless a dry run, makes its draft.
    PrepareDividend(aurion_l5_review::matcher::PrepareDividendArgs),
    /// Saves a deal's terms as a new version.
    SaveDeal(aurion_l5_review::matcher::SaveDealArgs),
    /// The effect of each saved deal on the acquirer's earnings per share.
    Mergers(aurion_l6_readmodels::mergers::MergersArgs),
    /// Marks a facility's rate fixed or floating, as a new version of the basis map.
    SaveRateBasis(aurion_l5_review::matcher::SaveRateBasisArgs),
    /// The floating debt in use and its yearly cost under a rate shock, as at a date.
    MarketRisk(aurion_l5_review::matcher::MarketRiskArgs),
    /// Saves a simulation of a forecast version's drivers, as a new version.
    SaveSimulation(aurion_l5_review::matcher::SaveSimulationArgs),
    /// The forecast versions, the current drivers and the current simulations.
    ListSimulations(aurion_l5_review::matcher::ListSimulationsArgs),
    /// A simulation run: the spread of the forecast's result over its runs.
    RunSimulation(aurion_l5_review::matcher::RunSimulationArgs),
    /// Revenue, quantity, average price and margin by tracking value, and its customers.
    PricingMargins(aurion_l6_readmodels::pricing::PricingArgs),
    /// How tagged revenue moved from a base range to a current one, step by step.
    RevenueBridge(aurion_l6_readmodels::bridges::BridgeArgs),
    /// Saves a peer benchmark data set as a new version.
    SaveBenchmark(aurion_l5_review::matcher::SaveBenchmarkArgs),
    /// A saved benchmark data set set against this book's ratios for a fiscal year.
    Benchmarks(aurion_l6_readmodels::benchmarks::BenchmarksArgs),
    /// The transfer pricing policies, and the recorded tests of one.
    TransferPricing(aurion_l5_review::matcher::TransferPricingArgs),
    /// Saves a transfer pricing policy as a new version.
    SaveTransferPricingPolicy(aurion_l5_review::matcher::SaveTransferPricingPolicyArgs),
    /// Runs a transfer pricing policy's test for a period and records it.
    TransferPricingTest(aurion_l5_review::matcher::TransferPricingTestArgs),
    /// The open client's figures for the practice console, read live.
    ClientStatus(aurion_l6_readmodels::command_centre::ClientStatusArgs),
    /// Finds posted documents by words, reference or amount, a page at a time.
    SearchPostings(aurion_l6_readmodels::search::SearchPostingsArgs),
    /// The sealable sales documents, the seals sent and the sealed files received.
    SealedLedger(aurion_l5_review::matcher::SealedLedgerArgs),
    /// Writes a sealed sales document, or the acknowledgement of a sealed file received.
    ExportSealed(aurion_l5_review::matcher::ExportSealedArgs),
    /// Receives a seller's sealed file as a purchase draft.
    ReceiveSealed(aurion_l5_review::matcher::ReceiveSealedArgs),
    /// Reads a buyer's acknowledgement of a seal.
    AcknowledgeSealed(aurion_l5_review::matcher::AcknowledgeSealedArgs),
    /// The entity returns imported and the consolidations, and the worksheet of one.
    Consolidation(aurion_l5_review::matcher::ConsolidationArgs),
    /// Writes this book's sealed entity return at a period end.
    ExportEntityReturn(aurion_l5_review::matcher::ExportEntityReturnArgs),
    /// Reads a sealed entity return in.
    ImportEntityReturn(aurion_l5_review::matcher::ImportEntityReturnArgs),
    /// Saves a consolidation as a new version.
    SaveConsolidation(aurion_l5_review::matcher::SaveConsolidationArgs),
    ExitCashScheme(aurion_l4_practice::commands::args::ExitCashSchemeArgs),
    /// The wire form of `setlockdate`.
    SetLockDate(SetLockDateRequest),
    /// The wire form of `buildyearendclose`.
    BuildYearEndClose(BuildYearEndCloseRequest),
    /// The wire form of `closeyear`.
    CloseYear(CloseYearRequest),
    /// The wire form of `reopenyear`.
    ReopenYear(ReopenYearRequest),
    /// The wire form of `definestatutoryperiod`.
    DefineStatutoryPeriod(DefineStatutoryPeriodRequest),
    /// The wire form of `liststatutoryperiods`.
    ListStatutoryPeriods(ListStatutoryPeriodsRequest),
    /// The wire form of `transitionstatutoryperiod`.
    TransitionStatutoryPeriod(TransitionStatutoryPeriodRequest),
    /// The wire form of `definemanagementslice`.
    DefineManagementSlice(DefineManagementSliceRequest),
    /// The wire form of `listmanagementslices`.
    ListManagementSlices(ListManagementSlicesRequest),
    /// The wire form of `reopenreconciliation`.
    ReopenReconciliation(ReopenReconciliationRequest),
    /// The wire form of `adduser`.
    AddUser(AddUserRequest),
    /// The wire form of `listusers`.
    ListUsers(ListUsersRequest),
    /// The wire form of `disableuser`.
    DisableUser(DisableUserRequest),
    /// The wire form of `setrole`.
    SetRole(SetRoleRequest),
    /// The wire form of `changepassphrase`.
    ChangePassphrase(ChangePassphraseRequest),
    /// The wire form of `removekeyslot`.
    RemoveKeySlot(RemoveKeySlotRequest),
}

/// The answer of the channel, one variant per result type. Posting and
/// reversing both answer with a commit receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "result", content = "value", rename_all = "snake_case")]
#[ts(export)]
pub enum CommandResult {
    /// The answer of `selfcheck`.
    SelfcheckReport(SelfcheckReport),
    /// The answer of `save_account`.
    MasterDataReceipt(MasterDataReceiptRecord),
    /// The answer of `list_accounts`, in code order.
    AccountList(Vec<AccountRecord>),
    /// The answer of `save_manual_journal_draft`.
    DraftReceipt(DraftReceipt),
    /// The answer of `list_manual_journal_drafts`, in id order.
    DraftList(Vec<DraftRecord>),
    /// The answer of `post_manual_journal` and `reverse_manual_journal`.
    CommitReceipt(CommitReceiptRecord),
    /// The answer of `trial_balance`.
    TrialBalance(TrialBalanceReport),
    /// The answer of `list_documents`, in journal and number order.
    DocumentList(Vec<DocumentRecord>),
    /// The answer of `profit_and_loss` and `balance_sheet`.
    Statement(StatementReport),
    /// The answer of `drill_down`.
    Drill(DrillReport),
    /// The answer of `create_vault`.
    NewVaultSession(NewVaultSession),
    /// The answer of `open_vault`.
    SessionView(SessionView),
    /// The answer of `close_vault`.
    CloseReport(CloseReportView),
    /// The answer of `backup_vault`.
    BackupReceipt(BackupReceiptView),
    /// The answer of `restore_vault`.
    RestoreResult(RestoreResult),
    /// The answer of `accept_restore`.
    ReplaceReceipt(ReplaceReceiptView),
    /// The answer of `list_contacts`, in id order.
    ContactList(Vec<ContactRecord>),
    /// The answer of `list_tax_codes`, in id order.
    TaxCodeList(Vec<TaxCodeRecord>),
    FxRateList(Vec<crate::wire_fx::FxRateRecord>),
    /// The answer of `later_features`.
    LaterFeatures(aurion_l4_practice::permissions::LaterFeatures),
    /// The answer of `group_status`: whether the vault's book is a group book.
    GroupStatus(bool),
    /// The answer of `second_books`.
    SecondBookList(Vec<crate::wire_group::SecondBookRecord>),
    /// The answer of `preview_document`.
    DocumentPreview(PreviewRecord),
    /// The answer of `list_open_items`, in journal and number order.
    OpenItemList(Vec<OpenItemRecord>),
    /// The answer of `allocate` and `unallocate`.
    AllocationReceipt(AllocationReceiptRecord),
    /// The answer of `aged_list`.
    AgedList(AgedListRecord),
    /// The answer of `import_bank_csv`.
    ImportResult(ImportResultRecord),
    /// The answer of `list_statement_lines`.
    StatementLineList(Vec<BankLineRecord>),
    /// The answer of `code_statement_line`.
    CodingReceipt(CodingReceiptRecord),
    /// The answer of `find_candidates`.
    CandidateList(Vec<CandidateRecord>),
    /// The answer of `confirm_match` and `unmatch`.
    MatchReceipt(MatchReceiptRecord),
    /// The answer of `save_reconciliation` and `finalise_reconciliation`.
    Reconciliation(ReconciliationRecord),
    /// The answer of `list_reconciliations`.
    ReconciliationList(Vec<ReconciliationRecord>),
    /// The answer of the commands that create a record: its id.
    Created(CreatedRecord),
    /// The answer of `list_fiscal_years`.
    FiscalYearList(FiscalYearListRecord),
    /// The answer of `ledger_policy`.
    LedgerPolicy(LedgerPolicyRecord),
    /// The answer of `set_lock_date`.
    LockReceipt(LockReceiptRecord),
    /// The answer of `build_year_end_close`.
    ClosePreview(ClosePreviewRecord),
    /// The answer of `list_statutory_periods`.
    StatutoryPeriodList(Vec<StatutoryPeriodRecord>),
    /// The answer of `transition_statutory_period`.
    StatutoryState(StatutoryStateRecord),
    /// The answer of `list_management_slices`.
    ManagementSliceList(Vec<ManagementSliceRecord>),
    /// The answer of `list_users`.
    UserList(Vec<UserRecord>),
    /// The answer of `install_pack`.
    PackView(PackView),
    /// The answer of `list_packs`.
    PackList(Vec<PackView>),
    /// The answer of `pin_pack_set`.
    PinReceipt(PinReceiptView),
    /// The answer of `drift_report`.
    DriftReport(DriftReportView),
    /// The answer of `rule_in_force`.
    RuleVersionSet(RuleVersionSetView),
    /// The answer of `list_rule_versions`.
    RuleVersionList(RuleVersionListView),
    /// The answer of `pack_info`.
    PackInfo(PackInfoView),
    StatutoryCalendar(Vec<CalendarPeriodView>),
    PartyIdentifier(PartyIdentifierView),
    /// The answer of `document_tax`.
    DocumentTax(DocumentTaxView),
    /// The answer of `reproduce_document`.
    ReproduceDocument(ReproduceView),
    /// The answer of `get_return_draft` and `prepare_return`.
    ReturnDraft(ReturnDraftView),
    /// The answer of `write_vat_handoff` and `check_vat_handoff`.
    VatHandoff(VatHandoffView),
    /// The answer of `list_registers`.
    Registers(aurion_l4_practice::registers::RegistersView),
    /// The answer of `accountant_checklist`.
    AccountantChecklist(aurion_l4_practice::checklist::AccountantChecklistView),
    /// The answer of `record_decision`.
    DecisionReceipt(aurion_l4_practice::checklist::DecisionReceipt),
    /// The answer of `list_tracking`.
    TrackingList(Vec<TrackingCategoryRecord>),
    /// The answer of `import_opening_balances`.
    OpeningImport(OpeningImportRecord),
    CashExit(aurion_l4_practice::commands::args::CashExitReceipt),
    /// The answer of `list_vaults`.
    VaultList(Vec<VaultEntry>),
    Licence(LicenceView),
    /// The answer of `import_exchange_batch`.
    ExchangeReceipt(ExchangeReceipt),
    /// The answer of `exchange_drafts`.
    ExchangeDrafts(ExchangeDrafts),
    /// The answer of `take_exchange_drafts`.
    ExchangeTaken(TakenReceipt),
    /// The answer of `attach_file`.
    Attachment(AttachmentRecord),
    /// The answer of `list_attachments`.
    AttachmentList(Vec<AttachmentRecord>),
    /// The answer of `open_attachment`.
    OpenedAttachment(OpenedAttachmentView),
    /// The answer of `check_attachments`.
    BlobCheck(BlobCheckView),
    /// The answer of `clean_unreferenced_blobs`.
    BlobRemoval(BlobRemovalView),
    /// The answer of `build_checklist`.
    Checklist(Checklist),
    /// The answer of `close_month`.
    MonthClosed(MonthClosedView),
    /// The answer of `export_audit_trail`.
    AuditTrailExport(AuditTrailExportView),
    /// The answer of `list_queue`.
    ProposalQueue(aurion_l5_review::proposal::ProposalQueue),
    /// The answer of `view_proposal`.
    Proposal(Box<aurion_l5_review::proposal::ProposalView>),
    /// The answer of `approve`.
    Approved(aurion_l5_review::proposal::ApprovedView),
    /// The answer of `reject`.
    Rejected(aurion_l5_review::proposal::RejectedView),
    /// The answer of `rebuild_rule_index`.
    RuleIndex(aurion_l5_review::matcher::RuleIndexStats),
    /// The answer of `propose_from_rules`.
    Proposed(aurion_l5_review::proposal::ProposedView),
    /// The answer of `propose_from_matches`.
    MatchesProposed(aurion_l5_review::matcher::MatchesProposedView),
    /// The answer of `list_match_proposals`.
    MatchProposals(aurion_l5_review::matcher::MatchProposalList),
    /// The answer of `approve_match`.
    MatchApproved(aurion_l5_review::matcher::MatchApprovedView),
    /// The answer of `batch_approve`.
    BatchApproved(aurion_l5_review::proposal::BatchApprovedView),
    /// The answer of `reverse_batch`.
    BatchReversed(aurion_l5_review::proposal::BatchReversedView),
    /// The answer of `set_air_gap` and `air_gap_state`.
    AirGap(aurion_l4_practice::commands::AirGapStateView),
    /// The answer of `add_destination` and `allow_list`.
    Egress(aurion_l4_practice::commands::AllowListView),
    /// The answer of `classify_with_model`.
    Classified(aurion_l5_review::matcher::ClassifiedView),
    /// The answer of `compute_ratios`.
    RatioReport(aurion_l6_readmodels::ratios::RatioReport),
    /// The answer of `activity_statistics`.
    ActivityStats(aurion_l6_readmodels::activity::ActivityStats),
    /// The answer of `rebuild_read_models`.
    CacheStats(aurion_l6_readmodels::cache::CacheStats),
    /// The answer of `compare_periods`.
    ComparisonTable(aurion_l6_readmodels::compare::ComparisonTable),
    /// The answer of `chart_series`.
    ChartSeries(aurion_l6_readmodels::charts::ChartSeries),
    /// The answer of `cash_flow_statement`.
    CashFlow(aurion_l6_readmodels::cash_flow::CashFlowReport),
    /// The answer of `save_skill`.
    Skill(aurion_l5_review::matcher::SkillView),
    /// The answer of `list_skills`.
    SkillList(aurion_l5_review::matcher::SkillListView),
    /// The answer of `propose_from_skills`.
    SkillRun(aurion_l5_review::matcher::SkillRunView),
    /// The answer of `save_recurring_journal`.
    RecurringJournal(RecurringJournalRecord),
    /// The answer of `list_recurring_journals`.
    RecurringJournalList(Vec<RecurringJournalRecord>),
    /// The answer of `run_recurring_journals`.
    RecurringRun(aurion_l5_review::matcher::RecurringRunView),
    /// The answer of `list_audit_events`.
    AuditLog(AuditLogView),
    /// The answer of `save_budget`.
    BudgetSaved(aurion_l5_review::matcher::BudgetSavedView),
    /// The answer of `budget_against_actual`.
    BudgetReport(aurion_l5_review::matcher::BudgetReportView),
    /// The answer of `save_asset`.
    Asset(aurion_l5_review::matcher::AssetView),
    /// The answer of `list_assets`.
    AssetRegister(aurion_l5_review::matcher::AssetRegisterView),
    /// The answer of `prepare_depreciation`.
    DepreciationRun(aurion_l5_review::matcher::DepreciationRunView),
    /// The answer of `flux_review`.
    FluxReview(aurion_l5_review::matcher::FluxReviewView),
    /// The answer of `save_flux_explanation`.
    FluxExplanationSaved(aurion_l5_review::matcher::FluxExplanationSavedView),
    /// The answer of `journal_audit`.
    JournalAudit(aurion_l5_review::matcher::JournalAuditView),
    /// The answer of `review_audit_entry`.
    AuditEntryReviewed(aurion_l5_review::matcher::AuditEntryReviewedView),
    /// The answer of `save_loss_rates`.
    LossRatesSaved(aurion_l5_review::matcher::LossRatesSavedView),
    /// The answer of `expected_credit_loss`.
    ExpectedCreditLoss(aurion_l5_review::matcher::ExpectedCreditLossView),
    /// The answer of `prepare_credit_provision`.
    CreditProvisionRun(aurion_l5_review::matcher::CreditProvisionRunView),
    /// The answer of `save_capital_project`.
    CapitalProject(aurion_l5_review::matcher::CapitalProjectView),
    /// The answer of `list_capital_projects`.
    CapitalProjects(aurion_l5_review::matcher::CapitalProjectsView),
    /// The answer of `save_driver`.
    DriverSaved(aurion_l5_review::matcher::DriverView),
    /// The answer of `save_forecast`.
    ForecastSaved(aurion_l5_review::matcher::ForecastView),
    /// The answer of `list_forecasts`.
    Forecasts(aurion_l5_review::matcher::ForecastsView),
    /// The answer of `save_scenario`.
    ScenarioSaved(aurion_l5_review::matcher::ScenarioView),
    /// The answer of `list_scenarios`.
    Scenarios(aurion_l5_review::matcher::ScenariosView),
    /// The answer of `compare_scenarios`.
    ScenarioComparison(aurion_l5_review::matcher::ScenarioComparison),
    /// The answer of `forecast_accuracy`.
    ForecastAccuracy(aurion_l5_review::matcher::AccuracyView),
    /// The answer of `save_facility`.
    FacilitySaved(aurion_l5_review::matcher::FacilityRecord),
    /// The answer of `save_covenant`.
    CovenantSaved(aurion_l5_review::matcher::CovenantRecord),
    /// The answer of `treasury_position`.
    TreasuryPosition(aurion_l6_readmodels::treasury::TreasuryPosition),
    /// The answer of `save_revenue_contract`.
    RevenueContract(aurion_l5_review::matcher::RevenueContractView),
    /// The answer of `list_revenue_contracts`.
    RevenueContracts(aurion_l5_review::matcher::RevenueContractsView),
    /// The answer of `prepare_recognition`.
    RecognitionRun(aurion_l5_review::matcher::RecognitionRunView),
    /// The answer of `save_capital_structure`.
    CapitalStructureSaved(aurion_l5_review::matcher::CapitalStructureRecord),
    /// The answer of `capital_structure`.
    CapitalStructure(Box<aurion_l5_review::matcher::CapitalStructureView>),
    /// The answer of `returns_and_eva`.
    Returns(Box<aurion_l5_review::matcher::ReturnsView>),
    /// The answer of `save_tax_computation` and `tax_computation`.
    TaxComputation(Box<aurion_l5_review::matcher::TaxComputationView>),
    /// The answer of `prepare_tax_journal`.
    TaxJournalRun(aurion_l5_review::matcher::TaxJournalRunView),
    /// The answer of `command_centre`.
    CommandCentre(aurion_l6_readmodels::command_centre::CommandCentreView),
    /// The answer of `spend_review`.
    SpendReview(aurion_l6_readmodels::spend::SpendView),
    /// The answer of `save_earnings_map`.
    EarningsMapSaved(aurion_l5_review::matcher::EarningsMapRecord),
    /// The answer of `earnings_quality`.
    EarningsQuality(Box<aurion_l6_readmodels::earnings_quality::EarningsQualityView>),
    /// The answer of `board_pack`, `save_board_commentary` and `mark_board_pack_final`.
    BoardPack(Box<aurion_l5_review::matcher::BoardPackView>),
    /// The answer of `save_valuation`.
    ValuationSaved(aurion_l5_review::matcher::ValuationRecord),
    /// The answer of `list_valuations`.
    Valuations(aurion_l5_review::matcher::ValuationsView),
    /// The answer of `valuation_range`.
    ValuationRange(Box<aurion_l6_readmodels::valuation::ValuationView>),
    /// The answer of `model_register`.
    ModelRegister(aurion_l5_review::matcher::ModelRegisterView),
    /// The answer of `review_model`.
    ModelReviewed(aurion_l5_review::matcher::ModelReviewedView),
    /// The answer of `controls`, `save_control`, `record_control_test` and `certify_controls`.
    Controls(Box<aurion_l5_review::matcher::ControlsView>),
    /// The answer of `unit_economics`.
    UnitEconomics(Box<aurion_l6_readmodels::unit_economics::UnitEconomicsView>),
    /// The answer of `save_fair_value`.
    FairValue(Box<aurion_l5_review::matcher::FairValueView>),
    /// The answer of `list_fair_values`.
    FairValues(aurion_l5_review::matcher::FairValuesView),
    /// The answer of `prepare_remeasurement`.
    RemeasurementRun(Box<aurion_l5_review::matcher::RemeasurementRunView>),
    /// The answer of `save_distributable_map`.
    DistributableMapSaved(aurion_l5_review::matcher::DistributableMapRecord),
    /// The answer of `save_shareholder_return`.
    ShareholderReturn(Box<aurion_l5_review::matcher::ShareholderReturnView>),
    /// The answer of `shareholder_returns`.
    ShareholderReturns(aurion_l5_review::matcher::ShareholderReturnsView),
    /// The answer of `prepare_dividend`.
    DividendRun(Box<aurion_l5_review::matcher::DividendRunView>),
    /// The answer of `save_deal`.
    DealSaved(Box<aurion_l5_review::matcher::DealRecord>),
    /// The answer of `mergers`.
    Mergers(Box<aurion_l6_readmodels::mergers::MergersView>),
    /// The answer of `save_rate_basis`.
    RateBasisSaved(aurion_l5_review::matcher::RateBasisSavedView),
    /// The answer of `market_risk`.
    MarketRisk(Box<aurion_l5_review::matcher::MarketRiskView>),
    /// The answer of `save_simulation`.
    SimulationSaved(Box<aurion_l5_review::matcher::SimulationView>),
    /// The answer of `list_simulations`.
    Simulations(aurion_l5_review::matcher::SimulationsView),
    /// The answer of `run_simulation`.
    SimulationRun(Box<aurion_l5_review::matcher::SimulationRunView>),
    /// The answer of `pricing_margins`.
    PricingMargins(Box<aurion_l6_readmodels::pricing::PricingView>),
    /// The answer of `revenue_bridge`.
    RevenueBridge(Box<aurion_l6_readmodels::bridges::BridgeView>),
    /// The answer of `save_benchmark`.
    BenchmarkSaved(Box<aurion_l5_review::matcher::BenchmarkRecord>),
    /// The answer of `benchmarks`.
    Benchmarks(Box<aurion_l6_readmodels::benchmarks::BenchmarksView>),
    /// The answer of `transfer_pricing`, `save_transfer_pricing_policy` and
    /// `transfer_pricing_test`.
    TransferPricing(Box<aurion_l5_review::matcher::TransferPricingView>),
    /// The answer of `client_status`.
    ClientStatus(aurion_l6_readmodels::command_centre::ClientStatusView),
    /// The answer of `search_postings`.
    SearchPostings(aurion_l6_readmodels::search::SearchPostingsView),
    /// The answer of `sealed_ledger`, `export_sealed`, `receive_sealed` and
    /// `acknowledge_sealed`.
    SealedLedger(Box<aurion_l5_review::matcher::SealedLedgerView>),
    /// The answer of `consolidation`, `export_entity_return`, `import_entity_return` and
    /// `save_consolidation`.
    Consolidation(Box<aurion_l5_review::matcher::ConsolidationView>),
}

/// The five account types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AccountType {
    /// An asset.
    Asset,
    /// A liability.
    Liability,
    /// Equity.
    Equity,
    /// Income.
    Income,
    /// An expense.
    Expense,
}

/// A flag of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AccountFlag {
    /// The receivables control account.
    ControlAr,
    /// The payables control account.
    ControlAp,
    /// A tax control account.
    ControlTax,
    /// A bank account.
    ControlBank,
    /// A suspense account.
    Suspense,
    /// The retained-earnings account.
    RetainedEarnings,
    /// Restricted equity.
    RestrictedEquity,
}

/// The neutral analysis class of an account (D-125).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AnalysisClass {
    /// `cash`
    Cash,
    /// `trade_receivables`
    TradeReceivables,
    /// `inventory`
    Inventory,
    /// `other_current_assets`
    OtherCurrentAssets,
    /// `non_current_assets`
    NonCurrentAssets,
    /// `trade_payables`
    TradePayables,
    /// `other_current_liabilities`
    OtherCurrentLiabilities,
    /// `non_current_liabilities`
    NonCurrentLiabilities,
    /// `equity`
    Equity,
    /// `revenue`
    Revenue,
    /// `cost_of_sales`
    CostOfSales,
    /// `operating_expenses`
    OperatingExpenses,
    /// `finance_costs`
    FinanceCosts,
    /// `tax_expense`
    TaxExpense,
    /// `other_income`
    OtherIncome,
}

/// The arguments of `save_account`. Without `account_id` the save creates
/// an account; `active` false deactivates one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveAccountRequest {
    /// The account to change; absent to create one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account_id: Option<String>,
    /// The account code.
    pub code: String,
    /// The account name.
    pub name: String,
    /// The name in an alternate language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub alt_name: Option<String>,
    /// The account type.
    #[serde(rename = "type")]
    pub account_type: AccountType,
    /// The flags.
    pub flags: Vec<AccountFlag>,
    /// The neutral analysis class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub analysis_class: Option<AnalysisClass>,
    /// Whether the account accepts postings.
    pub active: bool,
}

/// An account as `list_accounts` returns it: its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AccountRecord {
    /// The account's id.
    pub account_id: String,
    /// The account code.
    pub code: String,
    /// The account name.
    pub name: String,
    /// The name in an alternate language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub alt_name: Option<String>,
    /// The account type.
    #[serde(rename = "type")]
    pub account_type: AccountType,
    /// The flags, in their declared order.
    pub flags: Vec<AccountFlag>,
    /// The neutral analysis class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub analysis_class: Option<AnalysisClass>,
    /// Whether the account accepts postings.
    pub active: bool,
}

/// What a save of master data returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MasterDataReceiptRecord {
    /// The object saved, as the audit row names it.
    pub object_ref: String,
    /// The version the save created.
    pub version: u32,
    /// The sequence number of the audit row.
    pub audit_seq: u32,
}

/// The arguments of `list_accounts`: none, every account is listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListAccountsRequest {}

/// One line of a manual journal as the UI shows it. The amount stands in
/// `debit` or in `credit`, and the other is empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct JournalLine {
    /// The account the line posts to.
    pub account_id: String,
    /// The debit amount, or empty.
    pub debit: String,
    /// The credit amount, or empty.
    pub credit: String,
    /// The line's narrative; empty when it has none.
    pub narrative: String,
}

/// The arguments of `save_manual_journal_draft`. The amounts are text as
/// typed; the book and its currency come from the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveDraftRequest {
    /// The draft to update; absent to create one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub draft_id: Option<String>,
    /// The accounting date, `YYYY-MM-DD`.
    pub date: String,
    /// The journal's narrative.
    pub narrative: String,
    /// Whether the journal belongs to the adjustment period.
    pub adjustment: bool,
    /// The lines.
    pub lines: Vec<JournalLine>,
}

/// The arguments of `save_recurring_journal`. The amounts are text as typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveRecurringJournalRequest {
    /// The recurring journal to save a new version of; absent to create one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recurring_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The narrative of each draft.
    pub narrative: String,
    /// The lines of each draft.
    pub lines: Vec<JournalLine>,
    /// The dates it falls on.
    pub schedule: aurion_l5_review::matcher::RecurringSchedule,
    /// The first date, `YYYY-MM-DD`.
    pub first_date: String,
    /// The last date, `YYYY-MM-DD`; empty when it has none.
    pub last_date: String,
    /// Whether a run makes drafts for it.
    pub enabled: bool,
}

/// The latest version of a recurring journal, with the amounts as they were typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RecurringJournalRecord {
    /// The recurring journal's id.
    pub recurring_id: String,
    /// The version, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// When this version was saved.
    pub saved_at: String,
    /// The narrative of each draft.
    pub narrative: String,
    /// The lines of each draft.
    pub lines: Vec<JournalLine>,
    /// The dates it falls on.
    pub schedule: aurion_l5_review::matcher::RecurringSchedule,
    /// The first date, `YYYY-MM-DD`.
    pub first_date: String,
    /// The last date, `YYYY-MM-DD`; empty when it has none.
    pub last_date: String,
    /// Whether a run makes drafts for it.
    pub enabled: bool,
}

/// What a draft save returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DraftReceipt {
    /// The draft's id.
    pub draft_id: String,
}

/// The arguments of `list_manual_journal_drafts`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListDraftsRequest {}

/// An unposted draft, with the amounts as they were typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DraftRecord {
    /// The draft's id.
    pub draft_id: String,
    /// The accounting date, `YYYY-MM-DD`.
    pub date: String,
    /// The journal's narrative.
    pub narrative: String,
    /// Whether the journal belongs to the adjustment period.
    pub adjustment: bool,
    /// The lines.
    pub lines: Vec<JournalLine>,
}

/// The arguments of `post_manual_journal`. The UI makes the key once per
/// entry form and reuses it when the same form is sent again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PostJournalRequest {
    /// The draft to post.
    pub draft_id: String,
    /// The key of this posting call.
    pub idempotency_key: String,
}

/// The arguments of `reverse_manual_journal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReverseJournalRequest {
    /// The posted document to reverse.
    pub document_id: String,
    /// The reversal's date, `YYYY-MM-DD`; the original's date when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub date: Option<String>,
    /// The key of this posting call.
    pub idempotency_key: String,
}

/// What a commit returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CommitReceiptRecord {
    /// The posted document.
    pub document_id: String,
    /// The code of the journal it is numbered in.
    pub journal_code: String,
    /// Its number in that journal, or inside its fiscal year when `number_prefix` is set.
    pub number: u32,
    /// The fiscal-year prefix of the number under per-year numbering; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub number_prefix: Option<String>,
    /// The sequence number of its audit row.
    pub audit_seq: u32,
    /// Whether this is the receipt of an earlier call with the same key.
    pub replayed: bool,
}

/// The arguments of `trial_balance`: both ends included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TrialBalanceRequest {
    /// The first date, `YYYY-MM-DD`.
    pub from: String,
    /// The last date, `YYYY-MM-DD`.
    pub to: String,
}

/// One row of a trial balance: the balance in its column, the other
/// column empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrialBalanceLine {
    /// The account.
    pub account_id: String,
    /// The debit balance, or empty.
    pub debit: String,
    /// The credit balance, or empty.
    pub credit: String,
}

/// A trial balance as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrialBalanceReport {
    /// The first date.
    pub from: String,
    /// The last date.
    pub to: String,
    /// One row per account with a posting in the range, in code order.
    pub rows: Vec<TrialBalanceLine>,
    /// The kernel's sum of the rows, as signed text: `0.00` for a book
    /// that balances.
    pub total: String,
}

/// The arguments of `list_documents`: none, every document is listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListDocumentsRequest {}

/// A posted document as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DocumentRecord {
    /// The document's id.
    pub document_id: String,
    /// The code of the journal it is numbered in.
    pub journal_code: String,
    /// Its number in that journal.
    pub number: u32,
    /// The accounting date.
    pub date: String,
    /// The document's narrative.
    pub narrative: String,
    /// Whether the document is a reversal.
    pub reversal: bool,
    /// The document a reversal reverses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reverses_document_id: Option<String>,
    /// The document that reverses this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reversed_by: Option<String>,
    /// The provenance colour: Purple when a person wrote it, Green when a person accepted a
    /// proposal as it was, Amber when a person edited it first. Computed from the stored facts.
    pub colour: Colour,
    /// The lines, each amount in its column.
    pub lines: Vec<JournalLine>,
}

/// The arguments of `profit_and_loss`: both ends included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ProfitAndLossRequest {
    /// The first date, `YYYY-MM-DD`.
    pub from: String,
    /// The last date, `YYYY-MM-DD`.
    pub to: String,
}

/// The arguments of `balance_sheet`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BalanceSheetRequest {
    /// The date the balance sheet is as at, `YYYY-MM-DD`.
    pub as_at: String,
}

/// Which statement a cell belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StatementKind {
    /// Profit and loss.
    ProfitAndLoss,
    /// The balance sheet.
    BalanceSheet,
}

/// How a cell is shown: as it is, or with its sign turned. The kernel has
/// already written `display` accordingly; the UI never applies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PresentationSign {
    /// Shown as the signed sum.
    AsIs,
    /// Shown negated.
    Negated,
}

/// The address of a statement cell: what the UI sends back to open it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CellRef {
    /// The statement.
    pub kind: StatementKind,
    /// An account code or a fixed key such as `total.asset`.
    pub row_key: String,
    /// The first date the cell sums over, `YYYY-MM-DD`.
    pub from: String,
    /// The last date the cell sums over, `YYYY-MM-DD`.
    pub to: String,
}

/// One line of a statement as the UI shows it: the kernel's label and
/// display text, and the address to open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StatementLineRecord {
    /// The cell's address.
    pub cell: CellRef,
    /// The account's name, or a fixed English label.
    pub label: String,
    /// The text to show, written by the kernel.
    pub display: String,
    /// Whether `display` is the signed cell or its negation.
    pub presentation_sign: PresentationSign,
}

/// A profit and loss or a balance sheet: lines in order, each section
/// closed by its total line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StatementReport {
    /// Which statement.
    pub kind: StatementKind,
    /// The first date covered.
    pub from: String,
    /// The last date covered.
    pub to: String,
    /// The lines.
    pub lines: Vec<StatementLineRecord>,
}

/// A trial-balance cell to open: an account over the trial balance's dates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AccountTarget {
    /// The account.
    pub account_id: String,
    /// The first date, `YYYY-MM-DD`.
    pub from: String,
    /// The last date, `YYYY-MM-DD`.
    pub to: String,
}

/// A document to open to its postings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DocumentTarget {
    /// The posted document.
    pub document_id: String,
}

/// What a drill opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "target", content = "value", rename_all = "snake_case")]
#[ts(export)]
pub enum DrillTargetRecord {
    /// A cell of the profit and loss or the balance sheet.
    Cell(CellRef),
    /// A trial-balance cell.
    Account(AccountTarget),
    /// One document.
    Document(DocumentTarget),
}

/// The arguments of `drill_down`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DrillDownRequest {
    /// What to open.
    pub target: DrillTargetRecord,
}

/// One posting: its address, its account and its amount in its column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PostingRecord {
    /// The document the posting belongs to.
    pub document_id: String,
    /// The posting's place in the document, from 0.
    pub posting_index: u32,
    /// The account.
    pub account_id: String,
    /// The debit amount, or empty.
    pub debit: String,
    /// The credit amount, or empty.
    pub credit: String,
}

/// The postings behind a cell and their documents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DrillReport {
    /// The postings, in the kernel's order.
    pub postings: Vec<PostingRecord>,
    /// The documents of those postings, each once.
    pub documents: Vec<DocumentRecord>,
}

/// The magnitude of a count of minor units as decimal text with
/// `exponent` places, by digits alone: 5 at exponent 2 is `0.05`.
fn magnitude_text(magnitude: u64, exponent: u8) -> String {
    let digits = magnitude.to_string();
    let places = usize::from(exponent);
    if places == 0 {
        return digits;
    }
    let padded = if digits.len() <= places {
        format!("{}{digits}", "0".repeat(places + 1 - digits.len()))
    } else {
        digits
    };
    let (whole, fraction) = padded.split_at(padded.len() - places);
    format!("{whole}.{fraction}")
}

/// A signed count of minor units as display text in its column: a debit
/// (positive or zero) in the first, a credit (negative) in the second, the
/// other empty. `unsigned_abs` keeps `i64::MIN` in range.
pub fn debit_credit_text(minor: i64, exponent: u8) -> (String, String) {
    let text = magnitude_text(minor.unsigned_abs(), exponent);
    if minor < 0 {
        (String::new(), text)
    } else {
        (text, String::new())
    }
}

/// A signed count of minor units as signed display text: `-5.00`, `0.00`.
pub fn signed_text(minor: i64, exponent: u8) -> String {
    let text = magnitude_text(minor.unsigned_abs(), exponent);
    if minor < 0 { format!("-{text}") } else { text }
}

/// The kernel's signed amount of a line typed in a debit or a credit
/// column: the debit text as it is, or `-` and the credit text. A line
/// with both or neither column filled is `ShapeInvalid`. Each column holds
/// a magnitude, its side gives the sign: a typed `-` or `+` is
/// `InvalidAmount`, since a minus in Debit would otherwise post a credit.
pub fn line_amount(debit: &str, credit: &str) -> Result<MoneyText, CommandFailure> {
    if [debit, credit]
        .iter()
        .any(|column| column.starts_with(['-', '+']))
    {
        return Err(CommandFailure::new("InvalidAmount"));
    }
    let text = match (debit.is_empty(), credit.is_empty()) {
        (false, true) => debit.to_owned(),
        (true, false) => format!("-{credit}"),
        _ => return Err(CommandFailure::shape_invalid()),
    };
    Ok(MoneyText {
        text,
        currency: DEVELOPMENT_CURRENCY.to_owned(),
    })
}

/// The kernel's signed amount text split back into the debit and credit
/// columns: a leading `-` marks a credit.
pub fn line_columns(amount: &MoneyText) -> (String, String) {
    match amount.text.strip_prefix('-') {
        Some(credit) => (String::new(), credit.to_owned()),
        None => (amount.text.clone(), String::new()),
    }
}

fn parse<T: std::str::FromStr>(text: &str) -> Result<T, CommandFailure> {
    text.parse().map_err(|_| CommandFailure::shape_invalid())
}

fn counter(value: i64) -> Result<u32, CommandFailure> {
    u32::try_from(value).map_err(|_| CommandFailure::shape_invalid())
}

fn payload<T: Serialize>(arguments: &T) -> Result<CommandPayload, CommandFailure> {
    CommandPayload::of(arguments).map_err(|error| CommandFailure::new(error.code()))
}

fn read<T: for<'de> Deserialize<'de>>(outcome: &CommandOutcome) -> Result<T, CommandFailure> {
    outcome
        .read()
        .map_err(|error| CommandFailure::new(error.code()))
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

impl SaveAccountRequest {
    fn into_args(self) -> Result<SaveAccountArgs, CommandFailure> {
        let account_id = self
            .account_id
            .as_deref()
            .map(parse::<AccountId>)
            .transpose()?;
        Ok(SaveAccountArgs {
            account: AccountInput {
                account_id,
                code: self.code,
                name: self.name,
                alt_name: self.alt_name,
                account_type: account_type_in(self.account_type),
                flags: self.flags.into_iter().map(flag_in).collect::<BTreeSet<_>>(),
                analysis_class: self.analysis_class.map(class_in),
                active: self.active,
            },
        })
    }
}

impl From<Account> for AccountRecord {
    fn from(account: Account) -> Self {
        AccountRecord {
            account_id: account.account_id.to_string(),
            code: account.code,
            name: account.name,
            alt_name: account.alt_name,
            account_type: account_type_out(account.account_type),
            flags: account.flags.into_iter().map(flag_out).collect(),
            analysis_class: account.analysis_class.map(class_out),
            active: account.active,
        }
    }
}

impl JournalLine {
    pub(crate) fn into_input(self) -> Result<LineInput, CommandFailure> {
        let amount = line_amount(&self.debit, &self.credit)?;
        Ok(LineInput {
            account_id: parse(&self.account_id)?,
            amount,
            narrative: non_empty(&self.narrative),
        })
    }

    fn of_input(line: LineInput) -> Self {
        let (debit, credit) = line_columns(&line.amount);
        JournalLine {
            account_id: line.account_id.to_string(),
            debit,
            credit,
            narrative: line.narrative.unwrap_or_default(),
        }
    }
}

impl SaveDraftRequest {
    fn into_args(self) -> Result<SaveManualJournalDraftArgs, CommandFailure> {
        let draft_id = self
            .draft_id
            .as_deref()
            .map(parse::<ManualJournalDraftId>)
            .transpose()?;
        let lines = self
            .lines
            .into_iter()
            .map(JournalLine::into_input)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(SaveManualJournalDraftArgs {
            draft_id,
            date: parse::<Date>(&self.date)?,
            adjustment: self.adjustment,
            lines,
            narrative: self.narrative,
        })
    }
}

impl SaveRecurringJournalRequest {
    fn into_args(
        self,
    ) -> Result<aurion_l5_review::matcher::SaveRecurringJournalArgs, CommandFailure> {
        let lines = self
            .lines
            .into_iter()
            .map(JournalLine::into_input)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(aurion_l5_review::matcher::SaveRecurringJournalArgs {
            recurring_id: self.recurring_id,
            name: self.name,
            definition: aurion_l5_review::matcher::RecurringDefinition {
                narrative: self.narrative,
                lines,
                schedule: self.schedule,
                first_date: parse::<Date>(&self.first_date)?,
                last_date: non_empty(&self.last_date)
                    .as_deref()
                    .map(parse::<Date>)
                    .transpose()?,
                enabled: self.enabled,
            },
        })
    }
}

impl From<aurion_l5_review::matcher::RecurringJournalView> for RecurringJournalRecord {
    fn from(view: aurion_l5_review::matcher::RecurringJournalView) -> Self {
        let definition = view.definition;
        RecurringJournalRecord {
            recurring_id: view.recurring_id,
            version: view.version,
            name: view.name,
            saved_at: view.saved_at,
            narrative: definition.narrative,
            lines: definition
                .lines
                .into_iter()
                .map(JournalLine::of_input)
                .collect(),
            schedule: definition.schedule,
            first_date: definition.first_date.to_string(),
            last_date: definition
                .last_date
                .map(|date| date.to_string())
                .unwrap_or_default(),
            enabled: definition.enabled,
        }
    }
}

impl From<ManualJournalDraftView> for DraftRecord {
    fn from(draft: ManualJournalDraftView) -> Self {
        DraftRecord {
            draft_id: draft.draft_id.to_string(),
            date: draft.input.dates.date.to_string(),
            narrative: draft.input.narrative,
            adjustment: draft.input.adjustment,
            lines: draft
                .input
                .lines
                .into_iter()
                .map(JournalLine::of_input)
                .collect(),
        }
    }
}

fn key(text: String) -> Result<IdempotencyKey, CommandFailure> {
    IdempotencyKey::new(text).map_err(|_| CommandFailure::shape_invalid())
}

impl TryFrom<CommitReceipt> for CommitReceiptRecord {
    type Error = CommandFailure;

    fn try_from(receipt: CommitReceipt) -> Result<Self, Self::Error> {
        Ok(CommitReceiptRecord {
            document_id: receipt.document_id.to_string(),
            journal_code: receipt.journal_code,
            number: counter(receipt.number)?,
            number_prefix: receipt.number_prefix,
            audit_seq: counter(receipt.audit_seq)?,
            replayed: receipt.replayed,
        })
    }
}

impl TryFrom<MasterDataReceipt> for MasterDataReceiptRecord {
    type Error = CommandFailure;

    fn try_from(receipt: MasterDataReceipt) -> Result<Self, Self::Error> {
        Ok(MasterDataReceiptRecord {
            object_ref: receipt.object_ref,
            version: counter(receipt.version)?,
            audit_seq: counter(receipt.audit_seq)?,
        })
    }
}

impl From<TrialBalance> for TrialBalanceReport {
    fn from(balance: TrialBalance) -> Self {
        // The kernel resolves every selector to the range it covers.
        let (from, to) = range_texts(balance.selector);
        TrialBalanceReport {
            from,
            to,
            rows: balance
                .rows
                .into_iter()
                .map(|row| {
                    let (debit, credit) =
                        debit_credit_text(row.balance.minor, row.balance.currency.exponent());
                    TrialBalanceLine {
                        account_id: row.account_id.to_string(),
                        debit,
                        credit,
                    }
                })
                .collect(),
            total: signed_text(balance.total.minor, balance.total.currency.exponent()),
        }
    }
}

impl DocumentRecord {
    /// The document with its amounts at `exponent` places: a posted line
    /// carries minor units of the book's base currency and no code.
    fn of_view(document: DocumentView, exponent: u8) -> Result<Self, CommandFailure> {
        let colour = aurion_l5_review::proposal::colour_of(&document.provenance);
        let header = document.intent.header;
        Ok(DocumentRecord {
            document_id: document.document_id.to_string(),
            journal_code: document.journal_code,
            number: counter(document.number)?,
            date: header.dates.date.to_string(),
            narrative: header.narrative,
            reversal: header.reversal,
            reverses_document_id: header.reverses_document_id.map(|id| id.to_string()),
            reversed_by: document.reversed_by.map(|id| id.to_string()),
            colour,
            lines: document
                .intent
                .lines
                .into_iter()
                .map(|line| {
                    let (debit, credit) = debit_credit_text(line.amount_minor, exponent);
                    JournalLine {
                        account_id: line.account_id.to_string(),
                        debit,
                        credit,
                        narrative: line.narrative.unwrap_or_default(),
                    }
                })
                .collect(),
        })
    }
}

impl From<posting::StatementKind> for StatementKind {
    fn from(kind: posting::StatementKind) -> Self {
        match kind {
            posting::StatementKind::ProfitAndLoss => StatementKind::ProfitAndLoss,
            posting::StatementKind::BalanceSheet => StatementKind::BalanceSheet,
        }
    }
}

impl From<StatementKind> for posting::StatementKind {
    fn from(kind: StatementKind) -> Self {
        match kind {
            StatementKind::ProfitAndLoss => posting::StatementKind::ProfitAndLoss,
            StatementKind::BalanceSheet => posting::StatementKind::BalanceSheet,
        }
    }
}

impl From<posting::PresentationSign> for PresentationSign {
    fn from(sign: posting::PresentationSign) -> Self {
        match sign {
            posting::PresentationSign::AsIs => PresentationSign::AsIs,
            posting::PresentationSign::Negated => PresentationSign::Negated,
        }
    }
}

/// The dates of a selector. The kernel resolves a year, a month or a slice to
/// its range before it answers, so the answers carry a range.
fn range_texts(selector: PeriodSelector) -> (String, String) {
    match selector {
        PeriodSelector::Range(range) => (range.start.to_string(), range.end.to_string()),
        _ => (String::new(), String::new()),
    }
}

fn selector_of(from: &str, to: &str) -> Result<PeriodSelector, CommandFailure> {
    Ok(PeriodSelector::Range(DateRange {
        start: parse(from)?,
        end: parse(to)?,
    }))
}

impl From<StatementCellRef> for CellRef {
    fn from(cell: StatementCellRef) -> Self {
        let (from, to) = range_texts(cell.selector);
        CellRef {
            kind: cell.kind.into(),
            row_key: cell.row_key,
            from,
            to,
        }
    }
}

impl CellRef {
    fn into_kernel(self) -> Result<StatementCellRef, CommandFailure> {
        Ok(StatementCellRef {
            kind: self.kind.into(),
            row_key: self.row_key,
            selector: selector_of(&self.from, &self.to)?,
        })
    }
}

impl From<Statement> for StatementReport {
    fn from(statement: Statement) -> Self {
        let (from, to) = range_texts(statement.selector);
        StatementReport {
            kind: statement.kind.into(),
            from,
            to,
            lines: statement
                .lines
                .into_iter()
                .map(|line| StatementLineRecord {
                    cell: line.cell.into(),
                    label: line.label,
                    display: line.display.text,
                    presentation_sign: line.presentation_sign.into(),
                })
                .collect(),
        }
    }
}

impl DrillTargetRecord {
    fn into_kernel(self) -> Result<DrillTarget, CommandFailure> {
        Ok(match self {
            DrillTargetRecord::Cell(cell) => DrillTarget::Cell(cell.into_kernel()?),
            DrillTargetRecord::Account(target) => DrillTarget::Account(
                parse::<AccountId>(&target.account_id)?,
                selector_of(&target.from, &target.to)?,
            ),
            DrillTargetRecord::Document(target) => {
                DrillTarget::Document(parse::<DocumentId>(&target.document_id)?)
            }
        })
    }
}

impl DrillReport {
    /// The drill with its amounts at `exponent` places.
    fn of_result(result: DrillResult, exponent: u8) -> Result<Self, CommandFailure> {
        Ok(DrillReport {
            postings: result
                .postings
                .into_iter()
                .map(|posting| {
                    let (debit, credit) = debit_credit_text(posting.line.amount_minor, exponent);
                    PostingRecord {
                        document_id: posting.reference.document_id.to_string(),
                        posting_index: posting.reference.posting_index,
                        account_id: posting.line.account_id.to_string(),
                        debit,
                        credit,
                    }
                })
                .collect(),
            documents: result
                .documents
                .into_iter()
                .map(|document| DocumentRecord::of_view(document, exponent))
                .collect::<Result<Vec<_>, _>>()?,
        })
    }
}

/// The base currency's exponent. The development book's currency is fixed
/// (S01 and S02), and the UI never names one.
fn base_exponent() -> Result<u8, CommandFailure> {
    aurion_money::currency(DEVELOPMENT_CURRENCY)
        .map(|currency| currency.exponent())
        .map_err(|error| CommandFailure::new(error.code()))
}

/// What `save_manual_journal_draft` returns: the bare id, or an object
/// that holds it. The handler's choice is not in the contract index.
#[derive(Deserialize)]
#[serde(untagged)]
enum DraftIdOutcome {
    Bare(ManualJournalDraftId),
    Object { draft_id: ManualJournalDraftId },
}

impl CommandArgs {
    /// The command this variant calls.
    pub fn name(&self) -> CommandName {
        match self {
            CommandArgs::Selfcheck(_) => CommandName::Selfcheck,
            CommandArgs::SaveAccount(_) => CommandName::SaveAccount,
            CommandArgs::ListAccounts(_) => CommandName::ListAccounts,
            CommandArgs::SaveManualJournalDraft(_) => CommandName::SaveManualJournalDraft,
            CommandArgs::ListManualJournalDrafts(_) => CommandName::ListManualJournalDrafts,
            CommandArgs::PostManualJournal(_) => CommandName::PostManualJournal,
            CommandArgs::ReverseManualJournal(_) => CommandName::ReverseManualJournal,
            CommandArgs::TrialBalance(_) => CommandName::TrialBalance,
            CommandArgs::ListDocuments(_) => CommandName::ListDocuments,
            CommandArgs::ProfitAndLoss(_) => CommandName::ProfitAndLoss,
            CommandArgs::BalanceSheet(_) => CommandName::BalanceSheet,
            CommandArgs::DrillDown(_) => CommandName::DrillDown,
            CommandArgs::CreateVault(_) => CommandName::CreateVault,
            CommandArgs::OpenVault(_) => CommandName::OpenVault,
            CommandArgs::CloseVault(_) => CommandName::CloseVault,
            CommandArgs::BackupVault(_) => CommandName::BackupVault,
            CommandArgs::RestoreVault(_) => CommandName::RestoreVault,
            CommandArgs::AcceptRestore(_) => CommandName::AcceptRestore,
            CommandArgs::SaveVaultSetting(_) => CommandName::SaveVaultSetting,
            CommandArgs::SaveContact(_) => CommandName::SaveContact,
            CommandArgs::ListContacts(_) => CommandName::ListContacts,
            CommandArgs::SaveTaxCode(_) => CommandName::SaveTaxCode,
            CommandArgs::ListTaxCodes(_) => CommandName::ListTaxCodes,
            CommandArgs::RecordFxRate(_) => CommandName::RecordFxRate,
            CommandArgs::ListFxRates(_) => CommandName::ListFxRates,
            CommandArgs::PostFxRealisation(_) => CommandName::PostFxRealisation,
            CommandArgs::PostRevaluation(_) => CommandName::PostRevaluation,
            CommandArgs::EnableSecondBook(_) => CommandName::EnableSecondBook,
            CommandArgs::SecondBooks(_) => CommandName::SecondBooks,
            CommandArgs::LaterFeatures(_) => CommandName::LaterFeatures,
            CommandArgs::DeclareGroupBook(_) => CommandName::DeclareGroupBook,
            CommandArgs::GroupStatus(_) => CommandName::GroupStatus,
            CommandArgs::PostElimination(_) => CommandName::PostElimination,
            CommandArgs::SaveDocumentDraft(_) => CommandName::SaveDocumentDraft,
            CommandArgs::PreviewDocument(_) => CommandName::PreviewDocument,
            CommandArgs::PostDocument(_) => CommandName::PostDocument,
            CommandArgs::ReverseDocument(_) => CommandName::ReverseDocument,
            CommandArgs::ListOpenItems(_) => CommandName::ListOpenItems,
            CommandArgs::Allocate(_) => CommandName::Allocate,
            CommandArgs::Unallocate(_) => CommandName::Unallocate,
            CommandArgs::AgedList(_) => CommandName::AgedList,
            CommandArgs::ImportBankCsv(_) => CommandName::ImportBankCsv,
            CommandArgs::ListStatementLines(_) => CommandName::ListStatementLines,
            CommandArgs::CodeStatementLine(_) => CommandName::CodeStatementLine,
            CommandArgs::FindCandidates(_) => CommandName::FindCandidates,
            CommandArgs::ConfirmMatch(_) => CommandName::ConfirmMatch,
            CommandArgs::Unmatch(_) => CommandName::Unmatch,
            CommandArgs::SaveReconciliation(_) => CommandName::SaveReconciliation,
            CommandArgs::ListReconciliations(_) => CommandName::ListReconciliations,
            CommandArgs::FinaliseReconciliation(_) => CommandName::FinaliseReconciliation,
            CommandArgs::CreateFiscalYear(_) => CommandName::CreateFiscalYear,
            CommandArgs::ListFiscalYears(_) => CommandName::ListFiscalYears,
            CommandArgs::LedgerPolicy(_) => CommandName::LedgerPolicy,
            CommandArgs::ApplyLedgerPolicy(_) => CommandName::ApplyLedgerPolicy,
            CommandArgs::InstallPack(_) => CommandName::InstallPack,
            CommandArgs::PinPackSet(_) => CommandName::PinPackSet,
            CommandArgs::DriftReport(_) => CommandName::DriftReport,
            CommandArgs::ListPacks(_) => CommandName::ListPacks,
            CommandArgs::RuleInForce(_) => CommandName::RuleInForce,
            CommandArgs::ListRuleVersions(_) => CommandName::ListRuleVersions,
            CommandArgs::PackInfo(_) => CommandName::PackInfo,
            CommandArgs::StatutoryCalendar(_) => CommandName::StatutoryCalendar,
            CommandArgs::CheckPartyIdentifier(_) => CommandName::CheckPartyIdentifier,
            CommandArgs::DocumentTax(_) => CommandName::DocumentTax,
            CommandArgs::ReproduceDocument(_) => CommandName::ReproduceDocument,
            CommandArgs::GetReturnDraft(_) => CommandName::GetReturnDraft,
            CommandArgs::PrepareReturn(_) => CommandName::PrepareReturn,
            CommandArgs::WriteVatHandoff(_) => CommandName::WriteVatHandoff,
            CommandArgs::CheckVatHandoff(_) => CommandName::CheckVatHandoff,
            CommandArgs::ListRegisters(_) => CommandName::ListRegisters,
            CommandArgs::AccountantChecklist(_) => CommandName::AccountantChecklist,
            CommandArgs::RecordDecision(_) => CommandName::RecordDecision,
            CommandArgs::SaveTracking(_) => CommandName::SaveTracking,
            CommandArgs::ListTracking(_) => CommandName::ListTracking,
            CommandArgs::ImportOpeningBalances(_) => CommandName::ImportOpeningBalances,
            CommandArgs::ListVaults(_) => CommandName::ListVaults,
            CommandArgs::LicenceStatus(_) => CommandName::LicenceStatus,
            CommandArgs::EnterLicence(_) => CommandName::EnterLicence,
            CommandArgs::ImportExchangeBatch(_) => CommandName::ImportExchangeBatch,
            CommandArgs::ExchangeDrafts(_) => CommandName::ExchangeDrafts,
            CommandArgs::TakeExchangeDrafts(_) => CommandName::TakeExchangeDrafts,
            CommandArgs::AttachFile(_) => CommandName::AttachFile,
            CommandArgs::OpenAttachment(_) => CommandName::OpenAttachment,
            CommandArgs::ListAttachments(_) => CommandName::ListAttachments,
            CommandArgs::CheckAttachments(_) => CommandName::CheckAttachments,
            CommandArgs::CleanUnreferencedBlobs(_) => CommandName::CleanUnreferencedBlobs,
            CommandArgs::BuildChecklist(_) => CommandName::BuildChecklist,
            CommandArgs::CloseMonth(_) => CommandName::CloseMonth,
            CommandArgs::ExportAuditTrail(_) => CommandName::ExportAuditTrail,
            CommandArgs::ListQueue(_) => CommandName::ListQueue,
            CommandArgs::ViewProposal(_) => CommandName::ViewProposal,
            CommandArgs::Approve(_) => CommandName::Approve,
            CommandArgs::Reject(_) => CommandName::Reject,
            CommandArgs::RebuildRuleIndex(_) => CommandName::RebuildRuleIndex,
            CommandArgs::ProposeFromRules(_) => CommandName::ProposeFromRules,
            CommandArgs::ProposeFromMatches(_) => CommandName::ProposeFromMatches,
            CommandArgs::ListMatchProposals(_) => CommandName::ListMatchProposals,
            CommandArgs::ApproveMatch(_) => CommandName::ApproveMatch,
            CommandArgs::BatchApprove(_) => CommandName::BatchApprove,
            CommandArgs::ReverseBatch(_) => CommandName::ReverseBatch,
            CommandArgs::SetAirGap(_) => CommandName::SetAirGap,
            CommandArgs::AirGapState(_) => CommandName::AirGapState,
            CommandArgs::AddDestination(_) => CommandName::AddDestination,
            CommandArgs::AllowList(_) => CommandName::AllowList,
            CommandArgs::ClassifyWithModel(_) => CommandName::ClassifyWithModel,
            CommandArgs::ComputeRatios(_) => CommandName::ComputeRatios,
            CommandArgs::ActivityStatistics(_) => CommandName::ActivityStatistics,
            CommandArgs::RebuildReadModels(_) => CommandName::RebuildReadModels,
            CommandArgs::ComparePeriods(_) => CommandName::ComparePeriods,
            CommandArgs::ChartSeries(_) => CommandName::ChartSeries,
            CommandArgs::CashFlowStatement(_) => CommandName::CashFlowStatement,
            CommandArgs::SaveSkill(_) => CommandName::SaveSkill,
            CommandArgs::ListSkills(_) => CommandName::ListSkills,
            CommandArgs::ProposeFromSkills(_) => CommandName::ProposeFromSkills,
            CommandArgs::SaveRecurringJournal(_) => CommandName::SaveRecurringJournal,
            CommandArgs::ListRecurringJournals(_) => CommandName::ListRecurringJournals,
            CommandArgs::RunRecurringJournals(_) => CommandName::RunRecurringJournals,
            CommandArgs::ListAuditEvents(_) => CommandName::ListAuditEvents,
            CommandArgs::SaveBudget(_) => CommandName::SaveBudget,
            CommandArgs::BudgetAgainstActual(_) => CommandName::BudgetAgainstActual,
            CommandArgs::SaveAsset(_) => CommandName::SaveAsset,
            CommandArgs::ListAssets(_) => CommandName::ListAssets,
            CommandArgs::PrepareDepreciation(_) => CommandName::PrepareDepreciation,
            CommandArgs::FluxReview(_) => CommandName::FluxReview,
            CommandArgs::SaveFluxExplanation(_) => CommandName::SaveFluxExplanation,
            CommandArgs::JournalAudit(_) => CommandName::JournalAudit,
            CommandArgs::ReviewAuditEntry(_) => CommandName::ReviewAuditEntry,
            CommandArgs::SaveLossRates(_) => CommandName::SaveLossRates,
            CommandArgs::ExpectedCreditLoss(_) => CommandName::ExpectedCreditLoss,
            CommandArgs::PrepareCreditProvision(_) => CommandName::PrepareCreditProvision,
            CommandArgs::SaveCapitalProject(_) => CommandName::SaveCapitalProject,
            CommandArgs::ListCapitalProjects(_) => CommandName::ListCapitalProjects,
            CommandArgs::SaveDriver(_) => CommandName::SaveDriver,
            CommandArgs::SaveForecast(_) => CommandName::SaveForecast,
            CommandArgs::ListForecasts(_) => CommandName::ListForecasts,
            CommandArgs::SaveScenario(_) => CommandName::SaveScenario,
            CommandArgs::ListScenarios(_) => CommandName::ListScenarios,
            CommandArgs::CompareScenarios(_) => CommandName::CompareScenarios,
            CommandArgs::ForecastAccuracy(_) => CommandName::ForecastAccuracy,
            CommandArgs::SaveFacility(_) => CommandName::SaveFacility,
            CommandArgs::SaveCovenant(_) => CommandName::SaveCovenant,
            CommandArgs::TreasuryPosition(_) => CommandName::TreasuryPosition,
            CommandArgs::SaveRevenueContract(_) => CommandName::SaveRevenueContract,
            CommandArgs::ListRevenueContracts(_) => CommandName::ListRevenueContracts,
            CommandArgs::PrepareRecognition(_) => CommandName::PrepareRecognition,
            CommandArgs::SaveCapitalStructure(_) => CommandName::SaveCapitalStructure,
            CommandArgs::CapitalStructure(_) => CommandName::CapitalStructure,
            CommandArgs::ReturnsAndEva(_) => CommandName::ReturnsAndEva,
            CommandArgs::SaveTaxComputation(_) => CommandName::SaveTaxComputation,
            CommandArgs::TaxComputation(_) => CommandName::TaxComputation,
            CommandArgs::PrepareTaxJournal(_) => CommandName::PrepareTaxJournal,
            CommandArgs::CommandCentre(_) => CommandName::CommandCentre,
            CommandArgs::SpendReview(_) => CommandName::SpendReview,
            CommandArgs::SaveEarningsMap(_) => CommandName::SaveEarningsMap,
            CommandArgs::EarningsQuality(_) => CommandName::EarningsQuality,
            CommandArgs::BoardPack(_) => CommandName::BoardPack,
            CommandArgs::SaveBoardCommentary(_) => CommandName::SaveBoardCommentary,
            CommandArgs::MarkBoardPackFinal(_) => CommandName::MarkBoardPackFinal,
            CommandArgs::SaveValuation(_) => CommandName::SaveValuation,
            CommandArgs::ListValuations(_) => CommandName::ListValuations,
            CommandArgs::ValuationRange(_) => CommandName::ValuationRange,
            CommandArgs::ModelRegister(_) => CommandName::ModelRegister,
            CommandArgs::ReviewModel(_) => CommandName::ReviewModel,
            CommandArgs::Controls(_) => CommandName::Controls,
            CommandArgs::SaveControl(_) => CommandName::SaveControl,
            CommandArgs::RecordControlTest(_) => CommandName::RecordControlTest,
            CommandArgs::CertifyControls(_) => CommandName::CertifyControls,
            CommandArgs::UnitEconomics(_) => CommandName::UnitEconomics,
            CommandArgs::SaveFairValue(_) => CommandName::SaveFairValue,
            CommandArgs::ListFairValues(_) => CommandName::ListFairValues,
            CommandArgs::PrepareRemeasurement(_) => CommandName::PrepareRemeasurement,
            CommandArgs::SaveDistributableMap(_) => CommandName::SaveDistributableMap,
            CommandArgs::SaveShareholderReturn(_) => CommandName::SaveShareholderReturn,
            CommandArgs::ShareholderReturns(_) => CommandName::ShareholderReturns,
            CommandArgs::PrepareDividend(_) => CommandName::PrepareDividend,
            CommandArgs::SaveDeal(_) => CommandName::SaveDeal,
            CommandArgs::Mergers(_) => CommandName::Mergers,
            CommandArgs::SaveRateBasis(_) => CommandName::SaveRateBasis,
            CommandArgs::MarketRisk(_) => CommandName::MarketRisk,
            CommandArgs::SaveSimulation(_) => CommandName::SaveSimulation,
            CommandArgs::ListSimulations(_) => CommandName::ListSimulations,
            CommandArgs::RunSimulation(_) => CommandName::RunSimulation,
            CommandArgs::PricingMargins(_) => CommandName::PricingMargins,
            CommandArgs::RevenueBridge(_) => CommandName::RevenueBridge,
            CommandArgs::SaveBenchmark(_) => CommandName::SaveBenchmark,
            CommandArgs::Benchmarks(_) => CommandName::Benchmarks,
            CommandArgs::TransferPricing(_) => CommandName::TransferPricing,
            CommandArgs::SaveTransferPricingPolicy(_) => CommandName::SaveTransferPricingPolicy,
            CommandArgs::TransferPricingTest(_) => CommandName::TransferPricingTest,
            CommandArgs::ClientStatus(_) => CommandName::ClientStatus,
            CommandArgs::SearchPostings(_) => CommandName::SearchPostings,
            CommandArgs::SealedLedger(_) => CommandName::SealedLedger,
            CommandArgs::ExportSealed(_) => CommandName::ExportSealed,
            CommandArgs::ReceiveSealed(_) => CommandName::ReceiveSealed,
            CommandArgs::AcknowledgeSealed(_) => CommandName::AcknowledgeSealed,
            CommandArgs::Consolidation(_) => CommandName::Consolidation,
            CommandArgs::ExportEntityReturn(_) => CommandName::ExportEntityReturn,
            CommandArgs::ImportEntityReturn(_) => CommandName::ImportEntityReturn,
            CommandArgs::SaveConsolidation(_) => CommandName::SaveConsolidation,
            CommandArgs::ExitCashScheme(_) => CommandName::ExitCashScheme,
            CommandArgs::SetLockDate(_) => CommandName::SetLockDate,
            CommandArgs::BuildYearEndClose(_) => CommandName::BuildYearEndClose,
            CommandArgs::CloseYear(_) => CommandName::CloseYear,
            CommandArgs::ReopenYear(_) => CommandName::ReopenYear,
            CommandArgs::DefineStatutoryPeriod(_) => CommandName::DefineStatutoryPeriod,
            CommandArgs::ListStatutoryPeriods(_) => CommandName::ListStatutoryPeriods,
            CommandArgs::TransitionStatutoryPeriod(_) => CommandName::TransitionStatutoryPeriod,
            CommandArgs::DefineManagementSlice(_) => CommandName::DefineManagementSlice,
            CommandArgs::ListManagementSlices(_) => CommandName::ListManagementSlices,
            CommandArgs::ReopenReconciliation(_) => CommandName::ReopenReconciliation,
            CommandArgs::AddUser(_) => CommandName::AddUser,
            CommandArgs::ListUsers(_) => CommandName::ListUsers,
            CommandArgs::DisableUser(_) => CommandName::DisableUser,
            CommandArgs::SetRole(_) => CommandName::SetRole,
            CommandArgs::ChangePassphrase(_) => CommandName::ChangePassphrase,
            CommandArgs::RemoveKeySlot(_) => CommandName::RemoveKeySlot,
        }
    }

    /// The request `l4.commands.dispatch` takes: the command, the payload
    /// of the handler's argument struct and the session. Text that is not
    /// an id, a date or a key is `ShapeInvalid` before any dispatch.
    pub fn into_request(
        self,
        session_id: Option<String>,
    ) -> Result<CommandRequest, CommandFailure> {
        let command = self.name();
        let payload = match self {
            CommandArgs::Selfcheck(request) => payload(&request)?,
            CommandArgs::SaveAccount(request) => payload(&request.into_args()?)?,
            CommandArgs::ListAccounts(ListAccountsRequest {}) => {
                payload(&ListAccountsArgs::default())?
            }
            CommandArgs::SaveManualJournalDraft(request) => payload(&request.into_args()?)?,
            CommandArgs::ListManualJournalDrafts(ListDraftsRequest {}) => {
                payload(&ListManualJournalDraftsArgs {})?
            }
            CommandArgs::PostManualJournal(request) => payload(&PostManualJournalArgs {
                draft_id: parse(&request.draft_id)?,
                idempotency_key: key(request.idempotency_key)?,
            })?,
            CommandArgs::ReverseManualJournal(request) => payload(&ReverseManualJournalArgs {
                document_id: parse::<DocumentId>(&request.document_id)?,
                date: request.date.as_deref().map(parse::<Date>).transpose()?,
                idempotency_key: key(request.idempotency_key)?,
            })?,
            CommandArgs::TrialBalance(request) => payload(&TrialBalanceArgs {
                selector: PeriodSelector::Range(DateRange {
                    start: parse(&request.from)?,
                    end: parse(&request.to)?,
                }),
            })?,
            CommandArgs::ListDocuments(ListDocumentsRequest {}) => {
                payload(&ListDocumentsArgs::default())?
            }
            CommandArgs::ProfitAndLoss(request) => payload(&ProfitAndLossArgs {
                selector: selector_of(&request.from, &request.to)?,
            })?,
            CommandArgs::BalanceSheet(request) => payload(&BalanceSheetArgs {
                as_at: parse(&request.as_at)?,
            })?,
            CommandArgs::DrillDown(request) => payload(&DrillDownArgs {
                target: request.target.into_kernel()?,
            })?,
            // The vault arguments carry no amount, so the L4 structs cross
            // the channel as they are.
            CommandArgs::CreateVault(args) => payload(&args)?,
            CommandArgs::OpenVault(args) => payload(&args)?,
            CommandArgs::CloseVault(args) => payload(&args)?,
            CommandArgs::BackupVault(args) => payload(&args)?,
            CommandArgs::RestoreVault(args) => payload(&args)?,
            CommandArgs::AcceptRestore(args) => payload(&args)?,
            CommandArgs::SaveVaultSetting(args) => payload(&args)?,
            CommandArgs::SaveContact(request) => payload(&request.into_args()?)?,
            CommandArgs::ListContacts(request) => payload(&request.into_args())?,
            CommandArgs::SaveTaxCode(request) => payload(&request.into_args()?)?,
            CommandArgs::ListTaxCodes(request) => payload(&request.into_args())?,
            CommandArgs::RecordFxRate(request) => payload(&request.into_args()?)?,
            CommandArgs::ListFxRates(_) => payload(&aurion_l4_practice::commands::args::ListFxRatesArgs {})?,
            CommandArgs::PostFxRealisation(request) => payload(&request.into_args()?)?,
            CommandArgs::PostRevaluation(request) => payload(&request.into_args()?)?,
            CommandArgs::EnableSecondBook(request) => payload(&request.into_args()?)?,
            CommandArgs::SecondBooks(_) => payload(&aurion_l4_practice::commands::args::SecondBooksArgs {})?,
            CommandArgs::LaterFeatures(_) => payload(&aurion_l4_practice::commands::args::LaterFeaturesArgs {})?,
            CommandArgs::DeclareGroupBook(_) | CommandArgs::GroupStatus(_) => {
                payload(&aurion_l4_practice::commands::args::GroupBookArgs {})?
            }
            CommandArgs::PostElimination(request) => payload(&request.into_args()?)?,
            CommandArgs::SaveDocumentDraft(request) => payload(&request.into_args()?)?,
            CommandArgs::PreviewDocument(request) => payload(&request.into_args()?)?,
            CommandArgs::PostDocument(request) => payload(&request.into_args()?)?,
            CommandArgs::ReverseDocument(request) => payload(&request.into_args()?)?,
            CommandArgs::ListOpenItems(request) => payload(&request.into_args()?)?,
            CommandArgs::Allocate(request) => payload(&request.into_args()?)?,
            CommandArgs::Unallocate(request) => payload(&request.into_args()?)?,
            CommandArgs::AgedList(request) => payload(&request.into_args()?)?,
            CommandArgs::ImportBankCsv(request) => payload(&request.into_args()?)?,
            CommandArgs::ListStatementLines(request) => payload(&request.into_args()?)?,
            CommandArgs::CodeStatementLine(request) => payload(&request.into_args()?)?,
            CommandArgs::FindCandidates(request) => payload(&request.into_args()?)?,
            CommandArgs::ConfirmMatch(request) => payload(&request.into_args()?)?,
            CommandArgs::Unmatch(request) => payload(&request.into_args()?)?,
            CommandArgs::SaveReconciliation(request) => payload(&request.into_args()?)?,
            CommandArgs::ListReconciliations(request) => payload(&request.into_args()?)?,
            CommandArgs::FinaliseReconciliation(request) => payload(&request.into_args()?)?,
            CommandArgs::CreateFiscalYear(request) => payload(&request.into_args()?)?,
            CommandArgs::ListFiscalYears(request) => payload(&request.into_args())?,
            CommandArgs::LedgerPolicy(request) => payload(&request.into_args()?)?,
            CommandArgs::ApplyLedgerPolicy(request) => payload(&request.into_args())?,
            CommandArgs::InstallPack(request) => payload(&request)?,
            CommandArgs::PinPackSet(request) => payload(&request)?,
            CommandArgs::DriftReport(request) => payload(&request)?,
            CommandArgs::ListPacks(request) => payload(&request)?,
            CommandArgs::RuleInForce(request) => payload(&request)?,
            CommandArgs::ListRuleVersions(request) => payload(&request)?,
            CommandArgs::PackInfo(request) => payload(&request)?,
            CommandArgs::StatutoryCalendar(request) => payload(&request)?,
            CommandArgs::CheckPartyIdentifier(request) => payload(&request)?,
            CommandArgs::DocumentTax(request) => payload(&request)?,
            CommandArgs::ReproduceDocument(request) => payload(&request)?,
            CommandArgs::GetReturnDraft(request) => payload(&request)?,
            CommandArgs::PrepareReturn(request) => payload(&request)?,
            CommandArgs::WriteVatHandoff(request) => payload(&request)?,
            CommandArgs::CheckVatHandoff(request) => payload(&request)?,
            CommandArgs::ListRegisters(request) => payload(&request)?,
            CommandArgs::AccountantChecklist(request) => payload(&request)?,
            CommandArgs::RecordDecision(request) => payload(&request)?,
            CommandArgs::SaveTracking(request) => payload(&request.into_args()?)?,
            CommandArgs::ListTracking(request) => payload(&request.into_args())?,
            CommandArgs::ImportOpeningBalances(request) => payload(&request.into_args()?)?,
            CommandArgs::ListVaults(_) => payload(&aurion_l4_practice::commands::ListVaultsArgs {})?,
            CommandArgs::LicenceStatus(_) => payload(&aurion_l4_practice::licensing::LicenceStatusArgs {})?,
            CommandArgs::EnterLicence(args) => payload(&args)?,
            CommandArgs::ImportExchangeBatch(args) => payload(&args)?,
            CommandArgs::ExchangeDrafts(_) => payload(&aurion_l4_practice::exchange::ExchangeDraftsArgs {})?,
            CommandArgs::TakeExchangeDrafts(args) => payload(&args)?,
            CommandArgs::AttachFile(request) => payload(&request.into_args()?)?,
            CommandArgs::OpenAttachment(request) => payload(&request.into_args()?)?,
            CommandArgs::ListAttachments(request) => payload(&request.into_args()?)?,
            CommandArgs::CheckAttachments(_) => {
                payload(&aurion_l4_practice::commands::CheckAttachmentsArgs {})?
            }
            CommandArgs::CleanUnreferencedBlobs(_) => {
                payload(&aurion_l4_practice::commands::CleanBlobsArgs {})?
            }
            CommandArgs::BuildChecklist(request) => payload(&request)?,
            CommandArgs::CloseMonth(request) => payload(&request)?,
            CommandArgs::ExportAuditTrail(request) => payload(&request)?,
            CommandArgs::ListQueue(request) => payload(&request)?,
            CommandArgs::ViewProposal(request) => payload(&request)?,
            CommandArgs::Approve(request) => payload(&request)?,
            CommandArgs::Reject(request) => payload(&request)?,
            CommandArgs::RebuildRuleIndex(request) => payload(&request)?,
            CommandArgs::ProposeFromRules(request) => payload(&request)?,
            CommandArgs::ProposeFromMatches(request) => payload(&request)?,
            CommandArgs::ListMatchProposals(request) => payload(&request)?,
            CommandArgs::ApproveMatch(request) => payload(&request)?,
            CommandArgs::BatchApprove(request) => payload(&request)?,
            CommandArgs::ReverseBatch(request) => payload(&request)?,
            CommandArgs::SetAirGap(request) => payload(&request)?,
            CommandArgs::AirGapState(request) => payload(&request)?,
            CommandArgs::AddDestination(request) => payload(&request)?,
            CommandArgs::AllowList(request) => payload(&request)?,
            CommandArgs::ClassifyWithModel(request) => payload(&request)?,
            CommandArgs::ComputeRatios(request) => payload(&request)?,
            CommandArgs::ActivityStatistics(request) => payload(&request)?,
            CommandArgs::RebuildReadModels(request) => payload(&request)?,
            CommandArgs::ComparePeriods(request) => payload(&request)?,
            CommandArgs::ChartSeries(request) => payload(&request)?,
            CommandArgs::CashFlowStatement(request) => payload(&request)?,
            CommandArgs::SaveSkill(request) => payload(&request)?,
            CommandArgs::ListSkills(request) => payload(&request)?,
            CommandArgs::ProposeFromSkills(request) => payload(&request)?,
            CommandArgs::SaveRecurringJournal(request) => payload(&request.into_args()?)?,
            CommandArgs::ListRecurringJournals(request) => payload(&request)?,
            CommandArgs::RunRecurringJournals(request) => payload(&request)?,
            CommandArgs::ListAuditEvents(request) => payload(&request)?,
            CommandArgs::SaveBudget(request) => payload(&request)?,
            CommandArgs::BudgetAgainstActual(request) => payload(&request)?,
            CommandArgs::SaveAsset(request) => payload(&request)?,
            CommandArgs::ListAssets(request) => payload(&request)?,
            CommandArgs::PrepareDepreciation(request) => payload(&request)?,
            CommandArgs::FluxReview(request) => payload(&request)?,
            CommandArgs::SaveFluxExplanation(request) => payload(&request)?,
            CommandArgs::JournalAudit(request) => payload(&request)?,
            CommandArgs::ReviewAuditEntry(request) => payload(&request)?,
            CommandArgs::SaveLossRates(request) => payload(&request)?,
            CommandArgs::ExpectedCreditLoss(request) => payload(&request)?,
            CommandArgs::PrepareCreditProvision(request) => payload(&request)?,
            CommandArgs::SaveCapitalProject(request) => payload(&request)?,
            CommandArgs::ListCapitalProjects(request) => payload(&request)?,
            CommandArgs::SaveDriver(request) => payload(&request)?,
            CommandArgs::SaveForecast(request) => payload(&request)?,
            CommandArgs::ListForecasts(request) => payload(&request)?,
            CommandArgs::SaveScenario(request) => payload(&request)?,
            CommandArgs::ListScenarios(request) => payload(&request)?,
            CommandArgs::CompareScenarios(request) => payload(&request)?,
            CommandArgs::ForecastAccuracy(request) => payload(&request)?,
            CommandArgs::SaveFacility(request) => payload(&request)?,
            CommandArgs::SaveCovenant(request) => payload(&request)?,
            CommandArgs::TreasuryPosition(request) => payload(&request)?,
            CommandArgs::SaveRevenueContract(request) => payload(&request)?,
            CommandArgs::ListRevenueContracts(request) => payload(&request)?,
            CommandArgs::PrepareRecognition(request) => payload(&request)?,
            CommandArgs::SaveCapitalStructure(request) => payload(&request)?,
            CommandArgs::CapitalStructure(request) => payload(&request)?,
            CommandArgs::ReturnsAndEva(request) => payload(&request)?,
            CommandArgs::SaveTaxComputation(request) => payload(&request)?,
            CommandArgs::TaxComputation(request) => payload(&request)?,
            CommandArgs::PrepareTaxJournal(request) => payload(&request)?,
            CommandArgs::CommandCentre(request) => payload(&request)?,
            CommandArgs::SpendReview(request) => payload(&request)?,
            CommandArgs::SaveEarningsMap(request) => payload(&request)?,
            CommandArgs::EarningsQuality(request) => payload(&request)?,
            CommandArgs::BoardPack(request) => payload(&request)?,
            CommandArgs::SaveBoardCommentary(request) => payload(&request)?,
            CommandArgs::MarkBoardPackFinal(request) => payload(&request)?,
            CommandArgs::SaveValuation(request) => payload(&request)?,
            CommandArgs::ListValuations(request) => payload(&request)?,
            CommandArgs::ValuationRange(request) => payload(&request)?,
            CommandArgs::ModelRegister(request) => payload(&request)?,
            CommandArgs::ReviewModel(request) => payload(&request)?,
            CommandArgs::Controls(request) => payload(&request)?,
            CommandArgs::SaveControl(request) => payload(&request)?,
            CommandArgs::RecordControlTest(request) => payload(&request)?,
            CommandArgs::CertifyControls(request) => payload(&request)?,
            CommandArgs::UnitEconomics(request) => payload(&request)?,
            CommandArgs::SaveFairValue(request) => payload(&request)?,
            CommandArgs::ListFairValues(request) => payload(&request)?,
            CommandArgs::PrepareRemeasurement(request) => payload(&request)?,
            CommandArgs::SaveDistributableMap(request) => payload(&request)?,
            CommandArgs::SaveShareholderReturn(request) => payload(&request)?,
            CommandArgs::ShareholderReturns(request) => payload(&request)?,
            CommandArgs::PrepareDividend(request) => payload(&request)?,
            CommandArgs::SaveDeal(request) => payload(&request)?,
            CommandArgs::Mergers(request) => payload(&request)?,
            CommandArgs::SaveRateBasis(request) => payload(&request)?,
            CommandArgs::MarketRisk(request) => payload(&request)?,
            CommandArgs::SaveSimulation(request) => payload(&request)?,
            CommandArgs::ListSimulations(request) => payload(&request)?,
            CommandArgs::RunSimulation(request) => payload(&request)?,
            CommandArgs::PricingMargins(request) => payload(&request)?,
            CommandArgs::RevenueBridge(request) => payload(&request)?,
            CommandArgs::SaveBenchmark(request) => payload(&request)?,
            CommandArgs::Benchmarks(request) => payload(&request)?,
            CommandArgs::TransferPricing(request) => payload(&request)?,
            CommandArgs::SaveTransferPricingPolicy(request) => payload(&request)?,
            CommandArgs::TransferPricingTest(request) => payload(&request)?,
            CommandArgs::ClientStatus(request) => payload(&request)?,
            CommandArgs::SearchPostings(request) => payload(&request)?,
            CommandArgs::SealedLedger(request) => payload(&request)?,
            CommandArgs::ExportSealed(request) => payload(&request)?,
            CommandArgs::ReceiveSealed(request) => payload(&request)?,
            CommandArgs::AcknowledgeSealed(request) => payload(&request)?,
            CommandArgs::Consolidation(request) => payload(&request)?,
            CommandArgs::ExportEntityReturn(request) => payload(&request)?,
            CommandArgs::ImportEntityReturn(request) => payload(&request)?,
            CommandArgs::SaveConsolidation(request) => payload(&request)?,
            CommandArgs::ExitCashScheme(request) => payload(&request)?,
            CommandArgs::SetLockDate(request) => payload(&request.into_args()?)?,
            CommandArgs::BuildYearEndClose(request) => payload(&request.into_args()?)?,
            CommandArgs::CloseYear(request) => payload(&request.into_args()?)?,
            CommandArgs::ReopenYear(request) => payload(&request.into_args()?)?,
            CommandArgs::DefineStatutoryPeriod(request) => payload(&request.into_args()?)?,
            CommandArgs::ListStatutoryPeriods(request) => payload(&request.into_args()?)?,
            CommandArgs::TransitionStatutoryPeriod(request) => payload(&request.into_args()?)?,
            CommandArgs::DefineManagementSlice(request) => payload(&request.into_args()?)?,
            CommandArgs::ListManagementSlices(request) => payload(&request.into_args())?,
            CommandArgs::ReopenReconciliation(request) => payload(&request.into_args()?)?,
            CommandArgs::AddUser(request) => payload(&request.into_args())?,
            CommandArgs::ListUsers(request) => payload(&request.into_args())?,
            CommandArgs::DisableUser(request) => payload(&request.into_args()?)?,
            CommandArgs::SetRole(request) => payload(&request.into_args()?)?,
            CommandArgs::ChangePassphrase(request) => payload(&request.into_args())?,
            CommandArgs::RemoveKeySlot(request) => payload(&request.into_args()?)?,
        };
        Ok(CommandRequest {
            session_id,
            command,
            payload,
        })
    }
}

impl CommandResult {
    /// The outcome of `command` read as the kernel's result type and
    /// converted to its variant.
    pub fn of_outcome(
        command: CommandName,
        outcome: &CommandOutcome,
    ) -> Result<CommandResult, CommandFailure> {
        Ok(match command {
            CommandName::Selfcheck => CommandResult::SelfcheckReport(read(outcome)?),
            CommandName::SaveAccount => {
                CommandResult::MasterDataReceipt(read::<MasterDataReceipt>(outcome)?.try_into()?)
            }
            CommandName::ListAccounts => CommandResult::AccountList(
                read::<Vec<Account>>(outcome)?
                    .into_iter()
                    .map(AccountRecord::from)
                    .collect(),
            ),
            CommandName::SaveManualJournalDraft => {
                let draft_id = match read::<DraftIdOutcome>(outcome)? {
                    DraftIdOutcome::Bare(draft_id) | DraftIdOutcome::Object { draft_id } => {
                        draft_id
                    }
                };
                CommandResult::DraftReceipt(DraftReceipt {
                    draft_id: draft_id.to_string(),
                })
            }
            CommandName::ListManualJournalDrafts => CommandResult::DraftList(
                read::<Vec<ManualJournalDraftView>>(outcome)?
                    .into_iter()
                    .map(DraftRecord::from)
                    .collect(),
            ),
            CommandName::PostManualJournal | CommandName::ReverseManualJournal => {
                CommandResult::CommitReceipt(read::<CommitReceipt>(outcome)?.try_into()?)
            }
            CommandName::TrialBalance => {
                CommandResult::TrialBalance(read::<TrialBalance>(outcome)?.into())
            }
            CommandName::ListDocuments => {
                let exponent = base_exponent()?;
                CommandResult::DocumentList(
                    read::<Vec<DocumentView>>(outcome)?
                        .into_iter()
                        .map(|document| DocumentRecord::of_view(document, exponent))
                        .collect::<Result<Vec<_>, _>>()?,
                )
            }
            CommandName::ProfitAndLoss | CommandName::BalanceSheet => {
                CommandResult::Statement(read::<Statement>(outcome)?.into())
            }
            CommandName::DrillDown => CommandResult::Drill(DrillReport::of_result(
                read::<DrillResult>(outcome)?,
                base_exponent()?,
            )?),
            CommandName::CreateVault => CommandResult::NewVaultSession(read(outcome)?),
            CommandName::OpenVault => CommandResult::SessionView(read(outcome)?),
            CommandName::CloseVault => CommandResult::CloseReport(read(outcome)?),
            CommandName::BackupVault => CommandResult::BackupReceipt(read(outcome)?),
            CommandName::RestoreVault => CommandResult::RestoreResult(read(outcome)?),
            CommandName::AcceptRestore => CommandResult::ReplaceReceipt(read(outcome)?),
            CommandName::SaveVaultSetting => {
                CommandResult::MasterDataReceipt(read::<MasterDataReceipt>(outcome)?.try_into()?)
            }
            CommandName::SaveContact | CommandName::SaveTaxCode | CommandName::RecordFxRate | CommandName::DeclareGroupBook | CommandName::EnableSecondBook => {
                CommandResult::MasterDataReceipt(read::<MasterDataReceipt>(outcome)?.try_into()?)
            }
            CommandName::ListContacts => CommandResult::ContactList(
                read::<Vec<ContactView>>(outcome)?
                    .into_iter()
                    .map(ContactRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::ListTaxCodes => CommandResult::TaxCodeList(
                read::<Vec<TaxCodeView>>(outcome)?
                    .into_iter()
                    .map(TaxCodeRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::LaterFeatures => CommandResult::LaterFeatures(read(outcome)?),
            CommandName::GroupStatus => CommandResult::GroupStatus(read(outcome)?),
            CommandName::SecondBooks => CommandResult::SecondBookList(
                read::<Vec<aurion_l4_practice::commands::SecondBookView>>(outcome)?.into_iter().map(Into::into).collect(),
            ),
            CommandName::ListFxRates => CommandResult::FxRateList(
                read::<Vec<aurion_l1_ledger::fx::FxRate>>(outcome)?
                    .into_iter()
                    .map(crate::wire_fx::FxRateRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::SaveDocumentDraft => CommandResult::DraftReceipt(DraftReceipt {
                draft_id: read::<DraftId>(outcome)?.to_string(),
            }),
            CommandName::PreviewDocument => {
                CommandResult::DocumentPreview(read::<DocumentPreview>(outcome)?.try_into()?)
            }
            CommandName::PostDocument
            | CommandName::ReverseDocument
            | CommandName::PostFxRealisation
            | CommandName::PostRevaluation
            | CommandName::PostElimination => {
                CommandResult::CommitReceipt(read::<CommitReceipt>(outcome)?.try_into()?)
            }
            CommandName::ListOpenItems => CommandResult::OpenItemList(
                read::<Vec<OpenItem>>(outcome)?
                    .into_iter()
                    .map(OpenItemRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::Allocate | CommandName::Unallocate => {
                CommandResult::AllocationReceipt(read::<AllocationReceipt>(outcome)?.try_into()?)
            }
            CommandName::AgedList => {
                CommandResult::AgedList(read::<AgedList>(outcome)?.try_into()?)
            }
            CommandName::ImportBankCsv => {
                CommandResult::ImportResult(read::<ImportBatchResult>(outcome)?.try_into()?)
            }
            CommandName::ListStatementLines => CommandResult::StatementLineList(
                read::<Vec<StatementLineView>>(outcome)?
                    .into_iter()
                    .map(BankLineRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::CodeStatementLine => {
                CommandResult::CodingReceipt(read::<CodingReceipt>(outcome)?.try_into()?)
            }
            CommandName::FindCandidates => CommandResult::CandidateList(
                read::<Vec<MatchCandidate>>(outcome)?
                    .into_iter()
                    .map(CandidateRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::ConfirmMatch | CommandName::Unmatch => {
                CommandResult::MatchReceipt(read::<MatchId>(outcome)?.into())
            }
            CommandName::SaveReconciliation | CommandName::FinaliseReconciliation => {
                CommandResult::Reconciliation(read::<ReconciliationStatus>(outcome)?.try_into()?)
            }
            CommandName::ListReconciliations => CommandResult::ReconciliationList(
                read::<Vec<ReconciliationStatus>>(outcome)?
                    .into_iter()
                    .map(ReconciliationRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::CreateFiscalYear => CommandResult::Created(read::<FiscalYearId>(outcome)?.into()),
            CommandName::DefineStatutoryPeriod => CommandResult::Created(read::<StatutoryPeriodId>(outcome)?.into()),
            CommandName::DefineManagementSlice => CommandResult::Created(read::<ManagementSliceId>(outcome)?.into()),
            CommandName::ListFiscalYears => CommandResult::FiscalYearList(read::<FiscalYearList>(outcome)?.into()),
            CommandName::LedgerPolicy => CommandResult::LedgerPolicy(read::<LedgerPolicy>(outcome)?.into()),
            CommandName::SetLockDate => CommandResult::LockReceipt(read::<LockReceipt>(outcome)?.try_into()?),
            CommandName::BuildYearEndClose => CommandResult::ClosePreview(read::<YearEndClosePreview>(outcome)?.into()),
            CommandName::CloseYear | CommandName::ReopenYear => {
                CommandResult::CommitReceipt(read::<CommitReceipt>(outcome)?.try_into()?)
            }
            CommandName::ListStatutoryPeriods => CommandResult::StatutoryPeriodList(
                read::<Vec<StatutoryPeriodView>>(outcome)?.into_iter().map(StatutoryPeriodRecord::from).collect(),
            ),
            CommandName::TransitionStatutoryPeriod => CommandResult::StatutoryState(StatutoryStateRecord {
                state: read::<StatutoryPeriodState>(outcome)?.into(),
            }),
            CommandName::ListManagementSlices => CommandResult::ManagementSliceList(
                read::<Vec<ManagementSliceView>>(outcome)?.into_iter().map(ManagementSliceRecord::from).collect(),
            ),
            CommandName::ReopenReconciliation => {
                CommandResult::Reconciliation(read::<ReconciliationStatus>(outcome)?.try_into()?)
            }
            CommandName::ListUsers => CommandResult::UserList(
                read::<Vec<UserView>>(outcome)?
                    .into_iter()
                    .map(UserRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::InstallPack => CommandResult::PackView(read::<PackView>(outcome)?),
            CommandName::ListPacks => CommandResult::PackList(read::<Vec<PackView>>(outcome)?),
            CommandName::PinPackSet => CommandResult::PinReceipt(read::<PinReceiptView>(outcome)?),
            CommandName::DriftReport => CommandResult::DriftReport(read::<DriftReportView>(outcome)?),
            CommandName::RuleInForce => CommandResult::RuleVersionSet(read::<RuleVersionSetView>(outcome)?),
            CommandName::ListRuleVersions => CommandResult::RuleVersionList(read::<RuleVersionListView>(outcome)?),
            CommandName::PackInfo => CommandResult::PackInfo(read::<PackInfoView>(outcome)?),
            CommandName::StatutoryCalendar => CommandResult::StatutoryCalendar(read::<Vec<CalendarPeriodView>>(outcome)?),
            CommandName::CheckPartyIdentifier => CommandResult::PartyIdentifier(read::<PartyIdentifierView>(outcome)?),
            CommandName::DocumentTax => CommandResult::DocumentTax(read::<DocumentTaxView>(outcome)?),
            CommandName::GetReturnDraft | CommandName::PrepareReturn => {
                CommandResult::ReturnDraft(read::<ReturnDraftView>(outcome)?)
            }
            CommandName::WriteVatHandoff | CommandName::CheckVatHandoff => {
                CommandResult::VatHandoff(read::<VatHandoffView>(outcome)?)
            }
            CommandName::ListRegisters => CommandResult::Registers(read(outcome)?),
            CommandName::AccountantChecklist => CommandResult::AccountantChecklist(read(outcome)?),
            CommandName::RecordDecision => CommandResult::DecisionReceipt(read(outcome)?),
            CommandName::ReproduceDocument => {
                CommandResult::ReproduceDocument(read::<ReproduceView>(outcome)?)
            }
            CommandName::ListTracking => CommandResult::TrackingList(
                read::<Vec<TrackingCategory>>(outcome)?
                    .into_iter()
                    .map(TrackingCategoryRecord::from)
                    .collect(),
            ),
            CommandName::ImportOpeningBalances => {
                CommandResult::OpeningImport(read::<OpeningImportResult>(outcome)?.try_into()?)
            }
            CommandName::ListVaults => CommandResult::VaultList(read(outcome)?),
            CommandName::LicenceStatus | CommandName::EnterLicence => CommandResult::Licence(read(outcome)?),
            CommandName::ImportExchangeBatch => CommandResult::ExchangeReceipt(read(outcome)?),
            CommandName::ExchangeDrafts => CommandResult::ExchangeDrafts(read(outcome)?),
            CommandName::TakeExchangeDrafts => CommandResult::ExchangeTaken(read(outcome)?),
            CommandName::AttachFile => CommandResult::Attachment(
                read::<aurion_l2_subledger::documents::AttachmentLink>(outcome)?.try_into()?,
            ),
            CommandName::ListAttachments => CommandResult::AttachmentList(
                read::<Vec<aurion_l2_subledger::documents::AttachmentLink>>(outcome)?
                    .into_iter()
                    .map(AttachmentRecord::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            CommandName::OpenAttachment => CommandResult::OpenedAttachment(read(outcome)?),
            CommandName::CheckAttachments => CommandResult::BlobCheck(read(outcome)?),
            CommandName::CleanUnreferencedBlobs => CommandResult::BlobRemoval(read(outcome)?),
            CommandName::BuildChecklist => CommandResult::Checklist(read(outcome)?),
            CommandName::CloseMonth => CommandResult::MonthClosed(read(outcome)?),
            CommandName::ExportAuditTrail => CommandResult::AuditTrailExport(read(outcome)?),
            CommandName::ListQueue => CommandResult::ProposalQueue(read(outcome)?),
            CommandName::ViewProposal => CommandResult::Proposal(Box::new(read(outcome)?)),
            CommandName::Approve => CommandResult::Approved(read(outcome)?),
            CommandName::Reject => CommandResult::Rejected(read(outcome)?),
            CommandName::RebuildRuleIndex => CommandResult::RuleIndex(read(outcome)?),
            CommandName::ProposeFromRules => CommandResult::Proposed(read(outcome)?),
            CommandName::ProposeFromMatches => CommandResult::MatchesProposed(read(outcome)?),
            CommandName::ListMatchProposals => CommandResult::MatchProposals(read(outcome)?),
            CommandName::ApproveMatch => CommandResult::MatchApproved(read(outcome)?),
            CommandName::BatchApprove => CommandResult::BatchApproved(read(outcome)?),
            CommandName::ReverseBatch => CommandResult::BatchReversed(read(outcome)?),
            CommandName::SetAirGap | CommandName::AirGapState => CommandResult::AirGap(read(outcome)?),
            CommandName::AddDestination | CommandName::AllowList => CommandResult::Egress(read(outcome)?),
            CommandName::ClassifyWithModel => CommandResult::Classified(read(outcome)?),
            CommandName::ComputeRatios => CommandResult::RatioReport(read(outcome)?),
            CommandName::ActivityStatistics => CommandResult::ActivityStats(read(outcome)?),
            CommandName::RebuildReadModels => CommandResult::CacheStats(read(outcome)?),
            CommandName::ComparePeriods => CommandResult::ComparisonTable(read(outcome)?),
            CommandName::ChartSeries => CommandResult::ChartSeries(read(outcome)?),
            CommandName::CashFlowStatement => CommandResult::CashFlow(read(outcome)?),
            CommandName::SaveSkill => CommandResult::Skill(read(outcome)?),
            CommandName::ListSkills => CommandResult::SkillList(read(outcome)?),
            CommandName::ProposeFromSkills => CommandResult::SkillRun(read(outcome)?),
            CommandName::SaveRecurringJournal => CommandResult::RecurringJournal(
                read::<aurion_l5_review::matcher::RecurringJournalView>(outcome)?.into(),
            ),
            CommandName::ListRecurringJournals => CommandResult::RecurringJournalList(
                read::<Vec<aurion_l5_review::matcher::RecurringJournalView>>(outcome)?
                    .into_iter()
                    .map(RecurringJournalRecord::from)
                    .collect(),
            ),
            CommandName::RunRecurringJournals => CommandResult::RecurringRun(read(outcome)?),
            CommandName::ListAuditEvents => CommandResult::AuditLog(read(outcome)?),
            CommandName::SaveBudget => CommandResult::BudgetSaved(read(outcome)?),
            CommandName::BudgetAgainstActual => CommandResult::BudgetReport(read(outcome)?),
            CommandName::SaveAsset => CommandResult::Asset(read(outcome)?),
            CommandName::ListAssets => CommandResult::AssetRegister(read(outcome)?),
            CommandName::PrepareDepreciation => CommandResult::DepreciationRun(read(outcome)?),
            CommandName::FluxReview => CommandResult::FluxReview(read(outcome)?),
            CommandName::SaveFluxExplanation => {
                CommandResult::FluxExplanationSaved(read(outcome)?)
            }
            CommandName::JournalAudit => CommandResult::JournalAudit(read(outcome)?),
            CommandName::ReviewAuditEntry => CommandResult::AuditEntryReviewed(read(outcome)?),
            CommandName::SaveLossRates => CommandResult::LossRatesSaved(read(outcome)?),
            CommandName::ExpectedCreditLoss => CommandResult::ExpectedCreditLoss(read(outcome)?),
            CommandName::PrepareCreditProvision => {
                CommandResult::CreditProvisionRun(read(outcome)?)
            }
            CommandName::SaveCapitalProject => CommandResult::CapitalProject(read(outcome)?),
            CommandName::ListCapitalProjects => CommandResult::CapitalProjects(read(outcome)?),
            CommandName::SaveDriver => CommandResult::DriverSaved(read(outcome)?),
            CommandName::SaveForecast => CommandResult::ForecastSaved(read(outcome)?),
            CommandName::ListForecasts => CommandResult::Forecasts(read(outcome)?),
            CommandName::SaveScenario => CommandResult::ScenarioSaved(read(outcome)?),
            CommandName::ListScenarios => CommandResult::Scenarios(read(outcome)?),
            CommandName::CompareScenarios => CommandResult::ScenarioComparison(read(outcome)?),
            CommandName::ForecastAccuracy => CommandResult::ForecastAccuracy(read(outcome)?),
            CommandName::SaveFacility => CommandResult::FacilitySaved(read(outcome)?),
            CommandName::SaveCovenant => CommandResult::CovenantSaved(read(outcome)?),
            CommandName::TreasuryPosition => CommandResult::TreasuryPosition(read(outcome)?),
            CommandName::SaveRevenueContract => CommandResult::RevenueContract(read(outcome)?),
            CommandName::ListRevenueContracts => CommandResult::RevenueContracts(read(outcome)?),
            CommandName::PrepareRecognition => CommandResult::RecognitionRun(read(outcome)?),
            CommandName::SaveCapitalStructure => {
                CommandResult::CapitalStructureSaved(read(outcome)?)
            }
            CommandName::CapitalStructure => {
                CommandResult::CapitalStructure(Box::new(read(outcome)?))
            }
            CommandName::ReturnsAndEva => CommandResult::Returns(Box::new(read(outcome)?)),
            CommandName::SaveTaxComputation | CommandName::TaxComputation => {
                CommandResult::TaxComputation(Box::new(read(outcome)?))
            }
            CommandName::PrepareTaxJournal => CommandResult::TaxJournalRun(read(outcome)?),
            CommandName::CommandCentre => CommandResult::CommandCentre(read(outcome)?),
            CommandName::SpendReview => CommandResult::SpendReview(read(outcome)?),
            CommandName::SaveEarningsMap => CommandResult::EarningsMapSaved(read(outcome)?),
            CommandName::EarningsQuality => {
                CommandResult::EarningsQuality(Box::new(read(outcome)?))
            }
            CommandName::BoardPack
            | CommandName::SaveBoardCommentary
            | CommandName::MarkBoardPackFinal => CommandResult::BoardPack(Box::new(read(outcome)?)),
            CommandName::SaveValuation => CommandResult::ValuationSaved(read(outcome)?),
            CommandName::ListValuations => CommandResult::Valuations(read(outcome)?),
            CommandName::ValuationRange => CommandResult::ValuationRange(Box::new(read(outcome)?)),
            CommandName::ModelRegister => CommandResult::ModelRegister(read(outcome)?),
            CommandName::ReviewModel => CommandResult::ModelReviewed(read(outcome)?),
            CommandName::Controls
            | CommandName::SaveControl
            | CommandName::RecordControlTest
            | CommandName::CertifyControls => CommandResult::Controls(Box::new(read(outcome)?)),
            CommandName::UnitEconomics => CommandResult::UnitEconomics(Box::new(read(outcome)?)),
            CommandName::SaveFairValue => CommandResult::FairValue(Box::new(read(outcome)?)),
            CommandName::ListFairValues => CommandResult::FairValues(read(outcome)?),
            CommandName::PrepareRemeasurement => {
                CommandResult::RemeasurementRun(Box::new(read(outcome)?))
            }
            CommandName::SaveDistributableMap => {
                CommandResult::DistributableMapSaved(read(outcome)?)
            }
            CommandName::SaveShareholderReturn => {
                CommandResult::ShareholderReturn(Box::new(read(outcome)?))
            }
            CommandName::ShareholderReturns => CommandResult::ShareholderReturns(read(outcome)?),
            CommandName::PrepareDividend => CommandResult::DividendRun(Box::new(read(outcome)?)),
            CommandName::SaveDeal => CommandResult::DealSaved(Box::new(read(outcome)?)),
            CommandName::Mergers => CommandResult::Mergers(Box::new(read(outcome)?)),
            CommandName::SaveRateBasis => CommandResult::RateBasisSaved(read(outcome)?),
            CommandName::MarketRisk => CommandResult::MarketRisk(Box::new(read(outcome)?)),
            CommandName::SaveSimulation => CommandResult::SimulationSaved(Box::new(read(outcome)?)),
            CommandName::ListSimulations => CommandResult::Simulations(read(outcome)?),
            CommandName::RunSimulation => CommandResult::SimulationRun(Box::new(read(outcome)?)),
            CommandName::PricingMargins => CommandResult::PricingMargins(Box::new(read(outcome)?)),
            CommandName::RevenueBridge => CommandResult::RevenueBridge(Box::new(read(outcome)?)),
            CommandName::SaveBenchmark => CommandResult::BenchmarkSaved(Box::new(read(outcome)?)),
            CommandName::Benchmarks => CommandResult::Benchmarks(Box::new(read(outcome)?)),
            CommandName::TransferPricing
            | CommandName::SaveTransferPricingPolicy
            | CommandName::TransferPricingTest => {
                CommandResult::TransferPricing(Box::new(read(outcome)?))
            }
            CommandName::ClientStatus => CommandResult::ClientStatus(read(outcome)?),
            CommandName::SearchPostings => CommandResult::SearchPostings(read(outcome)?),
            CommandName::SealedLedger
            | CommandName::ExportSealed
            | CommandName::ReceiveSealed
            | CommandName::AcknowledgeSealed => {
                CommandResult::SealedLedger(Box::new(read(outcome)?))
            }
            CommandName::Consolidation
            | CommandName::ExportEntityReturn
            | CommandName::ImportEntityReturn
            | CommandName::SaveConsolidation => {
                CommandResult::Consolidation(Box::new(read(outcome)?))
            }
            CommandName::ExitCashScheme => CommandResult::CashExit(read(outcome)?),
            CommandName::ApplyLedgerPolicy
            | CommandName::SaveTracking
            | CommandName::AddUser
            | CommandName::DisableUser
            | CommandName::SetRole
            | CommandName::ChangePassphrase
            | CommandName::RemoveKeySlot => {
                CommandResult::MasterDataReceipt(read::<MasterDataReceipt>(outcome)?.try_into()?)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use aurion_l1_ledger::chart;
    use serde_json::json;

    use super::*;

    fn wire<T: Serialize>(value: &T) -> serde_json::Value {
        serde_json::to_value(value).expect("serialises")
    }

    fn args(text: serde_json::Value) -> CommandArgs {
        serde_json::from_value(text).expect("a CommandArgs")
    }

    fn line(account_id: &str, debit: &str, credit: &str, narrative: &str) -> JournalLine {
        JournalLine {
            account_id: account_id.to_owned(),
            debit: debit.to_owned(),
            credit: credit.to_owned(),
            narrative: narrative.to_owned(),
        }
    }

    fn payload_of(arguments: CommandArgs) -> Result<(CommandName, serde_json::Value), String> {
        arguments
            .into_request(Some("session-1".to_owned()))
            .map(|request| {
                assert_eq!(request.session_id.as_deref(), Some("session-1"));
                (request.command, request.payload.0)
            })
            .map_err(|failure| failure.code)
    }

    #[test]
    fn every_command_args_variant_has_its_exact_json() {
        let cases = [
            (
                CommandArgs::Selfcheck(SelfcheckRequest {}),
                json!({"command": "selfcheck", "args": {}}),
            ),
            (
                CommandArgs::SaveAccount(SaveAccountRequest {
                    account_id: Some("4".to_owned()),
                    code: "1200".to_owned(),
                    name: "Bank".to_owned(),
                    alt_name: Some("Banque".to_owned()),
                    account_type: AccountType::Asset,
                    flags: vec![AccountFlag::ControlBank],
                    analysis_class: Some(AnalysisClass::Cash),
                    active: true,
                }),
                json!({"command": "save_account", "args": {
                    "account_id": "4", "code": "1200", "name": "Bank", "alt_name": "Banque",
                    "type": "asset", "flags": ["control_bank"], "analysis_class": "cash",
                    "active": true}}),
            ),
            (
                CommandArgs::SaveAccount(SaveAccountRequest {
                    account_id: None,
                    code: "3000".to_owned(),
                    name: "Retained earnings".to_owned(),
                    alt_name: None,
                    account_type: AccountType::Equity,
                    flags: vec![AccountFlag::RetainedEarnings],
                    analysis_class: None,
                    active: false,
                }),
                json!({"command": "save_account", "args": {
                    "code": "3000", "name": "Retained earnings", "type": "equity",
                    "flags": ["retained_earnings"], "active": false}}),
            ),
            (
                CommandArgs::ListAccounts(ListAccountsRequest {}),
                json!({"command": "list_accounts", "args": {}}),
            ),
            (
                CommandArgs::SaveManualJournalDraft(SaveDraftRequest {
                    draft_id: Some("2".to_owned()),
                    date: "2030-01-05".to_owned(),
                    narrative: "Opening".to_owned(),
                    adjustment: false,
                    lines: vec![
                        line("1", "6800.00", "", "cash"),
                        line("2", "", "6800.00", ""),
                    ],
                }),
                json!({"command": "save_manual_journal_draft", "args": {
                    "draft_id": "2", "date": "2030-01-05", "narrative": "Opening",
                    "adjustment": false, "lines": [
                        {"account_id": "1", "debit": "6800.00", "credit": "", "narrative": "cash"},
                        {"account_id": "2", "debit": "", "credit": "6800.00", "narrative": ""}]}}),
            ),
            (
                CommandArgs::ListManualJournalDrafts(ListDraftsRequest {}),
                json!({"command": "list_manual_journal_drafts", "args": {}}),
            ),
            (
                CommandArgs::PostManualJournal(PostJournalRequest {
                    draft_id: "2".to_owned(),
                    idempotency_key: "k-1".to_owned(),
                }),
                json!({"command": "post_manual_journal", "args": {
                    "draft_id": "2", "idempotency_key": "k-1"}}),
            ),
            (
                CommandArgs::ReverseManualJournal(ReverseJournalRequest {
                    document_id: "7".to_owned(),
                    date: Some("2030-02-01".to_owned()),
                    idempotency_key: "k-2".to_owned(),
                }),
                json!({"command": "reverse_manual_journal", "args": {
                    "document_id": "7", "date": "2030-02-01", "idempotency_key": "k-2"}}),
            ),
            (
                CommandArgs::ReverseManualJournal(ReverseJournalRequest {
                    document_id: "7".to_owned(),
                    date: None,
                    idempotency_key: "k-3".to_owned(),
                }),
                json!({"command": "reverse_manual_journal", "args": {
                    "document_id": "7", "idempotency_key": "k-3"}}),
            ),
            (
                CommandArgs::TrialBalance(TrialBalanceRequest {
                    from: "2030-01-01".to_owned(),
                    to: "2030-12-31".to_owned(),
                }),
                json!({"command": "trial_balance", "args": {
                    "from": "2030-01-01", "to": "2030-12-31"}}),
            ),
            (
                CommandArgs::ListDocuments(ListDocumentsRequest {}),
                json!({"command": "list_documents", "args": {}}),
            ),
            (
                CommandArgs::ProfitAndLoss(ProfitAndLossRequest {
                    from: "2030-01-01".to_owned(),
                    to: "2030-01-31".to_owned(),
                }),
                json!({"command": "profit_and_loss", "args": {
                    "from": "2030-01-01", "to": "2030-01-31"}}),
            ),
            (
                CommandArgs::BalanceSheet(BalanceSheetRequest {
                    as_at: "2030-01-31".to_owned(),
                }),
                json!({"command": "balance_sheet", "args": {"as_at": "2030-01-31"}}),
            ),
            (
                CommandArgs::DrillDown(DrillDownRequest {
                    target: DrillTargetRecord::Cell(CellRef {
                        kind: StatementKind::BalanceSheet,
                        row_key: "total.asset".to_owned(),
                        from: "0001-01-01".to_owned(),
                        to: "2030-01-31".to_owned(),
                    }),
                }),
                json!({"command": "drill_down", "args": {"target": {
                    "target": "cell", "value": {"kind": "balance_sheet",
                    "row_key": "total.asset", "from": "0001-01-01", "to": "2030-01-31"}}}}),
            ),
            (
                CommandArgs::DrillDown(DrillDownRequest {
                    target: DrillTargetRecord::Account(AccountTarget {
                        account_id: "4".to_owned(),
                        from: "2030-01-01".to_owned(),
                        to: "2030-01-31".to_owned(),
                    }),
                }),
                json!({"command": "drill_down", "args": {"target": {
                    "target": "account", "value": {"account_id": "4",
                    "from": "2030-01-01", "to": "2030-01-31"}}}}),
            ),
            (
                CommandArgs::DrillDown(DrillDownRequest {
                    target: DrillTargetRecord::Document(DocumentTarget {
                        document_id: "7".to_owned(),
                    }),
                }),
                json!({"command": "drill_down", "args": {"target": {
                    "target": "document", "value": {"document_id": "7"}}}}),
            ),
            (
                CommandArgs::SaveLossRates(aurion_l5_review::matcher::SaveLossRatesArgs {
                    rates: vec!["1.50".to_owned()],
                }),
                json!({"command": "save_loss_rates", "args": {"rates": ["1.50"]}}),
            ),
            (
                CommandArgs::ExpectedCreditLoss(aurion_l5_review::matcher::ExpectedCreditLossArgs {
                    as_at: "2030-01-31".to_owned(),
                    provision_account_id: None,
                }),
                json!({"command": "expected_credit_loss", "args": {
                    "as_at": "2030-01-31", "provision_account_id": null}}),
            ),
            (
                CommandArgs::PrepareCreditProvision(
                    aurion_l5_review::matcher::PrepareCreditProvisionArgs {
                        as_at: "2030-01-31".to_owned(),
                        provision_account_id: "4".to_owned(),
                        expense_account_id: "5".to_owned(),
                        dry_run: true,
                    },
                ),
                json!({"command": "prepare_credit_provision", "args": {
                    "as_at": "2030-01-31", "provision_account_id": "4",
                    "expense_account_id": "5", "dry_run": true}}),
            ),
            (
                CommandArgs::ListCapitalProjects(
                    aurion_l5_review::matcher::ListCapitalProjectsArgs {},
                ),
                json!({"command": "list_capital_projects", "args": {}}),
            ),
            (
                CommandArgs::ListForecasts(aurion_l5_review::matcher::ListForecastsArgs {}),
                json!({"command": "list_forecasts", "args": {}}),
            ),
            (
                CommandArgs::ListScenarios(aurion_l5_review::matcher::ListScenariosArgs {}),
                json!({"command": "list_scenarios", "args": {}}),
            ),
            (
                CommandArgs::ListSimulations(aurion_l5_review::matcher::ListSimulationsArgs {}),
                json!({"command": "list_simulations", "args": {}}),
            ),
            (
                CommandArgs::TreasuryPosition(
                    aurion_l6_readmodels::treasury::TreasuryPositionArgs {
                        as_at: "2030-06-30".to_owned(),
                    },
                ),
                json!({"command": "treasury_position", "args": {"as_at": "2030-06-30"}}),
            ),
            (
                CommandArgs::CommandCentre(
                    aurion_l6_readmodels::command_centre::CommandCentreArgs {},
                ),
                json!({"command": "command_centre", "args": {}}),
            ),
            (
                CommandArgs::ClientStatus(
                    aurion_l6_readmodels::command_centre::ClientStatusArgs {},
                ),
                json!({"command": "client_status", "args": {}}),
            ),
            (
                CommandArgs::SealedLedger(aurion_l5_review::matcher::SealedLedgerArgs {}),
                json!({"command": "sealed_ledger", "args": {}}),
            ),
            (
                CommandArgs::Consolidation(aurion_l5_review::matcher::ConsolidationArgs {
                    consolidation_id: None,
                }),
                json!({"command": "consolidation", "args": {}}),
            ),
            (
                CommandArgs::SpendReview(aurion_l6_readmodels::spend::SpendReviewArgs {
                    from: None,
                    to: None,
                }),
                json!({"command": "spend_review", "args": {"from": null, "to": null}}),
            ),
            (
                CommandArgs::EarningsQuality(
                    aurion_l6_readmodels::earnings_quality::EarningsQualityArgs {
                        fiscal_year_id: "1".to_owned(),
                    },
                ),
                json!({"command": "earnings_quality", "args": {"fiscal_year_id": "1"}}),
            ),
            (
                CommandArgs::BoardPack(aurion_l5_review::matcher::BoardPackArgs {
                    fiscal_year_id: "1".to_owned(),
                    month: None,
                }),
                json!({"command": "board_pack", "args": {"fiscal_year_id": "1", "month": null}}),
            ),
            (
                CommandArgs::ValuationRange(aurion_l6_readmodels::valuation::ValuationRangeArgs {
                    valuation_id: "1".to_owned(),
                }),
                json!({"command": "valuation_range", "args": {"valuation_id": "1"}}),
            ),
            (
                CommandArgs::UnitEconomics(
                    aurion_l6_readmodels::unit_economics::UnitEconomicsArgs {
                        from: None,
                        to: None,
                        category_id: None,
                    },
                ),
                json!({"command": "unit_economics", "args": {"from": null, "to": null, "category_id": null}}),
            ),
            (
                CommandArgs::PricingMargins(aurion_l6_readmodels::pricing::PricingArgs {
                    from: None,
                    to: None,
                    category_id: None,
                    value_id: None,
                }),
                json!({"command": "pricing_margins", "args": {
                    "from": null, "to": null, "category_id": null, "value_id": null}}),
            ),
            (
                CommandArgs::RevenueBridge(aurion_l6_readmodels::bridges::BridgeArgs {
                    base_from: None,
                    base_to: None,
                    current_from: None,
                    current_to: None,
                    category_id: None,
                }),
                json!({"command": "revenue_bridge", "args": {"base_from": null, "base_to": null,
                    "current_from": null, "current_to": null, "category_id": null}}),
            ),
        ];
        for (value, text) in cases {
            assert_eq!(wire(&value), text);
            assert_eq!(args(text), value);
        }
    }

    #[test]
    fn unknown_commands_and_fields_are_refused_on_the_wire() {
        for text in [
            json!({"command": "delete_document", "args": {}}),
            json!({"command": "list_accounts", "args": {"book_id": "1"}}),
            json!({"command": "trial_balance", "args": {"from": "2030-01-01"}}),
            json!({"args": {}}),
        ] {
            assert!(
                serde_json::from_value::<CommandArgs>(text.clone()).is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn every_command_result_variant_has_its_exact_json() {
        let report = SelfcheckReport {
            slice: "S01".to_owned(),
            rows: Vec::new(),
        };
        let cases = [
            (
                CommandResult::SelfcheckReport(report),
                json!({"result": "selfcheck_report", "value": {"slice": "S01", "rows": []}}),
            ),
            (
                CommandResult::MasterDataReceipt(MasterDataReceiptRecord {
                    object_ref: "account:4".to_owned(),
                    version: 2,
                    audit_seq: 9,
                }),
                json!({"result": "master_data_receipt", "value": {
                    "object_ref": "account:4", "version": 2, "audit_seq": 9}}),
            ),
            (
                CommandResult::AccountList(vec![AccountRecord {
                    account_id: "4".to_owned(),
                    code: "1200".to_owned(),
                    name: "Bank".to_owned(),
                    alt_name: None,
                    account_type: AccountType::Asset,
                    flags: vec![AccountFlag::ControlBank, AccountFlag::Suspense],
                    analysis_class: None,
                    active: true,
                }]),
                json!({"result": "account_list", "value": [{
                    "account_id": "4", "code": "1200", "name": "Bank", "type": "asset",
                    "flags": ["control_bank", "suspense"], "active": true}]}),
            ),
            (
                CommandResult::DraftReceipt(DraftReceipt {
                    draft_id: "3".to_owned(),
                }),
                json!({"result": "draft_receipt", "value": {"draft_id": "3"}}),
            ),
            (
                CommandResult::DraftList(vec![DraftRecord {
                    draft_id: "3".to_owned(),
                    date: "2030-01-05".to_owned(),
                    narrative: "Rent".to_owned(),
                    adjustment: true,
                    lines: vec![line("5", "", "12.5", "")],
                }]),
                json!({"result": "draft_list", "value": [{
                    "draft_id": "3", "date": "2030-01-05", "narrative": "Rent",
                    "adjustment": true, "lines": [
                        {"account_id": "5", "debit": "", "credit": "12.5", "narrative": ""}]}]}),
            ),
            (
                CommandResult::CommitReceipt(CommitReceiptRecord {
                    document_id: "7".to_owned(),
                    journal_code: "GJ".to_owned(),
                    number: 4,
                    number_prefix: None,
                    audit_seq: 12,
                    replayed: false,
                }),
                json!({"result": "commit_receipt", "value": {
                    "document_id": "7", "journal_code": "GJ", "number": 4,
                    "audit_seq": 12, "replayed": false}}),
            ),
            (
                CommandResult::TrialBalance(TrialBalanceReport {
                    from: "2030-01-01".to_owned(),
                    to: "2030-12-31".to_owned(),
                    rows: vec![TrialBalanceLine {
                        account_id: "1".to_owned(),
                        debit: "6800.00".to_owned(),
                        credit: String::new(),
                    }],
                    total: "0.00".to_owned(),
                }),
                json!({"result": "trial_balance", "value": {
                    "from": "2030-01-01", "to": "2030-12-31",
                    "rows": [{"account_id": "1", "debit": "6800.00", "credit": ""}],
                    "total": "0.00"}}),
            ),
            (
                CommandResult::DocumentList(vec![DocumentRecord {
                    document_id: "8".to_owned(),
                    journal_code: "GJ".to_owned(),
                    number: 5,
                    date: "2030-02-01".to_owned(),
                    narrative: "Opening".to_owned(),
                    reversal: true,
                    reverses_document_id: Some("7".to_owned()),
                    reversed_by: None,
                    colour: Colour::Purple,
                    lines: vec![line("1", "", "6800.00", "")],
                }]),
                json!({"result": "document_list", "value": [{
                    "document_id": "8", "journal_code": "GJ", "number": 5,
                    "date": "2030-02-01", "narrative": "Opening", "reversal": true,
                    "reverses_document_id": "7", "colour": "purple", "lines": [
                        {"account_id": "1", "debit": "", "credit": "6800.00", "narrative": ""}]}]}),
            ),
            (
                CommandResult::LossRatesSaved(aurion_l5_review::matcher::LossRatesSavedView {
                    version: 2,
                    saved_at: "2030-01-31T00:00:00Z".to_owned(),
                }),
                json!({"result": "loss_rates_saved", "value": {
                    "version": 2, "saved_at": "2030-01-31T00:00:00Z"}}),
            ),
            (
                CommandResult::ExpectedCreditLoss(
                    aurion_l5_review::matcher::ExpectedCreditLossView {
                        as_at: "2030-01-31".to_owned(),
                        version: 2,
                        buckets: vec![aurion_l5_review::matcher::LossBucket {
                            label: "Current".to_owned(),
                            gross: "100.00".to_owned(),
                            rate: "1.50".to_owned(),
                            expected_loss: "1.50".to_owned(),
                        }],
                        customers: vec![aurion_l5_review::matcher::LossCustomer {
                            contact_id: "3".to_owned(),
                            name: "Acme".to_owned(),
                            gross: "100.00".to_owned(),
                            expected_loss: "1.50".to_owned(),
                        }],
                        gross: "100.00".to_owned(),
                        expected_loss: "1.50".to_owned(),
                        ledger_allowance: None,
                        difference: None,
                    },
                ),
                json!({"result": "expected_credit_loss", "value": {
                    "as_at": "2030-01-31", "version": 2,
                    "buckets": [{"label": "Current", "gross": "100.00", "rate": "1.50",
                        "expected_loss": "1.50"}],
                    "customers": [{"contact_id": "3", "name": "Acme", "gross": "100.00",
                        "expected_loss": "1.50"}],
                    "gross": "100.00", "expected_loss": "1.50",
                    "ledger_allowance": null, "difference": null}}),
            ),
            (
                CommandResult::CreditProvisionRun(
                    aurion_l5_review::matcher::CreditProvisionRunView {
                        dry_run: false,
                        as_at: "2030-01-31".to_owned(),
                        expected_loss: "1.50".to_owned(),
                        ledger_allowance: "0.00".to_owned(),
                        difference: "1.50".to_owned(),
                        draft_id: Some("9".to_owned()),
                        already_prepared: false,
                    },
                ),
                json!({"result": "credit_provision_run", "value": {
                    "dry_run": false, "as_at": "2030-01-31", "expected_loss": "1.50",
                    "ledger_allowance": "0.00", "difference": "1.50", "draft_id": "9",
                    "already_prepared": false}}),
            ),
        ];
        for (value, text) in cases {
            assert_eq!(wire(&value), text);
            let back: CommandResult = serde_json::from_value(text).expect("a CommandResult");
            assert_eq!(back, value);
        }
        assert_eq!(
            wire(&CommandFailure::new("Unbalanced")),
            json!({"code": "Unbalanced"})
        );
    }

    #[test]
    fn a_debit_or_a_credit_becomes_the_kernels_signed_text() {
        let debit = line_amount("6800.00", "").expect("a debit");
        assert_eq!(debit.text, "6800.00");
        assert_eq!(debit.currency, DEVELOPMENT_CURRENCY);
        let credit = line_amount("", "6800.00").expect("a credit");
        assert_eq!(credit.text, "-6800.00");
        assert_eq!(credit.currency, DEVELOPMENT_CURRENCY);
    }

    #[test]
    fn a_line_with_both_or_neither_column_is_refused() {
        for (debit, credit) in [("1.00", "1.00"), ("", ""), ("0", "0")] {
            assert_eq!(
                line_amount(debit, credit),
                Err(CommandFailure::shape_invalid()),
                "{debit:?} {credit:?}"
            );
        }
        let draft = CommandArgs::SaveManualJournalDraft(SaveDraftRequest {
            draft_id: None,
            date: "2030-01-05".to_owned(),
            narrative: String::new(),
            adjustment: false,
            lines: vec![line("1", "5.00", "", ""), line("2", "5.00", "5.00", "")],
        });
        assert_eq!(payload_of(draft), Err("ShapeInvalid".to_owned()));
    }

    #[test]
    fn a_sign_typed_in_either_column_is_an_invalid_amount() {
        for (debit, credit) in [("-5.00", ""), ("+5.00", ""), ("", "-5.00"), ("", "+5.00")] {
            assert_eq!(
                line_amount(debit, credit),
                Err(CommandFailure::new("InvalidAmount")),
                "{debit:?} {credit:?}"
            );
        }
        let draft = CommandArgs::SaveManualJournalDraft(SaveDraftRequest {
            draft_id: None,
            date: "2030-01-05".to_owned(),
            narrative: String::new(),
            adjustment: false,
            lines: vec![line("1", "-5.00", "", ""), line("2", "5.00", "", "")],
        });
        assert_eq!(payload_of(draft), Err("InvalidAmount".to_owned()));
    }

    #[test]
    fn the_kernels_signed_text_splits_back_into_its_column() {
        let text = |text: &str| MoneyText {
            text: text.to_owned(),
            currency: DEVELOPMENT_CURRENCY.to_owned(),
        };
        assert_eq!(
            line_columns(&text("6800.00")),
            ("6800.00".to_owned(), String::new())
        );
        assert_eq!(
            line_columns(&text("-6800.00")),
            (String::new(), "6800.00".to_owned())
        );
        assert_eq!(line_columns(&text("0")), ("0".to_owned(), String::new()));
        // As typed: the round trip keeps the text, not a normal form.
        for (debit, credit) in [("12.5", ""), ("", "12.5"), ("007", "")] {
            let amount = line_amount(debit, credit).expect("one column");
            assert_eq!(line_columns(&amount), (debit.to_owned(), credit.to_owned()));
        }
    }

    #[test]
    fn a_draft_becomes_the_kernels_argument_struct() {
        let draft = CommandArgs::SaveManualJournalDraft(SaveDraftRequest {
            draft_id: None,
            date: "2030-01-05".to_owned(),
            narrative: "Opening".to_owned(),
            adjustment: false,
            lines: vec![
                line("1", "6800.00", "", "cash"),
                line("2", "", "6800.00", ""),
            ],
        });
        let (command, payload) = payload_of(draft).expect("a request");
        assert_eq!(command, CommandName::SaveManualJournalDraft);
        assert_eq!(
            payload,
            json!({"date": "2030-01-05", "adjustment": false, "narrative": "Opening",
                "lines": [
                    {"account_id": "1", "amount": {"text": "6800.00", "currency": "GBP"},
                     "narrative": "cash"},
                    {"account_id": "2", "amount": {"text": "-6800.00", "currency": "GBP"}}]})
        );
        let back: SaveManualJournalDraftArgs =
            serde_json::from_value(payload).expect("the L4 struct");
        assert_eq!(back.lines.len(), 2);
    }

    #[test]
    fn every_command_converts_to_its_l4_payload() {
        let (command, payload) =
            payload_of(CommandArgs::Selfcheck(SelfcheckRequest {})).expect("a request");
        assert_eq!((command, payload), (CommandName::Selfcheck, json!({})));

        let (command, payload) =
            payload_of(CommandArgs::ListAccounts(ListAccountsRequest {})).expect("a request");
        assert_eq!(command, CommandName::ListAccounts);
        serde_json::from_value::<ListAccountsArgs>(payload).expect("the L4 struct");

        // The credit risk commands carry their L5 struct as it is.
        let rates = aurion_l5_review::matcher::SaveLossRatesArgs {
            rates: vec!["1.50".to_owned()],
        };
        let (command, payload) =
            payload_of(CommandArgs::SaveLossRates(rates.clone())).expect("a request");
        assert_eq!(command, CommandName::SaveLossRates);
        assert_eq!(serde_json::from_value(payload).ok(), Some(rates));
        let loss = aurion_l5_review::matcher::ExpectedCreditLossArgs {
            as_at: "2030-01-31".to_owned(),
            provision_account_id: Some("4".to_owned()),
        };
        let (command, payload) =
            payload_of(CommandArgs::ExpectedCreditLoss(loss.clone())).expect("a request");
        assert_eq!(command, CommandName::ExpectedCreditLoss);
        assert_eq!(serde_json::from_value(payload).ok(), Some(loss));
        let provision = aurion_l5_review::matcher::PrepareCreditProvisionArgs {
            as_at: "2030-01-31".to_owned(),
            provision_account_id: "4".to_owned(),
            expense_account_id: "5".to_owned(),
            dry_run: false,
        };
        let (command, payload) =
            payload_of(CommandArgs::PrepareCreditProvision(provision.clone())).expect("a request");
        assert_eq!(command, CommandName::PrepareCreditProvision);
        assert_eq!(serde_json::from_value(payload).ok(), Some(provision));

        let (command, payload) = payload_of(CommandArgs::SaveAccount(SaveAccountRequest {
            account_id: Some("4".to_owned()),
            code: "1200".to_owned(),
            name: "Bank".to_owned(),
            alt_name: None,
            account_type: AccountType::Asset,
            flags: vec![AccountFlag::Suspense, AccountFlag::ControlBank],
            analysis_class: Some(AnalysisClass::Cash),
            active: false,
        }))
        .expect("a request");
        assert_eq!(command, CommandName::SaveAccount);
        let account = serde_json::from_value::<SaveAccountArgs>(payload)
            .expect("the L4 struct")
            .account;
        assert_eq!(account.account_id, Some("4".parse().expect("an id")));
        assert_eq!(account.account_type, chart::AccountType::Asset);
        assert_eq!(
            account.flags,
            BTreeSet::from([
                chart::AccountFlag::ControlBank,
                chart::AccountFlag::Suspense
            ])
        );
        assert!(!account.active);

        let (command, payload) =
            payload_of(CommandArgs::ListManualJournalDrafts(ListDraftsRequest {}))
                .expect("a request");
        assert_eq!(command, CommandName::ListManualJournalDrafts);
        serde_json::from_value::<ListManualJournalDraftsArgs>(payload).expect("the L4 struct");

        let (command, payload) = payload_of(CommandArgs::PostManualJournal(PostJournalRequest {
            draft_id: "2".to_owned(),
            idempotency_key: "k-1".to_owned(),
        }))
        .expect("a request");
        assert_eq!(command, CommandName::PostManualJournal);
        assert_eq!(payload, json!({"draft_id": "2", "idempotency_key": "k-1"}));
        serde_json::from_value::<PostManualJournalArgs>(payload).expect("the L4 struct");

        let (command, payload) =
            payload_of(CommandArgs::ReverseManualJournal(ReverseJournalRequest {
                document_id: "7".to_owned(),
                date: None,
                idempotency_key: "k-2".to_owned(),
            }))
            .expect("a request");
        assert_eq!(command, CommandName::ReverseManualJournal);
        assert_eq!(
            payload,
            json!({"document_id": "7", "idempotency_key": "k-2"})
        );
        serde_json::from_value::<ReverseManualJournalArgs>(payload).expect("the L4 struct");

        let (command, payload) = payload_of(CommandArgs::TrialBalance(TrialBalanceRequest {
            from: "0001-01-01".to_owned(),
            to: "2030-12-31".to_owned(),
        }))
        .expect("a request");
        assert_eq!(command, CommandName::TrialBalance);
        assert_eq!(
            payload,
            json!({"selector": {"range": {"start": "0001-01-01", "end": "2030-12-31"}}})
        );
        serde_json::from_value::<TrialBalanceArgs>(payload).expect("the L4 struct");

        let (command, payload) =
            payload_of(CommandArgs::ListDocuments(ListDocumentsRequest {})).expect("a request");
        assert_eq!(command, CommandName::ListDocuments);
        serde_json::from_value::<ListDocumentsArgs>(payload).expect("the L4 struct");

        let (command, payload) = payload_of(CommandArgs::ProfitAndLoss(ProfitAndLossRequest {
            from: "2030-01-01".to_owned(),
            to: "2030-01-31".to_owned(),
        }))
        .expect("a request");
        assert_eq!(command, CommandName::ProfitAndLoss);
        assert_eq!(
            payload,
            json!({"selector": {"range": {"start": "2030-01-01", "end": "2030-01-31"}}})
        );
        serde_json::from_value::<ProfitAndLossArgs>(payload).expect("the L4 struct");

        let (command, payload) = payload_of(CommandArgs::BalanceSheet(BalanceSheetRequest {
            as_at: "2030-01-31".to_owned(),
        }))
        .expect("a request");
        assert_eq!(command, CommandName::BalanceSheet);
        assert_eq!(payload, json!({"as_at": "2030-01-31"}));
        serde_json::from_value::<BalanceSheetArgs>(payload).expect("the L4 struct");

        for target in [
            DrillTargetRecord::Cell(CellRef {
                kind: StatementKind::ProfitAndLoss,
                row_key: "result".to_owned(),
                from: "2030-01-01".to_owned(),
                to: "2030-01-31".to_owned(),
            }),
            DrillTargetRecord::Account(AccountTarget {
                account_id: "4".to_owned(),
                from: "2030-01-01".to_owned(),
                to: "2030-01-31".to_owned(),
            }),
            DrillTargetRecord::Document(DocumentTarget {
                document_id: "7".to_owned(),
            }),
        ] {
            let (command, payload) =
                payload_of(CommandArgs::DrillDown(DrillDownRequest { target })).expect("a request");
            assert_eq!(command, CommandName::DrillDown);
            serde_json::from_value::<DrillDownArgs>(payload).expect("the L4 struct");
        }
    }

    #[test]
    fn bad_dates_and_ids_of_the_statement_commands_are_shape_invalid() {
        let bad = |arguments: CommandArgs| payload_of(arguments).expect_err("refused");
        assert_eq!(
            bad(CommandArgs::BalanceSheet(BalanceSheetRequest {
                as_at: "2030-13-01".to_owned()
            })),
            "ShapeInvalid"
        );
        assert_eq!(
            bad(CommandArgs::ProfitAndLoss(ProfitAndLossRequest {
                from: "2030-01-01".to_owned(),
                to: "soon".to_owned()
            })),
            "ShapeInvalid"
        );
        assert_eq!(
            bad(CommandArgs::DrillDown(DrillDownRequest {
                target: DrillTargetRecord::Document(DocumentTarget {
                    document_id: "0".to_owned()
                })
            })),
            "ShapeInvalid"
        );
    }

    #[test]
    fn a_statement_and_a_drill_are_read_as_the_kernels_result_types() {
        let statement = CommandResult::of_outcome(
            CommandName::BalanceSheet,
            &CommandOutcome(json!({
                "book_id": "1", "kind": "balance_sheet",
                "selector": {"range": {"start": "0001-01-01", "end": "2030-01-31"}},
                "lines": [{
                    "cell": {"kind": "balance_sheet", "row_key": "3000",
                        "selector": {"range": {"start": "0001-01-01", "end": "2030-01-31"}}},
                    "label": "Capital",
                    "amount": {"minor": "-500000", "currency": "GBP"},
                    "presentation_sign": "negated",
                    "display": {"text": "5000.00", "currency": "GBP"}}],
                "current_earnings": {"minor": "-180000", "currency": "GBP"}})),
        );
        assert_eq!(
            statement,
            Ok(CommandResult::Statement(StatementReport {
                kind: StatementKind::BalanceSheet,
                from: "0001-01-01".to_owned(),
                to: "2030-01-31".to_owned(),
                lines: vec![StatementLineRecord {
                    cell: CellRef {
                        kind: StatementKind::BalanceSheet,
                        row_key: "3000".to_owned(),
                        from: "0001-01-01".to_owned(),
                        to: "2030-01-31".to_owned(),
                    },
                    label: "Capital".to_owned(),
                    display: "5000.00".to_owned(),
                    presentation_sign: PresentationSign::Negated,
                }],
            }))
        );

        let drill = CommandResult::of_outcome(
            CommandName::DrillDown,
            &CommandOutcome(json!({"postings": [{
                "reference": {"document_id": "1", "posting_index": 1},
                "line": {"account_id": "7", "amount_minor": "-500000"}}],
                "documents": []})),
        );
        assert_eq!(
            drill,
            Ok(CommandResult::Drill(DrillReport {
                postings: vec![PostingRecord {
                    document_id: "1".to_owned(),
                    posting_index: 1,
                    account_id: "7".to_owned(),
                    debit: String::new(),
                    credit: "5000.00".to_owned(),
                }],
                documents: Vec::new(),
            }))
        );
    }

    #[test]
    fn bad_ids_dates_and_keys_are_shape_invalid_before_dispatch() {
        let refused = [
            CommandArgs::PostManualJournal(PostJournalRequest {
                draft_id: "0".to_owned(),
                idempotency_key: "k".to_owned(),
            }),
            CommandArgs::PostManualJournal(PostJournalRequest {
                draft_id: "2".to_owned(),
                idempotency_key: String::new(),
            }),
            CommandArgs::ReverseManualJournal(ReverseJournalRequest {
                document_id: "seven".to_owned(),
                date: None,
                idempotency_key: "k".to_owned(),
            }),
            CommandArgs::ReverseManualJournal(ReverseJournalRequest {
                document_id: "7".to_owned(),
                date: Some("2030-02-30".to_owned()),
                idempotency_key: "k".to_owned(),
            }),
            CommandArgs::TrialBalance(TrialBalanceRequest {
                from: "2030-1-1".to_owned(),
                to: "2030-12-31".to_owned(),
            }),
            CommandArgs::SaveAccount(SaveAccountRequest {
                account_id: Some(String::new()),
                code: "1".to_owned(),
                name: "A".to_owned(),
                alt_name: None,
                account_type: AccountType::Asset,
                flags: Vec::new(),
                analysis_class: None,
                active: true,
            }),
            CommandArgs::SaveManualJournalDraft(SaveDraftRequest {
                draft_id: None,
                date: "05/01/2030".to_owned(),
                narrative: String::new(),
                adjustment: false,
                lines: Vec::new(),
            }),
            CommandArgs::SaveManualJournalDraft(SaveDraftRequest {
                draft_id: None,
                date: "2030-01-05".to_owned(),
                narrative: String::new(),
                adjustment: false,
                lines: vec![line("", "1.00", "", "")],
            }),
        ];
        for arguments in refused {
            let shown = format!("{arguments:?}");
            assert_eq!(
                payload_of(arguments),
                Err("ShapeInvalid".to_owned()),
                "{shown}"
            );
        }
    }

    #[test]
    fn display_text_is_written_from_digits_at_any_exponent() {
        let pair = |debit: &str, credit: &str| (debit.to_owned(), credit.to_owned());
        assert_eq!(debit_credit_text(680_000, 2), pair("6800.00", ""));
        assert_eq!(debit_credit_text(-500_000, 2), pair("", "5000.00"));
        assert_eq!(debit_credit_text(5, 2), pair("0.05", ""));
        assert_eq!(debit_credit_text(-5, 2), pair("", "0.05"));
        assert_eq!(debit_credit_text(0, 2), pair("0.00", ""));
        assert_eq!(debit_credit_text(100, 2), pair("1.00", ""));

        assert_eq!(debit_credit_text(0, 0), pair("0", ""));
        assert_eq!(debit_credit_text(5, 0), pair("5", ""));
        assert_eq!(debit_credit_text(-1234, 0), pair("", "1234"));

        assert_eq!(debit_credit_text(5, 3), pair("0.005", ""));
        assert_eq!(debit_credit_text(1000, 3), pair("1.000", ""));
        assert_eq!(debit_credit_text(-123_456, 3), pair("", "123.456"));
        assert_eq!(debit_credit_text(0, 3), pair("0.000", ""));
    }

    #[test]
    fn display_text_covers_the_edges_of_i64() {
        assert_eq!(
            debit_credit_text(i64::MIN, 2),
            (String::new(), "92233720368547758.08".to_owned())
        );
        assert_eq!(
            debit_credit_text(i64::MAX, 2),
            ("92233720368547758.07".to_owned(), String::new())
        );
        assert_eq!(
            debit_credit_text(i64::MIN, 0),
            (String::new(), "9223372036854775808".to_owned())
        );
        assert_eq!(
            debit_credit_text(i64::MIN, 3),
            (String::new(), "9223372036854775.808".to_owned())
        );
        assert_eq!(signed_text(i64::MIN, 2), "-92233720368547758.08");
        assert_eq!(signed_text(0, 2), "0.00");
        assert_eq!(signed_text(-5, 2), "-0.05");
        assert_eq!(signed_text(5, 3), "0.005");
    }

    #[test]
    fn outcomes_are_read_as_the_kernels_result_types() {
        let outcome = |value: serde_json::Value| CommandOutcome(value);

        let receipt = CommandResult::of_outcome(
            CommandName::PostManualJournal,
            &outcome(
                json!({"document_id": "7", "journal_code": "GJ", "number": 4,
                "audit_seq": 12, "replayed": true}),
            ),
        );
        assert_eq!(
            receipt,
            Ok(CommandResult::CommitReceipt(CommitReceiptRecord {
                document_id: "7".to_owned(),
                journal_code: "GJ".to_owned(),
                number: 4,
                number_prefix: None,
                audit_seq: 12,
                replayed: true,
            }))
        );

        for value in [json!("3"), json!({"draft_id": "3"})] {
            assert_eq!(
                CommandResult::of_outcome(CommandName::SaveManualJournalDraft, &outcome(value)),
                Ok(CommandResult::DraftReceipt(DraftReceipt {
                    draft_id: "3".to_owned()
                }))
            );
        }

        let balance = CommandResult::of_outcome(
            CommandName::TrialBalance,
            &outcome(json!({"book_id": "1",
                "selector": {"range": {"start": "2030-01-01", "end": "2030-12-31"}},
                "rows": [
                    {"account_id": "1", "balance": {"minor": "680000", "currency": "GBP"}},
                    {"account_id": "2", "balance": {"minor": "-680000", "currency": "GBP"}}],
                "total": {"minor": "0", "currency": "GBP"}})),
        );
        assert_eq!(
            balance,
            Ok(CommandResult::TrialBalance(TrialBalanceReport {
                from: "2030-01-01".to_owned(),
                to: "2030-12-31".to_owned(),
                rows: vec![
                    TrialBalanceLine {
                        account_id: "1".to_owned(),
                        debit: "6800.00".to_owned(),
                        credit: String::new(),
                    },
                    TrialBalanceLine {
                        account_id: "2".to_owned(),
                        debit: String::new(),
                        credit: "6800.00".to_owned(),
                    },
                ],
                total: "0.00".to_owned(),
            }))
        );

        let accounts = CommandResult::of_outcome(
            CommandName::ListAccounts,
            &outcome(json!([{"account_id": "4", "code": "1200", "name": "Bank",
                "type": "asset", "flags": ["control_bank"], "active": true}])),
        );
        assert_eq!(
            accounts,
            Ok(CommandResult::AccountList(vec![AccountRecord {
                account_id: "4".to_owned(),
                code: "1200".to_owned(),
                name: "Bank".to_owned(),
                alt_name: None,
                account_type: AccountType::Asset,
                flags: vec![AccountFlag::ControlBank],
                analysis_class: None,
                active: true,
            }]))
        );

        let drafts = CommandResult::of_outcome(
            CommandName::ListManualJournalDrafts,
            &outcome(json!([{"draft_id": "3", "input": {
                "book_id": "1", "dates": {"date": "2030-01-05"}, "adjustment": false,
                "narrative": "Rent", "lines": [
                    {"account_id": "5", "amount": {"text": "12.50", "currency": "GBP"},
                     "narrative": "May"},
                    {"account_id": "6", "amount": {"text": "-12.50", "currency": "GBP"}}]}}])),
        );
        assert_eq!(
            drafts,
            Ok(CommandResult::DraftList(vec![DraftRecord {
                draft_id: "3".to_owned(),
                date: "2030-01-05".to_owned(),
                narrative: "Rent".to_owned(),
                adjustment: false,
                lines: vec![line("5", "12.50", "", "May"), line("6", "", "12.50", "")],
            }]))
        );

        assert_eq!(
            CommandResult::of_outcome(CommandName::ListAccounts, &outcome(json!({}))),
            Err(CommandFailure::shape_invalid())
        );
        assert_eq!(
            CommandResult::of_outcome(
                CommandName::SaveAccount,
                &outcome(json!({"object_ref": "account:1", "version": 1,
                    "before_digest": null, "after_digest": "ab", "audit_seq": -1})),
            ),
            Err(CommandFailure::shape_invalid())
        );
    }

    #[test]
    fn a_posted_document_shows_its_amounts_and_reversal_links() {
        let documents = CommandResult::of_outcome(
            CommandName::ListDocuments,
            &CommandOutcome(json!([{
                "document_id": "8", "journal_code": "GJ", "number": 5,
                "intent": {
                    "header": {"document_type": "manual_journal", "book_id": "1",
                        "dates": {"date": "2030-02-01"}, "adjustment": false,
                        "reversal": true, "reverses_document_id": "7",
                        "narrative": "Opening"},
                    "lines": [
                        {"account_id": "1", "amount_minor": "-680000"},
                        {"account_id": "2", "amount_minor": "680000", "narrative": "x"}],
                    "postings": [
                        {"account_id": "1", "amount_minor": "-680000"},
                        {"account_id": "2", "amount_minor": "680000"}]},
                "provenance": {"origin": "human", "decision": "authored",
                    "approved_by": "1", "approved_at": "2030-02-01T09:00:00Z"}}])),
        );
        assert_eq!(
            documents,
            Ok(CommandResult::DocumentList(vec![DocumentRecord {
                document_id: "8".to_owned(),
                journal_code: "GJ".to_owned(),
                number: 5,
                date: "2030-02-01".to_owned(),
                narrative: "Opening".to_owned(),
                reversal: true,
                reverses_document_id: Some("7".to_owned()),
                reversed_by: None,
                colour: Colour::Purple,
                lines: vec![line("1", "", "6800.00", ""), line("2", "6800.00", "", "x")],
            }]))
        );
    }
}
