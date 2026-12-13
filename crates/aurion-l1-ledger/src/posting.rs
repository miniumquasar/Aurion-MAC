//! L1 `posting`: validate and commit intents as immutable documents, lines
//! and postings with their audit row in one transaction (D-54 steps 5 to 7),
//! reverse them, and answer the trial balance.
//!
//! A posting stores a signed `amount_minor` in the book's base currency:
//! positive is debit, negative is credit (D-39). Every commit sums to zero,
//! so the sum of all postings of a book is zero at every moment.

use std::collections::BTreeMap;

use aurion_money::{Money, MoneyError};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::audit::{self, AuditAction, AuditEventDraft, HumanActor, UserId};
use crate::canonical::{Canonical, ObjectBuilder};
use crate::chart::{self, AccountId};
use crate::connection::{LedgerRead, Unit};
#[cfg(feature = "test-fixtures")]
use crate::fixtures::FaultPoint;
use crate::ids::opaque_id;
use crate::journal::{
    BANK_JOURNAL_PREFIX, CLOSING_JOURNAL, GENERAL_JOURNAL, JournalId, OPENING_JOURNAL,
    PURCHASE_JOURNAL, SALES_JOURNAL,
};
use crate::{Date, LedgerConnection, LedgerError, UtcTimestamp};

opaque_id!(
    /// The id of a book.
    BookId
);

opaque_id!(
    /// The id of a posted document.
    DocumentId
);

/// The key of one posting call, unique per book (D-44). A repeated key
/// returns the first receipt and writes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// The key with this text; `ShapeInvalid` for empty text.
    pub fn new(text: impl Into<String>) -> Result<Self, LedgerError> {
        let text = text.into();
        if text.is_empty() {
            return Err(LedgerError::ShapeInvalid);
        }
        Ok(IdempotencyKey(text))
    }

    /// The key as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for IdempotencyKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        IdempotencyKey::new(text)
            .map_err(|_| serde::de::Error::custom("an idempotency key is not empty"))
    }
}

/// The document types of D-41 that exist so far. ManualJournal is the only
/// one at S01; each later type enters at its first slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentType {
    /// A manual journal.
    ManualJournal,
    /// A sales invoice (S04); numbered in journal SJ, posts to the AR control
    /// account, with tax determination.
    SalesInvoice,
    /// A supplier bill (S05); numbered in journal PJ, posts to the AP control
    /// account, with tax determination.
    PurchaseBill,
    /// A sales credit note (S10): numbered in journal SJ, posts to the AR control
    /// account with the opposite sign of an invoice, with tax determination.
    SalesCreditNote,
    /// A purchase credit note (S10): numbered in journal PJ, posts to the AP control
    /// account with the opposite sign of a bill, with tax determination.
    PurchaseCreditNote,
    /// Money received from a customer (S06): debits a bank account, credits the
    /// AR control account; numbered in the journal of its bank account.
    CustomerReceipt,
    /// Money paid to a supplier (S06): debits the AP control account, credits a
    /// bank account; numbered in the journal of its bank account.
    SupplierPayment,
    /// A spend typed against a bank account (S07): credits the bank account,
    /// numbered in its journal, with tax determination.
    BankSpend,
    /// A receipt typed against a bank account (S07): debits the bank account,
    /// numbered in its journal, with tax determination.
    BankReceive,
    /// A transfer between two bank accounts (S07): numbered in the journal of
    /// the source account, with no tax determination.
    BankTransfer,
    /// The year-end close (S08): numbered in journal CL, dated the fiscal year
    /// end, flagged closing, built by `l1.period` and never by a subledger.
    YearEndClose,
    /// A payment-basis release of deferred tax (S11): numbered in journal GJ, moves
    /// stored deferred components to the output or input tax account, computes no
    /// tax and is never reversed directly.
    TaxRelease,
    /// The opening balances of a book (S12): numbered in journal OB, balanced with
    /// no suspense line, accepted on AR, AP, Bank and Tax control accounts, built by
    /// L2 `documents` and reversed there.
    OpeningBalance,
}

impl DocumentType {
    /// The stored and canonical name.
    pub fn as_str(self) -> &'static str {
        match self {
            DocumentType::ManualJournal => "manual_journal",
            DocumentType::SalesInvoice => "sales_invoice",
            DocumentType::PurchaseBill => "purchase_bill",
            DocumentType::SalesCreditNote => "sales_credit_note",
            DocumentType::PurchaseCreditNote => "purchase_credit_note",
            DocumentType::CustomerReceipt => "customer_receipt",
            DocumentType::SupplierPayment => "supplier_payment",
            DocumentType::BankSpend => "bank_spend",
            DocumentType::BankReceive => "bank_receive",
            DocumentType::BankTransfer => "bank_transfer",
            DocumentType::YearEndClose => "year_end_close",
            DocumentType::TaxRelease => "tax_release",
            DocumentType::OpeningBalance => "opening_balance",
        }
    }
}

/// The neutral date fields of a document (D-100). `date` is the accounting
/// date; the other fields arrive in S04 and S05.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentDates {
    /// The accounting date.
    pub date: Date,
    /// The date printed on the document (S04); absent for a manual journal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_date: Option<Date>,
    /// The delivery or performance date, when there is one (S04).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supply_date: Option<Date>,
    /// The payment due date, when there is one (S04).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_date: Option<Date>,
    /// The day the document was held, for purchase documents (S05).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_date: Option<Date>,
}

impl DocumentDates {
    /// Dates with only the accounting date, as a manual journal has them.
    pub fn on(date: Date) -> Self {
        DocumentDates {
            date,
            document_date: None,
            supply_date: None,
            due_date: None,
            received_date: None,
        }
    }
}

/// The current date, supplied by the L4 handler from its clock and fixed by
/// tests. L1 reads no clock for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentDate(pub Date);

/// The header of an intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntentHeader {
    /// The document type.
    pub document_type: DocumentType,
    /// The book.
    pub book_id: BookId,
    /// The dates.
    pub dates: DocumentDates,
    /// Whether the document belongs to the adjustment period.
    pub adjustment: bool,
    /// Whether the document is a reversal.
    pub reversal: bool,
    /// The document a reversal reverses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverses_document_id: Option<DocumentId>,
    /// The document's narrative.
    pub narrative: String,
    /// The pin set whose rule versions produced the tax (S10), kept as an opaque
    /// copy; L1 never interprets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_set_id: Option<String>,
    /// The module version of every cartridge whose code ran (S10), an opaque copy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module_versions: Vec<String>,
    /// The reference-date overrides a human set (S10), as opaque JSON text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_date_overrides: Option<String>,
}

/// One line of an intent, as the user entered it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntentLine {
    /// The account.
    pub account_id: AccountId,
    /// The signed amount in minor units of the base currency.
    #[serde(with = "minor_text")]
    pub amount_minor: i64,
    /// The line's narrative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narrative: Option<String>,
    /// The tracking values on the line (S12), at most one per category. Each must name an
    /// Active value of an Active category when the line is validated and committed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracking: Vec<chart::TrackingValueId>,
}

/// One posting of an intent: positive is debit, negative is credit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostingLine {
    /// The account.
    pub account_id: AccountId,
    /// The signed amount in minor units of the base currency.
    #[serde(with = "minor_text")]
    pub amount_minor: i64,
}

/// The role of a tax component (D-55). Withheld is reserved and has no code
/// path before its gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxRole {
    /// Credit the output tax account.
    Output,
    /// Debit the input tax account.
    InputRecoverable,
    /// Debit the line's own account (added to cost).
    InputIrrecoverable,
    /// Credit the output tax account for reverse charge.
    ReverseChargeOutput,
    /// Debit the input tax account for reverse charge.
    ReverseChargeInput,
    /// Credit the deferred output tax account.
    DeferredOutput,
    /// Debit the deferred input tax account.
    DeferredInput,
}

