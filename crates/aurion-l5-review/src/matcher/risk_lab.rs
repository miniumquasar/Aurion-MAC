//! Risk lab (v1): a simulation draws some drivers of one forecast version between a low and a
//! high, evenly or about a most likely value, run after run from a seed, and gives the spread of
//! the forecast's result over the runs: the 10th, 50th and 90th percentiles, the mean and how
//! often it falls below zero, month by month and in total. The same seed gives the same answer.
//! Every figure is worked out here with the money types. It is held beside the books: nothing
//! here posts or drafts. A save adds a version; no version is edited.

use std::collections::BTreeSet;

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::{LedgerConnection, LedgerError, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{Money, MoneyError, add};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::{amount_of, money, percent_text};
use super::capital::two_places;
use super::forecast::{
    DriverKind, DriverView, ForecastDefinition, ForecastTotals, Inputs, Projected, Stored, Table,
    base_actuals, driver_value, driver_view, inputs, named, projected, projected_from,
    save_version, shape, signed_hundredths, stored, summed, versions,
};
use super::scenarios::{
    ALL_VERSIONS, ForecastVersionRef, ScenarioOverride, overridden, version_of, version_ref,
};
use crate::close::CloseMonth;
use crate::proposal::{ProposalError, add as add_command, refused};

/// The most drivers a simulation draws.
const MAX_DRIVERS: usize = 5;

/// The fewest runs.
const MIN_RUNS: usize = 100;

/// The most runs.
const MAX_RUNS: usize = 2_000;

/// The most forecast cells a run of a simulation works out in all: runs, months and lines.
const MAX_CELLS: usize = 600_000;

/// One driver a simulation draws, and the values it is drawn between.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SimulatedDriver {
    /// The driver, decimal text: one a line of the forecast version names.
    pub driver_id: String,
    /// The lowest value, of the driver's kind.
    pub low: String,
    /// The highest value, of the driver's kind, above the lowest.
    pub high: String,
    /// The most likely value, from the lowest to the highest; absent draws evenly.
    #[serde(default)]
    pub most_likely: Option<String>,
}

/// `save_simulation`: a new simulation, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveSimulationArgs {
    /// The simulation to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub simulation_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The forecast, decimal text.
    pub forecast_id: String,
    /// The version of the forecast, decimal text. A simulation keeps the one of its first version.
    pub forecast_version: String,
    /// The drivers it draws, 1 to 5, each once.
    pub drivers: Vec<SimulatedDriver>,
    /// How many runs, `100` to `2000`.
    pub runs: String,
    /// The whole number the draws start from.
    pub seed: String,
}

/// `list_simulations`: the forecast versions, the current drivers and the current simulations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListSimulationsArgs {}

/// `run_simulation`: the current version of a simulation, run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RunSimulationArgs {
    /// The simulation, decimal text.
    pub simulation_id: String,
}

/// The current version of a simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SimulationView {
    /// The simulation, decimal text.
    pub simulation_id: String,
    /// The version, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// The forecast, decimal text.
    pub forecast_id: String,
    /// The version of the forecast, decimal text.
    pub forecast_version: String,
    /// The drivers it draws, in driver order.
    pub drivers: Vec<SimulatedDriver>,
    /// How many runs.
    pub runs: String,
    /// The whole number the draws start from.
    pub seed: String,
    /// When this version was saved.
    pub saved_at: String,
}

/// The answer of `list_simulations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SimulationsView {
    /// Every version of every forecast, by forecast and version.
    pub versions: Vec<ForecastVersionRef>,
    /// The current version of each driver, in id order.
    pub drivers: Vec<DriverView>,
    /// The current version of each simulation, in id order.
    pub simulations: Vec<SimulationView>,
}

/// The spread of a result over the runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RiskFigures {
    /// The 10th percentile, by nearest rank.
    pub p10: String,
    /// The 50th percentile, by nearest rank.
    pub p50: String,
    /// The 90th percentile, by nearest rank.
    pub p90: String,
    /// The mean, to the minor unit, the midpoint away from zero.
    pub mean: String,
    /// The share of the runs below zero, a percentage with two decimals.
    pub below_zero: String,
}

