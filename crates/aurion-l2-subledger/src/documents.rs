//! L2 `documents`: contacts, tax codes, drafts and intents. S04 build step 1
//! holds the tax determination core; the rest follows in later steps.

mod tax;

pub use self::tax::{
    FlatRate, LineAmount, LineTax, PriceMode, RoundingLevel, TaxError, tax_for_lines,
};
