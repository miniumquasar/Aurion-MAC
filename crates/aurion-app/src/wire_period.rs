//! The wire forms of the S08 commands: fiscal years and the lock date, the ledger
//! policy, the year-end close, statutory periods, management slices, the
//! reopening of a reconciliation and the users of the vault.
//!
//! Every id, date and amount is text, and every figure the UI shows is written
//! by the kernel, so the UI does no arithmetic on money (INV-A04). Passphrases
//! are text that the wire forms never print.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::audit::{Reason, UserId};
use aurion_l1_ledger::period::{
    BackPostingLimit, FiscalYearId, FiscalYearList, LedgerPolicy, LockReceipt, ManagementSliceId,
    ManagementSliceView, StatutoryPeriodId, StatutoryPeriodState, StatutoryPeriodView,
    YearEndClosePreview,
};
use aurion_l1_ledger::posting::IdempotencyKey;
use aurion_l2_subledger::ids::ReconciliationId;
use aurion_l4_practice::commands::args::{
    AddUserArgs, ApplyLedgerPolicyArgs, BuildYearEndCloseArgs, ChangePassphraseArgs, CloseYearArgs,
    CreateFiscalYearArgs, DefineManagementSliceArgs, DefineStatutoryPeriodArgs, DisableUserArgs,
    LedgerPolicyArgs, ListFiscalYearsArgs, ListManagementSlicesArgs, ListStatutoryPeriodsArgs,
    ListUsersArgs, RemoveKeySlotArgs, ReopenReconciliationArgs, ReopenYearArgs, SetLockDateArgs,
    SetRoleArgs, TransitionStatutoryPeriodArgs,
};
use aurion_l4_practice::permissions::{Role, UserInput, UserState, UserView};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::CommandFailure;

fn failure() -> CommandFailure {
    CommandFailure::shape_invalid()
}

fn parse<T: std::str::FromStr>(text: &str) -> Result<T, CommandFailure> {
    text.parse().map_err(|_| failure())
}

fn optional_date(text: &Option<String>) -> Result<Option<Date>, CommandFailure> {
    text.as_deref()
        .filter(|text| !text.is_empty())
        .map(parse::<Date>)
        .transpose()
}

/// A reason as typed: empty text is `ReasonRequired`, as the kernel refuses it (D-149).
fn reason_of(text: &str) -> Result<Reason, CommandFailure> {
    Reason::new(text).map_err(|_| CommandFailure::new("ReasonRequired"))
}

fn optional_reason(text: &Option<String>) -> Result<Option<Reason>, CommandFailure> {
    text.as_deref()
        .filter(|text| !text.trim().is_empty())
        .map(reason_of)
        .transpose()
}

fn counter<T: TryInto<u32>>(value: T) -> Result<u32, CommandFailure> {
    value.try_into().map_err(|_| failure())
}

/// The id of a record a command created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreatedRecord {
    /// The new record's id.
    pub id: String,
}

impl From<FiscalYearId> for CreatedRecord {
    fn from(id: FiscalYearId) -> Self {
        CreatedRecord { id: id.to_string() }
    }
}

impl From<StatutoryPeriodId> for CreatedRecord {
    fn from(id: StatutoryPeriodId) -> Self {
        CreatedRecord { id: id.to_string() }
    }
}

impl From<ManagementSliceId> for CreatedRecord {
    fn from(id: ManagementSliceId) -> Self {
        CreatedRecord { id: id.to_string() }
    }
}

// ---- fiscal years, the lock date, the policy ---------------------------------

/// The arguments of `create_fiscal_year`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CreateFiscalYearRequest {
    /// The first day, `YYYY-MM-DD`.
    pub start: String,
    /// The last day, `YYYY-MM-DD`.
    pub end: String,
    /// Whether the year has an adjustment period.
    pub adjustment_period: bool,
    /// `first_year` or `cessation`: the kind of longer fiscal year the Owner
    /// applies, where the policy lists it. Absent for a plain year.
    #[serde(default)]
    pub long_year: Option<String>,
}

impl CreateFiscalYearRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<CreateFiscalYearArgs, CommandFailure> {
        let long_year = match self.long_year.as_deref() {
            None => None,
            Some("first_year") => Some(aurion_l1_ledger::period::LongYearKind::FirstYear),
            Some("cessation") => Some(aurion_l1_ledger::period::LongYearKind::Cessation),
            Some(_) => return Err(failure()),
        };
        Ok(CreateFiscalYearArgs {
            start: parse(&self.start)?,
            end: parse(&self.end)?,
            adjustment_period: self.adjustment_period,
            long_year,
        })
    }
}

