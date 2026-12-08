//! `cache/cache.db`: the rebuildable tables of L6 (`l6_ratio_cache`, `l6_activity_cache`). Each
//! entry is the report of one request, keyed by its period, kept as JSON.

use aurion_l0_platform::vault_container::VaultKeep;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// What a rebuild did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CacheStats {
    /// Ratio reports kept after the rebuild.
    pub ratio_entries: u32,
    /// Activity reports kept after the rebuild.
    pub activity_entries: u32,
}

/// Why the cache could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheError {
    /// The session works on no vault, or the file cannot be written.
    CacheUnwritable,
}

impl CacheError {
    /// The error name.
    #[must_use]
    pub fn code(&self) -> &'static str {
        "CacheUnwritable"
    }
}

const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS l6_ratio_cache (\
    period_from TEXT NOT NULL, period_to TEXT NOT NULL, report TEXT NOT NULL, \
    PRIMARY KEY (period_from, period_to)) STRICT;\
CREATE TABLE IF NOT EXISTS l6_activity_cache (\
    period_from TEXT NOT NULL, period_to TEXT NOT NULL, report TEXT NOT NULL, \
    PRIMARY KEY (period_from, period_to)) STRICT;";

/// Opens the cache. A file that will not open (damaged, or keyed by another vault) is deleted and
/// made again: the cache is never a source of truth.
fn open(keep: &VaultKeep) -> Result<Connection, CacheError> {
    let attempt = |keep: &VaultKeep| -> Result<Connection, CacheError> {
        let connection = keep.open_cache().map_err(|_| CacheError::CacheUnwritable)?;
        connection
            .execute_batch(SCHEMA)
            .map_err(|_| CacheError::CacheUnwritable)?;
        Ok(connection)
    };
    attempt(keep).or_else(|_| {
        let _ = std::fs::remove_file(keep.cache_file());
        attempt(keep)
    })
}

/// Keeps `report` for the period.
///
/// # Errors
/// `CacheUnwritable`.
pub fn store(
    keep: &VaultKeep,
    table: Table,
    from: &str,
    to: &str,
    report: &str,
) -> Result<(), CacheError> {
    let connection = open(keep)?;
    connection
        .execute(
            &format!(
                "INSERT OR REPLACE INTO {} (period_from, period_to, report) VALUES (?1, ?2, ?3)",
                table.name()
            ),
            params![from, to, report],
        )
        .map_err(|_| CacheError::CacheUnwritable)?;
    Ok(())
}

/// The two cache tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// Ratio reports.
    Ratios,
    /// Activity reports.
    Activity,
}

impl Table {
    fn name(self) -> &'static str {
        match self {
            Table::Ratios => "l6_ratio_cache",
            Table::Activity => "l6_activity_cache",
        }
    }
}

/// The periods the cache holds for `table`.
///
/// # Errors
/// `CacheUnwritable`.
pub fn periods(keep: &VaultKeep, table: Table) -> Result<Vec<(String, String)>, CacheError> {
    let connection = open(keep)?;
    let mut statement = connection
        .prepare(&format!(
            "SELECT period_from, period_to FROM {} ORDER BY period_from, period_to",
            table.name()
        ))
        .map_err(|_| CacheError::CacheUnwritable)?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| CacheError::CacheUnwritable)?;
    rows.collect::<Result<_, _>>()
        .map_err(|_| CacheError::CacheUnwritable)
}

/// Empties both tables.
///
/// # Errors
/// `CacheUnwritable`.
pub fn clear(keep: &VaultKeep) -> Result<(), CacheError> {
    let connection = open(keep)?;
    connection
        .execute_batch("DELETE FROM l6_ratio_cache; DELETE FROM l6_activity_cache;")
        .map_err(|_| CacheError::CacheUnwritable)
}

/// How many entries each table holds.
///
/// # Errors
/// `CacheUnwritable`.
pub fn counts(keep: &VaultKeep) -> Result<CacheStats, CacheError> {
    let connection = open(keep)?;
    let count = |table: Table| -> Result<u32, CacheError> {
        connection
            .query_row(
                &format!("SELECT COUNT(*) FROM {}", table.name()),
                [],
                |row| row.get(0),
            )
            .map_err(|_| CacheError::CacheUnwritable)
    };
    Ok(CacheStats {
        ratio_entries: count(Table::Ratios)?,
        activity_entries: count(Table::Activity)?,
    })
}
