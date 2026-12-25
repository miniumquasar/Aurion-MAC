//! L4 `commands`: the single registry of named commands and the single
//! entry point, `dispatch`, between the UI and the kernel (D-90).
//!
//! A [`Commands`] value is that registry: the registered handlers, the
//! session table and the clock. The composition root builds one at
//! start-up; scripts and selfcheck rows build their own on a temporary
//! ledger. `dispatch` refuses a command before its handler runs when the
//! command is not registered, when it needs a session and has none, when
//! it needs the network, or when `authorize` refuses it.
//!
//! `CommandPayload` and `CommandOutcome` are opaque JSON values: each
//! handler deserialises the argument struct of its own layer, so L4 names
//! no type of a higher layer (D-149).

use std::collections::BTreeMap;
use std::fmt;

use aurion_l0_platform::vault_container::MigrationUnit;
use aurion_l1_ledger::audit::AuditActionSpec;
use aurion_l1_ledger::posting::CurrentDate;
use aurion_l1_ledger::{LedgerError, UtcTimestamp};
use serde::{Deserialize, Serialize};

use crate::permissions::{self, Role, Session, SessionView};

pub mod args;
pub(crate) mod cartridge_tax;
mod anchor;
mod close_status;
mod egress;
mod handlers;
mod handlers_s08;
mod handlers_s09;
mod handlers_fx;
mod handlers_s12;
mod handlers_s13;
mod handlers_s14;
mod selfcheck;
pub mod vault;
#[cfg(any(test, feature = "test-fixtures"))]
mod write_probe;

pub use self::vault::{KdfProfile, empty_payload, migration_units};
pub use self::cartridge_tax::tax_determiner;

pub use self::selfcheck::{
    InvariantKind, InvariantRow, SelfcheckReport, SelfcheckRequest, SelfcheckRow, SelfcheckStatus,
};