/// The arguments of `list_fiscal_years`: none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListFiscalYearsRequest {}

impl ListFiscalYearsRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> ListFiscalYearsArgs {
        ListFiscalYearsArgs {}
    }
}

/// A fiscal year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FiscalYearRecord {
    /// The year.
    pub fiscal_year_id: String,
    /// The first day.
    pub start: String,
    /// The last day.
    pub end: String,
    /// Whether it has an adjustment period.
    pub adjustment_period: bool,
    /// Whether its year-end close is posted and not reversed.
    pub closed: bool,
}

/// The lock date and the fiscal years.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FiscalYearListRecord {
    /// The lock date; absent when none is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub lock_date: Option<String>,
    /// The fiscal years, oldest first.
    pub years: Vec<FiscalYearRecord>,
}

impl From<FiscalYearList> for FiscalYearListRecord {
    fn from(list: FiscalYearList) -> Self {
        FiscalYearListRecord {
            lock_date: list.lock_date.map(|date| date.to_string()),
            years: list
                .years
                .into_iter()
                .map(|year| FiscalYearRecord {
                    fiscal_year_id: year.fiscal_year_id.to_string(),
                    start: year.start.to_string(),
                    end: year.end.to_string(),
                    adjustment_period: year.adjustment_period,
                    closed: year.closed,
                })
                .collect(),
        }
    }
}

/// How far back a posting may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BackPostingLimitKind {
    /// No limit.
    None,
    /// Refused once the following period has ended.
    RefusedAfterFollowingPeriodEnds,
}

/// The ledger policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct LedgerPolicyRecord {
    /// Whether a closed year may be reopened.
    pub year_reopen_allowed: bool,
    /// Whether a fiscal year may have an adjustment period.
    pub adjustment_period_allowed: bool,
    /// Whether the lock date may move back.
    pub lock_move_back_allowed: bool,
    /// How far back a posting may go.
    pub back_posting_limit: BackPostingLimitKind,
    /// The longest fiscal year, in months.
    pub max_year_months: u32,
    /// The longest first fiscal year, where the policy lists that exception.
    #[serde(default)]
    pub first_year_max_months: Option<u32>,
    /// The longest final fiscal year, where the policy lists that exception.
    #[serde(default)]
    pub cessation_max_months: Option<u32>,
}

impl From<LedgerPolicy> for LedgerPolicyRecord {
    fn from(policy: LedgerPolicy) -> Self {
        LedgerPolicyRecord {
            year_reopen_allowed: policy.year_reopen_allowed,
            adjustment_period_allowed: policy.adjustment_period_allowed,
            lock_move_back_allowed: policy.lock_move_back_allowed,
            back_posting_limit: match policy.back_posting_limit {
                BackPostingLimit::None => BackPostingLimitKind::None,
                BackPostingLimit::RefusedAfterFollowingPeriodEnds => {
                    BackPostingLimitKind::RefusedAfterFollowingPeriodEnds
                }
            },
            max_year_months: policy.max_year_months,
            first_year_max_months: policy.first_year_max_months,
            cessation_max_months: policy.cessation_max_months,
        }
    }
}

impl LedgerPolicyRecord {
    fn into_policy(self) -> LedgerPolicy {
        LedgerPolicy {
            year_reopen_allowed: self.year_reopen_allowed,
            adjustment_period_allowed: self.adjustment_period_allowed,
            lock_move_back_allowed: self.lock_move_back_allowed,
            back_posting_limit: match self.back_posting_limit {
                BackPostingLimitKind::None => BackPostingLimit::None,
                BackPostingLimitKind::RefusedAfterFollowingPeriodEnds => {
                    BackPostingLimit::RefusedAfterFollowingPeriodEnds
                }
            },
            max_year_months: self.max_year_months,
            first_year_max_months: self.first_year_max_months,
            cessation_max_months: self.cessation_max_months,
        }
    }
}

/// The arguments of `ledger_policy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct LedgerPolicyRequest {
    /// The date the policy is read for; today when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub date: Option<String>,
}

