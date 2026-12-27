//! The headless gate runner: the invariant registry, the binding table and
//! the selfcheck runner, the composition root of the development ledger,
//! the S01 ledger checks and the scripts. `aurion-app` links this library,
//! so the app and `aurion-cli selfcheck` report the same table from the
//! same code. The `selfcheck` types are `l4.commands` types (D-144).
#![forbid(unsafe_code)]

pub mod bank_checks;
pub mod cli;
pub mod compose;
pub mod harness;
#[cfg(feature = "test-fixtures")]
pub mod ledger_checks;
#[cfg(feature = "test-fixtures")]
pub mod pack_checks;
pub mod release_checks;
#[cfg(feature = "test-fixtures")]
pub mod pack_tool;
pub mod paths;
#[cfg(feature = "test-fixtures")]
pub mod period_checks;
#[cfg(feature = "test-fixtures")]
pub mod s11_checks;
#[cfg(feature = "test-fixtures")]
pub mod uk_quarter_checks;
#[cfg(feature = "test-fixtures")]
pub mod engagement_checks;
#[cfg(feature = "test-fixtures")]
pub mod registers_checks;
#[cfg(feature = "test-fixtures")]
pub mod numbers_checks;
#[cfg(feature = "test-fixtures")]
pub mod perf;
#[cfg(feature = "test-fixtures")]
pub mod checklist_checks;
#[cfg(feature = "test-fixtures")]
pub mod s12_checks;
#[cfg(feature = "test-fixtures")]
pub mod s14_checks;
#[cfg(feature = "test-fixtures")]
pub mod s36_checks;
#[cfg(feature = "test-fixtures")]
pub mod s37_checks;
#[cfg(feature = "test-fixtures")]
pub mod s38_checks;
#[cfg(feature = "test-fixtures")]
pub mod s39_checks;
#[cfg(feature = "test-fixtures")]
pub mod s40_checks;
#[cfg(feature = "test-fixtures")]
pub mod s41_checks;
#[cfg(feature = "test-fixtures")]
pub mod stub_model;
pub mod uk_checks;
#[cfg(feature = "test-fixtures")]
pub mod ae_checks;
#[cfg(feature = "test-fixtures")]
pub mod de_checks;
#[cfg(feature = "test-fixtures")]
pub mod de_doc_checks;
#[cfg(feature = "test-fixtures")]
pub mod fr_checks;
#[cfg(feature = "test-fixtures")]
pub mod fr_doc_checks;
#[cfg(feature = "test-fixtures")]
pub mod x_checks;
pub mod registry;
#[cfg(feature = "test-fixtures")]
pub mod sales_checks;
pub mod script;
pub mod selfcheck;
pub mod test_data;
pub mod trail_tool;
#[cfg(feature = "test-fixtures")]
pub mod vault_checks;
#[cfg(feature = "test-fixtures")]
pub mod vault_child;