/// The closed list of commands, by first slice. A command is named after
/// the function its handler reaches. A new command needs a blueprint
/// change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandName {
    /// Runs the invariant registry (pre-session).
    Selfcheck,
    /// Creates, edits or deactivates an account.
    SaveAccount,
    /// Lists accounts.
    ListAccounts,
    /// Saves a manual-journal draft.
    SaveManualJournalDraft,
    /// Lists the unposted manual-journal drafts.
    ListManualJournalDrafts,
    /// Posts a manual-journal draft (`l1.journal.post_manual_journal_draft`).
    PostManualJournal,
    /// Reverses a posted manual journal.
    ReverseManualJournal,
    /// Reads the trial balance.
    TrialBalance,
    /// Lists posted documents.
    ListDocuments,
    /// Reads the profit and loss for a range of dates (S02).
    ProfitAndLoss,
    /// Reads the balance sheet as at a date (S02).
    BalanceSheet,
    /// Opens a cell of a report, or a document, to its postings (S02).
    DrillDown,
    /// Creates a vault and its first session (pre-session; S03).
    CreateVault,
    /// Opens a vault with a passphrase or the recovery key (pre-session; S03).
    OpenVault,
    /// Closes the vault and releases its lock (S03).
    CloseVault,
    /// Writes a backup file (S03).
    BackupVault,
    /// Restores a backup into a staging directory (pre-session; S03).
    RestoreVault,
    /// Accepts the restored copy: the Owner swaps it in (S03).
    AcceptRestore,
    /// Saves a vault setting as a new version (S03).
    SaveVaultSetting,
    /// Creates or edits a contact (S04).
    SaveContact,
    /// Lists contacts, newest version each (S04).
    ListContacts,
    /// Creates or edits a manual tax code (S04).
    SaveTaxCode,
    /// Lists manual tax codes, newest version each (S04).
    ListTaxCodes,
    /// `record_fx_rate`: records an exchange rate (the multi-currency gate).
    RecordFxRate,
    /// `list_fx_rates`: the recorded exchange rates.
    ListFxRates,
    /// `post_fx_realisation`: posts the realised exchange difference of a settlement.
    PostFxRealisation,
    /// `view_setup_answers`: the vault's setup answers as they stand.
    ViewSetupAnswers,
    /// Saves a document draft (`l2.documents.save_draft`; S04).
    SaveDocumentDraft,
    /// Previews the tax and totals of a draft; writes nothing (S04).
    PreviewDocument,
    /// Posts a document draft (`l2.documents.post`; S04).
    PostDocument,
    /// Reverses a posted document (`l2.documents.reverse`; S04).
    ReverseDocument,
    /// Lists open receivable items (S04).
    ListOpenItems,
    /// Allocates part of a receipt or payment to an invoice or bill (S06).
    Allocate,
    /// Cancels an allocation with a new row (S06).
    Unallocate,
    /// Reads an aged list of one side as at a date (S06).
    AgedList,
    /// Reads a bank CSV under a column mapping, as a Preview or a Commit (S07).
    ImportBankCsv,
    /// Checks an OmniFinance `aurion.v1` batch and stores its bank transactions as drafts (C4).
    ImportExchangeBatch,
    /// The OmniFinance mappings, the last batch and the drafts awaiting a person (C4).
    ExchangeDrafts,
    /// Takes OmniFinance drafts into their bank statement (C4).
    TakeExchangeDrafts,
    /// Lists a bank account's statement lines with their match state (S07).
    ListStatementLines,
    /// Posts a BankSpend or BankReceive from one statement line and matches it (S07).
    CodeStatementLine,
    /// Lists deterministic candidates for a statement line (S07).
    FindCandidates,
    /// Confirms a match between statement lines and ledger postings (S07).
    ConfirmMatch,
    /// Cancels a match with a new row (S07).
    Unmatch,
    /// Saves a Draft reconciliation against a typed statement balance (S07).
    SaveReconciliation,
    /// Lists the reconciliations of a bank account (S07).
    ListReconciliations,
    /// Finalises a reconciliation when the equation holds (S07).
    FinaliseReconciliation,
    /// Defines a fiscal year (S08).
    CreateFiscalYear,
    /// Reads the lock date and the fiscal years (S08).
    ListFiscalYears,
    /// Reads the ledger policy in force (S08).
    LedgerPolicy,
    /// Tightens the ledger policy (S08).
    ApplyLedgerPolicy,
    /// Moves the lock date (S08).
    SetLockDate,
    /// Previews the year-end close; writes nothing (S08).
    BuildYearEndClose,
    /// Posts the year-end close (S08).
    CloseYear,
    /// Reopens a closed year (S08).
    ReopenYear,
    /// Defines a statutory period (S08).
    DefineStatutoryPeriod,
    /// Lists statutory periods (S08).
    ListStatutoryPeriods,
    /// Moves a statutory period between states (S08).
    TransitionStatutoryPeriod,
    /// Defines a management slice (S08).
    DefineManagementSlice,
    /// Lists management slices (S08).
    ListManagementSlices,
    /// Reopens a Finalised reconciliation (S08).
    ReopenReconciliation,
    /// Adds a user with a passphrase and a role (S08).
    AddUser,
    /// Lists the users (S08).
    ListUsers,
    /// Disables a user (S08).
    DisableUser,
    /// Changes a user's role (S08).
    SetRole,
    /// Changes the session user's own passphrase (S08).
    ChangePassphrase,
    /// Removes a user's key slot (S08).
    RemoveKeySlot,
    /// Loads a signed cartridge pack from disk and stores it (S09).
    InstallPack,
    /// Replaces the vault's pinned pack set as a whole (S09).
    PinPackSet,
    /// The documents a pin-set change would re-price; empty until S10 (S09).
    DriftReport,
    /// Lists the packs stored on this computer (S09).
    ListPacks,
    /// Reads the rule versions in force on a date (S09).
    RuleInForce,
    /// Lists every version of one rule (S09).
    ListRuleVersions,
    /// Reads a pack's obligations, configuration keys and watch list (S09).
    PackInfo,
    /// Reads the tax components, proof fields and reference dates of a posted document (S10).
    DocumentTax,
    /// Recomputes a posted document from its stored module version and rule versions (S10).
    ReproduceDocument,
    /// Reads the live return draft of a statutory period (S11).
    GetReturnDraft,
    /// Builds the return draft of a statutory period and marks the period Prepared (S11).
    PrepareReturn,
    /// AC24: writes the handoff file of a prepared return.
    WriteVatHandoff,
    /// AC24: checks the file a filing product gave back.
    CheckVatHandoff,
    /// E2 to E4: the risk, incident and retention registers.
    ListRegisters,
    /// G: the accountant's checklist page.
    AccountantChecklist,
    /// G: records a decision the books depend on.
    RecordDecision,
    /// Creates or edits a tracking category or value as a new version (S12).
    SaveTracking,
    /// Lists the tracking categories with their values, newest version each (S12).
    ListTracking,
    /// Reads an opening trial balance CSV, as a Preview or a Commit that posts it (S12).
    ImportOpeningBalances,
    /// Lists the client vaults of the library; needs no session (S13).
    ListVaults,
    /// The licence of this installation; needs no session (H2).
    LicenceStatus,
    /// Enters a licence key or a revocation file's text; needs no session (H2).
    EnterLicence,
    /// Encrypts a file into the vault and links it to a draft or a document (S13).
    AttachFile,
    /// Verifies one attachment and writes its bytes to a file the person names (S13).
    OpenAttachment,
    /// Lists the attachments of a draft or a document (S13).
    ListAttachments,
    /// Reports present, missing, damaged and unreferenced blobs (S13).
    CheckAttachments,
    /// Removes the unreferenced blobs; Owner only (S13).
    CleanUnreferencedBlobs,
    /// Builds the month-end checklist from stored data (S14).
    BuildChecklist,
    /// Closes a month: moves the lock date to its end when no checklist item fails (S14).
    CloseMonth,
    /// Writes the audit trail as a file with a detached SHA-256 (S14).
    ExportAuditTrail,
    /// Lists the pending classification proposals (S36).
    ListQueue,
    /// Shows one proposal with its source line (S36).
    ViewProposal,
    /// Approves a proposal, unchanged or edited, and posts it (S36).
    Approve,
    /// Rejects a proposal with a reason (S36).
    Reject,
    /// Reports the rules the earlier human approvals support (S37).
    RebuildRuleIndex,
    /// Makes rule proposals for bank lines nobody has coded (S37).
    ProposeFromRules,
    /// Makes match proposals for statement lines with one candidate posting (S37).
    ProposeFromMatches,
    /// Lists the match proposals (S37).
    ListMatchProposals,
    /// Confirms the match a match proposal names, for a human (S37).
    ApproveMatch,
    /// Releases a set of Blue proposals in one act (S37).
    BatchApprove,
    /// Reverses every document of a batch in one act (S37).
    ReverseBatch,
    /// Switches the air-gap On or Off (S38).
    SetAirGap,
    /// Reports the air-gap state and which features need the network (S38).
    AirGapState,
    /// Adds a remote destination to the egress allow-list for a named feature (S38).
    AddDestination,
    /// Lists the egress allow-list (S38).
    AllowList,
    /// Classifies uncoded bank lines with the local model (S39); needs the network.
    ClassifyWithModel,
    /// Computes the v1 ratios of a period in plain language (S40).
    ComputeRatios,
    /// Counts the documents and proposals of a period (S40).
    ActivityStatistics,
    /// Empties the cache and builds the read models again (S40).
    RebuildReadModels,
    /// Compares one statement over periods, years, months or slices (S41).
    ComparePeriods,
    /// The points of a trend or comparison chart (S41).
    ChartSeries,
    /// The cash flow statement of a period, with its check against cash.
    CashFlowStatement,
    /// Saves a treatment skill as a new version (rules a person wrote).
    SaveSkill,
    /// Lists the latest version of each treatment skill.
    ListSkills,
    /// Reports what the treatment skills cover and, unless a dry run, makes their proposals.
    ProposeFromSkills,
    /// Saves a recurring journal as a new version.
    SaveRecurringJournal,
    /// Lists the latest version of each recurring journal.
    ListRecurringJournals,
    /// Reports the recurring journals that are due and, unless a dry run, makes their drafts.
    RunRecurringJournals,
    /// Lists one page of the audit chain, newest first, with the chain check.
    ListAuditEvents,
    /// Saves the months of one account in the budget of a fiscal year, as a new version.
    SaveBudget,
    /// Sets the budget of a fiscal year against the profit and loss, through a month.
    BudgetAgainstActual,
    /// Saves a fixed asset as a new version.
    SaveAsset,
    /// Lists the latest version of each fixed asset, with the schedule of one.
    ListAssets,
    /// Reports the depreciation that is due and, unless a dry run, makes its drafts.
    PrepareDepreciation,
    /// Sets each account's amount in one period against another, with the thresholds.
    FluxReview,
    /// Saves the explanation of one account's movement between two periods, as a new version.
    SaveFluxExplanation,
    /// Runs the continuous audit tests over the journals of a range of dates.
    JournalAudit,
    /// Marks a held journal as reviewed, with a reason, as a new version.
    ReviewAuditEntry,
    /// Saves the loss rates of the aged buckets as a new version.
    SaveLossRates,
    /// Works out the expected credit loss on the open receivables as at a date.
    ExpectedCreditLoss,
    /// Reports the provision that is due and, unless a dry run, makes its draft.
    PrepareCreditProvision,
    /// Saves a capital project as a new version.
    SaveCapitalProject,
    /// Lists the latest version of each capital project, appraised, with the ranking.
    ListCapitalProjects,
    /// Saves a driver as a new version.
    SaveDriver,
    /// Saves a rolling forecast as a new version.
    SaveForecast,
    /// Lists the current drivers and the current forecasts, each projected.
    ListForecasts,
    /// Saves a scenario on a forecast version as a new version.
    SaveScenario,
    /// Lists the forecast versions, the current drivers and the current scenarios.
    ListScenarios,
    /// Sets scenarios of one forecast version beside their base.
    CompareScenarios,
    /// Sets a forecast version against the actuals of its months that have ended.
    ForecastAccuracy,
    /// Saves a borrowing facility as a new version.
    SaveFacility,
    /// Saves a covenant as a new version.
    SaveCovenant,
    /// The cash, the undrawn facilities and the covenants as at a date.
    TreasuryPosition,
    /// Saves a revenue contract as a new version.
    SaveRevenueContract,
    /// Lists the latest version of each revenue contract, with the schedule of one.
    ListRevenueContracts,
    /// Reports the revenue recognition that is due and, unless a dry run, makes its drafts.
    PrepareRecognition,
    /// Saves the capital structure assumptions as a new version.
    SaveCapitalStructure,
    /// The debt, the equity and the weighted cost of capital as at a date.
    CapitalStructure,
    /// The return on invested capital and the economic profit of a period.
    ReturnsAndEva,
    /// Saves a year's corporate tax computation as a new version.
    SaveTaxComputation,
    /// A year's corporate tax computation, worked out against the books.
    TaxComputation,
    /// Reports the tax journal that is due and, unless a dry run, makes its draft.
    PrepareTaxJournal,
    /// What needs a person today: cash, the results, the close checks and the work waiting.
    CommandCentre,
    /// The money going out that needs a person: uncoded lines, missing receipts, unusual spends.
    SpendReview,
    /// Saves the accounts mapped to the earnings quality inputs as a new version.
    SaveEarningsMap,
    /// The Altman Z'' score and the Beneish M-score of a fiscal year.
    EarningsQuality,
    /// One month's board pack: its commentary versions, the figures being read by the screen.
    BoardPack,
    /// Saves a month's board pack commentary as a new draft version.
    SaveBoardCommentary,
    /// Marks the latest version of a month's board pack commentary final.
    MarkBoardPackFinal,
    /// Saves a valuation's assumptions as a new version.
    SaveValuation,
    /// The current valuations and the forecast versions a valuation may read.
    ListValuations,
    /// The value range of a valuation by method, with its assumptions.
    ValuationRange,
    /// The saved models of every kind, each with its version, owner and review standing.
    ModelRegister,
    /// Records a person's review of the current version of a saved model.
    ReviewModel,
    /// The controls in the period that holds a month, their tests and the month's certification.
    Controls,
    /// Saves a control as a new version.
    SaveControl,
    /// Records a test of a control for a month.
    RecordControlTest,
    /// Records the Owner's certification of a month's controls.
    CertifyControls,
    /// Revenue, gross margin and contribution by tracking value over a range of dates.
    UnitEconomics,
    /// Saves a fair value measurement as a new version.
    SaveFairValue,
    /// Lists the latest version of each fair value measurement, with its difference.
    ListFairValues,
    /// Reports a measurement's remeasurement and, unless a dry run, makes its draft.
    PrepareRemeasurement,
    /// Saves the distributable reserves map as a new version.
    SaveDistributableMap,
    /// Saves a dividend or buy-back proposal as a new version.
    SaveShareholderReturn,
    /// The distributable reserves as at a date, and every proposal with its check.
    ShareholderReturns,
    /// Checks a dividend proposal and, unless a dry run, makes its draft.
    PrepareDividend,
    /// Saves a deal's terms as a new version.
    SaveDeal,
    /// The effect of each saved deal on the acquirer's earnings per share.
    Mergers,
    /// Marks a facility's rate fixed or floating, as a new version of the basis map.
    SaveRateBasis,
    /// The floating debt in use and its yearly cost under a rate shock, as at a date.
    MarketRisk,
    /// Saves a simulation of a forecast version's drivers, as a new version.
    SaveSimulation,
    /// The forecast versions, the current drivers and the current simulations.
    ListSimulations,
    /// A simulation run: the spread of the forecast's result over its runs.
    RunSimulation,
    /// Revenue, quantity, average price and margin by tracking value, and its customers.
    PricingMargins,
    /// How tagged revenue moved from a base range to a current one: volume, mix, price, new,
    /// lost, no quantity and rounding.
    RevenueBridge,
    /// Saves a peer benchmark data set as a new version.
    SaveBenchmark,
    /// A saved benchmark data set set against this book's ratios for a fiscal year.
    Benchmarks,
    /// The transfer pricing policies, and the recorded tests of one.
    TransferPricing,
    /// Saves a transfer pricing policy as a new version.
    SaveTransferPricingPolicy,
    /// Runs a transfer pricing policy's test for a period and records it.
    TransferPricingTest,
    /// The open client's close checks, open proposals, unposted drafts, lock date and last
    /// backup, read live for the practice console.
    ClientStatus,
    /// Finds posted documents by words, reference or amount, newest first, a page at a time.
    SearchPostings,
    /// The sealable sales documents, the seals sent and the sealed files received.
    SealedLedger,
    /// Writes a sealed sales document, or the acknowledgement of a sealed file received.
    ExportSealed,
    /// Receives a seller's sealed file as a purchase draft.
    ReceiveSealed,
    /// Reads a buyer's acknowledgement of a seal.
    AcknowledgeSealed,
    /// The entity returns imported and the consolidations, and the worksheet of one.
    Consolidation,
    /// Writes this book's sealed entity return at a period end.
    ExportEntityReturn,
    /// Reads a sealed entity return in.
    ImportEntityReturn,
    /// Saves a consolidation as a new version.
    SaveConsolidation,
    /// The guided exit from the UK VAT cash accounting scheme (AC23).
    ExitCashScheme,
}

