//! The wire forms of the S07 commands: the bank CSV import, statement lines,
//! candidates, matches, coding and reconciliations.
//!
//! Every id, date and amount is text and every figure the UI shows is written
//! by the kernel, so the UI does no arithmetic on money (INV-A04). Column
//! numbers and counters are small whole numbers. The enums here have the same
//! snake_case names as the kernel's and are converted by name.

use aurion_cli::compose::DEVELOPMENT_CURRENCY;
use aurion_l1_ledger::Date;
use aurion_l1_ledger::chart::{AccountId, TrackingValueId};
use aurion_l1_ledger::posting::{DocumentId, IdempotencyKey, PostingRef};
use aurion_l2_subledger::documents::{CodingReceipt, LineCoding};
use aurion_l2_subledger::ids::{
    ContactId, MatchId, ReconciliationId, StatementLineId, TaxCodeId,
};
use aurion_l2_subledger::matching::{
    ImportBatchResult, MatchCandidate, MatchInput, ReconciliationInput, ReconciliationStatus,
    StatementLineFilter, StatementLineView,
};
use aurion_l4_practice::commands::args::{
    CodeStatementLineArgs, ConfirmMatchArgs, FinaliseReconciliationArgs, FindCandidatesArgs,
    ImportBankCsvArgs, ListReconciliationsArgs, ListStatementLinesArgs, SaveReconciliationArgs,
    UnmatchArgs,
};
use aurion_l4_practice::import::{
    AmountColumns, BankCsvImport, CsvMapping, DateFormat, DecimalSeparator, DeclaredControls, FileFormat, ImportMode,
    SignConvention,
};
use aurion_money::MoneyText;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::{CommandFailure, CommitReceiptRecord};

fn failure() -> CommandFailure {
    CommandFailure::shape_invalid()
}

pub(crate) fn parse<T: std::str::FromStr>(text: &str) -> Result<T, CommandFailure> {
    text.parse().map_err(|_| failure())
}

pub(crate) fn by_name<A: Serialize, B: for<'de> Deserialize<'de>>(value: &A) -> Result<B, CommandFailure> {
    let json = serde_json::to_value(value).map_err(|_| failure())?;
    serde_json::from_value(json).map_err(|_| failure())
}

pub(crate) fn counter<T: TryInto<u32>>(value: T) -> Result<u32, CommandFailure> {
    value.try_into().map_err(|_| failure())
}

fn text_of(amount: &MoneyText) -> String {
    amount.text.clone()
}

/// How the date column is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DateFormatKind {
    /// `2030-02-07`.
    Iso,
    /// `07/02/2030`.
    DayMonthYear,
    /// `02/07/2030`.
    MonthDayYear,
}

/// How amounts are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DecimalSeparatorKind {
    /// `1,234.50`.
    Point,
    /// `1.234,50`.
    Comma,
}

/// What a positive number in a single amount column means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SignKind {
    /// Positive is money in.
    PositiveIsMoneyIn,
    /// Positive is money out.
    PositiveIsMoneyOut,
}

/// One signed amount column, or a money-in and a money-out column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AmountKind {
    /// One signed column.
    Signed,
    /// Two columns, money in and money out.
    InOut,
}

/// Whether an import reads or stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ImportModeKind {
    /// Read and report; store nothing.
    Preview,
    /// Store the new lines.
    Commit,
}

/// The columns, date format and decimal separator of a bank file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CsvMappingRequest {
    /// Whether the first row is a header.
    pub has_header: bool,
    /// The date column, counted from 1 as in a spreadsheet, as text.
    pub date_column: String,
    /// How dates are written.
    pub date_format: DateFormatKind,
    /// The description column, from 1, as text.
    pub description_column: String,
    /// The reference column, from 1, as text, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_column: Option<String>,
    /// How amounts are written.
    pub decimal_separator: DecimalSeparatorKind,
    /// One signed column, or two.
    pub amount_kind: AmountKind,
    /// The signed amount column, from 1 (`signed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub signed_column: Option<String>,
    /// What a positive number means (`signed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sign: Option<SignKind>,
    /// The money-in column, from 1 (`in_out`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub money_in_column: Option<String>,
    /// The money-out column, from 1 (`in_out`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub money_out_column: Option<String>,
    /// The running-balance column, from 1, when the file has one (C5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub balance_column: Option<String>,
}

/// A column as a person counts it, from 1, as the channel counts it, from 0.
pub(crate) fn column(text: &str) -> Result<u32, CommandFailure> {
    text.trim()
        .parse::<u32>()
        .ok()
        .and_then(|number| number.checked_sub(1))
        .ok_or_else(failure)
}

pub(crate) fn optional_column(text: &Option<String>) -> Result<Option<u32>, CommandFailure> {
    text.as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(column)
        .transpose()
}

