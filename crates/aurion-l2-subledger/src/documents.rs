//! L2 `documents`: contacts, tax codes, drafts, intents and the manual tax
//! determiner (S04).

mod coding;
mod determiner;
mod invoice;
mod master;
#[cfg(test)]
mod purchase_tests;
mod tax;
mod types;

pub use self::determiner::{
    DeterminerError, LineComponent, LineTaxResult, ManualTaxDeterminer, PeriodCause, PeriodRequest,
    TaxCodeRef, TaxDeterminer, TaxRequest, TaxRequestLine, TaxResult, manual_statutory_period_for,
    manual_statutory_periods, manual_tax_for_document,
};
pub use self::coding::{CodingReceipt, LineCoding, code_statement_line, code_statement_line_in};
pub(crate) use self::invoice::money_text;
pub use self::invoice::{
    BuiltIntent, DocumentDraftInput, DocumentPreview, DraftLine, PreviewLine, build_intent, post,
    post_in, preview_document, reverse, reverse_in, save_draft,
};
pub(crate) use self::master::digest_of;
pub use self::master::{list_contacts, list_tax_codes, save_contact, save_tax_code};
pub use self::tax::{
    FlatRate, LineAmount, LineTax, PriceMode, RoundingLevel, TaxError, tax_for_lines,
};
pub use self::types::{
    ContactInput, ContactState, ContactView, RoundingModeName, TaxCodeInput, TaxCodeState,
    TaxCodeView,
};
