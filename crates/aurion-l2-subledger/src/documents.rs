//! L2 `documents`: contacts, tax codes, drafts, intents and the manual tax
//! determiner (S04).

mod attachment;
#[cfg(test)]
mod attachment_tests;
mod coding;
#[cfg(test)]
mod credit_note_tests;
mod determiner;
mod fx;
mod invoice;
mod master;
mod opening;
#[cfg(test)]
mod opening_tests;
#[cfg(test)]
mod purchase_tests;
mod tax;
mod types;

pub use self::determiner::{
    DeterminerError, LineComponent, LineTaxResult, ManualTaxDeterminer, PartyFacts, PeriodCause,
    PeriodRequest, ReleaseAccounts, TaxCodeRef, TaxDeterminer, TaxRequest, TaxRequestLine, TaxResult, manual_statutory_period_for,
    manual_statutory_periods, manual_tax_for_document,
};
pub use self::attachment::{
    AttachmentId, AttachmentLink, AttachmentTarget, BlobKey, all_attachments, get_attachment, link_attachment,
    link_attachment_in, list_attachments,
    referenced_blob_keys,
};
pub use self::coding::{CodingReceipt, LineCoding, code_statement_line, code_statement_line_in};
pub use self::invoice::{
    BuiltIntent, DocumentDraftInput, DocumentDraftView, DocumentPreview, DraftLine, OriginalLineRef, PreviewLine,
    ReferenceDateOverrideInput, build_intent, document_contact, line_quantities, list_document_drafts, money_text,
    party_facts, post, post_in, posted_draft, preview_document, quantity_of, reverse, reverse_in, save_draft,
    save_draft_in,
};
pub use self::opening::{
    BalanceSide, BuiltOpening, OpeningBalanceInput, OpeningLineInput, OpeningOpenLine, build_opening, documents_dated_before, has_live_opening,
    opening_totals, post_opening, post_opening_in,
};
pub(crate) use self::master::digest_of;
pub use self::master::{list_contacts, list_tax_codes, save_contact, save_tax_code};
pub use self::tax::{
    FlatRate, LineAmount, LineTax, PriceMode, RoundingLevel, TaxError, tax_for_lines,
};
pub use self::types::{
    ContactInput, ContactState, ContactView, IdentifierState, PartyKind, RoundingModeName,
    TaxCodeInput, TaxCodeState, TaxCodeView,
};
