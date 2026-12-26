//! The argument structs of the S01 and S02 commands whose handlers L4 owns.
//!
//! Each handler deserialises its own struct from the opaque
//! `CommandPayload` (D-149). No struct names a book: the handler takes the
//! book from the session (D-184). Results are the kernel's own result types.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::audit::{Reason, UserId};
use aurion_l1_ledger::period::{FiscalYearId, LedgerPolicy, LongYearKind, StatutoryPeriodId, StatutoryPeriodState};
use aurion_l2_subledger::ids::ReconciliationId;
use crate::permissions::{Role, UserInput};
use aurion_l1_ledger::chart::{AccountInput, ChartFilter};
use aurion_l1_ledger::journal::{LineInput, ManualJournalDraftId};
use aurion_l1_ledger::posting::{
    DateRange, DocumentId, DocumentType, DrillTarget, IdempotencyKey, PeriodSelector,
};
use aurion_l2_subledger::documents::{ContactInput, DocumentDraftInput, TaxCodeInput};
use aurion_l2_subledger::ids::DraftId;
use aurion_l2_subledger::ids::{AllocationId, ContactId};
use aurion_l2_subledger::open_items::{AllocationInput, OpenItemQuery, OpenItemSide};
use serde::{Deserialize, Serialize};

/// The arguments of `save_account`: create, edit or deactivate an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveAccountArgs {
    /// The account as it should be.
    pub account: AccountInput,
}

/// The arguments of `save_tracking`: create, edit or archive a tracking category or value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveTrackingArgs {
    /// The category or value as it should be.
    pub tracking: aurion_l1_ledger::chart::TrackingInput,
}

/// The arguments of `list_tracking`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListTrackingArgs {}

/// The arguments of `list_accounts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListAccountsArgs {
    /// Which accounts to list.
    #[serde(default)]
    pub filter: ChartFilter,
}

/// The arguments of `save_manual_journal_draft`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveManualJournalDraftArgs {
    /// The draft to update; absent to create one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_id: Option<ManualJournalDraftId>,
    /// The accounting date.
    pub date: Date,
    /// Whether the journal belongs to the adjustment period.
    pub adjustment: bool,
    /// The lines.
    pub lines: Vec<LineInput>,
    /// The journal's narrative.
    pub narrative: String,
}

/// The arguments of `list_manual_journal_drafts`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListManualJournalDraftsArgs {}

/// The arguments of `post_manual_journal`. The UI creates the key once per
/// entry form and reuses it when the same form is sent again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostManualJournalArgs {
    /// The draft to post.
    pub draft_id: ManualJournalDraftId,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `reverse_manual_journal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverseManualJournalArgs {
    /// The posted document to reverse.
    pub document_id: DocumentId,
    /// The reversal's date; the original's date when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<Date>,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `trial_balance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialBalanceArgs {
    /// The dates covered.
    pub selector: PeriodSelector,
}

/// The arguments of `list_documents`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListDocumentsArgs {
    /// Only documents of this type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_type: Option<DocumentType>,
    /// Only documents of the journal with this code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal_code: Option<String>,
    /// Only documents dated within this range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<DateRange>,
}

/// The arguments of `profit_and_loss`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfitAndLossArgs {
    /// The dates covered, both ends included.
    pub selector: PeriodSelector,
}

/// The arguments of `balance_sheet`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BalanceSheetArgs {
    /// The date the balance sheet is as at.
    pub as_at: Date,
}

/// The arguments of `drill_down`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrillDownArgs {
    /// The cell, account or document to open.
    pub target: DrillTarget,
}

/// The arguments of `save_contact`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveContactArgs {
    /// The contact as it should be.
    pub contact: ContactInput,
}

/// The arguments of `list_contacts`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListContactsArgs {}

/// The arguments of `save_tax_code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveTaxCodeArgs {
    /// The tax code as it should be.
    pub tax_code: TaxCodeInput,
}

/// The arguments of `list_tax_codes`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListTaxCodesArgs {}

/// The arguments of `record_fx_rate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordFxRateArgs {
    /// The rate as a person typed it.
    pub rate: aurion_l1_ledger::fx::FxRateInput,
}

/// The arguments of `list_fx_rates`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListFxRatesArgs {}

/// The arguments of `later_features`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaterFeaturesArgs {}

/// The arguments of `declare_group_book` and `group_status`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupBookArgs {}

