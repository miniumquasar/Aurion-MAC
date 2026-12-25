//! The wire forms of the S04 commands: contacts, tax codes, document drafts,
//! the preview, and open items.
//!
//! Every id, date and amount is text, and every figure the UI shows is
//! written by the kernel, so the UI does no arithmetic on money (INV-A04). A
//! draft line carries its amount as a string; this module adds the book's
//! currency when it builds the kernel's `MoneyText`, as the S01 journal
//! lines do. The enums here have the same snake_case names as the kernel's
//! and are converted by name.

use aurion_cli::compose::DEVELOPMENT_CURRENCY;
use aurion_l1_ledger::Date;
use aurion_l1_ledger::chart::{AccountId, TrackingValueId};
use aurion_l1_ledger::posting::{DocumentDates, DocumentId, DocumentType, IdempotencyKey};
use aurion_l2_subledger::documents::{
    ContactInput, ContactView, DocumentDraftInput, DocumentPreview, DraftLine, IdentifierState,
    OriginalLineRef, PartyKind, ReferenceDateOverrideInput, TaxCodeInput, TaxCodeView,
};
use aurion_l2_subledger::ids::{AllocationId, ContactId, DraftId, TaxCodeId};
use aurion_l2_subledger::open_items::{
    AgedList, AllocationInput, AllocationReceipt, OpenItem, OpenItemQuery, OpenItemSide,
};
use aurion_l4_practice::commands::args::{
    AgedListArgs, AllocateArgs, ListContactsArgs, ListOpenItemsArgs, ListTaxCodesArgs,
    PostDocumentArgs, PreviewDocumentArgs, ReverseDocumentArgs, SaveContactArgs,
    SaveDocumentDraftArgs, SaveTaxCodeArgs, UnallocateArgs,
};
use aurion_money::MoneyText;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::CommandFailure;

fn failure() -> CommandFailure {
    CommandFailure::shape_invalid()
}

/// A document's currency as the UI sent it, upper case; the base currency when absent or empty.
fn currency_or_base(currency: Option<&str>) -> String {
    match currency.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => text.to_ascii_uppercase(),
        None => DEVELOPMENT_CURRENCY.to_owned(),
    }
}

fn parse<T: std::str::FromStr>(text: &str) -> Result<T, CommandFailure> {
    text.parse().map_err(|_| failure())
}

/// A wire enum read by name as the kernel's enum of the same snake_case names.
fn by_name<A: Serialize, B: for<'de> Deserialize<'de>>(value: &A) -> Result<B, CommandFailure> {
    let json = serde_json::to_value(value).map_err(|_| failure())?;
    serde_json::from_value(json).map_err(|_| failure())
}

fn counter(value: i64) -> Result<u32, CommandFailure> {
    u32::try_from(value).map_err(|_| failure())
}

fn optional_date(text: &Option<String>) -> Result<Option<Date>, CommandFailure> {
    text.as_deref()
        .filter(|text| !text.is_empty())
        .map(parse::<Date>)
        .transpose()
}

/// A contact's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ContactState {
    /// May be named on a new document.
    Active,
    /// Kept for the documents that name it.
    Archived,
}

/// A tax code's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TaxCodeState {
    /// May be named on a new document.
    Active,
    /// Refused on a new document.
    Retired,
}

/// How a tax code rounds. The form has no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RoundingMode {
    /// Nearest; a midpoint goes away from zero.
    HalfUp,
    /// Nearest; a midpoint goes to the even neighbour.
    HalfEven,
    /// Toward zero.
    Down,
    /// Away from zero.
    Up,
    /// Toward negative infinity.
    Floor,
    /// Toward positive infinity.
    Ceiling,
}

/// Where a tax code rounds. The form has no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RoundingLevel {
    /// Each line is rounded.
    Line,
    /// The document's tax per code is rounded and then split over its lines.
    Document,
}