impl TaxRole {
    const ALL: [TaxRole; 7] = [
        TaxRole::Output,
        TaxRole::InputRecoverable,
        TaxRole::InputIrrecoverable,
        TaxRole::ReverseChargeOutput,
        TaxRole::ReverseChargeInput,
        TaxRole::DeferredOutput,
        TaxRole::DeferredInput,
    ];

    /// The stored and canonical name.
    pub fn as_str(self) -> &'static str {
        match self {
            TaxRole::Output => "output",
            TaxRole::InputRecoverable => "input_recoverable",
            TaxRole::InputIrrecoverable => "input_irrecoverable",
            TaxRole::ReverseChargeOutput => "reverse_charge_output",
            TaxRole::ReverseChargeInput => "reverse_charge_input",
            TaxRole::DeferredOutput => "deferred_output",
            TaxRole::DeferredInput => "deferred_input",
        }
    }

    fn from_stored(text: &str) -> Option<TaxRole> {
        TaxRole::ALL.into_iter().find(|role| role.as_str() == text)
    }
}

/// The statutory period a component belongs to, per obligation (opaque text
/// copies of a cartridge's or the manual obligation code and a period id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObligationPeriod {
    /// The obligation code.
    pub obligation: String,
    /// The statutory period.
    pub period_id: String,
}

/// One tax component of a line (D-55). L1 stores it and computes none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaxComponent {
    /// The component's index within its line.
    pub component_id: i64,
    /// The role.
    pub role: TaxRole,
    /// The tax base, in minor units.
    #[serde(with = "minor_text")]
    pub base_minor: i64,
    /// The tax, in minor units.
    #[serde(with = "minor_text")]
    pub tax_minor: i64,
    /// The rate as decimal text (0.20 is twenty percent).
    pub rate: String,
    /// The rule versions the tax was computed under; empty for a manual
    /// code (D-20).
    #[serde(default)]
    pub rule_version_ids: Vec<String>,
    /// Whether the tax waits on payment (S11).
    #[serde(default)]
    pub deferred: bool,
    /// The statutory periods per obligation; empty before S08.
    #[serde(default)]
    pub obligation_periods: Vec<ObligationPeriod>,
}

/// A tax component and the line it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineTaxComponent {
    /// The index of the line in `DocumentIntent.lines`.
    pub line_index: i64,
    /// The component.
    pub component: TaxComponent,
}

/// What a commit would post: header, lines and the balanced posting set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentIntent {
    /// The header.
    pub header: IntentHeader,
    /// The lines.
    pub lines: Vec<IntentLine>,
    /// The postings.
    pub postings: Vec<PostingLine>,
    /// The tax components of the lines; none for a document with no tax
    /// determination.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tax_components: Vec<LineTaxComponent>,
}

/// An intent that passed `validate`, with the journal it posts to. Only
/// `validate` builds one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedIntent {
    pub(crate) intent: DocumentIntent,
    pub(crate) journal_id: JournalId,
}

impl ValidatedIntent {
    /// The validated intent.
    pub fn intent(&self) -> &DocumentIntent {
        &self.intent
    }

    /// The journal the document will be numbered in.
    pub fn journal_id(&self) -> JournalId {
        self.journal_id
    }
}

/// Where a document came from (D-62).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Authored by a human.
    Human,
    /// Proposed by a rule.
    Rule,
    /// Proposed by a model.
    Model,
}

/// How a human decided on a document (D-62).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// The human wrote it.
    Authored,
    /// The human accepted a proposal as it was.
    AcceptedUnchanged,
    /// The human accepted a proposal after editing it.
    AcceptedEdited,
}

/// The provenance facts stored on a posted document, immutable with it
/// (D-62). Colour is computed from them and never stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvenanceFacts {
    /// Where the document came from.
    pub origin: Origin,
    /// An opaque copy of a higher layer's decision id; absent for a human
    /// origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
    /// How the human decided.
    pub decision: Decision,
    /// The approving user.
    pub approved_by: UserId,
    /// When the user approved.
    pub approved_at: UtcTimestamp,
    /// An opaque copy of a batch id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_ref: Option<String>,
    /// The guardrail result; present exactly when the origin is a rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardrails_clear: Option<bool>,
}

impl ProvenanceFacts {
    /// The facts of a document its human actor wrote: origin human,
    /// decision authored, approved by the actor at `approved_at`.
    pub fn authored(actor: &HumanActor, approved_at: UtcTimestamp) -> Self {
        ProvenanceFacts {
            origin: Origin::Human,
            source_ref: None,
            decision: Decision::Authored,
            approved_by: actor.user_id(),
            approved_at,
            group_ref: None,
            guardrails_clear: None,
        }
    }
}

/// The input of `commit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRequest {
    /// The validated intent.
    pub intent: ValidatedIntent,
    /// The provenance facts.
    pub provenance: ProvenanceFacts,
}

/// What a commit returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitReceipt {
    /// The posted document.
    pub document_id: DocumentId,
    /// The code of the journal it is numbered in.
    pub journal_code: String,
    /// Its number in that journal, or inside its fiscal year when `number_prefix` is set.
    pub number: i64,
    /// The fiscal-year prefix of the number under `PerFiscalYear` numbering; absent under
    /// `Continuous`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_prefix: Option<String>,
    /// The sequence number of its audit row.
    pub audit_seq: i64,
    /// Whether this is the receipt of an earlier call with the same key.
    pub replayed: bool,
}

/// The input of `commit_reversal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReversalRequest {
    /// The document to reverse.
    pub document_id: DocumentId,
    /// The reversal's date; the original's date when absent.
    pub date: Option<Date>,
    /// The provenance facts: origin human, decision authored.
    pub provenance: ProvenanceFacts,
}

/// A range of dates, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DateRange {
    /// The first date.
    pub start: Date,
    /// The last date.
    pub end: Date,
}

/// Which dates a statement covers (D-177). A `Slice` is a management slice:
/// only a management query accepts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeriodSelector {
    /// A range of dates.
    Range(DateRange),
    /// A month of a fiscal year, counted from 1.
    Month(crate::period::FiscalYearId, u32),
    /// A whole fiscal year.
    Year(crate::period::FiscalYearId),
    /// A management slice.
    Slice(crate::period::ManagementSliceId),
}

/// One row of a trial balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialBalanceRow {
    /// The account.
    pub account_id: AccountId,
    /// The signed sum of the account's postings dated within the range.
    #[serde(with = "money_form")]
    pub balance: Money,
}

/// A trial balance: per account, the signed sum of postings dated within
/// the selector's range, both ends included (D-177).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialBalance {
    /// The book.
    pub book_id: BookId,
    /// The dates covered.
    pub selector: PeriodSelector,
    /// One row per account with a posting in the range, in code order.
    pub rows: Vec<TrialBalanceRow>,
    /// The sum of the rows.
    #[serde(with = "money_form")]
    pub total: Money,
}

/// Which posted documents `list_documents` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentFilter {
    /// The book.
    pub book_id: BookId,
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

/// A posted document as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentView {
    /// The document's id.
    pub document_id: DocumentId,
    /// The code of the journal it is numbered in.
    pub journal_code: String,
    /// Its number in that journal, or inside its fiscal year when `number_prefix` is set.
    pub number: i64,
    /// The fiscal-year prefix of the number under `PerFiscalYear` numbering; absent under
    /// `Continuous`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_prefix: Option<String>,
    /// What was posted.
    pub intent: DocumentIntent,
    /// The provenance facts.
    pub provenance: ProvenanceFacts,
    /// The document that reverses this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversed_by: Option<DocumentId>,
}