/// The arguments of `post_elimination`: signed lines in the base currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostEliminationArgs {
    /// The date of the elimination.
    pub date: Date,
    /// Why it is posted.
    pub narrative: String,
    /// The lines; they sum to zero.
    pub lines: Vec<LineInput>,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `post_fx_realisation`: the invoice or bill and the receipt or payment
/// allocated to it, and the account that takes the exchange difference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostFxRealisationArgs {
    /// The invoice or bill.
    pub settled: DocumentId,
    /// The receipt or payment.
    pub paying: DocumentId,
    /// The account for exchange gains and losses.
    pub difference_account: aurion_l1_ledger::chart::AccountId,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `post_revaluation`: the period-end date and the account that takes the
/// unrealised exchange difference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostRevaluationArgs {
    /// The date the open items are revalued at; the reversal is dated the day after.
    pub date: aurion_l1_ledger::Date,
    /// The account for exchange gains and losses.
    pub difference_account: aurion_l1_ledger::chart::AccountId,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `enable_second_book`: its name and how it recognises differently, as
/// pairs of statutory account and the account this book uses instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnableSecondBookArgs {
    /// The book's name.
    pub name: String,
    /// Statutory account to this book's account.
    pub remap: Vec<(aurion_l1_ledger::chart::AccountId, aurion_l1_ledger::chart::AccountId)>,
}

/// The arguments of `second_books`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecondBooksArgs {}

/// The arguments of `save_document_draft`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveDocumentDraftArgs {
    /// The draft as it should be.
    pub draft: DocumentDraftInput,
}

/// The arguments of `preview_document`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewDocumentArgs {
    /// The draft to preview.
    pub draft_id: DraftId,
}

/// The arguments of `post_document`. The UI creates the key once per entry
/// form and reuses it when the same form is sent again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostDocumentArgs {
    /// The draft to post.
    pub draft_id: DraftId,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `reverse_document`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverseDocumentArgs {
    /// The posted document to reverse.
    pub document_id: DocumentId,
    /// The reversal's date; the original's date when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<Date>,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `list_open_items`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListOpenItemsArgs {
    /// The question.
    pub query: OpenItemQuery,
}

/// The arguments of `allocate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocateArgs {
    /// The payment, the invoice or bill, the amount and the date.
    pub allocation: AllocationInput,
    /// The key of this call; a repeat returns the first receipt.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `unallocate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnallocateArgs {
    /// The allocation to cancel.
    pub allocation_id: AllocationId,
    /// The key of this call; a repeat returns the first receipt.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `aged_list`. The buckets are not an argument: the handler reads
/// the vault setting `aged_buckets` and passes it to the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgedListArgs {
    /// The side.
    pub side: OpenItemSide,
    /// The date the list is as at.
    pub as_of: Date,
    /// Only the items of this contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<ContactId>,
}

/// The arguments of `import_bank_csv`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportBankCsvArgs {
    /// The file, the column mapping, the bank account and the mode.
    pub import: crate::import::BankCsvImport,
}

/// The arguments of `list_statement_lines`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListStatementLinesArgs {
    /// The bank account and which lines.
    pub filter: aurion_l2_subledger::matching::StatementLineFilter,
}

/// The arguments of `code_statement_line`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeStatementLineArgs {
    /// The line, the account, the tax code, the contact and the narrative.
    pub coding: aurion_l2_subledger::documents::LineCoding,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `find_candidates`. The window is not an argument: the handler
/// reads the vault setting `match_window` and passes it to the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindCandidatesArgs {
    /// The statement line.
    pub line_id: aurion_l2_subledger::ids::StatementLineId,
}

/// The arguments of `confirm_match`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmMatchArgs {
    /// The statement lines and the ledger postings that belong together.
    pub input: aurion_l2_subledger::matching::MatchInput,
}

/// The arguments of `unmatch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnmatchArgs {
    /// The match to cancel.
    pub match_id: aurion_l2_subledger::ids::MatchId,
}

/// The arguments of `save_reconciliation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveReconciliationArgs {
    /// The bank account, the statement date and the typed balance.
    pub reconciliation: aurion_l2_subledger::matching::ReconciliationInput,
}

/// The arguments of `list_reconciliations`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListReconciliationsArgs {
    /// The bank account.
    pub bank_account: aurion_l1_ledger::chart::AccountId,
}

/// The arguments of `finalise_reconciliation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinaliseReconciliationArgs {
    /// The Draft to finalise.
    pub reconciliation_id: aurion_l2_subledger::ids::ReconciliationId,
}