impl CommandName {
    /// Every command, in the order of the blueprint's table.
    pub const ALL: &'static [CommandName] = &[
        CommandName::Selfcheck,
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
        CommandName::CreateVault,
        CommandName::OpenVault,
        CommandName::CloseVault,
        CommandName::BackupVault,
        CommandName::RestoreVault,
        CommandName::AcceptRestore,
        CommandName::SaveVaultSetting,
        CommandName::SaveContact,
        CommandName::ListContacts,
        CommandName::SaveTaxCode,
        CommandName::ListTaxCodes,
        CommandName::RecordFxRate,
        CommandName::ListFxRates,
        CommandName::PostFxRealisation,
        CommandName::ViewSetupAnswers,
        CommandName::SaveDocumentDraft,
        CommandName::PreviewDocument,
        CommandName::PostDocument,
        CommandName::ReverseDocument,
        CommandName::ListOpenItems,
        CommandName::Allocate,
        CommandName::Unallocate,
        CommandName::AgedList,
        CommandName::ImportBankCsv,
        CommandName::ImportExchangeBatch,
        CommandName::ExchangeDrafts,
        CommandName::TakeExchangeDrafts,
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
        CommandName::InstallPack,
        CommandName::PinPackSet,
        CommandName::DriftReport,
        CommandName::ListPacks,
        CommandName::RuleInForce,
        CommandName::ListRuleVersions,
        CommandName::PackInfo,
        CommandName::DocumentTax,
        CommandName::ReproduceDocument,
        CommandName::GetReturnDraft,
        CommandName::PrepareReturn,
        CommandName::WriteVatHandoff,
        CommandName::CheckVatHandoff,
        CommandName::ListRegisters,
        CommandName::AccountantChecklist,
        CommandName::RecordDecision,
        CommandName::SaveTracking,
        CommandName::ListTracking,
        CommandName::ImportOpeningBalances,
        CommandName::ListVaults,
        CommandName::LicenceStatus,
        CommandName::EnterLicence,
        CommandName::AttachFile,
        CommandName::OpenAttachment,
        CommandName::ListAttachments,
        CommandName::CheckAttachments,
        CommandName::CleanUnreferencedBlobs,
        CommandName::BuildChecklist,
        CommandName::CloseMonth,
        CommandName::ExportAuditTrail,
        CommandName::ListQueue,
        CommandName::ViewProposal,
        CommandName::Approve,
        CommandName::Reject,
        CommandName::RebuildRuleIndex,
        CommandName::ProposeFromRules,
        CommandName::ProposeFromMatches,
        CommandName::ListMatchProposals,
        CommandName::ApproveMatch,
        CommandName::BatchApprove,
        CommandName::ReverseBatch,
        CommandName::SetAirGap,
        CommandName::AirGapState,
        CommandName::AddDestination,
        CommandName::AllowList,
        CommandName::ClassifyWithModel,
        CommandName::ComputeRatios,
        CommandName::ActivityStatistics,
        CommandName::RebuildReadModels,
        CommandName::ComparePeriods,
        CommandName::ChartSeries,
        CommandName::CashFlowStatement,
        CommandName::SaveSkill,
        CommandName::ListSkills,
        CommandName::ProposeFromSkills,
        CommandName::SaveRecurringJournal,
        CommandName::ListRecurringJournals,
        CommandName::RunRecurringJournals,
        CommandName::ListAuditEvents,
        CommandName::SaveBudget,
        CommandName::BudgetAgainstActual,
        CommandName::SaveAsset,
        CommandName::ListAssets,
        CommandName::PrepareDepreciation,
        CommandName::FluxReview,
        CommandName::SaveFluxExplanation,
        CommandName::JournalAudit,
        CommandName::ReviewAuditEntry,
        CommandName::SaveLossRates,
        CommandName::ExpectedCreditLoss,
        CommandName::PrepareCreditProvision,
        CommandName::SaveCapitalProject,
        CommandName::ListCapitalProjects,
        CommandName::SaveDriver,
        CommandName::SaveForecast,
        CommandName::ListForecasts,
        CommandName::SaveScenario,
        CommandName::ListScenarios,
        CommandName::CompareScenarios,
        CommandName::ForecastAccuracy,
        CommandName::SaveFacility,
        CommandName::SaveCovenant,
        CommandName::TreasuryPosition,
        CommandName::SaveRevenueContract,
        CommandName::ListRevenueContracts,
        CommandName::PrepareRecognition,
        CommandName::SaveCapitalStructure,
        CommandName::CapitalStructure,
        CommandName::ReturnsAndEva,
        CommandName::SaveTaxComputation,
        CommandName::TaxComputation,
        CommandName::PrepareTaxJournal,
        CommandName::CommandCentre,
        CommandName::SpendReview,
        CommandName::SaveEarningsMap,
        CommandName::EarningsQuality,
        CommandName::BoardPack,
        CommandName::SaveBoardCommentary,
        CommandName::MarkBoardPackFinal,
        CommandName::SaveValuation,
        CommandName::ListValuations,
        CommandName::ValuationRange,
        CommandName::ModelRegister,
        CommandName::ReviewModel,
        CommandName::Controls,
        CommandName::SaveControl,
        CommandName::RecordControlTest,
        CommandName::CertifyControls,
        CommandName::UnitEconomics,
        CommandName::SaveFairValue,
        CommandName::ListFairValues,
        CommandName::PrepareRemeasurement,
        CommandName::SaveDistributableMap,
        CommandName::SaveShareholderReturn,
        CommandName::ShareholderReturns,
        CommandName::PrepareDividend,
        CommandName::SaveDeal,
        CommandName::Mergers,
        CommandName::SaveRateBasis,
        CommandName::MarketRisk,
        CommandName::SaveSimulation,
        CommandName::ListSimulations,
        CommandName::RunSimulation,
        CommandName::PricingMargins,
        CommandName::RevenueBridge,
        CommandName::SaveBenchmark,
        CommandName::Benchmarks,
        CommandName::TransferPricing,
        CommandName::SaveTransferPricingPolicy,
        CommandName::TransferPricingTest,
        CommandName::ClientStatus,
        CommandName::SearchPostings,
        CommandName::SealedLedger,
        CommandName::ExportSealed,
        CommandName::ReceiveSealed,
        CommandName::AcknowledgeSealed,
        CommandName::Consolidation,
        CommandName::ExportEntityReturn,
        CommandName::ImportEntityReturn,
        CommandName::SaveConsolidation,
        CommandName::ExitCashScheme,
    ];

    /// The name as it is written on the channel.
    pub fn as_str(self) -> &'static str {
        match self {
            CommandName::Selfcheck => "selfcheck",
            CommandName::SaveAccount => "save_account",
            CommandName::ListAccounts => "list_accounts",
            CommandName::SaveManualJournalDraft => "save_manual_journal_draft",
            CommandName::ListManualJournalDrafts => "list_manual_journal_drafts",
            CommandName::PostManualJournal => "post_manual_journal",
            CommandName::ReverseManualJournal => "reverse_manual_journal",
            CommandName::TrialBalance => "trial_balance",
            CommandName::ListDocuments => "list_documents",
            CommandName::ProfitAndLoss => "profit_and_loss",
            CommandName::BalanceSheet => "balance_sheet",
            CommandName::DrillDown => "drill_down",
            CommandName::CreateVault => "create_vault",
            CommandName::OpenVault => "open_vault",
            CommandName::CloseVault => "close_vault",
            CommandName::BackupVault => "backup_vault",
            CommandName::RestoreVault => "restore_vault",
            CommandName::AcceptRestore => "accept_restore",
            CommandName::SaveVaultSetting => "save_vault_setting",
            CommandName::SaveContact => "save_contact",
            CommandName::ListContacts => "list_contacts",
            CommandName::SaveTaxCode => "save_tax_code",
            CommandName::ListTaxCodes => "list_tax_codes",
            CommandName::RecordFxRate => "record_fx_rate",
            CommandName::ListFxRates => "list_fx_rates",
            CommandName::PostFxRealisation => "post_fx_realisation",
            CommandName::ViewSetupAnswers => "view_setup_answers",
            CommandName::SaveDocumentDraft => "save_document_draft",
            CommandName::PreviewDocument => "preview_document",
            CommandName::PostDocument => "post_document",
            CommandName::ReverseDocument => "reverse_document",
            CommandName::ListOpenItems => "list_open_items",
            CommandName::Allocate => "allocate",
            CommandName::Unallocate => "unallocate",
            CommandName::AgedList => "aged_list",
            CommandName::ImportBankCsv => "import_bank_csv",
            CommandName::ImportExchangeBatch => "import_exchange_batch",
            CommandName::ExchangeDrafts => "exchange_drafts",
            CommandName::TakeExchangeDrafts => "take_exchange_drafts",
            CommandName::ListStatementLines => "list_statement_lines",
            CommandName::CodeStatementLine => "code_statement_line",
            CommandName::FindCandidates => "find_candidates",
            CommandName::ConfirmMatch => "confirm_match",
            CommandName::Unmatch => "unmatch",
            CommandName::SaveReconciliation => "save_reconciliation",
            CommandName::ListReconciliations => "list_reconciliations",
            CommandName::FinaliseReconciliation => "finalise_reconciliation",
            CommandName::CreateFiscalYear => "create_fiscal_year",
            CommandName::ListFiscalYears => "list_fiscal_years",
            CommandName::LedgerPolicy => "ledger_policy",
            CommandName::ApplyLedgerPolicy => "apply_ledger_policy",
            CommandName::SetLockDate => "set_lock_date",
            CommandName::BuildYearEndClose => "build_year_end_close",
            CommandName::CloseYear => "close_year",
            CommandName::ReopenYear => "reopen_year",
            CommandName::DefineStatutoryPeriod => "define_statutory_period",
            CommandName::ListStatutoryPeriods => "list_statutory_periods",
            CommandName::TransitionStatutoryPeriod => "transition_statutory_period",
            CommandName::DefineManagementSlice => "define_management_slice",
            CommandName::ListManagementSlices => "list_management_slices",
            CommandName::ReopenReconciliation => "reopen_reconciliation",
            CommandName::AddUser => "add_user",
            CommandName::ListUsers => "list_users",
            CommandName::DisableUser => "disable_user",
            CommandName::SetRole => "set_role",
            CommandName::ChangePassphrase => "change_passphrase",
            CommandName::RemoveKeySlot => "remove_key_slot",
            CommandName::InstallPack => "install_pack",
            CommandName::PinPackSet => "pin_pack_set",
            CommandName::DriftReport => "drift_report",
            CommandName::ListPacks => "list_packs",
            CommandName::RuleInForce => "rule_in_force",
            CommandName::ListRuleVersions => "list_rule_versions",
            CommandName::PackInfo => "pack_info",
            CommandName::DocumentTax => "document_tax",
            CommandName::ReproduceDocument => "reproduce_document",
            CommandName::GetReturnDraft => "get_return_draft",
            CommandName::PrepareReturn => "prepare_return",
            CommandName::WriteVatHandoff => "write_vat_handoff",
            CommandName::CheckVatHandoff => "check_vat_handoff",
            CommandName::ListRegisters => "list_registers",
            CommandName::AccountantChecklist => "accountant_checklist",
            CommandName::RecordDecision => "record_decision",
            CommandName::SaveTracking => "save_tracking",
            CommandName::ListTracking => "list_tracking",
            CommandName::ImportOpeningBalances => "import_opening_balances",
            CommandName::ListVaults => "list_vaults",
            CommandName::LicenceStatus => "licence_status",
            CommandName::EnterLicence => "enter_licence",
            CommandName::AttachFile => "attach_file",
            CommandName::OpenAttachment => "open_attachment",
            CommandName::ListAttachments => "list_attachments",
            CommandName::CheckAttachments => "check_attachments",
            CommandName::CleanUnreferencedBlobs => "clean_unreferenced_blobs",
            CommandName::BuildChecklist => "build_checklist",
            CommandName::CloseMonth => "close_month",
            CommandName::ExportAuditTrail => "export_audit_trail",
            CommandName::ListQueue => "list_queue",
            CommandName::ViewProposal => "view_proposal",
            CommandName::Approve => "approve",
            CommandName::Reject => "reject",
            CommandName::RebuildRuleIndex => "rebuild_rule_index",
            CommandName::ProposeFromRules => "propose_from_rules",
            CommandName::ProposeFromMatches => "propose_from_matches",
            CommandName::ListMatchProposals => "list_match_proposals",
            CommandName::ApproveMatch => "approve_match",
            CommandName::BatchApprove => "batch_approve",
            CommandName::ReverseBatch => "reverse_batch",
            CommandName::SetAirGap => "set_air_gap",
            CommandName::AirGapState => "air_gap_state",
            CommandName::AddDestination => "add_destination",
            CommandName::AllowList => "allow_list",
            CommandName::ClassifyWithModel => "classify_with_model",
            CommandName::ComputeRatios => "compute_ratios",
            CommandName::ActivityStatistics => "activity_statistics",
            CommandName::RebuildReadModels => "rebuild_read_models",
            CommandName::ComparePeriods => "compare_periods",
            CommandName::ChartSeries => "chart_series",
            CommandName::CashFlowStatement => "cash_flow_statement",
            CommandName::SaveSkill => "save_skill",
            CommandName::ListSkills => "list_skills",
            CommandName::ProposeFromSkills => "propose_from_skills",
            CommandName::SaveRecurringJournal => "save_recurring_journal",
            CommandName::ListRecurringJournals => "list_recurring_journals",
            CommandName::RunRecurringJournals => "run_recurring_journals",
            CommandName::ListAuditEvents => "list_audit_events",
            CommandName::SaveBudget => "save_budget",
            CommandName::BudgetAgainstActual => "budget_against_actual",
            CommandName::SaveAsset => "save_asset",
            CommandName::ListAssets => "list_assets",
            CommandName::PrepareDepreciation => "prepare_depreciation",
            CommandName::FluxReview => "flux_review",
            CommandName::SaveFluxExplanation => "save_flux_explanation",
            CommandName::JournalAudit => "journal_audit",
            CommandName::ReviewAuditEntry => "review_audit_entry",
            CommandName::SaveLossRates => "save_loss_rates",
            CommandName::ExpectedCreditLoss => "expected_credit_loss",
            CommandName::PrepareCreditProvision => "prepare_credit_provision",
            CommandName::SaveCapitalProject => "save_capital_project",
            CommandName::ListCapitalProjects => "list_capital_projects",
            CommandName::SaveDriver => "save_driver",
            CommandName::SaveForecast => "save_forecast",
            CommandName::ListForecasts => "list_forecasts",
            CommandName::SaveScenario => "save_scenario",
            CommandName::ListScenarios => "list_scenarios",
            CommandName::CompareScenarios => "compare_scenarios",
            CommandName::ForecastAccuracy => "forecast_accuracy",
            CommandName::SaveFacility => "save_facility",
            CommandName::SaveCovenant => "save_covenant",
            CommandName::TreasuryPosition => "treasury_position",
            CommandName::SaveRevenueContract => "save_revenue_contract",
            CommandName::ListRevenueContracts => "list_revenue_contracts",
            CommandName::PrepareRecognition => "prepare_recognition",
            CommandName::SaveCapitalStructure => "save_capital_structure",
            CommandName::CapitalStructure => "capital_structure",
            CommandName::ReturnsAndEva => "returns_and_eva",
            CommandName::SaveTaxComputation => "save_tax_computation",
            CommandName::TaxComputation => "tax_computation",
            CommandName::PrepareTaxJournal => "prepare_tax_journal",
            CommandName::CommandCentre => "command_centre",
            CommandName::SpendReview => "spend_review",
            CommandName::SaveEarningsMap => "save_earnings_map",
            CommandName::EarningsQuality => "earnings_quality",
            CommandName::BoardPack => "board_pack",
            CommandName::SaveBoardCommentary => "save_board_commentary",
            CommandName::MarkBoardPackFinal => "mark_board_pack_final",
            CommandName::SaveValuation => "save_valuation",
            CommandName::ListValuations => "list_valuations",
            CommandName::ValuationRange => "valuation_range",
            CommandName::ModelRegister => "model_register",
            CommandName::ReviewModel => "review_model",
            CommandName::Controls => "controls",
            CommandName::SaveControl => "save_control",
            CommandName::RecordControlTest => "record_control_test",
            CommandName::CertifyControls => "certify_controls",
            CommandName::UnitEconomics => "unit_economics",
            CommandName::SaveFairValue => "save_fair_value",
            CommandName::ListFairValues => "list_fair_values",
            CommandName::PrepareRemeasurement => "prepare_remeasurement",
            CommandName::SaveDistributableMap => "save_distributable_map",
            CommandName::SaveShareholderReturn => "save_shareholder_return",
            CommandName::ShareholderReturns => "shareholder_returns",
            CommandName::PrepareDividend => "prepare_dividend",
            CommandName::SaveDeal => "save_deal",
            CommandName::Mergers => "mergers",
            CommandName::SaveRateBasis => "save_rate_basis",
            CommandName::MarketRisk => "market_risk",
            CommandName::SaveSimulation => "save_simulation",
            CommandName::ListSimulations => "list_simulations",
            CommandName::RunSimulation => "run_simulation",
            CommandName::PricingMargins => "pricing_margins",
            CommandName::RevenueBridge => "revenue_bridge",
            CommandName::SaveBenchmark => "save_benchmark",
            CommandName::Benchmarks => "benchmarks",
            CommandName::TransferPricing => "transfer_pricing",
            CommandName::SaveTransferPricingPolicy => "save_transfer_pricing_policy",
            CommandName::TransferPricingTest => "transfer_pricing_test",
            CommandName::ClientStatus => "client_status",
            CommandName::SearchPostings => "search_postings",
            CommandName::SealedLedger => "sealed_ledger",
            CommandName::ExportSealed => "export_sealed",
            CommandName::ReceiveSealed => "receive_sealed",
            CommandName::AcknowledgeSealed => "acknowledge_sealed",
            CommandName::Consolidation => "consolidation",
            CommandName::ExportEntityReturn => "export_entity_return",
            CommandName::ImportEntityReturn => "import_entity_return",
            CommandName::SaveConsolidation => "save_consolidation",
            CommandName::ExitCashScheme => "exit_cash_scheme",
        }
    }

    /// What the command may do to a posted document whose id its arguments
    /// take: nothing when it takes none. No command edits or deletes a
    /// posted document (INV-L03), so [`PostedDocumentUse`] has no such
    /// variant, and a new command has to be placed here before it compiles.
    pub fn posted_document_use(self) -> Option<PostedDocumentUse> {
        match self {
            CommandName::ReverseManualJournal | CommandName::ReverseDocument => {
                Some(PostedDocumentUse::Reverse)
            }
            CommandName::DrillDown
            | CommandName::Allocate
            | CommandName::PostFxRealisation
            | CommandName::ConfirmMatch
            | CommandName::AttachFile
            | CommandName::ListAttachments
            | CommandName::ExportSealed => {
                Some(PostedDocumentUse::Read)
            }
            CommandName::Selfcheck
            | CommandName::SaveAccount
            | CommandName::ListAccounts
            | CommandName::SaveManualJournalDraft
            | CommandName::ListManualJournalDrafts
            | CommandName::PostManualJournal
            | CommandName::TrialBalance
            | CommandName::ListDocuments
            | CommandName::ProfitAndLoss
            | CommandName::BalanceSheet
            | CommandName::CreateVault
            | CommandName::OpenVault
            | CommandName::CloseVault
            | CommandName::BackupVault
            | CommandName::RestoreVault
            | CommandName::AcceptRestore
            | CommandName::SaveVaultSetting
            | CommandName::SaveContact
            | CommandName::ListContacts
            | CommandName::SaveTaxCode
            | CommandName::ListTaxCodes
            | CommandName::RecordFxRate
            | CommandName::ListFxRates
            | CommandName::ViewSetupAnswers
            | CommandName::SaveDocumentDraft
            | CommandName::PreviewDocument
            | CommandName::PostDocument
            | CommandName::ListOpenItems
            | CommandName::Unallocate
            | CommandName::AgedList
            | CommandName::ImportBankCsv
            | CommandName::ImportExchangeBatch
            | CommandName::ExchangeDrafts
            | CommandName::TakeExchangeDrafts
            | CommandName::ListStatementLines
            | CommandName::CodeStatementLine
            | CommandName::FindCandidates
            | CommandName::Unmatch
            | CommandName::SaveReconciliation
            | CommandName::ListReconciliations
            | CommandName::FinaliseReconciliation
            | CommandName::CreateFiscalYear
            | CommandName::ListFiscalYears
            | CommandName::LedgerPolicy
            | CommandName::ApplyLedgerPolicy
            | CommandName::SetLockDate
            | CommandName::BuildYearEndClose
            | CommandName::CloseYear
            | CommandName::ReopenYear
            | CommandName::DefineStatutoryPeriod
            | CommandName::ListStatutoryPeriods
            | CommandName::TransitionStatutoryPeriod
            | CommandName::DefineManagementSlice
            | CommandName::ListManagementSlices
            | CommandName::ReopenReconciliation
            | CommandName::AddUser
            | CommandName::ListUsers
            | CommandName::DisableUser
            | CommandName::SetRole
            | CommandName::ChangePassphrase
            | CommandName::RemoveKeySlot
            | CommandName::InstallPack
            | CommandName::PinPackSet
            | CommandName::DriftReport
            | CommandName::ListPacks
            | CommandName::RuleInForce
            | CommandName::ListRuleVersions
            | CommandName::PackInfo
            | CommandName::DocumentTax
            | CommandName::GetReturnDraft
            | CommandName::PrepareReturn
            | CommandName::WriteVatHandoff
            | CommandName::CheckVatHandoff
            | CommandName::ListRegisters
            | CommandName::AccountantChecklist
            | CommandName::RecordDecision
            | CommandName::SaveTracking
            | CommandName::ListTracking
            | CommandName::ImportOpeningBalances
            | CommandName::ListVaults
            | CommandName::LicenceStatus
            | CommandName::EnterLicence
            | CommandName::OpenAttachment
            | CommandName::CheckAttachments
            | CommandName::CleanUnreferencedBlobs
            | CommandName::BuildChecklist
            | CommandName::CloseMonth
            | CommandName::ExportAuditTrail
            | CommandName::ListQueue
            | CommandName::ViewProposal
            | CommandName::Approve
            | CommandName::Reject
            | CommandName::RebuildRuleIndex
            | CommandName::ProposeFromRules
            | CommandName::ProposeFromMatches
            | CommandName::ListMatchProposals
            | CommandName::ApproveMatch
            | CommandName::BatchApprove
            | CommandName::ReverseBatch
            | CommandName::SetAirGap
            | CommandName::AirGapState
            | CommandName::AddDestination
            | CommandName::AllowList
            | CommandName::ClassifyWithModel
            | CommandName::ComputeRatios
            | CommandName::ActivityStatistics
            | CommandName::RebuildReadModels
            | CommandName::ComparePeriods
            | CommandName::ChartSeries
            | CommandName::CashFlowStatement
            | CommandName::SaveSkill
            | CommandName::ListSkills
            | CommandName::ProposeFromSkills
            | CommandName::SaveRecurringJournal
            | CommandName::ListRecurringJournals
            | CommandName::RunRecurringJournals
            | CommandName::ListAuditEvents
            | CommandName::SaveBudget
            | CommandName::BudgetAgainstActual
            | CommandName::SaveAsset
            | CommandName::ListAssets
            | CommandName::PrepareDepreciation
            | CommandName::FluxReview
            | CommandName::SaveFluxExplanation
            | CommandName::JournalAudit
            | CommandName::ReviewAuditEntry
            | CommandName::SaveLossRates
            | CommandName::ExpectedCreditLoss
            | CommandName::PrepareCreditProvision
            | CommandName::SaveCapitalProject
            | CommandName::ListCapitalProjects
            | CommandName::SaveDriver
            | CommandName::SaveForecast
            | CommandName::ListForecasts
            | CommandName::SaveScenario
            | CommandName::ListScenarios
            | CommandName::CompareScenarios
            | CommandName::ForecastAccuracy
            | CommandName::SaveFacility
            | CommandName::SaveCovenant
            | CommandName::TreasuryPosition
            | CommandName::SaveRevenueContract
            | CommandName::ListRevenueContracts
            | CommandName::PrepareRecognition
            | CommandName::SaveCapitalStructure
            | CommandName::CapitalStructure
            | CommandName::ReturnsAndEva
            | CommandName::SaveTaxComputation
            | CommandName::TaxComputation
            | CommandName::PrepareTaxJournal
            | CommandName::CommandCentre
            | CommandName::SpendReview
            | CommandName::SaveEarningsMap
            | CommandName::EarningsQuality
            | CommandName::BoardPack
            | CommandName::SaveBoardCommentary
            | CommandName::MarkBoardPackFinal
            | CommandName::SaveValuation
            | CommandName::ListValuations
            | CommandName::ValuationRange
            | CommandName::ModelRegister
            | CommandName::ReviewModel
            | CommandName::Controls
            | CommandName::SaveControl
            | CommandName::RecordControlTest
            | CommandName::CertifyControls
            | CommandName::UnitEconomics
            | CommandName::SaveFairValue
            | CommandName::ListFairValues
            | CommandName::PrepareRemeasurement
            | CommandName::SaveDistributableMap
            | CommandName::SaveShareholderReturn
            | CommandName::ShareholderReturns
            | CommandName::PrepareDividend
            | CommandName::SaveDeal
            | CommandName::Mergers
            | CommandName::SaveRateBasis
            | CommandName::MarketRisk
            | CommandName::SaveSimulation
            | CommandName::ListSimulations
            | CommandName::RunSimulation
            | CommandName::PricingMargins
            | CommandName::RevenueBridge
            | CommandName::SaveBenchmark
            | CommandName::Benchmarks
            | CommandName::TransferPricing
            | CommandName::SaveTransferPricingPolicy
            | CommandName::TransferPricingTest
            | CommandName::ClientStatus
            | CommandName::SearchPostings
            | CommandName::SealedLedger
            | CommandName::ReceiveSealed
            | CommandName::AcknowledgeSealed
            | CommandName::Consolidation
            | CommandName::ExportEntityReturn
            | CommandName::ImportEntityReturn
            | CommandName::SaveConsolidation
            | CommandName::ExitCashScheme
            | CommandName::ReproduceDocument => None,
        }
    }
}