impl LedgerPolicyRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<LedgerPolicyArgs, CommandFailure> {
        Ok(LedgerPolicyArgs {
            date: optional_date(&self.date)?,
        })
    }
}

/// The arguments of `apply_ledger_policy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ApplyLedgerPolicyRequest {
    /// The policy to apply.
    pub policy: LedgerPolicyRecord,
}

impl ApplyLedgerPolicyRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> ApplyLedgerPolicyArgs {
        ApplyLedgerPolicyArgs {
            policy: self.policy.into_policy(),
        }
    }
}

/// The arguments of `set_lock_date`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SetLockDateRequest {
    /// The new lock date.
    pub date: String,
    /// Why; required to move the date back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    /// The person's own passphrase, re-entered; required to move the date back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub passphrase: Option<String>,
}

impl std::fmt::Debug for SetLockDateRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SetLockDateRequest")
            .field("date", &self.date)
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

impl SetLockDateRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SetLockDateArgs, CommandFailure> {
        Ok(SetLockDateArgs {
            date: parse(&self.date)?,
            reason: optional_reason(&self.reason)?,
            passphrase: self.passphrase,
        })
    }
}

/// What a lock change returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LockReceiptRecord {
    /// The lock date before; absent when there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub previous: Option<String>,
    /// The lock date now.
    pub new: String,
    /// The sequence number of the audit row.
    pub audit_seq: u32,
}

impl TryFrom<LockReceipt> for LockReceiptRecord {
    type Error = CommandFailure;

    fn try_from(receipt: LockReceipt) -> Result<Self, CommandFailure> {
        Ok(LockReceiptRecord {
            previous: receipt.previous.map(|date| date.to_string()),
            new: receipt.new.to_string(),
            audit_seq: counter(receipt.audit_seq)?,
        })
    }
}

// ---- the year-end close ------------------------------------------------------

/// The arguments of `build_year_end_close`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BuildYearEndCloseRequest {
    /// The fiscal year.
    pub fiscal_year_id: String,
}

impl BuildYearEndCloseRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<BuildYearEndCloseArgs, CommandFailure> {
        Ok(BuildYearEndCloseArgs {
            fiscal_year_id: parse::<FiscalYearId>(&self.fiscal_year_id)?,
        })
    }
}

/// One line of the close preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CloseLineRecord {
    /// The account.
    pub account_id: String,
    /// The signed amount the close posts: debit positive, credit negative.
    pub amount: String,
}

/// The year-end close as it would be posted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ClosePreviewRecord {
    /// The fiscal year.
    pub fiscal_year_id: String,
    /// The date it is posted on.
    pub date: String,
    /// Whether it sits in the adjustment period.
    pub adjustment: bool,
    /// Its narrative.
    pub narrative: String,
    /// What it posts.
    pub lines: Vec<CloseLineRecord>,
}

impl From<YearEndClosePreview> for ClosePreviewRecord {
    fn from(preview: YearEndClosePreview) -> Self {
        ClosePreviewRecord {
            fiscal_year_id: preview.fiscal_year_id.to_string(),
            date: preview.date.to_string(),
            adjustment: preview.adjustment,
            narrative: preview.narrative,
            lines: preview
                .lines
                .into_iter()
                .map(|line| CloseLineRecord {
                    account_id: line.account_id.to_string(),
                    amount: line.amount.text,
                })
                .collect(),
        }
    }
}

/// The arguments of `close_year`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CloseYearRequest {
    /// The fiscal year.
    pub fiscal_year_id: String,
    /// The key of this posting call.
    pub idempotency_key: String,
}

impl CloseYearRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<CloseYearArgs, CommandFailure> {
        Ok(CloseYearArgs {
            fiscal_year_id: parse::<FiscalYearId>(&self.fiscal_year_id)?,
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| failure())?,
        })
    }
}

/// The arguments of `reopen_year`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReopenYearRequest {
    /// The fiscal year.
    pub fiscal_year_id: String,
    /// Why the year is reopened.
    pub reason: String,
    /// The key of this posting call.
    pub idempotency_key: String,
}

impl ReopenYearRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ReopenYearArgs, CommandFailure> {
        Ok(ReopenYearArgs {
            fiscal_year_id: parse::<FiscalYearId>(&self.fiscal_year_id)?,
            reason: reason_of(&self.reason)?,
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| failure())?,
        })
    }
}

// ---- statutory periods and management slices ---------------------------------