/// The answer of `run_simulation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SimulationRunView {
    /// The simulation, decimal text.
    pub simulation_id: String,
    /// The version run, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// How many runs.
    pub runs: String,
    /// The whole number the draws started from.
    pub seed: String,
    /// The label of each month, `YYYY-MM`.
    pub labels: Vec<String>,
    /// The result of the forecast version with the current drivers.
    pub base: ForecastTotals,
    /// The spread of the result over all the months.
    pub total: RiskFigures,
    /// The spread of the result of each month.
    pub months: Vec<RiskFigures>,
}

/// What one version of a simulation says. A value is the stored text of a driver's value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SimulationDefinition {
    forecast_id: String,
    forecast_version: String,
    drivers: Vec<SimulatedDriver>,
    runs: String,
    seed: String,
}

const SIMULATIONS: Table = Table {
    latest: "SELECT v.simulation_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_simulation_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_simulation_version \
                 WHERE simulation_id = v.simulation_id) \
             ORDER BY v.simulation_id",
    next_id: "SELECT COALESCE(MAX(simulation_id), 0) + 1 FROM l5_simulation_version",
    insert: "INSERT INTO l5_simulation_version \
             (simulation_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "simulation",
};

/// The values a driver is drawn between: hundredths of a percent, or minor units.
struct Spread {
    driver_id: String,
    kind: DriverKind,
    low: i64,
    high: i64,
    most_likely: Option<i64>,
}

/// The spread of each driver a simulation draws, its runs and its seed.
///
/// `ShapeInvalid` for no drivers or over 5, a driver id that is not a number, one twice or one
/// no line of the version names, a value that does not read, a low not below the high, a most
/// likely outside them, runs that are not `100` to `2000` written plainly, a seed that is not a
/// whole number written plainly, or over 600,000 cells; `NotFound` for an unknown driver; the
/// money error of an amount that does not parse.
fn spreads(
    inputs: &Inputs,
    version: &Stored<ForecastDefinition>,
    definition: &SimulationDefinition,
) -> Result<(Vec<Spread>, usize, u64), ProposalError> {
    let runs = definition
        .runs
        .parse::<usize>()
        .ok()
        .filter(|runs| (MIN_RUNS..=MAX_RUNS).contains(runs) && runs.to_string() == definition.runs)
        .ok_or(LedgerError::ShapeInvalid)?;
    let seed = definition
        .seed
        .parse::<u64>()
        .ok()
        .filter(|seed| seed.to_string() == definition.seed)
        .ok_or(LedgerError::ShapeInvalid)?;
    let months = version.definition.months.parse::<usize>().map_err(shape)?;
    let cells = runs
        .checked_mul(months)
        .and_then(|cells| cells.checked_mul(version.definition.lines.len()));
    if !(1..=MAX_DRIVERS).contains(&definition.drivers.len())
        || cells.is_none_or(|cells| cells > MAX_CELLS)
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let on_lines = version_ref(version).driver_ids;
    let mut seen = BTreeSet::new();
    let spreads = definition
        .drivers
        .iter()
        .map(|drawn| {
            let id = drawn.driver_id.parse::<i64>().map_err(shape)?;
            let driver = inputs
                .drivers
                .iter()
                .find(|driver| driver.id == id)
                .ok_or(ProposalError::NotFound)?;
            let driver_id = id.to_string();
            if !seen.insert(id) || !on_lines.contains(&driver_id) {
                return Err(LedgerError::ShapeInvalid.into());
            }
            let kind = driver.definition.kind;
            let units = |text: &str| -> Result<i64, ProposalError> {
                Ok(match kind {
                    DriverKind::Percent => {
                        signed_hundredths(text).ok_or(LedgerError::ShapeInvalid)?
                    }
                    DriverKind::Amount => amount_of(text.trim(), inputs.currency)?.minor,
                })
            };
            let (low, high) = (units(&drawn.low)?, units(&drawn.high)?);
            let most_likely = drawn.most_likely.as_deref().map(units).transpose()?;
            if low >= high || most_likely.is_some_and(|mode| !(low..=high).contains(&mode)) {
                return Err(LedgerError::ShapeInvalid.into());
            }
            Ok(Spread {
                driver_id,
                kind,
                low,
                high,
                most_likely,
            })
        })
        .collect::<Result<Vec<_>, ProposalError>>()?;
    Ok((spreads, runs, seed))
}