impl fmt::Display for CommandName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// What a command does with the posted document its arguments name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostedDocumentUse {
    /// It posts a reversal; the document itself is never touched.
    Reverse,
    /// It only reads the document.
    Read,
}

/// Whether a command works with the network off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureTag {
    /// The command needs no network.
    OfflineOk,
    /// The command needs the network. Before the air-gap switch of S38
    /// every such command is refused.
    NeedsNetwork,
}

/// How a command is registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    /// The command.
    pub name: CommandName,
    /// The roles that may run it (enforced from S08).
    pub roles: &'static [Role],
    /// Whether it needs the network.
    pub feature_tag: FeatureTag,
    /// Whether it runs without a session.
    pub pre_session: bool,
}

/// A command's arguments: an opaque JSON value that L4 never interprets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPayload(pub serde_json::Value);

/// A command's result: an opaque JSON value that L4 never interprets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutcome(pub serde_json::Value);

impl CommandPayload {
    /// The payload of an argument struct.
    pub fn of<T: Serialize>(arguments: &T) -> Result<Self, CommandError> {
        serde_json::to_value(arguments)
            .map(CommandPayload)
            .map_err(|_| CommandError::ShapeInvalid)
    }

    /// The argument struct in the payload; `ShapeInvalid` when the payload
    /// is not one.
    pub fn read<T: for<'de> Deserialize<'de>>(&self) -> Result<T, CommandError> {
        serde_json::from_value(self.0.clone()).map_err(|error| {
            // A `Reason` cannot be built from empty text, so a payload that holds
            // one is refused here, before any handler runs (D-149).
            if error.to_string().contains("ReasonRequired") {
                CommandError::Ledger(LedgerError::ReasonRequired)
            } else {
                CommandError::ShapeInvalid
            }
        })
    }
}