/// Minor units cross serde as decimal text, never as a JSON number (D-38).
pub(crate) mod minor_text {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(value: &i64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
        let text = String::deserialize(deserializer)?;
        let digits = text.strip_prefix('-').unwrap_or(&text);
        let canonical = !digits.is_empty()
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && (digits == "0" || !digits.starts_with('0'))
            && text != "-0";
        match text.parse::<i64>() {
            Ok(value) if canonical => Ok(value),
            _ => Err(serde::de::Error::custom(
                "minor units are whole decimal text",
            )),
        }
    }
}

/// `Money` crosses serde in its S00 form, `{"minor":"1234","currency":"GBP"}`.
pub(crate) mod money_form {
    use aurion_money::Money;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Form {
        #[serde(with = "super::minor_text")]
        minor: i64,
        currency: String,
    }

    pub(crate) fn serialize<S: Serializer>(
        value: &Money,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Money, D::Error> {
        let form = Form::deserialize(deserializer)?;
        let currency = aurion_money::currency(&form.currency)
            .map_err(|_| serde::de::Error::custom("not a compiled currency code"))?;
        Ok(Money {
            minor: form.minor,
            currency,
        })
    }
}

impl DocumentType {
    fn from_stored(text: &str) -> Option<DocumentType> {
        [
            DocumentType::ManualJournal,
            DocumentType::SalesInvoice,
            DocumentType::PurchaseBill,
            DocumentType::SalesCreditNote,
            DocumentType::PurchaseCreditNote,
            DocumentType::CustomerReceipt,
            DocumentType::SupplierPayment,
            DocumentType::BankSpend,
            DocumentType::BankReceive,
            DocumentType::BankTransfer,
            DocumentType::YearEndClose,
            DocumentType::TaxRelease,
            DocumentType::OpeningBalance,
        ]
        .into_iter()
        .find(|document_type| document_type.as_str() == text)
    }

    /// The code of the journal that documents of this type are numbered in
    /// (the fixed mapping of L1 `journal`).
    ///
    /// A receipt or a payment has no fixed journal: it is numbered in the journal
    /// of its bank account, which `journal_for` finds.
    fn journal_code(self) -> Option<&'static str> {
        match self {
            DocumentType::ManualJournal | DocumentType::TaxRelease => Some(GENERAL_JOURNAL),
            DocumentType::SalesInvoice | DocumentType::SalesCreditNote => Some(SALES_JOURNAL),
            DocumentType::PurchaseBill | DocumentType::PurchaseCreditNote => Some(PURCHASE_JOURNAL),
            DocumentType::YearEndClose => Some(CLOSING_JOURNAL),
            DocumentType::OpeningBalance => Some(OPENING_JOURNAL),
            DocumentType::CustomerReceipt
            | DocumentType::SupplierPayment
            | DocumentType::BankSpend
            | DocumentType::BankReceive
            | DocumentType::BankTransfer => None,
        }
    }
}

impl Origin {
    fn as_str(self) -> &'static str {
        match self {
            Origin::Human => "human",
            Origin::Rule => "rule",
            Origin::Model => "model",
        }
    }

    fn from_stored(text: &str) -> Option<Origin> {
        [Origin::Human, Origin::Rule, Origin::Model]
            .into_iter()
            .find(|origin| origin.as_str() == text)
    }
}

impl Decision {
    fn as_str(self) -> &'static str {
        match self {
            Decision::Authored => "authored",
            Decision::AcceptedUnchanged => "accepted_unchanged",
            Decision::AcceptedEdited => "accepted_edited",
        }
    }

    fn from_stored(text: &str) -> Option<Decision> {
        [
            Decision::Authored,
            Decision::AcceptedUnchanged,
            Decision::AcceptedEdited,
        ]
        .into_iter()
        .find(|decision| decision.as_str() == text)
    }
}

/// A stored value outside its closed list or form: the file is not one
/// this kernel wrote.
fn corrupt(what: &str) -> LedgerError {
    LedgerError::StorageFailed(format!("l1_document holds an unreadable {what}"))
}

/// An amount of `i64::MIN` minor units has no negation in range, so a
/// document that carried one could never be reversed. It is refused as an
/// overflow before it can be posted.
pub(crate) fn check_amount(amount_minor: i64) -> Result<(), LedgerError> {
    if amount_minor == i64::MIN {
        return Err(LedgerError::Money(MoneyError::Overflow));
    }
    Ok(())
}

/// The sum of a posting set must be zero (INV-L01), and every amount of the
/// intent must be one that a reversal can negate. The sum is taken in 128
/// bits, so no order of the postings can overflow on the way to it.
fn check_postings(intent: &DocumentIntent) -> Result<(), LedgerError> {
    for line in &intent.lines {
        check_amount(line.amount_minor)?;
    }
    let mut sum: i128 = 0;
    for posting in &intent.postings {
        check_amount(posting.amount_minor)?;
        sum += i128::from(posting.amount_minor);
    }
    if sum == 0 {
        Ok(())
    } else {
        Err(LedgerError::Unbalanced)
    }
}