/// The next number of the SplitMix64 sequence `state` is at.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A value drawn from a spread, to the nearest unit with the midpoint up: evenly between the low
/// and the high, or triangular about the most likely value from the smaller and the larger of two
/// draws (Stein and Keblis).
fn draw(spread: &Spread, state: &mut u64) -> i64 {
    const HALF: i128 = 1 << 31;
    let (low, high) = (i128::from(spread.low), i128::from(spread.high));
    let u = i128::from(next(state) >> 32);
    let scaled = match spread.most_likely {
        None => (high - low) * u,
        Some(mode) => {
            let mode = i128::from(mode);
            let v = i128::from(next(state) >> 32);
            (high - mode) * u.min(v) + (mode - low) * u.max(v)
        }
    };
    i64::try_from(low + ((scaled + HALF) >> 32)).unwrap_or(spread.high)
}

/// The 10th, 50th and 90th percentiles by nearest rank, the mean to the minor unit with the
/// midpoint away from zero, and the share below zero.
///
/// `InvalidAmount` for no values.
fn summary(mut values: Vec<Money>, zero: Money) -> Result<RiskFigures, MoneyError> {
    values.sort_by_key(|value| value.minor);
    let count = values.len();
    let rank = |k: usize| {
        (k * count)
            .div_ceil(100)
            .checked_sub(1)
            .and_then(|at| values.get(at))
            .map(|value| money_text(*value).text)
            .ok_or(MoneyError::InvalidAmount)
    };
    let (p10, p50, p90) = (rank(10)?, rank(50)?, rank(90)?);
    let sum = values.iter().try_fold(zero, |sum, value| add(sum, *value))?;
    let below = values.iter().filter(|value| value.minor < 0).count();
    let (Ok(runs), Ok(below)) = (i64::try_from(count), i64::try_from(below)) else {
        return Err(MoneyError::InvalidAmount);
    };
    let size = (2 * i128::from(sum.minor.unsigned_abs()) + i128::from(runs))
        .checked_div(2 * i128::from(runs))
        .ok_or(MoneyError::InvalidAmount)?;
    let minor = i64::try_from(if sum.minor < 0 { -size } else { size })
        .map_err(|_| MoneyError::InvalidAmount)?;
    Ok(RiskFigures {
        p10,
        p50,
        p90,
        mean: money_text(Money { minor, ..zero }).text,
        below_zero: percent_text(below, runs).ok_or(MoneyError::InvalidAmount)?,
    })
}

/// Runs a simulation: each run draws every spread in order from the one sequence the seed starts,
/// and `project` gives the result of each month for those draws. The spread of the results over
/// the runs, in total and month by month.
fn simulate(
    spreads: &[Spread],
    runs: usize,
    seed: u64,
    zero: Money,
    mut project: impl FnMut(&[i64]) -> Result<Vec<Money>, ProposalError>,
) -> Result<(RiskFigures, Vec<RiskFigures>), ProposalError> {
    let mut state = seed;
    let mut totals = Vec::with_capacity(runs);
    let mut months: Vec<Vec<Money>> = Vec::new();
    for _ in 0..runs {
        let draws: Vec<i64> = spreads.iter().map(|spread| draw(spread, &mut state)).collect();
        let result = project(&draws)?;
        totals.push(
            result
                .iter()
                .try_fold(zero, |sum, month| add(sum, *month))
                .map_err(money)?,
        );
        months.resize_with(result.len(), || Vec::with_capacity(runs));
        for (month, amount) in months.iter_mut().zip(result) {
            month.push(amount);
        }
    }
    Ok((
        summary(totals, zero).map_err(money)?,
        months
            .into_iter()
            .map(|month| summary(month, zero))
            .collect::<Result<Vec<_>, MoneyError>>()
            .map_err(money)?,
    ))
}

fn simulation_view(simulation: &Stored<SimulationDefinition>) -> SimulationView {
    SimulationView {
        simulation_id: simulation.id.to_string(),
        version: simulation.version,
        name: simulation.name.clone(),
        forecast_id: simulation.definition.forecast_id.clone(),
        forecast_version: simulation.definition.forecast_version.clone(),
        drivers: simulation.definition.drivers.clone(),
        runs: simulation.definition.runs.clone(),
        seed: simulation.definition.seed.clone(),
        saved_at: simulation.saved_at.clone(),
    }
}

