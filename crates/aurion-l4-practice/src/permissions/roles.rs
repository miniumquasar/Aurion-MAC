//! The role table and the argument-dependent red lines (S08, D-88, D-157, D-170,
//! D-174). Every role check of the application sits in this module and nowhere
//! else (INV-L13): L1 and L2 do none.

use aurion_l1_ledger::period::StatutoryPeriodState;
use serde::{Deserialize, Serialize};

use super::{Role, Session};
use crate::commands::{CommandError, CommandName};

const EVERY_USER: &[Role] = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
const POSTING_RIGHTS: &[Role] = &[Role::Owner, Role::Reviewer, Role::Preparer];
const REVIEWER_OR_OWNER: &[Role] = &[Role::Owner, Role::Reviewer];
const OWNER: &[Role] = &[Role::Owner];

/// The least restrictive roles a command name allows (§9). A command that needs no
/// session is not asked.
#[must_use]
pub fn roles_of(command: CommandName) -> &'static [Role] {
    use CommandName as C;
    match command {
        // Reads, and the acts of every Active user: closing the vault (D-174) and
        // changing one's own passphrase.
        C::Selfcheck
        | C::ListAccounts
        | C::ListManualJournalDrafts
        | C::TrialBalance
        | C::ListDocuments
        | C::ProfitAndLoss
        | C::BalanceSheet
        | C::DrillDown
        | C::ListContacts
        | C::ListTaxCodes
        | C::ListFxRates
        | C::LaterFeatures
        | C::GroupStatus
        | C::SecondBooks
        | C::PreviewDocument
        | C::ListOpenItems
        | C::AgedList
        | C::ListStatementLines
        | C::ExchangeDrafts
        | C::FindCandidates
        | C::ListReconciliations
        | C::ListFiscalYears
        | C::LedgerPolicy
        | C::ListStatutoryPeriods
        | C::ListManagementSlices
        | C::BuildYearEndClose
        | C::ListUsers
        | C::DocumentTax
        | C::GetReturnDraft
        | C::ReproduceDocument
        | C::ListTracking
        | C::ListVaults
        | C::LicenceStatus
        | C::EnterLicence
        | C::OpenAttachment
        | C::ListAttachments
        | C::CheckAttachments
        | C::ListRegisters
        | C::BuildChecklist
        | C::ListQueue
        | C::ViewProposal
        | C::ComputeRatios
        | C::ActivityStatistics
        | C::RebuildReadModels
        | C::ComparePeriods
        | C::ChartSeries
        | C::CashFlowStatement
        | C::TreasuryPosition
        | C::MarketRisk
        | C::CommandCentre
        | C::ClientStatus
        | C::SearchPostings
        | C::SealedLedger
        | C::Consolidation
        | C::SpendReview
        | C::EarningsQuality
        | C::BoardPack
        | C::ListValuations
        | C::ValuationRange
        | C::Mergers
        | C::Benchmarks
        | C::TransferPricing
        | C::UnitEconomics
        | C::PricingMargins
        | C::RevenueBridge
        | C::ModelRegister
        | C::Controls
        | C::CapitalStructure
        | C::ReturnsAndEva
        | C::TaxComputation
        | C::AirGapState
        | C::AllowList
        | C::RebuildRuleIndex
        | C::ListMatchProposals
        | C::ListSkills
        | C::ListRecurringJournals
        | C::BudgetAgainstActual
        | C::ListAssets
        | C::ListRevenueContracts
        | C::ListFairValues
        | C::ShareholderReturns
        | C::ListCapitalProjects
        | C::ListForecasts
        | C::ListScenarios
        | C::ListSimulations
        | C::RunSimulation
        | C::CompareScenarios
        | C::ForecastAccuracy
        | C::ExpectedCreditLoss
        | C::FluxReview
        | C::ListPacks
        | C::RuleInForce
        | C::ListRuleVersions
        | C::StatutoryCalendar
        | C::PackInfo
        | C::CloseVault
        | C::ChangePassphrase
        | C::CreateVault
        | C::OpenVault
        | C::RestoreVault => EVERY_USER,
        // Any human with posting rights (D-157), and a backup (D-174).
        C::SaveAccount
        | C::SaveBudget
        | C::SaveLossRates
        | C::SaveAsset
        | C::SaveRevenueContract
        | C::SaveFairValue
        | C::SaveShareholderReturn
        | C::SaveCapitalProject
        | C::SaveFacility
        | C::SaveRateBasis
        | C::SaveCovenant
        | C::SaveCapitalStructure
        | C::SaveEarningsMap
        | C::SaveDistributableMap
        | C::SaveBoardCommentary
        | C::SaveValuation
        | C::SaveDeal
        | C::SaveBenchmark
        | C::SaveTransferPricingPolicy
        | C::TransferPricingTest
        | C::ExportSealed
        | C::ReceiveSealed
        | C::AcknowledgeSealed
        | C::ExportEntityReturn
        | C::ImportEntityReturn
        | C::SaveConsolidation
        | C::SaveTaxComputation
        | C::PrepareTaxJournal
        | C::SaveDriver
        | C::SaveForecast
        | C::SaveScenario
        | C::SaveSimulation
        | C::SaveFluxExplanation
        | C::SaveManualJournalDraft
        | C::RunRecurringJournals
        | C::PrepareDepreciation
        | C::PrepareRecognition
        | C::PrepareRemeasurement
        | C::PrepareDividend
        | C::PrepareCreditProvision
        | C::PostManualJournal
        | C::ReverseManualJournal
        | C::SaveContact
        | C::CheckPartyIdentifier
        | C::SaveTaxCode
        | C::RecordFxRate
        | C::PostFxRealisation
        | C::PostRevaluation
        | C::PostElimination
        | C::SaveTracking
        | C::ImportOpeningBalances
        | C::AttachFile
        | C::SaveDocumentDraft
        | C::PostDocument
        | C::ReverseDocument
        | C::Allocate
        | C::Unallocate
        | C::ImportBankCsv
        | C::ImportExchangeBatch
        | C::TakeExchangeDrafts
        | C::CodeStatementLine
        | C::Approve
        | C::Reject
        | C::ProposeFromRules
        | C::ProposeFromMatches
        | C::ProposeFromSkills
        | C::ApproveMatch
        | C::ClassifyWithModel
        | C::BatchApprove
        | C::ReverseBatch
        | C::ConfirmMatch
        | C::Unmatch
        | C::SaveReconciliation
        | C::FinaliseReconciliation
        | C::RecordControlTest
        | C::BackupVault => POSTING_RIGHTS,
        // Lock, year-end close, Finalise a statutory period, reopen a reconciliation.
        C::SetLockDate
        | C::CloseYear
        | C::TransitionStatutoryPeriod
        | C::CloseMonth
        | C::ExportAuditTrail
        | C::ListAuditEvents
        | C::JournalAudit
        | C::ReviewAuditEntry
        | C::ReviewModel
        | C::SaveControl
        | C::MarkBoardPackFinal
        | C::SaveSkill
        | C::SaveRecurringJournal
        | C::ReopenReconciliation
        | C::AccountantChecklist
        | C::RecordDecision => REVIEWER_OR_OWNER,
        // The Owner's acts.
        C::CreateFiscalYear
        | C::ExitCashScheme
        | C::DefineStatutoryPeriod
        | C::DefineManagementSlice
        | C::ApplyLedgerPolicy
        | C::ReopenYear
        | C::AddUser
        | C::DisableUser
        | C::SetRole
        | C::RemoveKeySlot
        | C::SetAirGap
        | C::AddDestination
        | C::SaveVaultSetting
        | C::InstallPack
        | C::PinPackSet
        | C::DriftReport
        | C::PrepareReturn
        | C::WriteVatHandoff
        | C::CheckVatHandoff
        | C::CleanUnreferencedBlobs
        | C::CertifyControls
        | C::DeclareGroupBook
        | C::EnableSecondBook
        | C::AcceptRestore => OWNER,
    }
}