/// Whether a draft's line amounts are net or gross.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PriceMode {
    /// Amounts are net of tax.
    Exclusive,
    /// Amounts include tax.
    Inclusive,
}

/// The document types a draft can be. A purchase bill enters at S05.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DocumentKind {
    /// A sales invoice: posts to the AR control account.
    SalesInvoice,
    /// A supplier bill: posts to the AP control account.
    PurchaseBill,
    /// Money received from a customer: debits a bank account, credits AR.
    CustomerReceipt,
    /// Money paid to a supplier: debits AP, credits a bank account.
    SupplierPayment,
    /// A spend typed against a bank account, with tax.
    BankSpend,
    /// A receipt typed against a bank account, with tax.
    BankReceive,
    /// A transfer between two bank accounts.
    BankTransfer,
    /// A sales credit note: reduces what a customer owes (S10).
    SalesCreditNote,
    /// A purchase credit note: reduces what is owed to a supplier (S10).
    PurchaseCreditNote,
}

/// Which side the open items are read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum OpenItemSideKind {
    /// Amounts customers owe.
    Receivable,
    /// Amounts owed to suppliers.
    Payable,
}

/// The arguments of `save_contact`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveContactRequest {
    /// The contact to change; absent to create one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub contact_id: Option<String>,
    /// The name.
    pub name: String,
    /// The state.
    pub state: ContactState,
    /// The country as typed (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub country: Option<String>,
    /// The tax identifier as typed (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tax_identifier: Option<String>,
    /// `unchecked`, `syntax_valid` or `validated:YYYY-MM-DD` (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tax_identifier_state: Option<String>,
    /// `business` or `consumer` (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub party_kind: Option<String>,
}

impl SaveContactRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SaveContactArgs, CommandFailure> {
        Ok(SaveContactArgs {
            contact: ContactInput {
                country: self.country.clone(),
                tax_identifier: self.tax_identifier.clone(),
                tax_identifier_state: match self.tax_identifier_state.as_deref() {
                    None | Some("") | Some("unchecked") => IdentifierState::Unchecked,
                    Some("syntax_valid") => IdentifierState::SyntaxValid,
                    Some(text) => match text.strip_prefix("validated:") {
                        Some(on) if on.parse::<Date>().is_ok() => IdentifierState::Validated {
                            on: on.to_owned(),
                        },
                        _ => return Err(failure()),
                    },
                },
                party_kind: match self.party_kind.as_deref() {
                    None | Some("") | Some("business") => PartyKind::Business,
                    Some("consumer") => PartyKind::Consumer,
                    _ => return Err(failure()),
                },
                contact_id: self
                    .contact_id
                    .as_deref()
                    .map(parse::<ContactId>)
                    .transpose()?,
                name: self.name,
                state: by_name(&self.state)?,
            },
        })
    }
}

/// The arguments of `list_contacts`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListContactsRequest {}

impl ListContactsRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> ListContactsArgs {
        ListContactsArgs {}
    }
}

/// A contact as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ContactRecord {
    /// The contact.
    pub contact_id: String,
    /// The version number.
    pub version: u32,
    /// The name.
    pub name: String,
    /// The state.
    pub state: ContactState,
    /// The country (S10).
    pub country: Option<String>,
    /// The tax identifier (S10).
    pub tax_identifier: Option<String>,
    /// `unchecked`, `syntax_valid` or `validated:YYYY-MM-DD` (S10).
    pub tax_identifier_state: String,
    /// `business` or `consumer` (S10).
    pub party_kind: String,
}

impl TryFrom<ContactView> for ContactRecord {
    type Error = CommandFailure;

