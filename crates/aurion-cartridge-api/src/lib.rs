//! The cartridge API: the types and functions a cartridge crate implements
//! and the L3 host calls (S09, 06_CARTRIDGE_CONTRACT.md section 7).
//!
//! The crate does no input or output: no file, no network, no clock, no
//! random source and no float (INV-C09). It depends only on `aurion-money`.
#![forbid(unsafe_code)]