impl CsvMappingRequest {
    fn into_mapping(self) -> Result<CsvMapping, CommandFailure> {
        let amount = match self.amount_kind {
            AmountKind::Signed => AmountColumns::Signed {
                column: optional_column(&self.signed_column)?.ok_or_else(failure)?,
                sign: by_name::<_, SignConvention>(&self.sign.ok_or_else(failure)?)?,
            },
            AmountKind::InOut => AmountColumns::InOut {
                money_in: optional_column(&self.money_in_column)?.ok_or_else(failure)?,
                money_out: optional_column(&self.money_out_column)?.ok_or_else(failure)?,
            },
        };
        Ok(CsvMapping {
            has_header: self.has_header,
            date_column: column(&self.date_column)?,
            date_format: by_name::<_, DateFormat>(&self.date_format)?,
            amount,
            description_column: column(&self.description_column)?,
            reference_column: optional_column(&self.reference_column)?,
            balance_column: optional_column(&self.balance_column)?,
            decimal_separator: by_name::<_, DecimalSeparator>(&self.decimal_separator)?,
        })
    }
}

/// The arguments of `import_bank_csv`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ImportBankCsvRequest {
    /// The file.
    pub file_path: String,
    /// How to read it.
    pub mapping: CsvMappingRequest,
    /// The bank account the lines belong to.
    pub bank_account: String,
    /// Preview or Commit.
    pub mode: ImportModeKind,
    /// `csv` (the default), `ofx`, read by its own tags, `qif`, read by its field letters, or `camt053`, read by its own tags (C5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub format: Option<String>,
    /// Control totals from a source independent of the file; absent, completeness is
    /// reported as unverified (AC15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub declared: Option<DeclaredControlsRequest>,
    /// On a Commit, the digest its preview returned (C3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview_digest: Option<String>,
}

/// Control totals from a source independent of the file (AC15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DeclaredControlsRequest {
    /// How many rows the source lists, as text.
    pub rows: String,
    /// The total of money in, a positive decimal text.
    pub money_in: String,
    /// The total of money out, a positive decimal text.
    pub money_out: String,
}

impl ImportBankCsvRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ImportBankCsvArgs, CommandFailure> {
        Ok(ImportBankCsvArgs {
            import: BankCsvImport {
                file_path: self.file_path,
                mapping: self.mapping.into_mapping()?,
                bank_account: parse::<AccountId>(&self.bank_account)?,
                mode: by_name::<_, ImportMode>(&self.mode)?,
                format: self.format.as_deref().map(|name| by_name::<_, FileFormat>(&name)).transpose()?.unwrap_or_default(),
                declared: self
                    .declared
                    .map(|declared| {
                        Ok::<_, CommandFailure>(DeclaredControls {
                            rows: declared.rows.trim().parse().map_err(|_| failure())?,
                            money_in: declared.money_in.trim().to_owned(),
                            money_out: declared.money_out.trim().to_owned(),
                        })
                    })
                    .transpose()?,
                preview_digest: self.preview_digest,
            },
        })
    }
}

/// A row of a file that could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RowErrorRecord {
    /// The row, from 1, the header not counted.
    pub row: u32,
    /// The error code.
    pub error: String,
}

/// What an import reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ImportResultRecord {
    /// The batch that was written; absent when nothing was stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub batch_id: Option<String>,
    /// How many lines are new.
    pub new: u32,
    /// How many lines were stored already.
    pub duplicates: u32,
    /// The rows that could not be read.
    pub errors: Vec<RowErrorRecord>,
    /// What the file was checked against, or that completeness is unverified (AC15).
    pub controls: Vec<String>,
    /// The digest of exactly what the import would store, for the Commit to name (C3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub digest: Option<String>,
}

impl TryFrom<ImportBatchResult> for ImportResultRecord {
    type Error = CommandFailure;

    fn try_from(result: ImportBatchResult) -> Result<Self, CommandFailure> {
        Ok(ImportResultRecord {
            batch_id: result.batch_id.map(|id| id.to_string()),
            new: counter(result.new)?,
            duplicates: counter(result.duplicates)?,
            errors: result
                .errors
                .into_iter()
                .map(|error| {
                    Ok(RowErrorRecord {
                        row: counter(error.row)?,
                        error: error.error,
                    })
                })
                .collect::<Result<Vec<_>, CommandFailure>>()?,
            controls: result.controls,
            digest: result.digest,
        })
    }
}

/// Which statement lines a listing returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MatchStateKind {
    /// Lines in no live match.
    Unmatched,
    /// Lines in a live match.
    Matched,
    /// Every line.
    All,
}

/// The arguments of `list_statement_lines`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListStatementLinesRequest {
    /// The bank account.
    pub bank_account: String,
    /// Which lines.
    pub state: MatchStateKind,
}