    fn try_from(view: ContactView) -> Result<Self, CommandFailure> {
        Ok(ContactRecord {
            contact_id: view.contact_id.to_string(),
            version: counter(view.version)?,
            name: view.name,
            state: by_name(&view.state)?,
            country: view.country,
            tax_identifier: view.tax_identifier,
            tax_identifier_state: match &view.tax_identifier_state {
                IdentifierState::Unchecked => "unchecked".to_owned(),
                IdentifierState::SyntaxValid => "syntax_valid".to_owned(),
                IdentifierState::Validated { on } => format!("validated:{on}"),
            },
            party_kind: match view.party_kind {
                PartyKind::Business => "business".to_owned(),
                PartyKind::Consumer => "consumer".to_owned(),
            },
        })
    }
}

/// The arguments of `save_tax_code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveTaxCodeRequest {
    /// The code to change; absent to create one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tax_code_id: Option<String>,
    /// The name.
    pub name: String,
    /// The rate as decimal text: 0.20 is twenty percent.
    pub rate: String,
    /// The output tax account.
    pub output_account: String,
    /// The input tax account.
    pub input_account: String,
    /// The recoverable share in percent.
    pub recoverable_percent: String,
    /// The rounding mode.
    pub rounding_mode: RoundingMode,
    /// The rounding level.
    pub rounding_level: RoundingLevel,
    /// The state.
    pub state: TaxCodeState,
}

impl SaveTaxCodeRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SaveTaxCodeArgs, CommandFailure> {
        Ok(SaveTaxCodeArgs {
            tax_code: TaxCodeInput {
                cartridge_code: None,
                tax_code_id: self
                    .tax_code_id
                    .as_deref()
                    .map(parse::<TaxCodeId>)
                    .transpose()?,
                name: self.name,
                rate: self.rate,
                output_account: parse::<AccountId>(&self.output_account)?,
                input_account: parse::<AccountId>(&self.input_account)?,
                recoverable_percent: self.recoverable_percent,
                rounding_mode: by_name(&self.rounding_mode)?,
                rounding_level: by_name(&self.rounding_level)?,
                state: by_name(&self.state)?,
            },
        })
    }
}

/// The arguments of `list_tax_codes`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListTaxCodesRequest {}

impl ListTaxCodesRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> ListTaxCodesArgs {
        ListTaxCodesArgs {}
    }
}

/// A tax code as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaxCodeRecord {
    /// The code.
    pub tax_code_id: String,
    /// The version number.
    pub version: u32,
    /// The name.
    pub name: String,
    /// The rate as decimal text.
    pub rate: String,
    /// The output tax account.
    pub output_account: String,
    /// The input tax account.
    pub input_account: String,
    /// The recoverable share in percent.
    pub recoverable_percent: String,
    /// The rounding mode.
    pub rounding_mode: RoundingMode,
    /// The rounding level.
    pub rounding_level: RoundingLevel,
    /// The state.
    pub state: TaxCodeState,
    /// The cartridge's own code this code stands for (S10).
    pub cartridge_code: Option<String>,
}

impl TryFrom<TaxCodeView> for TaxCodeRecord {
    type Error = CommandFailure;

    fn try_from(view: TaxCodeView) -> Result<Self, CommandFailure> {
        Ok(TaxCodeRecord {
            tax_code_id: view.tax_code_id.to_string(),
            version: counter(view.version)?,
            name: view.name,
            rate: view.rate,
            output_account: view.output_account.to_string(),
            input_account: view.input_account.to_string(),
            recoverable_percent: view.recoverable_percent,
            rounding_mode: by_name(&view.rounding_mode)?,
            rounding_level: by_name(&view.rounding_level)?,
            state: by_name(&view.state)?,
            cartridge_code: view.cartridge_code,
        })
    }
}

