//! L2 subledgers: `documents` and `open_items` (S04).
//!
//! A subledger turns business documents into intents; it never writes
//! postings (D-54). L1 `posting` validates and commits them. L2 names no
//! jurisdiction: tax arrives only through [`documents::TaxDeterminer`], and
//! until a cartridge is pinned that is the built-in
//! [`documents::ManualTaxDeterminer`] over user-defined flat-rate codes (D-20).
#![forbid(unsafe_code)]

pub mod documents;