impl CommandOutcome {
    /// The outcome of a result value.
    pub fn of<T: Serialize>(result: &T) -> Result<Self, CommandError> {
        serde_json::to_value(result)
            .map(CommandOutcome)
            .map_err(|_| CommandError::ShapeInvalid)
    }

    /// The result value in the outcome; `ShapeInvalid` when the outcome is
    /// not one.
    pub fn read<T: for<'de> Deserialize<'de>>(&self) -> Result<T, CommandError> {
        serde_json::from_value(self.0.clone()).map_err(|_| CommandError::ShapeInvalid)
    }
}

/// An event that a command reports beside its outcome: opaque text. No S01
/// command reports one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEvent(pub String);

/// A named error code of the command channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    /// The command is not registered.
    UnknownCommand,
    /// The command is already registered.
    DuplicateCommand,
    /// The command needs a session and the request names none that is live.
    NoSession,
    /// The command needs the network.
    FeatureNeedsNetwork,
    /// `permissions` refuses the command or the act.
    RedLine,
    /// The user is disabled.
    UserDisabled,
    /// No clock was set, so a handler cannot read the date or the time.
    ClockNotSet,
    /// The payload is not the handler's argument struct, or a result could
    /// not be written as an outcome.
    ShapeInvalid,
    /// An error of the ledger kernel passed through.
    Ledger(LedgerError),
    /// An error code of a handler outside L4.
    Other(String),
    /// A refusal of the vault: its code, and what it names (the path rule
    /// that fired, the holder, the paths as they now are).
    Vault {
        /// The blueprint's code.
        code: String,
        /// What a person is told.
        detail: String,
    },
}