/// One line of a document draft as it is typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DraftLineRequest {
    /// The account the line credits.
    pub account_id: String,
    /// The line's description.
    pub description: String,
    /// The amount as text: net for an exclusive draft, gross for an inclusive one.
    pub amount: String,
    /// The line's tax code; absent when the line has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tax_code_id: Option<String>,
    /// A human's override of the tax reference date, `YYYY-MM-DD` (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_date_override: Option<String>,
    /// Why the date is overridden; required with an override (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_date_reason: Option<String>,
    /// For a credit note, the posted document whose line this reduces (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub original_document_id: Option<String>,
    /// For a credit note, the line of that document, from 0 (S10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub original_line_index: Option<String>,
    /// The tracking values on the line, at most one per category (S12).
    #[serde(default)]
    pub tracking: Vec<String>,
    /// The quantity sold, as typed; absent or blank when the line has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub quantity: Option<String>,
}

/// The arguments of `save_document_draft`: a sales invoice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveDocumentDraftRequest {
    /// The draft to change; absent to create one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub draft_id: Option<String>,
    /// The document type.
    pub document_type: DocumentKind,
    /// The contact (customer or supplier); a document without one is refused at preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub contact_id: Option<String>,
    /// The accounting date.
    pub date: String,
    /// The date printed on the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub document_date: Option<String>,
    /// The delivery or performance date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub supply_date: Option<String>,
    /// The payment due date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub due_date: Option<String>,
    /// The day a purchase document was held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub received_date: Option<String>,
    /// The bank account of a receipt, payment, bank spend or bank receipt; the
    /// source of a bank transfer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bank_account: Option<String>,
    /// The destination bank account of a bank transfer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub to_bank_account: Option<String>,
    /// Whether the line amounts are net or gross.
    pub price_mode: PriceMode,
    /// The narrative.
    pub narrative: String,
    /// The supplier's own reference for a bill (AC17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub supplier_reference: Option<String>,
    /// The lines.
    pub lines: Vec<DraftLineRequest>,
    /// The document currency (ISO 4217); absent for the book's base currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub currency: Option<String>,
}

impl SaveDocumentDraftRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SaveDocumentDraftArgs, CommandFailure> {
        let lines = self
            .lines
            .iter()
            .map(|line| {
                Ok(DraftLine {
                    reference_date_override: match line
                        .reference_date_override
                        .as_deref()
                        .filter(|text| !text.is_empty())
                    {
                        Some(text) => Some(ReferenceDateOverrideInput {
                            date: parse(text)?,
                            reason: line.reference_date_reason.clone().unwrap_or_default(),
                        }),
                        None => None,
                    },
                    original_line: match (
                        line.original_document_id.as_deref().filter(|id| !id.is_empty()),
                        line.original_line_index.as_deref().filter(|text| !text.is_empty()),
                    ) {
                        (Some(id), Some(index)) => Some(OriginalLineRef {
                            document_id: parse::<DocumentId>(id)?,
                            line_index: index.trim().parse().map_err(|_| failure())?,
                        }),
                        _ => None,
                    },
                    account_id: parse::<AccountId>(&line.account_id)?,
                    description: line.description.clone(),
                    amount: MoneyText {
                        text: line.amount.clone(),
                        currency: currency_or_base(self.currency.as_deref()),
                    },
                    tax_code_id: line
                        .tax_code_id
                        .as_deref()
                        .filter(|id| !id.is_empty())
                        .map(parse::<TaxCodeId>)
                        .transpose()?,
                    tracking: line
                        .tracking
                        .iter()
                        .map(|id| parse::<TrackingValueId>(id))
                        .collect::<Result<Vec<_>, CommandFailure>>()?,
                    quantity: line
                        .quantity
                        .as_deref()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned),
                })
            })
            .collect::<Result<Vec<_>, CommandFailure>>()?;
        Ok(SaveDocumentDraftArgs {
            draft: DocumentDraftInput {
                supplier_reference: self
                    .supplier_reference
                    .as_deref()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned),
                bank_account: self
                    .bank_account
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(parse::<AccountId>)
                    .transpose()?,
                to_bank_account: self
                    .to_bank_account
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(parse::<AccountId>)
                    .transpose()?,
                draft_id: self.draft_id.as_deref().map(parse::<DraftId>).transpose()?,
                document_type: match self.document_type {
                    DocumentKind::SalesInvoice => DocumentType::SalesInvoice,
                    DocumentKind::PurchaseBill => DocumentType::PurchaseBill,
                    DocumentKind::CustomerReceipt => DocumentType::CustomerReceipt,
                    DocumentKind::SupplierPayment => DocumentType::SupplierPayment,
                    DocumentKind::BankSpend => DocumentType::BankSpend,
                    DocumentKind::BankReceive => DocumentType::BankReceive,
                    DocumentKind::BankTransfer => DocumentType::BankTransfer,
                    DocumentKind::SalesCreditNote => DocumentType::SalesCreditNote,
                    DocumentKind::PurchaseCreditNote => DocumentType::PurchaseCreditNote,
                },
                contact_id: self
                    .contact_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(parse::<ContactId>)
                    .transpose()?,
                dates: DocumentDates {
                    date: parse(&self.date)?,
                    document_date: optional_date(&self.document_date)?,
                    supply_date: optional_date(&self.supply_date)?,
                    due_date: optional_date(&self.due_date)?,
                    received_date: optional_date(&self.received_date)?,
                },
                price_mode: by_name(&self.price_mode)?,
                narrative: self.narrative,
                lines,
            },
        })
    }
}