impl ListStatementLinesRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ListStatementLinesArgs, CommandFailure> {
        Ok(ListStatementLinesArgs {
            filter: StatementLineFilter {
                bank_account: parse::<AccountId>(&self.bank_account)?,
                state: by_name(&self.state)?,
            },
        })
    }
}

/// A stored statement line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BankLineRecord {
    /// The line.
    pub line_id: String,
    /// Its date.
    pub date: String,
    /// Its signed amount: money in positive, money out negative.
    pub amount: String,
    /// The description.
    pub description: String,
    /// The reference, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference: Option<String>,
    /// The rank among equal lines of its file, from 0.
    pub occurrence: u32,
    /// Whether a live match covers it.
    pub matched: bool,
    /// The live match that covers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub match_id: Option<String>,
}

impl TryFrom<StatementLineView> for BankLineRecord {
    type Error = CommandFailure;

    fn try_from(line: StatementLineView) -> Result<Self, CommandFailure> {
        Ok(BankLineRecord {
            line_id: line.line_id.to_string(),
            date: line.date.to_string(),
            amount: text_of(&line.amount),
            description: line.description,
            reference: line.reference,
            occurrence: line.occurrence,
            matched: line.matched,
            match_id: line.match_id.map(|id| id.to_string()),
        })
    }
}

/// The arguments of `find_candidates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct FindCandidatesRequest {
    /// The statement line.
    pub line_id: String,
}

impl FindCandidatesRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<FindCandidatesArgs, CommandFailure> {
        Ok(FindCandidatesArgs {
            line_id: parse::<StatementLineId>(&self.line_id)?,
        })
    }
}

/// A ledger posting that a statement line may match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PostingRefRecord {
    /// The document.
    pub document_id: String,
    /// The posting's place in the document, from 0.
    pub posting_index: u32,
}

/// A candidate with the criteria it meets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CandidateRecord {
    /// The posting.
    pub posting: PostingRefRecord,
    /// The journal of its document.
    pub journal_code: String,
    /// Its number in that journal.
    pub number: u32,
    /// The accounting date.
    pub date: String,
    /// The posting's signed amount.
    pub amount: String,
    /// The criteria it meets: `amount`, `date`, `reference`.
    pub criteria: Vec<String>,
}

impl TryFrom<MatchCandidate> for CandidateRecord {
    type Error = CommandFailure;

    fn try_from(candidate: MatchCandidate) -> Result<Self, CommandFailure> {
        let criteria: Vec<String> = candidate
            .criteria
            .iter()
            .map(|criterion| {
                serde_json::to_value(criterion)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .ok_or_else(failure)
            })
            .collect::<Result<_, _>>()?;
        Ok(CandidateRecord {
            posting: PostingRefRecord {
                document_id: candidate.posting.document_id.to_string(),
                posting_index: candidate.posting.posting_index,
            },
            journal_code: candidate.journal_code,
            number: counter(candidate.number)?,
            date: candidate.date.to_string(),
            amount: text_of(&candidate.amount),
            criteria,
        })
    }
}

/// The arguments of `confirm_match`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ConfirmMatchRequest {
    /// The statement lines.
    pub line_ids: Vec<String>,
    /// The ledger postings.
    pub postings: Vec<PostingRefRecord>,
}

impl ConfirmMatchRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ConfirmMatchArgs, CommandFailure> {
        Ok(ConfirmMatchArgs {
            input: MatchInput {
                lines: self
                    .line_ids
                    .iter()
                    .map(|id| parse::<StatementLineId>(id))
                    .collect::<Result<_, _>>()?,
                postings: self
                    .postings
                    .iter()
                    .map(|posting| {
                        Ok(PostingRef {
                            document_id: parse::<DocumentId>(&posting.document_id)?,
                            posting_index: posting.posting_index,
                        })
                    })
                    .collect::<Result<_, CommandFailure>>()?,
            },
        })
    }
}

/// The arguments of `unmatch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct UnmatchRequest {
    /// The match to cancel.
    pub match_id: String,
}

impl UnmatchRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<UnmatchArgs, CommandFailure> {
        Ok(UnmatchArgs {
            match_id: parse::<MatchId>(&self.match_id)?,
        })
    }
}

/// What `confirm_match` and `unmatch` return: the row that was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MatchReceiptRecord {
    /// The match row.
    pub match_id: String,
}

impl From<MatchId> for MatchReceiptRecord {
    fn from(id: MatchId) -> Self {
        MatchReceiptRecord {
            match_id: id.to_string(),
        }
    }
}