impl CommandError {
    /// The code as written in the blueprint.
    pub fn code(&self) -> &str {
        match self {
            CommandError::UnknownCommand => "UnknownCommand",
            CommandError::DuplicateCommand => "DuplicateCommand",
            CommandError::NoSession => "NoSession",
            CommandError::FeatureNeedsNetwork => "FeatureNeedsNetwork",
            CommandError::RedLine => "RedLine",
            CommandError::UserDisabled => "UserDisabled",
            CommandError::ClockNotSet => "ClockNotSet",
            CommandError::ShapeInvalid => "ShapeInvalid",
            CommandError::Ledger(error) => error.code(),
            CommandError::Other(code) => code,
            CommandError::Vault { code, .. } => code,
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandError::Ledger(error) => error.fmt(formatter),
            CommandError::Vault { detail, .. } => formatter.write_str(detail),
            other => formatter.write_str(other.code()),
        }
    }
}

impl std::error::Error for CommandError {}

impl From<LedgerError> for CommandError {
    fn from(error: LedgerError) -> Self {
        CommandError::Ledger(error)
    }
}

impl From<aurion_l2_subledger::DocumentError> for CommandError {
    fn from(error: aurion_l2_subledger::DocumentError) -> Self {
        match error {
            aurion_l2_subledger::DocumentError::Ledger(error) => CommandError::Ledger(error),
            other => CommandError::Other(other.code().to_owned()),
        }
    }
}