/// The arguments of `preview_document`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PreviewDocumentRequest {
    /// The draft to preview.
    pub draft_id: String,
}

impl PreviewDocumentRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<PreviewDocumentArgs, CommandFailure> {
        Ok(PreviewDocumentArgs {
            draft_id: parse(&self.draft_id)?,
        })
    }
}

/// The tax of one line of a preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PreviewLineRecord {
    /// The index of the line.
    pub line_index: u32,
    /// Net of tax.
    pub net: String,
    /// The tax.
    pub tax: String,
    /// Net plus tax.
    pub gross: String,
    /// The tax reference date applied, when a cartridge computed one (S10).
    pub reference_date: Option<String>,
    /// The computed date a human's override replaced (S10).
    pub computed_date: Option<String>,
}

/// What the kernel computed for a draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PreviewRecord {
    /// The draft.
    pub draft_id: String,
    /// Tax per line.
    pub lines: Vec<PreviewLineRecord>,
    /// The net total.
    pub net_total: String,
    /// The tax total.
    pub tax_total: String,
    /// The gross total.
    pub gross_total: String,
    /// Warnings that never block, such as a possible duplicate bill (AC17).
    pub warnings: Vec<String>,
}

impl TryFrom<DocumentPreview> for PreviewRecord {
    type Error = CommandFailure;

    fn try_from(preview: DocumentPreview) -> Result<Self, CommandFailure> {
        Ok(PreviewRecord {
            draft_id: preview.draft_id.to_string(),
            lines: preview
                .lines
                .into_iter()
                .map(|line| {
                    Ok(PreviewLineRecord {
                        line_index: counter(line.line_index)?,
                        net: line.net.text,
                        tax: line.tax.text,
                        gross: line.gross.text,
                        reference_date: line.reference_date,
                        computed_date: line.computed_date,
                    })
                })
                .collect::<Result<Vec<_>, CommandFailure>>()?,
            net_total: preview.net_total.text,
            tax_total: preview.tax_total.text,
            gross_total: preview.gross_total.text,
            warnings: preview.warnings,
        })
    }
}

/// The arguments of `post_document`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PostDocumentRequest {
    /// The draft to post.
    pub draft_id: String,
    /// The key the UI made for this entry form.
    pub idempotency_key: String,
}

impl PostDocumentRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<PostDocumentArgs, CommandFailure> {
        Ok(PostDocumentArgs {
            draft_id: parse(&self.draft_id)?,
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| failure())?,
        })
    }
}