/// `list_simulations`: every forecast version with the drivers its lines name, the current
/// drivers, and the current simulations. Writes nothing.
///
/// # Errors
/// Kernel errors.
pub fn list_simulations(
    ledger: &LedgerConnection,
    _input: &ListSimulationsArgs,
) -> Result<SimulationsView, ProposalError> {
    let inputs = inputs(ledger)?;
    let all = versions::<ForecastDefinition>(ledger, ALL_VERSIONS, [])?;
    Ok(SimulationsView {
        versions: all.iter().map(version_ref).collect(),
        drivers: inputs.drivers.iter().map(driver_view).collect(),
        simulations: stored::<SimulationDefinition>(ledger, &SIMULATIONS)?
            .iter()
            .map(simulation_view)
            .collect(),
    })
}

/// `save_simulation`: a new version of a simulation (version 1 of a new one),
/// `MASTER_DATA_CHANGED`. A save equal to the latest version writes nothing and returns it. It
/// does not run.
///
/// # Errors
/// `ShapeInvalid` for a blank name, no drivers or over 5, a driver twice or one no line of the
/// version names, a value its driver's kind refuses, a low not below the high, a most likely
/// outside them, runs that are not `100` to `2000`, a seed that is not a whole number, over
/// 600,000 cells, a forecast version other than the simulation's own, or an id that is not a
/// number; `NotFound` for an unknown simulation, forecast version or driver; the money error of
/// a value that does not parse or of a version that does not project. Nothing is written on a
/// refusal.
pub fn save_simulation(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveSimulationArgs,
    utc: UtcTimestamp,
) -> Result<SimulationView, ProposalError> {
    let inputs = inputs(&*ledger)?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let all = versions::<ForecastDefinition>(&*ledger, ALL_VERSIONS, [])?;
    let version = version_of(&all, &input.forecast_id, &input.forecast_version)?;
    let simulations = stored::<SimulationDefinition>(&*ledger, &SIMULATIONS)?;
    let before = named(&simulations, input.simulation_id.as_ref())?;
    let (forecast_id, forecast_version) = (version.id.to_string(), version.version.to_string());
    if before.is_some_and(|latest| {
        latest.definition.forecast_id != forecast_id
            || latest.definition.forecast_version != forecast_version
    }) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let mut drivers = input
        .drivers
        .iter()
        .map(|drawn| {
            let id = drawn.driver_id.parse::<i64>().map_err(shape)?;
            let kind = inputs
                .drivers
                .iter()
                .find(|driver| driver.id == id)
                .ok_or(ProposalError::NotFound)?
                .definition
                .kind;
            let value = |text: &str| driver_value(kind, text, inputs.currency);
            Ok((
                id,
                SimulatedDriver {
                    driver_id: id.to_string(),
                    low: value(&drawn.low)?,
                    high: value(&drawn.high)?,
                    most_likely: drawn.most_likely.as_deref().map(value).transpose()?,
                },
            ))
        })
        .collect::<Result<Vec<_>, ProposalError>>()?;
    // In driver order, so the same drivers in another order are an unchanged save; a stable sort
    // keeps a driver given twice for `spreads` to refuse.
    drivers.sort_by_key(|(id, _)| *id);
    let definition = SimulationDefinition {
        forecast_id,
        forecast_version,
        drivers: drivers.into_iter().map(|(_, drawn)| drawn).collect(),
        runs: input.runs.trim().to_owned(),
        seed: input.seed.trim().to_owned(),
    };
    spreads(&inputs, version, &definition)?;
    projected(&*ledger, &inputs, &version.definition, None)?;
    let id = save_version(ledger, actor, utc, &SIMULATIONS, before, name, &definition)?;
    stored::<SimulationDefinition>(&*ledger, &SIMULATIONS)?
        .iter()
        .find(|simulation| simulation.id == id)
        .map(simulation_view)
        .ok_or(ProposalError::NotFound)
}