/// The control-account rules of D-47 (INV-S10): an account of control kind AR
/// accepts only the types that belong to receivables, one of control kind AP
/// only the types that belong to payables, and one of control kind Bank only
/// the receipt, payment and bank types, so a manual journal is refused on any
/// of the three. Tax control accounts accept every type that exists so far,
/// a manual journal included. A reversal is not checked: it may touch what its
/// original touched.
fn check_control_accounts(
    connection: &Connection,
    intent: &DocumentIntent,
) -> Result<(), LedgerError> {
    if intent.header.reversal {
        return Ok(());
    }
    let accepts_ar = matches!(
        intent.header.document_type,
        DocumentType::SalesInvoice
            | DocumentType::SalesCreditNote
            | DocumentType::CustomerReceipt
            | DocumentType::OpeningBalance
    );
    let accepts_ap = matches!(
        intent.header.document_type,
        DocumentType::PurchaseBill
            | DocumentType::PurchaseCreditNote
            | DocumentType::SupplierPayment
            | DocumentType::OpeningBalance
    );
    let accepts_bank = matches!(
        intent.header.document_type,
        DocumentType::CustomerReceipt
            | DocumentType::SupplierPayment
            | DocumentType::BankSpend
            | DocumentType::BankReceive
            | DocumentType::BankTransfer
            | DocumentType::OpeningBalance
    );
    for posting in &intent.postings {
        let kind: Option<String> = connection
            .query_row(
                "SELECT control_kind FROM l1_account_version WHERE account_id = ?1 \
                 ORDER BY version DESC LIMIT 1",
                [posting.account_id.0],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if (kind.as_deref() == Some("ar") && !accepts_ar)
            || (kind.as_deref() == Some("ap") && !accepts_ap)
            || (kind.as_deref() == Some("bank") && !accepts_bank)
        {
            return Err(LedgerError::ControlAccountRule);
        }
    }
    Ok(())
}

/// The combination rules of D-62: origin human requires decision authored
/// and no source; origin rule or model requires a source and an accepted
/// decision; the guardrail result is present exactly when the origin is a
/// rule.
fn check_provenance(facts: &ProvenanceFacts) -> Result<(), LedgerError> {
    let has_source = facts
        .source_ref
        .as_deref()
        .is_some_and(|source| !source.is_empty());
    let accepted = matches!(
        facts.decision,
        Decision::AcceptedUnchanged | Decision::AcceptedEdited
    );
    let valid = match facts.origin {
        Origin::Human => {
            facts.decision == Decision::Authored
                && facts.source_ref.is_none()
                && facts.guardrails_clear.is_none()
        }
        Origin::Rule => has_source && accepted && facts.guardrails_clear.is_some(),
        Origin::Model => has_source && accepted && facts.guardrails_clear.is_none(),
    };
    if valid {
        Ok(())
    } else {
        Err(LedgerError::ProvenanceInvalid)
    }
}

/// The receipt of the document that was posted with this key, when there
/// is one, with `replayed` set (D-44).
pub(crate) fn replayed(
    connection: &Connection,
    key: &IdempotencyKey,
) -> Result<Option<CommitReceipt>, LedgerError> {
    let Some(book) = chart::book_in(connection)? else {
        return Ok(None);
    };
    let found: Option<(i64, String, i64, Option<String>)> = connection
        .query_row(
            "SELECT document.document_id, journal.code, \
             COALESCE(document.fiscal_number, document.number), document.number_prefix \
             FROM l1_document AS document JOIN l1_journal AS journal USING (journal_id) \
             WHERE document.book_id = ?1 AND document.idempotency_key = ?2",
            params![book.book_id.0, key.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((document_id, journal_code, number, number_prefix)) = found else {
        return Ok(None);
    };
    // Every document is written with its audit row in one transaction, so
    // a document without one is a file this kernel did not write.
    let audit_seq: i64 = connection
        .query_row(
            "SELECT seq FROM l1_audit_event \
             WHERE object_ref = ?1 AND action IN (?2, ?3) ORDER BY seq LIMIT 1",
            params![
                format!("document:{document_id}"),
                AuditAction::DOCUMENT_POSTED,
                AuditAction::DOCUMENT_REVERSED
            ],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| corrupt("document without its audit row"))?;
    Ok(Some(CommitReceipt {
        document_id: DocumentId(document_id),
        journal_code,
        number,
        number_prefix,
        audit_seq,
        replayed: true,
    }))
}

/// `l1.posting.receipt_for_key`: the receipt of the document that was posted
/// with this idempotency key, with `replayed` set, when there is one. A layer
/// that builds an intent calls it first, so that a repeated key returns the
/// first receipt without building anything (D-44, INV-L14).
pub fn receipt_for_key(
    ledger: &(impl LedgerRead + ?Sized),
    key: &IdempotencyKey,
) -> Result<Option<CommitReceipt>, LedgerError> {
    replayed(ledger.read_sql(), key)
}

/// The module versions as the JSON text that is stored; `None` when there are none,
/// so a document with no cartridge code keeps a NULL column.
fn module_versions_text(versions: &[String]) -> Option<String> {
    if versions.is_empty() {
        None
    } else {
        serde_json::to_string(versions).ok()
    }
}

/// The canonical JSON of a document as it is stored: the header, the lines
/// and the postings, each with every non-null column of its row (D-147).
/// Its digest is the payload digest of the document's audit row.
fn document_payload(
    document_id: i64,
    journal_id: JournalId,
    number: &AssignedNumber,
    intent: &DocumentIntent,
    provenance: &ProvenanceFacts,
    key: &IdempotencyKey,
) -> Canonical {
    let header = &intent.header;
    let id = document_id.to_string();
    let header_object = ObjectBuilder::new()
        .text("document_id", id.clone())
        .text("book_id", header.book_id.to_string())
        .text("journal_id", journal_id.to_string())
        .integer("number", number.journal)
        .optional_text("number_prefix", number.prefix.clone())
        .optional_integer("fiscal_number", number.in_year)
        .text("document_type", header.document_type.as_str())
        .text("date", header.dates.date.to_string())
        .optional_text(
            "document_date",
            header.dates.document_date.map(|d| d.to_string()),
        )
        .optional_text(
            "supply_date",
            header.dates.supply_date.map(|d| d.to_string()),
        )
        .optional_text("due_date", header.dates.due_date.map(|d| d.to_string()))
        .optional_text(
            "received_date",
            header.dates.received_date.map(|d| d.to_string()),
        )
        .optional_text("pin_set_id", header.pin_set_id.clone())
        .optional_text(
            "module_versions",
            module_versions_text(&header.module_versions),
        )
        .optional_text(
            "reference_date_overrides",
            header.reference_date_overrides.clone(),
        )
        .flag("adjustment", header.adjustment)
        .flag("reversal", header.reversal)
        .optional_text(
            "reverses_document_id",
            header.reverses_document_id.map(|id| id.to_string()),
        )
        .text("narrative", header.narrative.clone())
        .text("origin", provenance.origin.as_str())
        .optional_text("source_ref", provenance.source_ref.clone())
        .text("decision", provenance.decision.as_str())
        .text("approved_by", provenance.approved_by.to_string())
        .text("approved_at", provenance.approved_at.to_string())
        .optional_text("group_ref", provenance.group_ref.clone())
        .optional_flag("guardrails_clear", provenance.guardrails_clear)
        .text("idempotency_key", key.as_str())
        .build();
    let lines = intent
        .lines
        .iter()
        .zip(0_i64..)
        .map(|(line, index)| {
            ObjectBuilder::new()
                .text("document_id", id.clone())
                .integer("line_index", index)
                .text("account_id", line.account_id.to_string())
                .text("amount_minor", line.amount_minor.to_string())
                .optional_text("narrative", line.narrative.clone())
                .build()
        })
        .collect();
    let postings = intent
        .postings
        .iter()
        .zip(0_i64..)
        .map(|(posting, index)| {
            ObjectBuilder::new()
                .text("document_id", id.clone())
                .integer("posting_index", index)
                .text("account_id", posting.account_id.to_string())
                .text("amount_minor", posting.amount_minor.to_string())
                .build()
        })
        .collect();
    let mut payload = ObjectBuilder::new()
        .set("header", header_object)
        .set("lines", Canonical::List(lines))
        .set("postings", Canonical::List(postings));
    // Only a document that has components carries them in its payload, so
    // the digest of a document with none is the digest it always had.
    if !intent.tax_components.is_empty() {
        let components = intent
            .tax_components
            .iter()
            .map(|entry| {
                let component = &entry.component;
                ObjectBuilder::new()
                    .text("document_id", id.clone())
                    .integer("line_index", entry.line_index)
                    .integer("component_id", component.component_id)
                    .text("role", component.role.as_str())
                    .text("base_minor", component.base_minor.to_string())
                    .text("tax_minor", component.tax_minor.to_string())
                    .text("rate", component.rate.clone())
                    .set(
                        "rule_version_ids",
                        Canonical::List(
                            component
                                .rule_version_ids
                                .iter()
                                .cloned()
                                .map(Canonical::Text)
                                .collect(),
                        ),
                    )
                    .flag("deferred", component.deferred)
                    .set(
                        "obligation_periods",
                        Canonical::List(
                            component
                                .obligation_periods
                                .iter()
                                .map(|period| {
                                    ObjectBuilder::new()
                                        .text("obligation", period.obligation.clone())
                                        .text("period_id", period.period_id.clone())
                                        .build()
                                })
                                .collect(),
                        ),
                    )
                    .build()
            })
            .collect();
        payload = payload.set("tax_components", Canonical::List(components));
    }
    payload.build()
}

/// The numbers a document is given: the gapless running number of its journal, and under
/// `PerFiscalYear` numbering also the prefix of its fiscal year and its number inside it.
struct AssignedNumber {
    journal: i64,
    prefix: Option<String>,
    in_year: Option<i64>,
}

/// The next numbers of `journal_id` for a document dated `date`. Under `PerFiscalYear` the date
/// must lie in a fiscal year (`NoFiscalYear` otherwise); the prefix is the year that fiscal year
/// starts in. Called inside the commit's transaction, so a refused commit takes no number.
fn assign_number(
    connection: &Connection,
    book: BookId,
    journal_id: JournalId,
    date: Date,
) -> Result<AssignedNumber, LedgerError> {
    let journal: i64 = connection.query_row(
        "SELECT COALESCE(MAX(number), 0) + 1 FROM l1_document WHERE journal_id = ?1",
        [journal_id.0],
        |row| row.get(0),
    )?;
    if crate::journal::numbering_scheme(connection, book)?
        != crate::journal::NumberingScheme::PerFiscalYear
    {
        return Ok(AssignedNumber {
            journal,
            prefix: None,
            in_year: None,
        });
    }
    let year = crate::period::years_in(connection, book)?
        .into_iter()
        .find(|year| year.start <= date && date <= year.end)
        .ok_or(LedgerError::NoFiscalYear)?;
    let prefix = year.start.to_string()[..4].to_owned();
    let in_year: i64 = connection.query_row(
        "SELECT COALESCE(MAX(fiscal_number), 0) + 1 FROM l1_document \
         WHERE journal_id = ?1 AND number_prefix = ?2",
        params![journal_id.0, prefix],
        |row| row.get(0),
    )?;
    Ok(AssignedNumber {
        journal,
        prefix: Some(prefix),
        in_year: Some(in_year),
    })
}

/// Pipeline steps 6 and 7: inserts the document with the next number of
/// its journal, its lines and its postings, and appends the audit row.
#[allow(clippy::too_many_arguments)]
fn write_document(
    unit: &mut Unit<'_>,
    intent: &DocumentIntent,
    journal_id: JournalId,
    provenance: &ProvenanceFacts,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    action: &str,
) -> Result<CommitReceipt, LedgerError> {
    let connection = unit.connection;
    let header = &intent.header;
    let journal_code: String = connection
        .query_row(
            "SELECT code FROM l1_journal WHERE journal_id = ?1 AND book_id = ?2",
            params![journal_id.0, header.book_id.0],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(LedgerError::NotFound)?;
    // The number is assigned here, inside the commit's transaction, and
    // never before: a refused or failed commit takes no number.
    let number = assign_number(connection, header.book_id, journal_id, header.dates.date)?;
    connection.execute(
        "INSERT INTO l1_document (book_id, journal_id, number, number_prefix, fiscal_number, \
         document_type, date, \
         adjustment, reversal, reverses_document_id, narrative, origin, source_ref, \
         decision, approved_by, approved_at, group_ref, guardrails_clear, idempotency_key, \
         document_date, supply_date, due_date, received_date, pin_set_id, module_versions, \
         reference_date_overrides) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
         ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)",
        params![
            header.book_id.0,
            journal_id.0,
            number.journal,
            number.prefix,
            number.in_year,
            header.document_type.as_str(),
            header.dates.date.to_string(),
            header.adjustment,
            header.reversal,
            header.reverses_document_id.map(|id| id.0),
            header.narrative,
            provenance.origin.as_str(),
            provenance.source_ref,
            provenance.decision.as_str(),
            provenance.approved_by.0,
            provenance.approved_at.to_string(),
            provenance.group_ref,
            provenance.guardrails_clear,
            key.as_str(),
            header.dates.document_date.map(|d| d.to_string()),
            header.dates.supply_date.map(|d| d.to_string()),
            header.dates.due_date.map(|d| d.to_string()),
            header.dates.received_date.map(|d| d.to_string()),
            header.pin_set_id,
            module_versions_text(&header.module_versions),
            header.reference_date_overrides,
        ],
    )?;
    let document_id = connection.last_insert_rowid();
    for (line, index) in intent.lines.iter().zip(0_i64..) {
        connection.execute(
            "INSERT INTO l1_line (document_id, line_index, account_id, amount_minor, narrative) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                document_id,
                index,
                line.account_id.0,
                line.amount_minor,
                line.narrative
            ],
        )?;
        for value in &line.tracking {
            connection.execute(
                "INSERT INTO l1_line_tracking (document_id, line_index, value_id) \
                 VALUES (?1, ?2, ?3)",
                params![document_id, index, value.0],
            )?;
        }
    }
    for (posting, index) in intent.postings.iter().zip(0_i64..) {
        connection.execute(
            "INSERT INTO l1_posting (document_id, posting_index, account_id, amount_minor) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                document_id,
                index,
                posting.account_id.0,
                posting.amount_minor
            ],
        )?;
    }

    for entry in &intent.tax_components {
        let component = &entry.component;
        let rule_versions = serde_json::to_string(&component.rule_version_ids)
            .map_err(|_| LedgerError::ShapeInvalid)?;
        let periods = serde_json::to_string(&component.obligation_periods)
            .map_err(|_| LedgerError::ShapeInvalid)?;
        connection.execute(
            "INSERT INTO l1_tax_component (document_id, line_index, component_id, role, \
             base_minor, tax_minor, rate, rule_version_ids, deferred, obligation_periods) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                document_id,
                entry.line_index,
                component.component_id,
                component.role.as_str(),
                component.base_minor,
                component.tax_minor,
                component.rate,
                rule_versions,
                component.deferred,
                periods,
            ],
        )?;
    }

    #[cfg(feature = "test-fixtures")]
    unit.fault(FaultPoint::CommitBeforeAudit)?;

    let payload = document_payload(document_id, journal_id, &number, intent, provenance, key);
    let appended = audit::append_in(
        unit.connection,
        unit.registry,
        &AuditEventDraft {
            action: AuditAction::new(action)?,
            object_ref: format!("document:{document_id}"),
            payload_digest: payload.digest(),
            utc,
        },
        &actor.actor_ref(),
    )?;
    Ok(CommitReceipt {
        document_id: DocumentId(document_id),
        journal_code,
        number: number.in_year.unwrap_or(number.journal),
        number_prefix: number.prefix,
        audit_seq: appended.seq,
        replayed: false,
    })
}

