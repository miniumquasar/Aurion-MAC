//! Which commands take a posted document, and what they may do to it (INV-L03).

use super::{CommandName, PostedDocumentUse};

impl CommandName {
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
            | CommandName::LaterFeatures
            | CommandName::DeclareGroupBook
            | CommandName::GroupStatus
            | CommandName::PostElimination
            | CommandName::PostRevaluation
            | CommandName::EnableSecondBook
            | CommandName::SecondBooks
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
            | CommandName::StatutoryCalendar
            | CommandName::CheckPartyIdentifier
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