/// Whether the user's role is one of `allowed`.
pub(crate) fn permits(session: &Session, allowed: &[Role]) -> bool {
    allowed.contains(&session.role())
}

/// Refuses with `RedLine` unless the session's user is an Owner.
pub(crate) fn require_owner(session: &Session) -> Result<(), CommandError> {
    if permits(session, OWNER) {
        Ok(())
    } else {
        Err(CommandError::RedLine)
    }
}

/// Which way a lock-date change moves the date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockMove {
    /// A first lock date, or a later one than the current.
    Forward,
    /// An earlier one than the current.
    Back,
}

/// What a handler reads before any write, for `authorize_act` (D-170).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActFacts {
    /// The command.
    pub command: CommandName,
    /// The `adjustment` flag of the intent to be committed (for a reversal, of the
    /// original).
    pub adjustment: bool,
    /// Whether a posting touches an account whose restricted-equity flag is set.
    pub restricted_equity: bool,
    /// For `set_lock_date`, the direction of the move.
    pub lock_move: Option<LockMove>,
    /// For `transition_statutory_period`, the from and the to state.
    pub statutory_transition: Option<(StatutoryPeriodState, StatutoryPeriodState)>,
}

impl ActFacts {
    /// Facts of a command with nothing argument-dependent.
    #[must_use]
    pub fn of(command: CommandName) -> ActFacts {
        ActFacts {
            command,
            adjustment: false,
            restricted_equity: false,
            lock_move: None,
            statutory_transition: None,
        }
    }
}

/// `l4.permissions.authorize_act`: the rows of the red-line table that depend on
/// the arguments. An adjustment posting or a posting to a restricted-equity account:
/// Reviewer or Owner. A lock-date move back: Owner. To Finalised: Reviewer or Owner.
/// Finalised to Open: Owner. A breach is `RedLine`, and the handler writes nothing.
pub fn authorize_act(session: &Session, facts: &ActFacts) -> Result<(), CommandError> {
    let refuse = || Err(CommandError::RedLine);
    if (facts.adjustment || facts.restricted_equity) && !permits(session, REVIEWER_OR_OWNER) {
        return refuse();
    }
    if facts.lock_move == Some(LockMove::Back) && !permits(session, OWNER) {
        return refuse();
    }
    if let Some((from, to)) = facts.statutory_transition {
        let allowed = match (from, to) {
            (StatutoryPeriodState::Finalised, StatutoryPeriodState::Open) => OWNER,
            (StatutoryPeriodState::Prepared, StatutoryPeriodState::Open) => REVIEWER_OR_OWNER,
            (_, StatutoryPeriodState::Finalised) => REVIEWER_OR_OWNER,
            _ => POSTING_RIGHTS,
        };
        if !permits(session, allowed) {
            return refuse();
        }
    }
    Ok(())
}

/// Whether a proposer (a rule or a model) may run `command`: never. A proposer holds no session
/// and no role; its one act, `l5.proposal.create_proposal`, is a library call and not a command,
/// so a command dispatched in its name is refused whatever it is (INV-R06, INV-L13).
#[must_use]
pub fn proposer_may(_command: CommandName) -> bool {
    false
}