/// The book of the intent is the book of the connection, and every account
/// that a line or a posting names exists and is active.
fn check_accounts(connection: &Connection, intent: &DocumentIntent) -> Result<(), LedgerError> {
    chart::book_in(connection)?
        .filter(|book| book.book_id == intent.header.book_id)
        .ok_or(LedgerError::NotFound)?;
    let accounts = intent
        .lines
        .iter()
        .map(|line| line.account_id)
        .chain(intent.postings.iter().map(|posting| posting.account_id));
    for account_id in accounts {
        match chart::account_state(connection, account_id)? {
            None => return Err(LedgerError::NotFound),
            Some((_, false)) => return Err(LedgerError::AccountInactive),
            Some((_, true)) => {}
        }
    }
    check_tracking(connection, intent)
}

/// A tracking value on a line must be an Active value of an Active category, and a line
/// holds at most one value of each category (`ShapeInvalid` otherwise).
fn check_tracking(connection: &Connection, intent: &DocumentIntent) -> Result<(), LedgerError> {
    for line in &intent.lines {
        let mut categories = Vec::with_capacity(line.tracking.len());
        for value in &line.tracking {
            let active: Option<(i64, bool, bool)> = connection
                .query_row(
                    "SELECT value.category_id, \
                            (SELECT active FROM l1_tracking_value_version \
                              WHERE value_id = value.value_id ORDER BY version DESC LIMIT 1), \
                            (SELECT active FROM l1_tracking_category_version \
                              WHERE category_id = value.category_id ORDER BY version DESC LIMIT 1) \
                     FROM l1_tracking_value AS value WHERE value.value_id = ?1",
                    [value.0],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            match active {
                Some((category, true, true)) if !categories.contains(&category) => {
                    categories.push(category);
                }
                _ => return Err(LedgerError::ShapeInvalid),
            }
        }
    }
    Ok(())
}

/// `validate` on a connection inside or outside a transaction.
/// The code of the journal the intent is numbered in: the fixed journal of its
/// type, or, for a receipt or a payment, `BK-<code>` of the one bank account
/// among its postings (`ShapeInvalid` when there is none or more than one).
fn journal_for(connection: &Connection, intent: &DocumentIntent) -> Result<String, LedgerError> {
    if let Some(code) = intent.header.document_type.journal_code() {
        return Ok(code.to_owned());
    }
    let mut banks = Vec::new();
    let transfer = intent.header.document_type == DocumentType::BankTransfer;
    for posting in &intent.postings {
        // A transfer is numbered in the journal of its source, the account
        // it credits (D-178).
        if transfer && posting.amount_minor >= 0 {
            continue;
        }
        let bank: Option<String> = connection
            .query_row(
                "SELECT code FROM l1_account_version WHERE account_id = ?1 AND control_kind = 'bank' ORDER BY version DESC LIMIT 1",
                [posting.account_id.0],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(code) = bank.filter(|code| !banks.contains(code)) {
            banks.push(code);
        }
    }
    match banks.as_slice() {
        [code] => Ok(format!("{BANK_JOURNAL_PREFIX}{code}")),
        _ => Err(LedgerError::ShapeInvalid),
    }
}

pub(crate) fn validate_in(
    connection: &Connection,
    intent: DocumentIntent,
    current_date: CurrentDate,
) -> Result<ValidatedIntent, LedgerError> {
    let header = &intent.header;
    chart::book_in(connection)?
        .filter(|book| book.book_id == header.book_id)
        .ok_or(LedgerError::NotFound)?;
    // A reversal is built only by `commit_reversal`, from the stored
    // original; an intent that claims to be one is not a valid intent.
    if intent.postings.is_empty() || header.reversal || header.reverses_document_id.is_some() {
        return Err(LedgerError::ShapeInvalid);
    }
    check_accounts(connection, &intent)?;
    crate::period::check_posting(connection, &intent, current_date)?;
    let journal = journal_for(connection, &intent)?;
    let journal_id: i64 = connection
        .query_row(
            "SELECT journal_id FROM l1_journal WHERE book_id = ?1 AND code = ?2",
            params![header.book_id.0, journal],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(LedgerError::NotFound)?;
    Ok(ValidatedIntent {
        intent,
        journal_id: JournalId(journal_id),
    })
}

/// `l1.posting.validate` (pipeline step 2 of D-54): checks the intent
/// against the chart and names its journal. `current_date` is the date the
/// L4 handler supplies; before S08 no period or lock check uses it.
///
/// Errors: `AccountInactive` when a line or posting names an inactive
/// account; `NotFound` for an unknown account, book or journal;
/// `ShapeInvalid` for an intent with no postings, or one that claims to be
/// a reversal (a reversal is built only by `commit_reversal`).
pub fn validate(
    ledger: &(impl LedgerRead + ?Sized),
    intent: DocumentIntent,
    current_date: CurrentDate,
) -> Result<ValidatedIntent, LedgerError> {
    validate_in(ledger.read_sql(), intent, current_date)
}

/// `commit` inside the caller's transaction.
pub(crate) fn commit_in(
    unit: &mut Unit<'_>,
    intent: &ValidatedIntent,
    provenance: &ProvenanceFacts,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<CommitReceipt, LedgerError> {
    if let Some(receipt) = replayed(unit.connection, key)? {
        return Ok(receipt);
    }
    // The intent may have been validated before the chart last changed:
    // its accounts are checked again here, inside the transaction.
    check_accounts(unit.connection, &intent.intent)?;
    check_postings(&intent.intent)?;
    check_control_accounts(unit.connection, &intent.intent)?;
    check_provenance(provenance)?;
    crate::period::reopen_prepared_in(unit, &intent.intent, actor, utc)?;
    write_document(
        unit,
        &intent.intent,
        intent.journal_id,
        provenance,
        actor,
        key,
        utc,
        AuditAction::DOCUMENT_POSTED,
    )
}

/// `l1.posting.commit` (pipeline steps 5 to 7 of D-54): in one transaction,
/// checks the posting set, inserts the document with its number, its lines
/// and its postings, and appends the chained `DOCUMENT_POSTED` audit row.
/// A repeated key returns the first receipt with `replayed` set and writes
/// nothing (INV-L14). `utc` is the time injected by the L4 handler.
///
/// Errors: `Unbalanced` when the postings do not sum to zero, `Overflow`
/// when their sum leaves the range; `ProvenanceInvalid` for a combination
/// of facts that D-62 refuses; the errors of `l1.audit.append`. The
/// transaction rolls back on an error: no document, number, line, posting
/// or audit row exists.
pub fn commit(
    ledger: &mut LedgerConnection,
    request: CommitRequest,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<CommitReceipt, LedgerError> {
    ledger.unit(|unit| commit_in(unit, &request.intent, &request.provenance, actor, key, utc))
}

/// `commit_reversal` inside the caller's transaction.
pub(crate) fn commit_reversal_in(
    unit: &mut Unit<'_>,
    request: &ReversalRequest,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<CommitReceipt, LedgerError> {
    commit_reversal_core(unit, request, actor, key, utc, ReversalMode::Ordinary)
}

/// Who asks for a reversal: an ordinary caller, which may not reverse a
/// YearEndClose, or `reopen_year`, which may and which moves the lock date itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReversalMode {
    Ordinary,
    Reopen,
}

pub(crate) fn commit_reversal_core(
    unit: &mut Unit<'_>,
    request: &ReversalRequest,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
    mode: ReversalMode,
) -> Result<CommitReceipt, LedgerError> {
    if let Some(receipt) = replayed(unit.connection, key)? {
        return Ok(receipt);
    }
    let original =
        load_document(unit.connection, request.document_id)?.ok_or(LedgerError::NotFound)?;
    let header = &original.view.intent.header;
    if header.document_type == DocumentType::YearEndClose && mode == ReversalMode::Ordinary {
        return Err(LedgerError::CloseReversalRefused);
    }
    if header.reversal {
        return Err(LedgerError::ReversalOfReversal);
    }
    if original.view.reversed_by.is_some() {
        return Err(LedgerError::AlreadyReversed);
    }
    check_provenance(&request.provenance)?;

    // Built from the stored original: same type and journal, every amount
    // negated exactly. The least amount has no negation in range.
    let negate = |amount: i64| {
        amount
            .checked_neg()
            .ok_or(LedgerError::Money(MoneyError::Overflow))
    };
    let mut lines = Vec::with_capacity(original.view.intent.lines.len());
    for line in &original.view.intent.lines {
        lines.push(IntentLine {
            account_id: line.account_id,
            amount_minor: negate(line.amount_minor)?,
            narrative: line.narrative.clone(),
            tracking: line.tracking.clone(),
        });
    }
    let mut postings = Vec::with_capacity(original.view.intent.postings.len());
    for posting in &original.view.intent.postings {
        postings.push(PostingLine {
            account_id: posting.account_id,
            amount_minor: negate(posting.amount_minor)?,
        });
    }
    // The stored components are negated with their stored rule versions;
    // tax is never recomputed for a reversal (D-43).
    let mut tax_components = Vec::with_capacity(original.view.intent.tax_components.len());
    for entry in &original.view.intent.tax_components {
        let component = &entry.component;
        tax_components.push(LineTaxComponent {
            line_index: entry.line_index,
            component: TaxComponent {
                base_minor: negate(component.base_minor)?,
                tax_minor: negate(component.tax_minor)?,
                ..component.clone()
            },
        });
    }
    let intent = DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: header.document_type,
            book_id: header.book_id,
            dates: DocumentDates {
                // The request's date; else the original's when that is after the
                // lock date, otherwise the current date (the date of `utc`).
                date: match request.date {
                    Some(date) => date,
                    None => {
                        let lock = crate::period::lock_in(unit.connection, header.book_id)?;
                        if lock.is_none_or(|lock| header.dates.date > lock) {
                            header.dates.date
                        } else {
                            utc.date()
                        }
                    }
                },
                ..header.dates
            },
            adjustment: header.adjustment,
            reversal: true,
            reverses_document_id: Some(original.view.document_id),
            narrative: header.narrative.clone(),
        },
        lines,
        postings,
        tax_components,
    };
    check_postings(&intent)?;
    crate::period::check_reversal(unit.connection, &intent, mode == ReversalMode::Reopen)?;
    write_document(
        unit,
        &intent,
        original.journal_id,
        &request.provenance,
        actor,
        key,
        utc,
        AuditAction::DOCUMENT_REVERSED,
    )
}

/// `l1.posting.commit_reversal`: in one transaction, posts a new document
/// that negates a posted one exactly: same type and journal, flagged as a
/// reversal, `reverses_document_id` set, its own number in the same
/// sequence, dated the request's date or the original's. It appends the
/// chained `DOCUMENT_REVERSED` audit row. The original is never touched.
/// A repeated key returns the first receipt with `replayed` set.
///
/// Errors: `AlreadyReversed`; `ReversalOfReversal`; `NotFound` for an
/// unknown document; `ProvenanceInvalid`; the errors of `l1.audit.append`.
/// Nothing is written on an error.
pub fn commit_reversal(
    ledger: &mut LedgerConnection,
    request: ReversalRequest,
    actor: &HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<CommitReceipt, LedgerError> {
    ledger.unit(|unit| commit_reversal_in(unit, &request, actor, key, utc))
}

/// `l1.posting.trial_balance`: per account, the signed sum of postings
/// dated within the selector's range, both ends included; a range from
/// 0001-01-01 gives balances at its end date (D-177). An account appears
/// when it has a posting dated within the range, even when its sum is zero.
/// Rows are in code order. Writes nothing.
///
/// Errors: `NotFound` for an unknown book; `Overflow` when a sum leaves the
/// range.
pub fn trial_balance(
    ledger: &(impl LedgerRead + ?Sized),
    book_id: BookId,
    selector: &PeriodSelector,
) -> Result<TrialBalance, LedgerError> {
    let connection = ledger.read_sql();
    let book = chart::book_in(connection)?
        .filter(|book| book.book_id == book_id)
        .ok_or(LedgerError::NotFound)?;
    let range = crate::period::resolve_selector(connection, selector)?;

    // The sums are taken here, not in SQL, and in 128 bits: no order of
    // the rows can overflow on the way, and a final sum outside the range
    // of the type is the kernel's own `Overflow`.
    let narrow =
        |sum: i128| i64::try_from(sum).map_err(|_| LedgerError::Money(MoneyError::Overflow));
    let mut sums: BTreeMap<i64, i128> = BTreeMap::new();
    let mut statement = connection.prepare(
        "SELECT posting.account_id, posting.amount_minor \
         FROM l1_posting AS posting JOIN l1_document AS document USING (document_id) \
         WHERE document.book_id = ?1 AND document.date >= ?2 AND document.date <= ?3",
    )?;
    let mut rows = statement.query(params![
        book_id.0,
        range.start.to_string(),
        range.end.to_string()
    ])?;
    while let Some(row) = rows.next()? {
        let account_id: i64 = row.get(0)?;
        let amount: i64 = row.get(1)?;
        *sums.entry(account_id).or_insert(0) += i128::from(amount);
    }

    let mut coded = Vec::with_capacity(sums.len());
    let mut total: i128 = 0;
    for (account_id, sum) in sums {
        let (code, _active) = chart::account_state(connection, AccountId(account_id))?
            .ok_or_else(|| corrupt("posting on an unknown account"))?;
        total += sum;
        coded.push((code, account_id, narrow(sum)?));
    }
    coded.sort();
    let total = narrow(total)?;
    let currency = book.base_currency;
    Ok(TrialBalance {
        book_id,
        selector: PeriodSelector::Range(range),
        rows: coded
            .into_iter()
            .map(|(_code, account_id, minor)| TrialBalanceRow {
                account_id: AccountId(account_id),
                balance: Money { minor, currency },
            })
            .collect(),
        total: Money {
            minor: total,
            currency,
        },
    })
}

/// A posted document with the journal it is numbered in.
pub(crate) struct StoredDocument {
    pub(crate) view: DocumentView,
    pub(crate) journal_id: JournalId,
}

const DOCUMENT_SELECT: &str = "SELECT document.document_id, document.book_id, \
     document.journal_id, journal.code, COALESCE(document.fiscal_number, document.number), \
     document.document_type, document.date, document.adjustment, document.reversal, document.reverses_document_id, \
     document.narrative, document.origin, document.source_ref, document.decision, \
     document.approved_by, document.approved_at, document.group_ref, \
     document.guardrails_clear, \
     (SELECT reversal.document_id FROM l1_document AS reversal \
      WHERE reversal.reverses_document_id = document.document_id), \
     document.document_date, document.supply_date, document.due_date, \
     document.received_date, document.pin_set_id, document.module_versions, \
     document.reference_date_overrides, document.number_prefix \
     FROM l1_document AS document JOIN l1_journal AS journal USING (journal_id)";

/// The header columns of one row of [`DOCUMENT_SELECT`], as stored.
struct HeaderRow {
    document_id: i64,
    book_id: i64,
    journal_id: i64,
    journal_code: String,
    number: i64,
    document_type: String,
    date: String,
    adjustment: bool,
    reversal: bool,
    reverses_document_id: Option<i64>,
    narrative: String,
    origin: String,
    source_ref: Option<String>,
    decision: String,
    approved_by: i64,
    approved_at: String,
    group_ref: Option<String>,
    guardrails_clear: Option<bool>,
    reversed_by: Option<i64>,
    document_date: Option<String>,
    supply_date: Option<String>,
    due_date: Option<String>,
    received_date: Option<String>,
    pin_set_id: Option<String>,
    module_versions: Option<String>,
    reference_date_overrides: Option<String>,
    number_prefix: Option<String>,
}

impl HeaderRow {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<HeaderRow> {
        Ok(HeaderRow {
            document_id: row.get(0)?,
            book_id: row.get(1)?,
            journal_id: row.get(2)?,
            journal_code: row.get(3)?,
            number: row.get(4)?,
            document_type: row.get(5)?,
            date: row.get(6)?,
            adjustment: row.get(7)?,
            reversal: row.get(8)?,
            reverses_document_id: row.get(9)?,
            narrative: row.get(10)?,
            origin: row.get(11)?,
            source_ref: row.get(12)?,
            decision: row.get(13)?,
            approved_by: row.get(14)?,
            approved_at: row.get(15)?,
            group_ref: row.get(16)?,
            guardrails_clear: row.get(17)?,
            reversed_by: row.get(18)?,
            document_date: row.get(19)?,
            supply_date: row.get(20)?,
            due_date: row.get(21)?,
            received_date: row.get(22)?,
            pin_set_id: row.get(23)?,
            module_versions: row.get(24)?,
            reference_date_overrides: row.get(25)?,
            number_prefix: row.get(26)?,
        })
    }

    /// The document with its lines and postings.
    fn into_stored(self, connection: &Connection) -> Result<StoredDocument, LedgerError> {
        let mut lines = Vec::new();
        let mut statement = connection.prepare(
            "SELECT account_id, amount_minor, narrative FROM l1_line \
             WHERE document_id = ?1 ORDER BY line_index",
        )?;
        let mut rows = statement.query([self.document_id])?;
        while let Some(row) = rows.next()? {
            lines.push(IntentLine {
                account_id: AccountId(row.get(0)?),
                amount_minor: row.get(1)?,
                narrative: row.get(2)?,
                tracking: Vec::new(),
            });
        }
        let mut statement = connection.prepare(
            "SELECT line_index, value_id FROM l1_line_tracking \
             WHERE document_id = ?1 ORDER BY line_index, value_id",
        )?;
        let mut rows = statement.query([self.document_id])?;
        while let Some(row) = rows.next()? {
            let index: usize = usize::try_from(row.get::<_, i64>(0)?)
                .map_err(|_| LedgerError::StorageFailed("line tracking index".to_owned()))?;
            let line = lines.get_mut(index).ok_or_else(|| {
                LedgerError::StorageFailed("line tracking without a line".to_owned())
            })?;
            line.tracking.push(chart::TrackingValueId(row.get(1)?));
        }
        let mut postings = Vec::new();
        let mut statement = connection.prepare(
            "SELECT account_id, amount_minor FROM l1_posting \
             WHERE document_id = ?1 ORDER BY posting_index",
        )?;
        let mut rows = statement.query([self.document_id])?;
        while let Some(row) = rows.next()? {
            postings.push(PostingLine {
                account_id: AccountId(row.get(0)?),
                amount_minor: row.get(1)?,
            });
        }

        let mut tax_components = Vec::new();
        let mut statement = connection.prepare(
            "SELECT line_index, component_id, role, base_minor, tax_minor, rate, \
             rule_version_ids, deferred, obligation_periods FROM l1_tax_component \
             WHERE document_id = ?1 ORDER BY line_index, component_id",
        )?;
        let mut rows = statement.query([self.document_id])?;
        while let Some(row) = rows.next()? {
            let role: String = row.get(2)?;
            let rule_versions: String = row.get(6)?;
            let periods: String = row.get(8)?;
            tax_components.push(LineTaxComponent {
                line_index: row.get(0)?,
                component: TaxComponent {
                    component_id: row.get(1)?,
                    role: TaxRole::from_stored(&role).ok_or_else(|| corrupt("tax role"))?,
                    base_minor: row.get(3)?,
                    tax_minor: row.get(4)?,
                    rate: row.get(5)?,
                    rule_version_ids: serde_json::from_str(&rule_versions)
                        .map_err(|_| corrupt("rule version ids"))?,
                    deferred: row.get(7)?,
                    obligation_periods: serde_json::from_str(&periods)
                        .map_err(|_| corrupt("obligation periods"))?,
                },
            });
        }
        let parse_date = |text: Option<String>, what: &str| -> Result<Option<Date>, LedgerError> {
            text.map(|text| text.parse().map_err(|_| corrupt(what)))
                .transpose()
        };
        let module_versions: Vec<String> = match &self.module_versions {
            Some(text) => serde_json::from_str(text).map_err(|_| corrupt("module versions"))?,
            None => Vec::new(),
        };
        let header = IntentHeader {
            pin_set_id: self.pin_set_id,
            module_versions,
            reference_date_overrides: self.reference_date_overrides,
            document_type: DocumentType::from_stored(&self.document_type)
                .ok_or_else(|| corrupt("document type"))?,
            book_id: BookId(self.book_id),
            dates: DocumentDates {
                date: self.date.parse().map_err(|_| corrupt("date"))?,
                document_date: parse_date(self.document_date, "document date")?,
                supply_date: parse_date(self.supply_date, "supply date")?,
                due_date: parse_date(self.due_date, "due date")?,
                received_date: parse_date(self.received_date, "received date")?,
            },
            adjustment: self.adjustment,
            reversal: self.reversal,
            reverses_document_id: self.reverses_document_id.map(DocumentId),
            narrative: self.narrative,
        };
        let provenance = ProvenanceFacts {
            origin: Origin::from_stored(&self.origin).ok_or_else(|| corrupt("origin"))?,
            source_ref: self.source_ref,
            decision: Decision::from_stored(&self.decision).ok_or_else(|| corrupt("decision"))?,
            approved_by: UserId(self.approved_by),
            approved_at: self
                .approved_at
                .parse()
                .map_err(|_| corrupt("approval time"))?,
            group_ref: self.group_ref,
            guardrails_clear: self.guardrails_clear,
        };
        Ok(StoredDocument {
            view: DocumentView {
                document_id: DocumentId(self.document_id),
                journal_code: self.journal_code,
                number: self.number,
                number_prefix: self.number_prefix,
                intent: DocumentIntent {
                    header,
                    lines,
                    postings,
                    tax_components,
                },
                provenance,
                reversed_by: self.reversed_by.map(DocumentId),
            },
            journal_id: JournalId(self.journal_id),
        })
    }
}

/// One posted document, when it exists.
pub(crate) fn load_document(
    connection: &Connection,
    document_id: DocumentId,
) -> Result<Option<StoredDocument>, LedgerError> {
    connection
        .query_row(
            &format!("{DOCUMENT_SELECT} WHERE document.document_id = ?1"),
            [document_id.0],
            HeaderRow::read,
        )
        .optional()?
        .map(|header| header.into_stored(connection))
        .transpose()
}

/// One posted document of the book by its id, or none. It reads one document, so a reversal
/// costs the same in a book of a hundred thousand documents as in a new one (F3).
pub fn posted_document(
    ledger: &(impl LedgerRead + ?Sized),
    book_id: BookId,
    document_id: DocumentId,
) -> Result<Option<DocumentView>, LedgerError> {
    Ok(load_document(ledger.read_sql(), document_id)?
        .map(|stored| stored.view)
        .filter(|view| view.intent.header.book_id == book_id))
}

/// `l1.posting.list_documents`: the posted documents that match `filter`,
/// with their numbers and reversal links, in journal and number order.
/// Writes nothing.
pub fn list_documents(
    ledger: &(impl LedgerRead + ?Sized),
    filter: &DocumentFilter,
) -> Result<Vec<DocumentView>, LedgerError> {
    let connection = ledger.read_sql();
    let mut statement = connection.prepare(&format!(
        "{DOCUMENT_SELECT} WHERE document.book_id = ?1 \
         AND (?2 IS NULL OR document.document_type = ?2) \
         AND (?3 IS NULL OR journal.code = ?3) \
         AND (?4 IS NULL OR document.date >= ?4) \
         AND (?5 IS NULL OR document.date <= ?5) \
         ORDER BY journal.code, document.number"
    ))?;
    let headers = statement.query_map(
        params![
            filter.book_id.0,
            filter.document_type.map(DocumentType::as_str),
            filter.journal_code,
            filter.range.map(|range| range.start.to_string()),
            filter.range.map(|range| range.end.to_string()),
        ],
        HeaderRow::read,
    )?;
    let mut documents = Vec::new();
    for header in headers {
        documents.push(header?.into_stored(connection)?.view);
    }
    Ok(documents)
}

pub(crate) mod statements;
mod unit;

pub use self::unit::{LayerTag, UnitHandle, with_unit};

pub use self::statements::{
    DrillResult, DrillTarget, DrilledPosting, PostingRef, PresentationSign, Statement,
    StatementCellRef, StatementKind, StatementLine, balance_sheet, drill_down, profit_and_loss,
};

#[cfg(test)]
mod invoice_tests;
#[cfg(test)]
mod opening_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tracking_tests;
#[cfg(test)]
mod unit_tests;