/// A statutory period's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StatutoryStateKind {
    /// Open to tax-affecting postings.
    Open,
    /// A return draft was built for the period.
    Prepared,
    /// Finalised.
    Finalised,
}

impl From<StatutoryPeriodState> for StatutoryStateKind {
    fn from(state: StatutoryPeriodState) -> Self {
        match state {
            StatutoryPeriodState::Open => StatutoryStateKind::Open,
            StatutoryPeriodState::Prepared => StatutoryStateKind::Prepared,
            StatutoryPeriodState::Finalised => StatutoryStateKind::Finalised,
        }
    }
}

impl From<StatutoryStateKind> for StatutoryPeriodState {
    fn from(state: StatutoryStateKind) -> Self {
        match state {
            StatutoryStateKind::Open => StatutoryPeriodState::Open,
            StatutoryStateKind::Prepared => StatutoryPeriodState::Prepared,
            StatutoryStateKind::Finalised => StatutoryPeriodState::Finalised,
        }
    }
}

/// The arguments of `define_statutory_period`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DefineStatutoryPeriodRequest {
    /// The obligation code; `manual` under the manual determiner.
    pub obligation: String,
    /// The period's code.
    pub code: String,
    /// The first day.
    pub start: String,
    /// The last day.
    pub end: String,
}

impl DefineStatutoryPeriodRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<DefineStatutoryPeriodArgs, CommandFailure> {
        Ok(DefineStatutoryPeriodArgs {
            obligation: self.obligation,
            code: self.code,
            start: parse(&self.start)?,
            end: parse(&self.end)?,
        })
    }
}

/// The arguments of `list_statutory_periods`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListStatutoryPeriodsRequest {
    /// Only this obligation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub obligation: Option<String>,
    /// Only periods containing this date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub containing: Option<String>,
    /// Only periods in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub state: Option<StatutoryStateKind>,
}

impl ListStatutoryPeriodsRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ListStatutoryPeriodsArgs, CommandFailure> {
        Ok(ListStatutoryPeriodsArgs {
            obligation: self.obligation.filter(|text| !text.is_empty()),
            containing: optional_date(&self.containing)?,
            state: self.state.map(StatutoryPeriodState::from),
        })
    }
}

/// A statutory period with its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StatutoryPeriodRecord {
    /// The period.
    pub statutory_period_id: String,
    /// Its obligation.
    pub obligation: String,
    /// Its code.
    pub code: String,
    /// The first day.
    pub start: String,
    /// The last day.
    pub end: String,
    /// Its state.
    pub state: StatutoryStateKind,
}

impl From<StatutoryPeriodView> for StatutoryPeriodRecord {
    fn from(view: StatutoryPeriodView) -> Self {
        StatutoryPeriodRecord {
            statutory_period_id: view.statutory_period_id.to_string(),
            obligation: view.obligation,
            code: view.code,
            start: view.start.to_string(),
            end: view.end.to_string(),
            state: view.state.into(),
        }
    }
}

/// The arguments of `transition_statutory_period`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TransitionStatutoryPeriodRequest {
    /// The period.
    pub statutory_period_id: String,
    /// The state to move to.
    pub to: StatutoryStateKind,
    /// Why; required to return a Finalised period to Open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}

impl TransitionStatutoryPeriodRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<TransitionStatutoryPeriodArgs, CommandFailure> {
        Ok(TransitionStatutoryPeriodArgs {
            statutory_period_id: parse::<StatutoryPeriodId>(&self.statutory_period_id)?,
            to: self.to.into(),
            reason: optional_reason(&self.reason)?,
        })
    }
}

/// The state a statutory period is in now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StatutoryStateRecord {
    /// The state.
    pub state: StatutoryStateKind,
}

/// The arguments of `define_management_slice`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DefineManagementSliceRequest {
    /// The slice's name.
    pub name: String,
    /// The first day.
    pub start: String,
    /// The last day.
    pub end: String,
}

impl DefineManagementSliceRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<DefineManagementSliceArgs, CommandFailure> {
        Ok(DefineManagementSliceArgs {
            name: self.name,
            start: parse(&self.start)?,
            end: parse(&self.end)?,
        })
    }
}

/// The arguments of `list_management_slices`: none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListManagementSlicesRequest {}

impl ListManagementSlicesRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> ListManagementSlicesArgs {
        ListManagementSlicesArgs {}
    }
}