/// Where every handler reads the current date and time (D-182): the system
/// clock in `aurion-app`; in scripts and selfcheck a fixture clock that
/// returns a fixed instant, which only the script itself moves forward.
pub trait Clock {
    /// The current date.
    fn today(&self) -> CurrentDate;
    /// The current UTC time.
    fn now(&self) -> UtcTimestamp;
}

/// The handler of one command. It deserialises the argument struct of its
/// own layer from the payload and returns the result as an outcome.
/// `session` is absent only for a pre-session command.
pub trait CommandHandler {
    /// Runs the command.
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &CommandPayload,
        clock: &dyn Clock,
    ) -> Result<CommandOutcome, CommandError>;
}

/// What a higher layer does after an act that can make its pending work stale (S36). L4 knows no
/// proposal: the composition root registers the hook, L4 calls it and depends on nothing above.
pub trait ProposalSweeper {
    /// Brings the higher layer's pending records up to date with the books, after `command`
    /// succeeded. The hook runs in a unit of its own: the L1 functions that move the lock date,
    /// close or reopen a year and pin a pack set own their units, so the sweep follows them.
    /// Nothing can post from a stale record meanwhile, because the decision re-checks the lock and
    /// the match state itself.
    fn refresh(
        &self,
        session: &mut Session,
        command: CommandName,
        clock: &dyn Clock,
    ) -> Result<(), CommandError>;
}

/// The acts after which pending proposals may be stale: a statement line was coded or matched,
/// the lock date moved, a year closed or reopened, a month closed, or the pin set changed.
#[must_use]
pub fn sweeps_after(command: CommandName) -> bool {
    matches!(
        command,
        CommandName::CodeStatementLine
            | CommandName::ConfirmMatch
            | CommandName::SetLockDate
            | CommandName::CloseYear
            | CommandName::ReopenYear
            | CommandName::PinPackSet
            | CommandName::CloseMonth
    )
}

/// One call on the command channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRequest {
    /// The session the call runs in; absent for a pre-session command.
    pub session_id: Option<String>,
    /// The command.
    pub command: CommandName,
    /// The command's arguments.
    pub payload: CommandPayload,
}

/// The answer of the command channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResponse {
    /// The outcome, or the error code.
    pub result: Result<CommandOutcome, CommandError>,
    /// The events the command reported.
    pub events: Vec<CommandEvent>,
}

struct Registered {
    spec: CommandSpec,
    handler: Box<dyn CommandHandler + Send>,
}

/// The command registry: handlers, sessions and the clock.
#[derive(Default)]
pub struct Commands {
    registered: BTreeMap<CommandName, Registered>,
    sessions: BTreeMap<String, Session>,
    clock: Option<Box<dyn Clock + Send>>,
    /// The migration units every layer registered (D-188).
    migrations: Vec<MigrationUnit>,
    /// The audit codes every vault connection registers on itself.
    audit_specs: Vec<AuditActionSpec>,
    kdf_profile: KdfProfile,
    /// Test builds: the frozen list a migration is checked against, in place
    /// of the compiled `FROZEN.lock` (INV-V07 fixture units).
    #[cfg(any(test, feature = "test-fixtures"))]
    frozen_lock: Option<String>,
    /// Test builds: the fault point `migration.unit(n)` for the next open.
    #[cfg(any(test, feature = "test-fixtures"))]
    migration_fault: Option<u32>,
    /// The restores `restore_vault` recorded, by session (D-175).
    restores: self::vault::Restores,
    /// Where installed cartridge packs are kept (S09).
    pack_config: std::sync::Arc<handlers_s09::PackConfig>,
    /// The application data folder: the library index and the closing snapshots live
    /// in it (S13). A host that sets none writes neither.
    app_data: Option<std::path::PathBuf>,
    /// The Keychain service that also keeps each vault's audit-chain head; `None` keeps the file only.
    anchor_keychain: Option<String>,
    /// Where the installation's egress settings are (S38): the application data folder.
    egress_dir: std::sync::Arc<EgressDir>,
    /// The hook a higher layer registered to refresh its pending records (S36).
    sweeper: Option<Box<dyn ProposalSweeper + Send>>,
    /// The act whose refresh failed after it committed; retried, alone, before the next command.
    sweep_pending: Option<CommandName>,
    /// Where the licence leaves writing, and the day that was worked out for (H2).
    licence_cache: Option<(String, crate::licensing::Writing)>,
}

impl fmt::Debug for Commands {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Commands")
            .field("registered", &self.registered.keys().collect::<Vec<_>>())
            .field("sessions", &self.sessions.keys().collect::<Vec<_>>())
            .field("clock_set", &self.clock.is_some())
            .finish()
    }
}

impl Commands {
    /// An empty registry: no handler, no session, no clock.
    pub fn new() -> Self {
        Self::default()
    }

    /// `l4.commands.register`: registers the handler of a command.
    ///
    /// Errors: `DuplicateCommand` when the command already has a handler;
    /// the first handler stays.
    pub fn register(
        &mut self,
        spec: CommandSpec,
        handler: Box<dyn CommandHandler + Send>,
    ) -> Result<CommandName, CommandError> {
        if self.registered.contains_key(&spec.name) {
            return Err(CommandError::DuplicateCommand);
        }
        self.registered
            .insert(spec.name, Registered { spec, handler });
        Ok(spec.name)
    }

    /// `l4.commands.register_sweeper`: registers the hook `dispatch` calls after an act of
    /// [`sweeps_after`] succeeded (S36). A second call replaces the first.
    pub fn register_sweeper(&mut self, sweeper: Box<dyn ProposalSweeper + Send>) {
        self.sweeper = Some(sweeper);
    }

    /// `l4.commands.set_clock`: sets the clock every handler reads. The
    /// composition root calls it once at start-up; a later call replaces
    /// the clock.
    /// `l4.commands.set_pack_store`: the folder where installed cartridge packs
    /// are kept. The composition root sets it once at start-up.
    pub fn set_pack_store(&mut self, path: std::path::PathBuf) {
        self.pack_config.set(path);
    }

    /// `l4.commands.set_app_data_dir`: the application data folder, where the library
    /// index (`library.json`) and the automatic closing snapshots (`snapshots/`) are
    /// written (S13, D-26). The composition root sets it once at start-up.
    pub fn set_app_data_dir(&mut self, path: std::path::PathBuf) {
        self.egress_dir.set(path.clone());
        self.app_data = Some(path);
    }

    /// `l4.commands.set_anchor_keychain`: the Keychain service under which each close also keeps
    /// the vault's audit-chain head, read before the file on open. The desktop app sets it once at
    /// start-up; tests and the command line leave it unset, so they never touch the Keychain.
    pub fn set_anchor_keychain(&mut self, service: String) {
        self.anchor_keychain = Some(service);
    }

    /// Test builds: verifies packs against `set` instead of the compiled key
    /// set, so a test can sign with the public test key (RFC 8032 TEST 1).
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn trust_keys_for_tests(&mut self, set: aurion_l0_platform::crypto::TrustedKeySet) {
        self.pack_config.trust_for_tests(set);
    }

