//! L5 review: `close` (S14). The month-end checklist, computed from stored data only, and the
//! close of a month. This crate holds nothing but `close`: no proposal, matcher or model code
//! (`cargo xtask check-layers` fails on any other module).
#![forbid(unsafe_code)]

pub mod close;