/// The arguments of `reverse_document`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReverseDocumentRequest {
    /// The posted document to reverse.
    pub document_id: String,
    /// The reversal's date; the original's date when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub date: Option<String>,
    /// The key the UI made for this call.
    pub idempotency_key: String,
}

impl ReverseDocumentRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ReverseDocumentArgs, CommandFailure> {
        Ok(ReverseDocumentArgs {
            document_id: parse::<DocumentId>(&self.document_id)?,
            date: optional_date(&self.date)?,
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| failure())?,
        })
    }
}

/// The arguments of `list_open_items`: the receivables, of one contact or of all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListOpenItemsRequest {
    /// The side; receivables when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub side: Option<OpenItemSideKind>,
    /// Only the items of this contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub contact_id: Option<String>,
    /// The date the items are as at; today's books when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub as_of: Option<String>,
}

impl ListOpenItemsRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ListOpenItemsArgs, CommandFailure> {
        Ok(ListOpenItemsArgs {
            query: OpenItemQuery {
                as_of: optional_date(&self.as_of)?,
                side: match self.side {
                    Some(OpenItemSideKind::Payable) => OpenItemSide::Payable,
                    _ => OpenItemSide::Receivable,
                },
                contact_id: self
                    .contact_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(parse::<ContactId>)
                    .transpose()?,
            },
        })
    }
}

/// One open receivable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OpenItemRecord {
    /// The document.
    pub document_id: String,
    /// Its type.
    pub document_type: DocumentKind,
    /// The journal it is numbered in.
    pub journal_code: String,
    /// Its number.
    pub number: u32,
    /// The contact.
    pub contact_id: String,
    /// The accounting date.
    pub date: String,
    /// The due date, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub due_date: Option<String>,
    /// What the invoice debited to the AR control account.
    pub original: String,
    /// What is still open.
    pub open: String,
    /// The currency of `original` and `open`: the document's currency.
    pub currency: String,
}

impl TryFrom<OpenItem> for OpenItemRecord {
    type Error = CommandFailure;

    fn try_from(item: OpenItem) -> Result<Self, CommandFailure> {
        Ok(OpenItemRecord {
            document_id: item.document_id.to_string(),
            document_type: by_name(&item.document_type)?,
            journal_code: item.journal_code,
            number: counter(item.number)?,
            contact_id: item.contact_id.to_string(),
            date: item.date.to_string(),
            due_date: item.due_date.map(|date| date.to_string()),
            original: item.original.text,
            currency: item.open.currency,
            open: item.open.text,
        })
    }
}

/// The arguments of `allocate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AllocateRequest {
    /// The receipt or payment.
    pub from: String,
    /// The invoice or bill.
    pub to: String,
    /// The amount as text.
    pub amount: String,
    /// The date of the allocation.
    pub date: String,
    /// The key the UI made for this call.
    pub idempotency_key: String,
    /// The currency of both documents; absent for the book's base currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub currency: Option<String>,
}

impl AllocateRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<AllocateArgs, CommandFailure> {
        Ok(AllocateArgs {
            allocation: AllocationInput {
                from_line: None,
                to_line: None,
                from: parse::<DocumentId>(&self.from)?,
                to: parse::<DocumentId>(&self.to)?,
                amount: MoneyText {
                    text: self.amount,
                    currency: currency_or_base(self.currency.as_deref()),
                },
                date: parse(&self.date)?,
            },
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| failure())?,
        })
    }
}

/// The arguments of `unallocate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct UnallocateRequest {
    /// The allocation to cancel.
    pub allocation_id: String,
    /// The key the UI made for this call.
    pub idempotency_key: String,
}

impl UnallocateRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<UnallocateArgs, CommandFailure> {
        Ok(UnallocateArgs {
            allocation_id: parse::<AllocationId>(&self.allocation_id)?,
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| failure())?,
        })
    }
}