/// `run_simulation`: the forecast version of a simulation with the current drivers, its base,
/// then each run with the drawn drivers in their place; the spread of the result over the runs,
/// month by month and in total. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number or a simulation `spreads` refuses; `NotFound`
/// for an unknown simulation, forecast version or driver; the error of a version that does not
/// project; kernel errors.
pub fn run_simulation(
    ledger: &LedgerConnection,
    input: &RunSimulationArgs,
) -> Result<SimulationRunView, ProposalError> {
    let simulations = stored::<SimulationDefinition>(ledger, &SIMULATIONS)?;
    let simulation =
        named(&simulations, Some(&input.simulation_id))?.ok_or(ProposalError::NotFound)?;
    let mut narrowed = inputs(ledger)?;
    let all = versions::<ForecastDefinition>(ledger, ALL_VERSIONS, [])?;
    let version = version_of(
        &all,
        &simulation.definition.forecast_id,
        &simulation.definition.forecast_version,
    )?;
    let (spreads, runs, seed) = spreads(&narrowed, version, &simulation.definition)?;
    let definition = &version.definition;
    let actuals = base_actuals(ledger, &narrowed, definition, None)?;
    // Only the accounts the lines name, so each run's copy and its look-ups stay small.
    let on_lines: BTreeSet<&str> = definition
        .lines
        .iter()
        .map(|line| line.account_id.as_str())
        .collect();
    narrowed
        .accounts
        .retain(|account| on_lines.contains(account.account_id.to_string().as_str()));
    let Projected {
        starts,
        totals: [_, _, base],
        zero,
        ..
    } = projected_from(&narrowed, definition, &actuals)?;
    let currency = narrowed.currency;
    let (total, months) = simulate(&spreads, runs, seed, zero, |draws| {
        let overrides: Vec<ScenarioOverride> = spreads
            .iter()
            .zip(draws)
            .map(|(spread, units)| ScenarioOverride {
                driver_id: spread.driver_id.clone(),
                value: match spread.kind {
                    DriverKind::Percent => two_places(i128::from(*units)),
                    DriverKind::Amount => money_text(Money {
                        minor: *units,
                        currency,
                    })
                    .text,
                },
            })
            .collect();
        let changed = overridden(&narrowed, &overrides);
        let Projected {
            totals: [_, _, result],
            ..
        } = projected_from(&changed, definition, &actuals)?;
        Ok(result)
    })?;
    Ok(SimulationRunView {
        simulation_id: simulation.id.to_string(),
        version: simulation.version,
        name: simulation.name.clone(),
        runs: simulation.definition.runs.clone(),
        seed: simulation.definition.seed.clone(),
        labels: starts
            .iter()
            .map(|start| CloseMonth::containing(*start).to_string())
            .collect(),
        base: summed(&base, zero).map_err(money)?,
        total,
        months,
    })
}

fn save_command(
    session: &mut Session,
    arguments: SaveSimulationArgs,
    clock: &dyn Clock,
) -> Result<SimulationView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_simulation(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    arguments: ListSimulationsArgs,
    _clock: &dyn Clock,
) -> Result<SimulationsView, CommandError> {
    list_simulations(session.connection(), &arguments).map_err(refused)
}

fn run_command(
    session: &mut Session,
    arguments: RunSimulationArgs,
    _clock: &dyn Clock,
) -> Result<SimulationRunView, CommandError> {
    run_simulation(session.connection(), &arguments).map_err(refused)
}

/// Registers the three risk lab commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_risk_lab(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveSimulation,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    let everyone = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
    add_command(commands, CommandName::ListSimulations, everyone, list_command)?;
    add_command(commands, CommandName::RunSimulation, everyone, run_command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::MoneyText;

    #[test]
    fn simulation_repeats_with_its_seed_and_ranks_nearest() {
        let zero = aurion_money::parse(&MoneyText {
            text: "0.00".to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("zero");
        let spreads = [
            Spread {
                driver_id: "1".to_owned(),
                kind: DriverKind::Amount,
                low: -100,
                high: 100,
                most_likely: None,
            },
            Spread {
                driver_id: "2".to_owned(),
                kind: DriverKind::Percent,
                low: 0,
                high: 500,
                most_likely: Some(100),
            },
        ];
        let run = || {
            simulate(&spreads, 100, 7, zero, |draws| {
                Ok(draws.iter().map(|minor| Money { minor: *minor, ..zero }).collect())
            })
            .expect("a simulation")
        };
        assert_eq!(run(), run());

        let values = (-9..=90).rev().map(|minor| Money { minor, ..zero }).collect();
        assert_eq!(
            summary(values, zero).expect("figures"),
            RiskFigures {
                p10: "0.00".to_owned(),
                p50: "0.40".to_owned(),
                p90: "0.80".to_owned(),
                mean: "0.41".to_owned(),
                below_zero: "9.00".to_owned(),
            }
        );
    }
}