/// The arguments of `create_fiscal_year`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateFiscalYearArgs {
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
    /// Whether the year has an adjustment period.
    pub adjustment_period: bool,
    /// The kind of longer fiscal year the Owner applies, where the policy
    /// lists it (S09).
    #[serde(default)]
    pub long_year: Option<LongYearKind>,
}

/// The arguments of `list_fiscal_years`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListFiscalYearsArgs {}

/// The arguments of `ledger_policy`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerPolicyArgs {
    /// The date the policy is read for; today when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<Date>,
}

/// The arguments of `apply_ledger_policy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyLedgerPolicyArgs {
    /// The policy to apply; a relaxation of the one in force is refused.
    pub policy: LedgerPolicy,
}

/// The arguments of `set_lock_date`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetLockDateArgs {
    /// The new lock date.
    pub date: Date,
    /// Why; required to move the date back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// The person's own passphrase, re-entered; required to move the date back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<String>,
}

impl std::fmt::Debug for SetLockDateArgs {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SetLockDateArgs")
            .field("date", &self.date)
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

/// The arguments of `build_year_end_close`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildYearEndCloseArgs {
    /// The fiscal year.
    pub fiscal_year_id: FiscalYearId,
}

/// The arguments of `close_year`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloseYearArgs {
    /// The fiscal year.
    pub fiscal_year_id: FiscalYearId,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `reopen_year`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReopenYearArgs {
    /// The fiscal year.
    pub fiscal_year_id: FiscalYearId,
    /// Why the year is reopened.
    pub reason: Reason,
    /// The key of this posting call.
    pub idempotency_key: IdempotencyKey,
}

/// The arguments of `define_statutory_period`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefineStatutoryPeriodArgs {
    /// The obligation code; `manual` under the manual determiner.
    pub obligation: String,
    /// The period's code.
    pub code: String,
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
}

/// The arguments of `list_statutory_periods`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListStatutoryPeriodsArgs {
    /// Only this obligation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obligation: Option<String>,
    /// Only periods containing this date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containing: Option<Date>,
    /// Only periods in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StatutoryPeriodState>,
}

/// The arguments of `transition_statutory_period`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransitionStatutoryPeriodArgs {
    /// The period.
    pub statutory_period_id: StatutoryPeriodId,
    /// The state to move to.
    pub to: StatutoryPeriodState,
    /// Why; required to return a Finalised period to Open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
}

/// The arguments of `define_management_slice`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefineManagementSliceArgs {
    /// The slice's name.
    pub name: String,
    /// The first day.
    pub start: Date,
    /// The last day.
    pub end: Date,
}

/// The arguments of `list_management_slices`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListManagementSlicesArgs {}

/// The arguments of `reopen_reconciliation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReopenReconciliationArgs {
    /// The Finalised reconciliation.
    pub reconciliation_id: ReconciliationId,
    /// Why it is reopened.
    pub reason: Reason,
}

/// The arguments of `add_user`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddUserArgs {
    /// The new user.
    pub user: UserInput,
    /// The Owner's current passphrase, which unwraps the data key.
    pub owner_passphrase: String,
}

/// The arguments of `list_users`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListUsersArgs {}

/// The arguments of `disable_user`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisableUserArgs {
    /// The user.
    pub user_id: UserId,
}

/// The arguments of `set_role`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetRoleArgs {
    /// The user.
    pub user_id: UserId,
    /// The new role.
    pub role: Role,
}

/// The arguments of `remove_key_slot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveKeySlotArgs {
    /// The user whose passphrase slot is removed.
    pub user_id: UserId,
}

/// The arguments of `change_passphrase`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangePassphraseArgs {
    /// The current passphrase.
    pub current: String,
    /// The new passphrase.
    pub new: String,
}

impl std::fmt::Debug for ChangePassphraseArgs {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ChangePassphraseArgs(..)")
    }
}

/// The arguments of `exit_cash_scheme` (AC23): the last day of the VAT period the exit closes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ExitCashSchemeArgs {
    /// The exit date, YYYY-MM-DD: the end of a VAT period.
    pub exit_date: String,
    /// The key of this call; a repeat posts nothing new.
    pub idempotency_key: String,
}

/// What `exit_cash_scheme` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct CashExitReceipt {
    /// The exit date.
    pub exit_date: String,
    /// How many TaxRelease documents brought outstanding VAT into the period's return.
    pub releases: u32,
    /// The audit row of the scheme setting's change to standard.
    pub audit_seq: u32,
}
