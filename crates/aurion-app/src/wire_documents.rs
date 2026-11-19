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
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::posting::{DocumentDates, DocumentId, DocumentType, IdempotencyKey};
use aurion_l2_subledger::documents::{
    ContactInput, ContactView, DocumentDraftInput, DocumentPreview, DraftLine, TaxCodeInput,
    TaxCodeView,
};
use aurion_l2_subledger::ids::{ContactId, DraftId, TaxCodeId};
use aurion_l2_subledger::open_items::{OpenItem, OpenItemQuery, OpenItemSide};
use aurion_l4_practice::commands::args::{
    ListContactsArgs, ListOpenItemsArgs, ListTaxCodesArgs, PostDocumentArgs, PreviewDocumentArgs,
    ReverseDocumentArgs, SaveContactArgs, SaveDocumentDraftArgs, SaveTaxCodeArgs,
};
use aurion_money::MoneyText;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::CommandFailure;

fn failure() -> CommandFailure {
    CommandFailure::shape_invalid()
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
}

impl SaveContactRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SaveContactArgs, CommandFailure> {
        Ok(SaveContactArgs {
            contact: ContactInput {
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
}

impl TryFrom<ContactView> for ContactRecord {
    type Error = CommandFailure;

    fn try_from(view: ContactView) -> Result<Self, CommandFailure> {
        Ok(ContactRecord {
            contact_id: view.contact_id.to_string(),
            version: counter(view.version)?,
            name: view.name,
            state: by_name(&view.state)?,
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
    /// Whether the line amounts are net or gross.
    pub price_mode: PriceMode,
    /// The narrative.
    pub narrative: String,
    /// The lines.
    pub lines: Vec<DraftLineRequest>,
}

impl SaveDocumentDraftRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SaveDocumentDraftArgs, CommandFailure> {
        let lines = self
            .lines
            .iter()
            .map(|line| {
                Ok(DraftLine {
                    account_id: parse::<AccountId>(&line.account_id)?,
                    description: line.description.clone(),
                    amount: MoneyText {
                        text: line.amount.clone(),
                        currency: DEVELOPMENT_CURRENCY.to_owned(),
                    },
                    tax_code_id: line
                        .tax_code_id
                        .as_deref()
                        .filter(|id| !id.is_empty())
                        .map(parse::<TaxCodeId>)
                        .transpose()?,
                })
            })
            .collect::<Result<Vec<_>, CommandFailure>>()?;
        Ok(SaveDocumentDraftArgs {
            draft: DocumentDraftInput {
                draft_id: self.draft_id.as_deref().map(parse::<DraftId>).transpose()?,
                document_type: match self.document_type {
                    DocumentKind::SalesInvoice => DocumentType::SalesInvoice,
                    DocumentKind::PurchaseBill => DocumentType::PurchaseBill,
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
                    })
                })
                .collect::<Result<Vec<_>, CommandFailure>>()?,
            net_total: preview.net_total.text,
            tax_total: preview.tax_total.text,
            gross_total: preview.gross_total.text,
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
}

impl ListOpenItemsRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ListOpenItemsArgs, CommandFailure> {
        Ok(ListOpenItemsArgs {
            query: OpenItemQuery {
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
    /// The invoice.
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
    /// What the invoice debited to the AR control account.
    pub original: String,
    /// What is still open.
    pub open: String,
}

impl TryFrom<OpenItem> for OpenItemRecord {
    type Error = CommandFailure;

    fn try_from(item: OpenItem) -> Result<Self, CommandFailure> {
        Ok(OpenItemRecord {
            document_id: item.document_id.to_string(),
            journal_code: item.journal_code,
            number: counter(item.number)?,
            contact_id: item.contact_id.to_string(),
            date: item.date.to_string(),
            due_date: item.due_date.map(|date| date.to_string()),
            original: item.original.text,
            open: item.open.text,
        })
    }
}