/// What an allocation or un-allocation returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AllocationReceiptRecord {
    /// The row that was written.
    pub allocation_id: String,
    /// The sequence number of its audit row.
    pub audit_seq: u32,
}

impl TryFrom<AllocationReceipt> for AllocationReceiptRecord {
    type Error = CommandFailure;

    fn try_from(receipt: AllocationReceipt) -> Result<Self, CommandFailure> {
        Ok(AllocationReceiptRecord {
            allocation_id: receipt.allocation_id.to_string(),
            audit_seq: counter(receipt.audit_seq)?,
        })
    }
}

/// The arguments of `aged_list`. The buckets are the vault setting `aged_buckets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AgedListRequest {
    /// The side.
    pub side: OpenItemSideKind,
    /// The date the list is as at.
    pub as_of: String,
    /// Only the items of this contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub contact_id: Option<String>,
}

impl AgedListRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<AgedListArgs, CommandFailure> {
        Ok(AgedListArgs {
            side: match self.side {
                OpenItemSideKind::Payable => OpenItemSide::Payable,
                OpenItemSideKind::Receivable => OpenItemSide::Receivable,
            },
            as_of: parse(&self.as_of)?,
            contact_id: self
                .contact_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(parse::<ContactId>)
                .transpose()?,
        })
    }
}

/// One item of an aged list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AgedItemRecord {
    /// The document, to drill to.
    pub document_id: String,
    /// The journal it is numbered in.
    pub journal_code: String,
    /// Its number.
    pub number: u32,
    /// The contact.
    pub contact_id: String,
    /// The accounting date.
    pub date: String,
    /// The due date, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub due_date: Option<String>,
    /// What is open on it; negative for an unallocated receipt or payment.
    pub open: String,
    /// The index of its bucket.
    pub bucket: u32,
}

/// One contact's row of an aged list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AgedRowRecord {
    /// The contact.
    pub contact_id: String,
    /// The amount in each bucket.
    pub buckets: Vec<String>,
    /// The sum of the buckets.
    pub total: String,
}

/// An aged list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AgedListRecord {
    /// The side.
    pub side: OpenItemSideKind,
    /// The date it is as at.
    pub as_of: String,
    /// The label of each bucket.
    pub bucket_labels: Vec<String>,
    /// One row per contact.
    pub rows: Vec<AgedRowRecord>,
    /// The items, to drill to documents.
    pub items: Vec<AgedItemRecord>,
    /// The amount in each bucket over every row.
    pub bucket_totals: Vec<String>,
    /// The sum of every bucket.
    pub total: String,
    /// The balance of the control account as at the date.
    pub control_total: String,
}

impl TryFrom<AgedList> for AgedListRecord {
    type Error = CommandFailure;

    fn try_from(list: AgedList) -> Result<Self, CommandFailure> {
        Ok(AgedListRecord {
            side: by_name(&list.side)?,
            as_of: list.as_of.to_string(),
            bucket_labels: list.bucket_labels,
            rows: list
                .rows
                .into_iter()
                .map(|row| AgedRowRecord {
                    contact_id: row.contact_id.to_string(),
                    buckets: row.buckets.into_iter().map(|b| b.text).collect(),
                    total: row.total.text,
                })
                .collect(),
            items: list
                .items
                .into_iter()
                .map(|item| {
                    Ok(AgedItemRecord {
                        document_id: item.document_id.to_string(),
                        journal_code: item.journal_code,
                        number: counter(item.number)?,
                        contact_id: item.contact_id.to_string(),
                        date: item.date.to_string(),
                        due_date: item.due_date.map(|date| date.to_string()),
                        open: item.open.text,
                        bucket: item.bucket,
                    })
                })
                .collect::<Result<Vec<_>, CommandFailure>>()?,
            bucket_totals: list.bucket_totals.into_iter().map(|b| b.text).collect(),
            total: list.total.text,
            control_total: list.control_total.text,
        })
    }
}