/// The arguments of `code_statement_line`. The statement amount is the gross.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CodeStatementLineRequest {
    /// The statement line.
    pub line_id: String,
    /// The account the spend or receipt is booked to.
    pub account_id: String,
    /// The tax code; tax is taken out of the statement amount.
    pub tax_code_id: String,
    /// The contact, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub contact_id: Option<String>,
    /// The narrative.
    pub narrative: String,
    /// The tracking values on the line, at most one per category (S12).
    #[serde(default)]
    pub tracking: Vec<String>,
    /// The key of this posting call.
    pub idempotency_key: String,
}

impl CodeStatementLineRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<CodeStatementLineArgs, CommandFailure> {
        Ok(CodeStatementLineArgs {
            coding: LineCoding {
                line: parse::<StatementLineId>(&self.line_id)?,
                account_id: parse::<AccountId>(&self.account_id)?,
                tax_code_id: Some(parse::<TaxCodeId>(&self.tax_code_id)?),
                contact_id: self
                    .contact_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(parse::<ContactId>)
                    .transpose()?,
                narrative: self.narrative,
                tracking: self
                    .tracking
                    .iter()
                    .map(|id| parse::<TrackingValueId>(id))
                    .collect::<Result<Vec<_>, CommandFailure>>()?,
            },
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| failure())?,
        })
    }
}

/// What coding returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CodingReceiptRecord {
    /// The posted document.
    pub commit: CommitReceiptRecord,
    /// The match that links it to the line.
    pub match_id: String,
}

impl TryFrom<CodingReceipt> for CodingReceiptRecord {
    type Error = CommandFailure;

    fn try_from(receipt: CodingReceipt) -> Result<Self, CommandFailure> {
        Ok(CodingReceiptRecord {
            commit: receipt.commit.try_into()?,
            match_id: receipt.match_id.to_string(),
        })
    }
}

/// The arguments of `save_reconciliation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveReconciliationRequest {
    /// The Draft to change; absent to start one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reconciliation_id: Option<String>,
    /// The bank account.
    pub bank_account: String,
    /// The date of the statement.
    pub statement_date: String,
    /// The balance on the statement.
    pub statement_balance: String,
}

impl SaveReconciliationRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SaveReconciliationArgs, CommandFailure> {
        Ok(SaveReconciliationArgs {
            reconciliation: ReconciliationInput {
                reconciliation_id: self
                    .reconciliation_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(parse::<ReconciliationId>)
                    .transpose()?,
                bank_account: parse::<AccountId>(&self.bank_account)?,
                statement_date: parse::<Date>(&self.statement_date)?,
                statement_balance: MoneyText {
                    text: self.statement_balance,
                    currency: DEVELOPMENT_CURRENCY.to_owned(),
                },
            },
        })
    }
}

/// The arguments of `list_reconciliations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListReconciliationsRequest {
    /// The bank account.
    pub bank_account: String,
}

impl ListReconciliationsRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ListReconciliationsArgs, CommandFailure> {
        Ok(ListReconciliationsArgs {
            bank_account: parse::<AccountId>(&self.bank_account)?,
        })
    }
}

/// The arguments of `finalise_reconciliation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct FinaliseReconciliationRequest {
    /// The Draft to finalise.
    pub reconciliation_id: String,
}

impl FinaliseReconciliationRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<FinaliseReconciliationArgs, CommandFailure> {
        Ok(FinaliseReconciliationArgs {
            reconciliation_id: parse::<ReconciliationId>(&self.reconciliation_id)?,
        })
    }
}

/// The state of a reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ReconciliationStateKind {
    /// Open to change.
    Draft,
    /// Finalised; never changed.
    Finalised,
}

/// A reconciliation with the figures of its equation, written by the kernel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReconciliationRecord {
    /// The reconciliation.
    pub reconciliation_id: String,
    /// Its bank account.
    pub bank_account: String,
    /// The statement date.
    pub statement_date: String,
    /// Draft or Finalised.
    pub state: ReconciliationStateKind,
    /// The ledger balance of the bank account at the statement date.
    pub ledger_balance: String,
    /// The ledger items up to that date that no live match covers.
    pub unreconciled_total: String,
    /// The typed statement balance.
    pub statement_balance: String,
    /// Ledger balance, minus unreconciled items, minus statement balance.
    pub difference: String,
}

impl TryFrom<ReconciliationStatus> for ReconciliationRecord {
    type Error = CommandFailure;

    fn try_from(status: ReconciliationStatus) -> Result<Self, CommandFailure> {
        Ok(ReconciliationRecord {
            reconciliation_id: status.reconciliation_id.to_string(),
            bank_account: status.bank_account.to_string(),
            statement_date: status.statement_date.to_string(),
            state: by_name(&status.state)?,
            ledger_balance: text_of(&status.ledger_balance),
            unreconciled_total: text_of(&status.unreconciled_total),
            statement_balance: text_of(&status.statement_balance),
            difference: text_of(&status.difference),
        })
    }
}
