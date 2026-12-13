//! Benchmarks (v1): a peer data set a person types from its licence: for some of the ratios of
//! L6 `ratios`, the lower quartile, the median and the upper quartile of the peers, with the
//! source, the licence and the year the figures describe. They are held beside the books:
//! nothing here posts, drafts or approves. A save adds a version; no version is edited. The
//! comparison with the book's ratios is L6's.

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::capital::two_places;
use super::forecast::{Stored, Table, named, save_version, signed_hundredths, stored, versions};
use super::treasury::COVENANT_RATIOS;
use crate::proposal::{ProposalError, add as add_command, refused};

/// One ratio of a data set; the quartiles are decimal text with up to two decimals, as the
/// ratios report shows the ratio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BenchmarkRow {
    /// The ratio id, one of L6 `ratios`.
    pub ratio_id: String,
    /// The lower quartile of the peers.
    pub lower: String,
    /// The median of the peers.
    pub median: String,
    /// The upper quartile of the peers.
    pub upper: String,
}

/// A peer data set as typed from its licence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BenchmarkSet {
    /// Where the figures come from.
    pub source: String,
    /// The licence note the figures are used under.
    pub licence: String,
    /// The year the figures describe, four digits.
    pub year: String,
    /// The ratios, one row each, in the order of the ratios report.
    pub rows: Vec<BenchmarkRow>,
}

/// `save_benchmark`: a new data set, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveBenchmarkArgs {
    /// The data set to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub benchmark_id: Option<String>,
    /// Its name.
    pub name: String,
    /// Its figures.
    pub set: BenchmarkSet,
}

/// A version of a data set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BenchmarkRecord {
    /// The data set, decimal text.
    pub benchmark_id: String,
    /// Its name.
    pub name: String,
    /// Its figures, normalised.
    pub set: BenchmarkSet,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

const BENCHMARKS: Table = Table {
    latest: "SELECT v.benchmark_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_benchmark_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_benchmark_version \
                 WHERE benchmark_id = v.benchmark_id) \
             ORDER BY v.benchmark_id",
    next_id: "SELECT COALESCE(MAX(benchmark_id), 0) + 1 FROM l5_benchmark_version",
    insert: "INSERT INTO l5_benchmark_version \
             (benchmark_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "benchmark",
};

const ONE_VERSION: &str = "SELECT benchmark_id, version, name, saved_at, definition \
                           FROM l5_benchmark_version \
                           WHERE benchmark_id = ?1 AND version = ?2";

fn record_of(stored: Stored<BenchmarkSet>) -> BenchmarkRecord {
    BenchmarkRecord {
        benchmark_id: stored.id.to_string(),
        name: stored.name,
        set: stored.definition,
        version: stored.version,
        saved_at: stored.saved_at,
    }
}

/// The lower quartile, median and upper quartile in hundredths, when all three read.
fn quartiles(row: &BenchmarkRow) -> Option<[i64; 3]> {
    Some([
        signed_hundredths(&row.lower)?,
        signed_hundredths(&row.median)?,
        signed_hundredths(&row.upper)?,
    ])
}

/// Whether the lower quartile is not above the median, nor the median above the upper quartile.
fn in_order([lower, median, upper]: [i64; 3]) -> bool {
    lower <= median && median <= upper
}

/// The data set, checked and normalised: trimmed text, the rows in the order of
/// `COVENANT_RATIOS` and the quartiles with two decimals.
fn set_of(set: &BenchmarkSet) -> Result<BenchmarkSet, ProposalError> {
    let source = set.source.trim();
    let licence = set.licence.trim();
    let year = set.year.trim();
    if source.is_empty()
        || licence.is_empty()
        || year.len() != 4
        || !year.bytes().all(|byte| byte.is_ascii_digit())
        || set.rows.is_empty()
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let mut rows = Vec::with_capacity(set.rows.len());
    for id in COVENANT_RATIOS {
        let mut typed = set.rows.iter().filter(|row| row.ratio_id == id);
        let Some(row) = typed.next() else {
            continue;
        };
        let read = quartiles(row).filter(|read| in_order(*read));
        let (Some([lower, median, upper]), None) = (read, typed.next()) else {
            return Err(LedgerError::ShapeInvalid.into());
        };
        rows.push(BenchmarkRow {
            ratio_id: id.to_owned(),
            lower: two_places(i128::from(lower)),
            median: two_places(i128::from(median)),
            upper: two_places(i128::from(upper)),
        });
    }
    // A row whose ratio is not one of the set was left out above.
    if rows.len() != set.rows.len() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(BenchmarkSet {
        source: source.to_owned(),
        licence: licence.to_owned(),
        year: year.to_owned(),
        rows,
    })
}

/// The latest version of every data set, in id order. Writes nothing.
///
/// # Errors
/// Kernel errors; `ShapeInvalid` for a stored definition that does not read.
pub fn stored_benchmarks(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<BenchmarkRecord>, ProposalError> {
    Ok(stored(ledger, &BENCHMARKS)?
        .into_iter()
        .map(record_of)
        .collect())
}

/// One version of a data set; `None` when there is no such version. Writes nothing.
///
/// # Errors
/// Kernel errors; `ShapeInvalid` for a stored definition that does not read.
pub fn benchmark_version(
    ledger: &(impl LedgerRead + ?Sized),
    id: i64,
    version: u32,
) -> Result<Option<BenchmarkRecord>, ProposalError> {
    Ok(versions(ledger, ONE_VERSION, params![id, version])?
        .into_iter()
        .next()
        .map(record_of))
}

/// `save_benchmark`: a new version of a data set (version 1 of a new one),
/// `MASTER_DATA_CHANGED`. A save equal to the latest version, the rows in any order, writes
/// nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, source or licence; a year that is not four ASCII digits; no
/// rows; a ratio that is not one of the set or is there twice; a quartile that is not a number
/// with up to two decimals; quartiles out of order; or an id that is not a number; `NotFound`
/// for an unknown data set. Nothing is written on a refusal.
pub fn save_benchmark(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveBenchmarkArgs,
    utc: UtcTimestamp,
) -> Result<BenchmarkRecord, ProposalError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let set = set_of(&input.set)?;
    let all = stored::<BenchmarkSet>(&*ledger, &BENCHMARKS)?;
    let before = named(&all, input.benchmark_id.as_ref())?;
    let id = save_version(ledger, actor, utc, &BENCHMARKS, before, name, &set)?;
    stored(&*ledger, &BENCHMARKS)?
        .into_iter()
        .find(|benchmark| benchmark.id == id)
        .map(record_of)
        .ok_or(ProposalError::NotFound)
}

fn save_command(
    session: &mut Session,
    arguments: SaveBenchmarkArgs,
    clock: &dyn Clock,
) -> Result<BenchmarkRecord, CommandError> {
    // Quartiles that read but are out of order are named with their ratio.
    if let Some(row) = arguments
        .set
        .rows
        .iter()
        .find(|row| quartiles(row).is_some_and(|read| !in_order(read)))
    {
        return Err(CommandError::Vault {
            code: "QuartilesOutOfOrder".to_owned(),
            detail: row.ratio_id.clone(),
        });
    }
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_benchmark(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers `save_benchmark` on the L4 registry. `benchmarks` is L6's.
///
/// # Errors
/// `DuplicateCommand` when it is already registered.
pub fn register_benchmarks(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveBenchmark,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )
}