    pub fn set_clock(&mut self, clock: Box<dyn Clock + Send>) {
        self.clock = Some(clock);
    }

    /// `l4.commands.attach_session`: places an authenticated session in the
    /// session table and returns its channel form. The composition root
    /// uses it in S01 and S02 after `l4.permissions.authenticate` (D-184).
    pub fn attach_session(&mut self, session: Session) -> SessionView {
        let view = session.view();
        self.sessions.insert(view.session_id.clone(), session);
        view
    }

    /// The shared holder of the installation's egress settings folder, for a higher layer's
    /// handler that reaches the gate (S39).
    pub fn egress_dir(&self) -> std::sync::Arc<EgressDir> {
        std::sync::Arc::clone(&self.egress_dir)
    }

    /// Whether the command has a handler.
    pub fn is_registered(&self, name: CommandName) -> bool {
        Self::is_vault_command(name) || self.registered.contains_key(&name)
    }

    /// The live session with this id, for reading.
    pub fn session(&self, session_id: &str) -> Option<&Session> {
        self.sessions.get(session_id)
    }

    /// The live session with this id, for a composition root, a script or
    /// a selfcheck row that works on the session's ledger directly.
    pub fn session_mut(&mut self, session_id: &str) -> Option<&mut Session> {
        self.sessions.get_mut(session_id)
    }

    /// `l4.commands.dispatch`: the single entry point. It finds the
    /// command's handler, finds the session unless the command is
    /// pre-session, refuses a command that needs the network, asks
    /// `l4.permissions.authorize`, and then runs the handler.
    ///
    /// Errors, each before any handler runs: `UnknownCommand`, `NoSession`,
    /// `FeatureNeedsNetwork`, the errors of `authorize`, `ClockNotSet`.
    /// `dispatch` never inspects the payload.
    pub fn dispatch(&mut self, request: CommandRequest) -> CommandResponse {
        CommandResponse {
            result: self.run(&request),
            // No S01 command reports an event.
            events: Vec::new(),
        }
    }

    /// The checks of `dispatch`, in order, then the handler.
    fn run(&mut self, request: &CommandRequest) -> Result<CommandOutcome, CommandError> {
        // The vault lifecycle creates and removes sessions, which only this
        // registry may do (D-175).
        if Self::is_vault_command(request.command) {
            return self.run_vault(request);
        }
        let registered = self
            .registered
            .get(&request.command)
            .ok_or(CommandError::UnknownCommand)?;
        let mut session = if registered.spec.pre_session {
            None
        } else {
            let session_id = request
                .session_id
                .as_deref()
                .ok_or(CommandError::NoSession)?;
            Some(
                self.sessions
                    .get_mut(session_id)
                    .ok_or(CommandError::NoSession)?,
            )
        };
        // The application makes no network call before the air-gap switch
        // of S38, so until then a command that needs the network is refused
        // whatever the state (fail closed).
        if registered.spec.feature_tag == FeatureTag::NeedsNetwork
            && self.egress_dir.air_gap() == aurion_l0_platform::egress::AirGap::On
        {
            return Err(CommandError::FeatureNeedsNetwork);
        }
        if let Some(session) = &session {
            permissions::authorize(session, request.command)?;
        }
        // A restored copy is for looking at until it is accepted (AC28): only commands a Viewer
        // may run are allowed in it.
        if request.session_id.as_deref().is_some_and(|id| self.restores.contains_key(id))
            && !registered.spec.roles.contains(&Role::Viewer)
        {
            return Err(CommandError::Other("RestoreCopyReadOnly".to_owned()));
        }
        let clock = self.clock.as_deref().ok_or(CommandError::ClockNotSet)?;
        // Once a licence's term and grace, or the vault's trial, have passed, only reading and
        // export run (H2); a licence never grants a role.
        if let Some(session) = &session
            && !registered.spec.roles.contains(&Role::Viewer)
            && !request.command.as_str().starts_with("export_")
            && let Some(code) = crate::licensing::licence_refusal(
                self.app_data.as_deref(),
                &mut self.licence_cache,
                &clock.today().0.to_string(),
                Some(session.connection()),
            )?
        {
            return Err(CommandError::Other(code.to_owned()));
        }
        // A refresh that failed after an earlier act is retried first, alone; the act itself is
        // never repeated (AC14).
        if let (Some(pending), Some(sweeper), Some(session)) =
            (self.sweep_pending, self.sweeper.as_deref(), session.as_deref_mut())
            && sweeper.refresh(session, pending, clock).is_ok()
        {
            self.sweep_pending = None;
        }
        #[cfg(any(test, feature = "test-fixtures"))]
        let before = session.as_deref().and_then(write_probe::mark);
        let outcome =
            registered
                .handler
                .handle(session.as_deref_mut(), &request.payload, clock)?;
        #[cfg(any(test, feature = "test-fixtures"))]
        if let (Some(before), Some(session)) = (before, session.as_deref()) {
            write_probe::check(request.command, session, before);
        }
        if sweeps_after(request.command)
            && let (Some(sweeper), Some(session)) = (self.sweeper.as_deref(), session)
        {
            // The act has committed and its result is returned once. A failed sweep leaves
            // proposals Pending that cannot be approved anyway (the decision re-checks the
            // books); it is kept and retried before the next command.
            if sweeper.refresh(session, request.command, clock).is_err() {
                self.sweep_pending = Some(request.command);
            }
        }
        Ok(outcome)
    }

    /// `l4.commands.selfcheck`: dispatches the pre-session `selfcheck`
    /// command and returns its report. L4 holds no registry: the report
    /// comes from the handler that the composition root registered.
    pub fn selfcheck(&mut self) -> Result<SelfcheckReport, CommandError> {
        let response = self.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::Selfcheck,
            payload: CommandPayload::of(&SelfcheckRequest {})?,
        });
        response.result?.read()
    }
}

/// Registers the handlers of the S01 commands that L4 owns: every S01
/// command but `selfcheck`, whose handler the composition root registers.
///
/// Errors: `DuplicateCommand` when one of them is already registered.
pub fn register_ledger_commands(commands: &mut Commands) -> Result<(), CommandError> {
    handlers::register(commands)?;
    egress::register(commands)
}

/// The spec of the `selfcheck` command: pre-session and offline, for every
/// role. The composition root registers its handler with it.
pub const SELFCHECK_SPEC: CommandSpec = CommandSpec {
    name: CommandName::Selfcheck,
    roles: &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
    feature_tag: FeatureTag::OfflineOk,
    pre_session: true,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod vault_tests;

#[cfg(test)]
mod s09_tests;

#[cfg(test)]
mod s12_tests;

pub use self::handlers_s13::{
    AttachFileArgs, BlobCheckView, BlobProblemView, BlobRemovalView, CheckAttachmentsArgs, CleanBlobsArgs,
    ListAttachmentsArgs, OpenAttachmentArgs, OpenedAttachmentView,
};
pub use self::handlers_s14::{
    AuditActorOption, AuditChainView, AuditLogView, AuditRowView, AuditTrailExportView,
    BACKUP_MAX_AGE_DEFAULT_DAYS, BACKUP_MAX_AGE_KEY, CloseFacts, ExportAuditTrailArgs, ListRegistersArgs, AccountantChecklistArgs,
    ListAuditEventsArgs, PAGE_ROWS, close_facts,
};
pub use self::vault::ListVaultsArgs;
pub use self::egress::{
    AddDestinationArgs, AirGapStateArgs, AirGapStateView, AllowListArgs, AllowListEntryView,
    AllowListView, EgressDir, FeatureView, SetAirGapArgs,
};

pub use self::handlers_s09::{
    DriftReportArgs, DriftReportView, InstallPackArgs, ListPacksArgs, ListRuleVersionsArgs,
    PackInfoArgs, PackInfoView, PackRef, PackView, PinPackSetArgs, PinReceiptView,
    DocumentTaxArgs, DocumentTaxView, DriftDocumentView, DrillRefView, ReferenceDateView,
    ReproduceView, ReturnArgs, ReturnBoxView, ReturnDraftView, VAT_REGISTRATION_KEY,
    WriteVatHandoffArgs, CheckVatHandoffArgs, VatHandoffView, VatHandoffEventView,
    RuleInForceArgs, RuleVersionListView, RuleVersionSetView, RuleVersionView, TaxComponentView,
    WatchEntryView,
};
