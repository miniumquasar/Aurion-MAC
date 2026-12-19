//! L6 read models (S40): ratios in plain language over the neutral analysis classes, and activity
//! statistics. Every figure comes from an L1 statement query; nothing here writes `ledger.db`. The
//! only writes are the rebuildable tables of `cache/cache.db`, which is keyed like the vault and
//! never backed up. Deleting it changes no posting and no value (INV-V05, INV-R10).
#![forbid(unsafe_code)]

pub mod activity;
pub mod benchmarks;
pub mod bridges;
pub mod cache;
pub mod cash_flow;
pub mod charts;
pub mod command_centre;
pub mod commands;
pub mod compare;
pub mod earnings_quality;
pub mod mergers;
pub mod pricing;
pub mod ratios;
pub mod search;
pub mod spend;
pub mod treasury;
pub mod unit_economics;
pub mod valuation;

pub use self::commands::{register, register_charts};
