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
use aurion_l1_ledger::chart::{self, Account, AccountId, AccountInput};
use aurion_l1_ledger::journal::{LineInput, ManualJournalDraftId, ManualJournalDraftView};
use aurion_l1_ledger::posting::{
    CommitReceipt, DateRange, DocumentId, DocumentView, IdempotencyKey, PeriodSelector,
    TrialBalance,
};
use aurion_l4_practice::commands::args::{
    ListAccountsArgs, ListDocumentsArgs, ListManualJournalDraftsArgs, PostManualJournalArgs,
    ReverseManualJournalArgs, SaveAccountArgs, SaveManualJournalDraftArgs, TrialBalanceArgs,
};
use aurion_l4_practice::commands::{
    CommandName, CommandOutcome, CommandPayload, CommandRequest, SelfcheckReport, SelfcheckRequest,
};
use aurion_money::MoneyText;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The error the UI receives: the code of the blueprint, such as
/// `Unbalanced` or `ShapeInvalid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CommandFailure {
    /// The error code.
    pub code: String,
}

impl CommandFailure {
    /// The failure with this code.
    pub fn new(code: &str) -> Self {
        CommandFailure {
            code: code.to_owned(),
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
    /// Its number in that journal.
    pub number: u32,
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
    /// The lines, each amount in its column.
    pub lines: Vec<JournalLine>,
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

fn account_type_in(value: AccountType) -> chart::AccountType {
    match value {
        AccountType::Asset => chart::AccountType::Asset,
        AccountType::Liability => chart::AccountType::Liability,
        AccountType::Equity => chart::AccountType::Equity,
        AccountType::Income => chart::AccountType::Income,
        AccountType::Expense => chart::AccountType::Expense,
    }
}

fn account_type_out(value: chart::AccountType) -> AccountType {
    match value {
        chart::AccountType::Asset => AccountType::Asset,
        chart::AccountType::Liability => AccountType::Liability,
        chart::AccountType::Equity => AccountType::Equity,
        chart::AccountType::Income => AccountType::Income,
        chart::AccountType::Expense => AccountType::Expense,
    }
}

fn flag_in(value: AccountFlag) -> chart::AccountFlag {
    match value {
        AccountFlag::ControlAr => chart::AccountFlag::ControlAr,
        AccountFlag::ControlAp => chart::AccountFlag::ControlAp,
        AccountFlag::ControlTax => chart::AccountFlag::ControlTax,
        AccountFlag::ControlBank => chart::AccountFlag::ControlBank,
        AccountFlag::Suspense => chart::AccountFlag::Suspense,
        AccountFlag::RetainedEarnings => chart::AccountFlag::RetainedEarnings,
        AccountFlag::RestrictedEquity => chart::AccountFlag::RestrictedEquity,
    }
}

fn flag_out(value: chart::AccountFlag) -> AccountFlag {
    match value {
        chart::AccountFlag::ControlAr => AccountFlag::ControlAr,
        chart::AccountFlag::ControlAp => AccountFlag::ControlAp,
        chart::AccountFlag::ControlTax => AccountFlag::ControlTax,
        chart::AccountFlag::ControlBank => AccountFlag::ControlBank,
        chart::AccountFlag::Suspense => AccountFlag::Suspense,
        chart::AccountFlag::RetainedEarnings => AccountFlag::RetainedEarnings,
        chart::AccountFlag::RestrictedEquity => AccountFlag::RestrictedEquity,
    }
}

fn class_in(value: AnalysisClass) -> chart::AnalysisClass {
    match value {
        AnalysisClass::Cash => chart::AnalysisClass::Cash,
        AnalysisClass::TradeReceivables => chart::AnalysisClass::TradeReceivables,
        AnalysisClass::Inventory => chart::AnalysisClass::Inventory,
        AnalysisClass::OtherCurrentAssets => chart::AnalysisClass::OtherCurrentAssets,
        AnalysisClass::NonCurrentAssets => chart::AnalysisClass::NonCurrentAssets,
        AnalysisClass::TradePayables => chart::AnalysisClass::TradePayables,
        AnalysisClass::OtherCurrentLiabilities => chart::AnalysisClass::OtherCurrentLiabilities,
        AnalysisClass::NonCurrentLiabilities => chart::AnalysisClass::NonCurrentLiabilities,
        AnalysisClass::Equity => chart::AnalysisClass::Equity,
        AnalysisClass::Revenue => chart::AnalysisClass::Revenue,
        AnalysisClass::CostOfSales => chart::AnalysisClass::CostOfSales,
        AnalysisClass::OperatingExpenses => chart::AnalysisClass::OperatingExpenses,
        AnalysisClass::FinanceCosts => chart::AnalysisClass::FinanceCosts,
        AnalysisClass::TaxExpense => chart::AnalysisClass::TaxExpense,
        AnalysisClass::OtherIncome => chart::AnalysisClass::OtherIncome,
    }
}

fn class_out(value: chart::AnalysisClass) -> AnalysisClass {
    match value {
        chart::AnalysisClass::Cash => AnalysisClass::Cash,
        chart::AnalysisClass::TradeReceivables => AnalysisClass::TradeReceivables,
        chart::AnalysisClass::Inventory => AnalysisClass::Inventory,
        chart::AnalysisClass::OtherCurrentAssets => AnalysisClass::OtherCurrentAssets,
        chart::AnalysisClass::NonCurrentAssets => AnalysisClass::NonCurrentAssets,
        chart::AnalysisClass::TradePayables => AnalysisClass::TradePayables,
        chart::AnalysisClass::OtherCurrentLiabilities => AnalysisClass::OtherCurrentLiabilities,
        chart::AnalysisClass::NonCurrentLiabilities => AnalysisClass::NonCurrentLiabilities,
        chart::AnalysisClass::Equity => AnalysisClass::Equity,
        chart::AnalysisClass::Revenue => AnalysisClass::Revenue,
        chart::AnalysisClass::CostOfSales => AnalysisClass::CostOfSales,
        chart::AnalysisClass::OperatingExpenses => AnalysisClass::OperatingExpenses,
        chart::AnalysisClass::FinanceCosts => AnalysisClass::FinanceCosts,
        chart::AnalysisClass::TaxExpense => AnalysisClass::TaxExpense,
        chart::AnalysisClass::OtherIncome => AnalysisClass::OtherIncome,
    }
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
    fn into_input(self) -> Result<LineInput, CommandFailure> {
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
        let PeriodSelector::Range(range) = balance.selector;
        TrialBalanceReport {
            from: range.start.to_string(),
            to: range.end.to_string(),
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
        })
    }
}

#[cfg(test)]
mod tests {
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
                    lines: vec![line("1", "", "6800.00", "")],
                }]),
                json!({"result": "document_list", "value": [{
                    "document_id": "8", "journal_code": "GJ", "number": 5,
                    "date": "2030-02-01", "narrative": "Opening", "reversal": true,
                    "reverses_document_id": "7", "lines": [
                        {"account_id": "1", "debit": "", "credit": "6800.00", "narrative": ""}]}]}),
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
                lines: vec![line("1", "", "6800.00", ""), line("2", "6800.00", "", "x")],
            }]))
        );
    }
}