/// A management slice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ManagementSliceRecord {
    /// The slice.
    pub management_slice_id: String,
    /// Its name.
    pub name: String,
    /// The first day.
    pub start: String,
    /// The last day.
    pub end: String,
}

impl From<ManagementSliceView> for ManagementSliceRecord {
    fn from(view: ManagementSliceView) -> Self {
        ManagementSliceRecord {
            management_slice_id: view.management_slice_id.to_string(),
            name: view.name,
            start: view.start.to_string(),
            end: view.end.to_string(),
        }
    }
}

/// The arguments of `reopen_reconciliation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReopenReconciliationRequest {
    /// The Finalised reconciliation.
    pub reconciliation_id: String,
    /// Why it is reopened.
    pub reason: String,
}

impl ReopenReconciliationRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ReopenReconciliationArgs, CommandFailure> {
        Ok(ReopenReconciliationArgs {
            reconciliation_id: parse::<ReconciliationId>(&self.reconciliation_id)?,
            reason: reason_of(&self.reason)?,
        })
    }
}

// ---- users -------------------------------------------------------------------

/// The arguments of `add_user`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AddUserRequest {
    /// The new user's name.
    pub name: String,
    /// The new user's role.
    pub role: Role,
    /// The new user's passphrase.
    pub passphrase: String,
    /// The Owner's current passphrase.
    pub owner_passphrase: String,
}

impl std::fmt::Debug for AddUserRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("AddUserRequest(..)")
    }
}

impl AddUserRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> AddUserArgs {
        AddUserArgs {
            user: UserInput {
                name: self.name,
                role: self.role,
                passphrase: self.passphrase,
            },
            owner_passphrase: self.owner_passphrase,
        }
    }
}

/// The arguments of `list_users`: none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListUsersRequest {}

impl ListUsersRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> ListUsersArgs {
        ListUsersArgs {}
    }
}

/// A user's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UserStateKind {
    /// May open the vault and work.
    Active,
    /// Refused; never deleted.
    Disabled,
}

/// A user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UserRecord {
    /// The user.
    pub user_id: String,
    /// The name.
    pub name: String,
    /// The role.
    pub role: Role,
    /// Active or Disabled.
    pub state: UserStateKind,
    /// The user's key slot that is still in the vault.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub slot_id: Option<u32>,
    /// The version of the row, from 1.
    pub version: u32,
}

impl TryFrom<UserView> for UserRecord {
    type Error = CommandFailure;

    fn try_from(view: UserView) -> Result<Self, CommandFailure> {
        Ok(UserRecord {
            user_id: view.user_id.to_string(),
            name: view.name,
            role: view.role,
            state: match view.state {
                UserState::Active => UserStateKind::Active,
                UserState::Disabled => UserStateKind::Disabled,
            },
            slot_id: view.slot_id,
            version: counter(view.version)?,
        })
    }
}

/// The arguments of `disable_user`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DisableUserRequest {
    /// The user.
    pub user_id: String,
}

impl DisableUserRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<DisableUserArgs, CommandFailure> {
        Ok(DisableUserArgs {
            user_id: parse::<UserId>(&self.user_id)?,
        })
    }
}

/// The arguments of `set_role`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SetRoleRequest {
    /// The user.
    pub user_id: String,
    /// The new role.
    pub role: Role,
}

impl SetRoleRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SetRoleArgs, CommandFailure> {
        Ok(SetRoleArgs {
            user_id: parse::<UserId>(&self.user_id)?,
            role: self.role,
        })
    }
}

/// The arguments of `remove_key_slot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RemoveKeySlotRequest {
    /// The user whose passphrase slot is removed.
    pub user_id: String,
}

impl RemoveKeySlotRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<RemoveKeySlotArgs, CommandFailure> {
        Ok(RemoveKeySlotArgs {
            user_id: parse::<UserId>(&self.user_id)?,
        })
    }
}

/// The arguments of `change_passphrase`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ChangePassphraseRequest {
    /// The current passphrase.
    pub current: String,
    /// The new passphrase.
    pub new: String,
}

impl std::fmt::Debug for ChangePassphraseRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ChangePassphraseRequest(..)")
    }
}

impl ChangePassphraseRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> ChangePassphraseArgs {
        ChangePassphraseArgs {
            current: self.current,
            new: self.new,
        }
    }
}
