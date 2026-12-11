//! Scenarios and forecast accuracy (v1): a scenario changes the value of some drivers in a copy
//! of one forecast version and is worked out against that version as it stands, its base. The
//! accuracy of a forecast version sets each month that has ended against the actuals, the
//! version read with the drivers and the actuals of its base month as they stood when it was
//! saved. Every figure is worked out here with the money types. It is held beside the books: nothing here posts or drafts. A save
//! adds a version; no version is edited.

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::posting::{DateRange, PeriodSelector, profit_and_loss};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{Money, MoneyError, add, sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::{money, percent_text, share_hundredths};
use super::capital::two_places;
use super::flux::amounts;
use super::forecast::{
    DriverView, ForecastDefinition, ForecastTotals, Inputs, Stored, Table, driver_value,
    driver_view, inputs, named, projected, save_version, shape, stored, summed, totals, versions,
};
use crate::close::CloseMonth;
use crate::proposal::{ProposalError, add as add_command, refused};

/// The most scenarios set side by side.
const MAX_COMPARED: usize = 3;

/// One driver a scenario changes, and its value there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ScenarioOverride {
    /// The driver, decimal text: one a line of the forecast version names.
    pub driver_id: String,
    /// Its value in the scenario, of the driver's kind.
    pub value: String,
}

/// `save_scenario`: a new scenario, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveScenarioArgs {
    /// The scenario to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The forecast, decimal text.
    pub forecast_id: String,
    /// The version of the forecast, decimal text. A scenario keeps the one of its first version.
    pub forecast_version: String,
    /// Whether it is a stress test.
    pub stress: bool,
    /// The drivers it changes, at least one, each once.
    pub overrides: Vec<ScenarioOverride>,
}

/// `list_scenarios`: the forecast versions, the current drivers and the current scenarios.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListScenariosArgs {}

/// `compare_scenarios`: scenarios of one forecast version side by side with their base.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CompareScenariosArgs {
    /// The scenarios, decimal text: 1 to 3 of them, each once, all on one forecast version.
    pub scenario_ids: Vec<String>,
}

/// `forecast_accuracy`: a forecast version against the actuals of its months that have ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ForecastAccuracyArgs {
    /// The forecast, decimal text.
    pub forecast_id: String,
    /// The version, decimal text.
    pub version: String,
}

/// One version of a forecast a scenario may be built on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForecastVersionRef {
    /// The forecast, decimal text.
    pub forecast_id: String,
    /// The version, decimal text.
    pub version: String,
    /// Its name.
    pub name: String,
    /// The first month, `YYYY-MM`.
    pub start_month: String,
    /// How many months.
    pub months: String,
    /// The drivers its lines name, each once, in line order.
    pub driver_ids: Vec<String>,
}

/// The current version of a scenario.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScenarioView {
    /// The scenario, decimal text.
    pub scenario_id: String,
    /// The version, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// The forecast, decimal text.
    pub forecast_id: String,
    /// The version of the forecast, decimal text.
    pub forecast_version: String,
    /// Whether it is a stress test.
    pub stress: bool,
    /// The drivers it changes.
    pub overrides: Vec<ScenarioOverride>,
    /// The result of the base over all its months; absent when it cannot be worked out.
    pub base_result: Option<String>,
    /// The result of the scenario over all its months; absent when it cannot be worked out.
    pub result: Option<String>,
    /// The scenario's result less the base's; absent when either cannot be worked out.
    pub difference: Option<String>,
}

/// The answer of `list_scenarios`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScenariosView {
    /// Every version of every forecast, by forecast and version.
    pub versions: Vec<ForecastVersionRef>,
    /// The current version of each driver, in id order.
    pub drivers: Vec<DriverView>,
    /// The current version of each scenario, in id order, each against its base.
    pub scenarios: Vec<ScenarioView>,
}

/// The income, the expenses and the result of a forecast or a scenario, month by month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScenarioFigures {
    /// The income lines together.
    pub income: ForecastTotals,
    /// The expense lines together.
    pub expenses: ForecastTotals,
    /// The income less the expenses.
    pub result: ForecastTotals,
}

/// One scenario set beside its base.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScenarioColumn {
    /// The scenario, decimal text.
    pub scenario_id: String,
    /// Its name.
    pub name: String,
    /// Its figures.
    pub figures: ScenarioFigures,
    /// Its figures less the base's, month by month.
    pub difference: ScenarioFigures,
}

/// The answer of `compare_scenarios`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScenarioComparison {
    /// The name of the forecast version.
    pub name: String,
    /// The label of each month, `YYYY-MM`.
    pub labels: Vec<String>,
    /// The forecast version with the current drivers.
    pub base: ScenarioFigures,
    /// The scenarios, in the order asked for.
    pub scenarios: Vec<ScenarioColumn>,
}

/// A forecast set against the actuals of the same months.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AccuracyFigures {
    /// The forecast of the months.
    pub forecast: String,
    /// The actual of the same months.
    pub actual: String,
    /// The actual less the forecast.
    pub error: String,
    /// The error as a percentage of the forecast, two decimals; absent for a zero forecast.
    pub error_percent: Option<String>,
    /// The mean of each month's error as a percentage of its forecast, sizes only, two
    /// decimals; absent when every month's forecast is zero.
    pub mape: Option<String>,
    /// How many months the mean leaves out for a zero forecast.
    pub excluded: u32,
}

/// One line of a forecast against its actuals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AccuracyRow {
    /// The account's code.
    pub code: String,
    /// Its name.
    pub name: String,
    /// Whether it is an income account; an expense one otherwise.
    pub income: bool,
    /// The line's forecast against its actual.
    pub figures: AccuracyFigures,
}

/// The answer of `forecast_accuracy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AccuracyView {
    /// The name of the forecast version.
    pub name: String,
    /// The months that have ended, `YYYY-MM`, from the first of the forecast.
    pub months: Vec<String>,
    /// One row a line, in line order.
    pub rows: Vec<AccuracyRow>,
    /// The income lines together.
    pub income: AccuracyFigures,
    /// The expense lines together.
    pub expenses: AccuracyFigures,
    /// The income less the expenses.
    pub result: AccuracyFigures,
}

/// What one version of a scenario says. A value is the stored text of a driver's value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ScenarioDefinition {
    forecast_id: String,
    forecast_version: String,
    stress: bool,
    overrides: Vec<ScenarioOverride>,
}

const SCENARIOS: Table = Table {
    latest: "SELECT v.scenario_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_scenario_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_scenario_version \
                 WHERE scenario_id = v.scenario_id) \
             ORDER BY v.scenario_id",
    next_id: "SELECT COALESCE(MAX(scenario_id), 0) + 1 FROM l5_scenario_version",
    insert: "INSERT INTO l5_scenario_version \
             (scenario_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "scenario",
};

/// Every version of every forecast.
pub(super) const ALL_VERSIONS: &str = "SELECT forecast_id, version, name, saved_at, definition \
                            FROM l5_forecast_version ORDER BY forecast_id, version";

/// The version of each driver that was current at `?1`; fixed-width UTC text sorts as time.
const DRIVERS_AS_AT: &str = "SELECT v.driver_id, v.version, v.name, v.saved_at, v.definition \
                             FROM l5_driver_version AS v \
                             WHERE v.version = (SELECT MAX(version) FROM l5_driver_version \
                                 WHERE driver_id = v.driver_id AND saved_at <= ?1) \
                             ORDER BY v.driver_id";

/// The inputs with the value of each named driver changed to the override's.
pub(super) fn overridden(inputs: &Inputs, overrides: &[ScenarioOverride]) -> Inputs {
    let mut changed = inputs.clone();
    for driver in &mut changed.drivers {
        let id = driver.id.to_string();
        if let Some(change) = overrides.iter().find(|change| change.driver_id == id) {
            driver.definition.value.clone_from(&change.value);
        }
    }
    changed
}

/// The income, the expenses and the result as text, each with its sum.
fn figures(totals: &[Vec<Money>; 3], zero: Money) -> Result<ScenarioFigures, MoneyError> {
    let [income, expenses, result] = totals;
    Ok(ScenarioFigures {
        income: summed(income, zero)?,
        expenses: summed(expenses, zero)?,
        result: summed(result, zero)?,
    })
}

/// The scenario's totals less the base's, month by month, as text.
fn difference(
    scenario: &[Vec<Money>; 3],
    base: &[Vec<Money>; 3],
    zero: Money,
) -> Result<ScenarioFigures, MoneyError> {
    let apart = |scenario: &[Money], base: &[Money]| -> Result<Vec<Money>, MoneyError> {
        scenario
            .iter()
            .zip(base)
            .map(|(scenario, base)| sub(*scenario, *base))
            .collect()
    };
    let [income, expenses, result] = scenario;
    let [base_income, base_expenses, base_result] = base;
    figures(
        &[
            apart(income, base_income)?,
            apart(expenses, base_expenses)?,
            apart(result, base_result)?,
        ],
        zero,
    )
}

/// A forecast against the actual of the same months. The mean error leaves out the months
/// whose forecast is zero and counts them; each month's share and the mean are rounded to the
/// hundredth of a percent, the midpoint away from zero.
fn accuracy(forecast: &[Money], actual: &[Money], zero: Money) -> Result<AccuracyFigures, MoneyError> {
    let sum = |months: &[Money]| months.iter().try_fold(zero, |sum, month| add(sum, *month));
    let (planned, came) = (sum(forecast)?, sum(actual)?);
    let error = sub(came, planned)?;
    let (mut shares, mut counted, mut excluded) = (0_u128, 0_u128, 0_u32);
    for (planned, came) in forecast.iter().zip(actual) {
        match share_hundredths(sub(*came, *planned)?.minor, planned.minor) {
            Some(share) => {
                shares = shares.saturating_add(share);
                counted = counted.saturating_add(1);
            }
            None => excluded = excluded.saturating_add(1),
        }
    }
    let mape = shares
        .saturating_mul(2)
        .saturating_add(counted)
        .checked_div(counted.saturating_mul(2))
        .and_then(|mean| i128::try_from(mean).ok())
        .map(two_places);
    Ok(AccuracyFigures {
        forecast: money_text(planned).text,
        actual: money_text(came).text,
        error: money_text(error).text,
        error_percent: percent_text(error.minor, planned.minor),
        mape,
        excluded,
    })
}

/// The forecast version an id and a version name.
///
/// `ShapeInvalid` for text that is not a number; `NotFound` for no such version.
pub(super) fn version_of<'a>(
    all: &'a [Stored<ForecastDefinition>],
    forecast_id: &str,
    version: &str,
) -> Result<&'a Stored<ForecastDefinition>, ProposalError> {
    let id = forecast_id.parse::<i64>().map_err(shape)?;
    let version = version.parse::<u32>().map_err(shape)?;
    all.iter()
        .find(|stored| stored.id == id && stored.version == version)
        .ok_or(ProposalError::NotFound)
}

/// A scenario worked out on a forecast version: its figures, and those less the base's.
fn worked(
    ledger: &LedgerConnection,
    inputs: &Inputs,
    definition: &ForecastDefinition,
    base: &[Vec<Money>; 3],
    overrides: &[ScenarioOverride],
) -> Result<(ScenarioFigures, ScenarioFigures), ProposalError> {
    let changed = overridden(inputs, overrides);
    let scenario = projected(ledger, &changed, definition, None)?;
    Ok((
        figures(&scenario.totals, scenario.zero).map_err(money)?,
        difference(&scenario.totals, base, scenario.zero).map_err(money)?,
    ))
}

/// The result of the base over all its months, the scenario's, and the second less the first.
fn results(
    ledger: &LedgerConnection,
    inputs: &Inputs,
    definition: &ForecastDefinition,
    overrides: &[ScenarioOverride],
) -> Result<[String; 3], ProposalError> {
    let base = projected(ledger, inputs, definition, None)?;
    let (scenario, difference) = worked(ledger, inputs, definition, &base.totals, overrides)?;
    Ok([
        figures(&base.totals, base.zero).map_err(money)?.result.total,
        scenario.result.total,
        difference.result.total,
    ])
}

pub(super) fn version_ref(version: &Stored<ForecastDefinition>) -> ForecastVersionRef {
    let mut driver_ids: Vec<String> = Vec::new();
    for id in version.definition.lines.iter().filter_map(|line| line.driver_id.as_ref()) {
        if !driver_ids.contains(id) {
            driver_ids.push(id.clone());
        }
    }
    ForecastVersionRef {
        forecast_id: version.id.to_string(),
        version: version.version.to_string(),
        name: version.name.clone(),
        start_month: version.definition.start_month.clone(),
        months: version.definition.months.clone(),
        driver_ids,
    }
}

fn scenario_view(scenario: &Stored<ScenarioDefinition>, results: Option<[String; 3]>) -> ScenarioView {
    let [base_result, result, difference] = results.map(|all| all.map(Some)).unwrap_or_default();
    ScenarioView {
        scenario_id: scenario.id.to_string(),
        version: scenario.version,
        name: scenario.name.clone(),
        forecast_id: scenario.definition.forecast_id.clone(),
        forecast_version: scenario.definition.forecast_version.clone(),
        stress: scenario.definition.stress,
        overrides: scenario.definition.overrides.clone(),
        base_result,
        result,
        difference,
    }
}

/// `list_scenarios`: every forecast version with the drivers its lines name, the current
/// drivers, and the current scenarios, each against its base; a scenario that cannot be worked
/// out has no results. Writes nothing.
///
/// # Errors
/// Kernel errors.
pub fn list_scenarios(
    ledger: &LedgerConnection,
    _input: &ListScenariosArgs,
) -> Result<ScenariosView, ProposalError> {
    let inputs = inputs(ledger)?;
    let all = versions::<ForecastDefinition>(ledger, ALL_VERSIONS, [])?;
    let scenarios = stored::<ScenarioDefinition>(ledger, &SCENARIOS)?
        .iter()
        .map(|scenario| {
            let worked = version_of(
                &all,
                &scenario.definition.forecast_id,
                &scenario.definition.forecast_version,
            )
            .and_then(|version| {
                results(
                    ledger,
                    &inputs,
                    &version.definition,
                    &scenario.definition.overrides,
                )
            })
            .ok();
            scenario_view(scenario, worked)
        })
        .collect();
    Ok(ScenariosView {
        versions: all.iter().map(version_ref).collect(),
        drivers: inputs.drivers.iter().map(driver_view).collect(),
        scenarios,
    })
}

/// `save_scenario`: a new version of a scenario (version 1 of a new one), `MASTER_DATA_CHANGED`.
/// A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, no overrides, a driver twice or one no line of the version
/// names, a value its driver's kind refuses, a forecast version other than the scenario's own,
/// or an id that is not a number; `NotFound` for an unknown scenario, forecast version or
/// driver; the money error of a value that does not parse or of a base or a scenario that does
/// not compute. Nothing is written on a refusal.
pub fn save_scenario(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveScenarioArgs,
    utc: UtcTimestamp,
) -> Result<ScenarioView, ProposalError> {
    let inputs = inputs(&*ledger)?;
    let name = input.name.trim();
    if name.is_empty() || input.overrides.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let all = versions::<ForecastDefinition>(&*ledger, ALL_VERSIONS, [])?;
    let version = version_of(&all, &input.forecast_id, &input.forecast_version)?;
    let scenarios = stored::<ScenarioDefinition>(&*ledger, &SCENARIOS)?;
    let before = named(&scenarios, input.scenario_id.as_ref())?;
    let (forecast_id, forecast_version) = (version.id.to_string(), version.version.to_string());
    if before.is_some_and(|latest| {
        latest.definition.forecast_id != forecast_id
            || latest.definition.forecast_version != forecast_version
    }) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let on_lines: BTreeSet<&str> = version
        .definition
        .lines
        .iter()
        .filter_map(|line| line.driver_id.as_deref())
        .collect();
    let mut seen = BTreeSet::new();
    let overrides = input
        .overrides
        .iter()
        .map(|change| {
            let id = change.driver_id.parse::<i64>().map_err(shape)?;
            let driver = inputs
                .drivers
                .iter()
                .find(|driver| driver.id == id)
                .ok_or(ProposalError::NotFound)?;
            let driver_id = id.to_string();
            if !seen.insert(id) || !on_lines.contains(driver_id.as_str()) {
                return Err(LedgerError::ShapeInvalid.into());
            }
            Ok((
                id,
                ScenarioOverride {
                    value: driver_value(driver.definition.kind, &change.value, inputs.currency)?,
                    driver_id,
                },
            ))
        })
        // In driver order, so the same overrides in another order are an unchanged save.
        .collect::<Result<BTreeMap<_, _>, ProposalError>>()?
        .into_values()
        .collect();
    let definition = ScenarioDefinition {
        forecast_id,
        forecast_version,
        stress: input.stress,
        overrides,
    };
    let against_base = results(&*ledger, &inputs, &version.definition, &definition.overrides)?;
    let id = save_version(ledger, actor, utc, &SCENARIOS, before, name, &definition)?;
    stored::<ScenarioDefinition>(&*ledger, &SCENARIOS)?
        .iter()
        .find(|scenario| scenario.id == id)
        .map(|scenario| scenario_view(scenario, Some(against_base)))
        .ok_or(ProposalError::NotFound)
}

/// `compare_scenarios`: the base, then each scenario asked for with its difference from the
/// base, month by month. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for no scenario or over 3, one twice, scenarios on more than one forecast
/// version, or an id that is not a number; `NotFound` for an unknown scenario or forecast
/// version; the money error of a base or a scenario that does not compute.
pub fn compare_scenarios(
    ledger: &LedgerConnection,
    input: &CompareScenariosArgs,
) -> Result<ScenarioComparison, ProposalError> {
    if !(1..=MAX_COMPARED).contains(&input.scenario_ids.len()) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let all_scenarios = stored::<ScenarioDefinition>(ledger, &SCENARIOS)?;
    let chosen = input
        .scenario_ids
        .iter()
        .map(|id| named(&all_scenarios, Some(id))?.ok_or(ProposalError::NotFound))
        .collect::<Result<Vec<_>, ProposalError>>()?;
    let first = chosen.first().ok_or(LedgerError::ShapeInvalid)?;
    let mut seen = BTreeSet::new();
    if !chosen.iter().all(|scenario| {
        seen.insert(scenario.id)
            && scenario.definition.forecast_id == first.definition.forecast_id
            && scenario.definition.forecast_version == first.definition.forecast_version
    }) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let inputs = inputs(ledger)?;
    let all = versions::<ForecastDefinition>(ledger, ALL_VERSIONS, [])?;
    let version = version_of(
        &all,
        &first.definition.forecast_id,
        &first.definition.forecast_version,
    )?;
    let base = projected(ledger, &inputs, &version.definition, None)?;
    let scenarios = chosen
        .iter()
        .map(|scenario| {
            let (figures, difference) = worked(
                ledger,
                &inputs,
                &version.definition,
                &base.totals,
                &scenario.definition.overrides,
            )?;
            Ok(ScenarioColumn {
                scenario_id: scenario.id.to_string(),
                name: scenario.name.clone(),
                figures,
                difference,
            })
        })
        .collect::<Result<Vec<_>, ProposalError>>()?;
    Ok(ScenarioComparison {
        name: version.name.clone(),
        labels: base
            .starts
            .iter()
            .map(|start| CloseMonth::containing(*start).to_string())
            .collect(),
        base: figures(&base.totals, base.zero).map_err(money)?,
        scenarios,
    })
}

/// `forecast_accuracy`: a forecast version, worked out with the drivers and the actuals of its
/// base month as they stood when it was saved, against the actuals of its leading months that
/// ended before `today`, line by line and in total. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for an id or a version that is not a number; `NotFound` for an unknown
/// forecast version; the error of a version that does not compute; kernel errors.
pub fn forecast_accuracy(
    ledger: &LedgerConnection,
    input: &ForecastAccuracyArgs,
    today: Date,
) -> Result<AccuracyView, ProposalError> {
    let all = versions::<ForecastDefinition>(ledger, ALL_VERSIONS, [])?;
    let version = version_of(&all, &input.forecast_id, &input.version)?;
    let inputs = Inputs {
        drivers: versions(ledger, DRIVERS_AS_AT, [version.saved_at.as_str()])?,
        ..inputs(ledger)?
    };
    let projection = projected(
        ledger,
        &inputs,
        &version.definition,
        Some(version.saved_at.as_str()),
    )?;
    let zero = projection.zero;
    let ended: Vec<Date> = projection
        .starts
        .iter()
        .copied()
        .take_while(|start| start.month_end() < today)
        .collect();
    let mut actual = vec![Vec::with_capacity(ended.len()); projection.accounts.len()];
    for start in &ended {
        let statement = profit_and_loss(
            ledger,
            inputs.book_id,
            &PeriodSelector::Range(DateRange {
                start: *start,
                end: start.month_end(),
            }),
        )?;
        let lines = amounts(&statement)?;
        for (row, account) in actual.iter_mut().zip(&projection.accounts) {
            row.push(lines.get(account.code.as_str()).copied().unwrap_or(zero));
        }
    }
    let forecast: Vec<Vec<Money>> = projection
        .rows
        .iter()
        .map(|row| row.iter().take(ended.len()).copied().collect())
        .collect();
    let [income, expenses, result] = totals(&projection.income, &forecast, zero).map_err(money)?;
    let [came_in, spent, came_out] = totals(&projection.income, &actual, zero).map_err(money)?;
    let rows = projection
        .accounts
        .iter()
        .zip(&projection.income)
        .zip(forecast.iter().zip(&actual))
        .map(|((account, income), (forecast, actual))| {
            Ok(AccuracyRow {
                code: account.code.clone(),
                name: account.name.clone(),
                income: *income,
                figures: accuracy(forecast, actual, zero)?,
            })
        })
        .collect::<Result<Vec<_>, MoneyError>>()
        .map_err(money)?;
    Ok(AccuracyView {
        name: version.name.clone(),
        months: ended
            .iter()
            .map(|start| CloseMonth::containing(*start).to_string())
            .collect(),
        rows,
        income: accuracy(&income, &came_in, zero).map_err(money)?,
        expenses: accuracy(&expenses, &spent, zero).map_err(money)?,
        result: accuracy(&result, &came_out, zero).map_err(money)?,
    })
}

fn save_command(
    session: &mut Session,
    arguments: SaveScenarioArgs,
    clock: &dyn Clock,
) -> Result<ScenarioView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_scenario(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    arguments: ListScenariosArgs,
    _clock: &dyn Clock,
) -> Result<ScenariosView, CommandError> {
    list_scenarios(session.connection(), &arguments).map_err(refused)
}

fn compare_command(
    session: &mut Session,
    arguments: CompareScenariosArgs,
    _clock: &dyn Clock,
) -> Result<ScenarioComparison, CommandError> {
    compare_scenarios(session.connection(), &arguments).map_err(refused)
}

fn accuracy_command(
    session: &mut Session,
    arguments: ForecastAccuracyArgs,
    clock: &dyn Clock,
) -> Result<AccuracyView, CommandError> {
    let today = clock.now().date();
    forecast_accuracy(session.connection(), &arguments, today).map_err(refused)
}

/// Registers the four scenario and accuracy commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_scenarios(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveScenario,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    let everyone = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
    add_command(commands, CommandName::ListScenarios, everyone, list_command)?;
    add_command(
        commands,
        CommandName::CompareScenarios,
        everyone,
        compare_command,
    )?;
    add_command(
        commands,
        CommandName::ForecastAccuracy,
        everyone,
        accuracy_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::MoneyText;

    #[test]
    fn accuracy_leaves_zero_forecast_months_out() {
        let amounts = |texts: &[&str]| -> Vec<Money> {
            texts
                .iter()
                .map(|text| {
                    aurion_money::parse(&MoneyText {
                        text: (*text).to_owned(),
                        currency: "GBP".to_owned(),
                    })
                    .expect("an amount")
                })
                .collect()
        };
        let zero = amounts(&["0.00"]).first().copied().expect("zero");
        let text = |text: &str| text.to_owned();
        assert_eq!(
            accuracy(
                &amounts(&["1.00", "0.00", "2.00", "3.00"]),
                &amounts(&["1.10", "0.50", "1.50", "3.00"]),
                zero,
            )
            .expect("figures"),
            AccuracyFigures {
                forecast: text("6.00"),
                actual: text("6.10"),
                error: text("0.10"),
                error_percent: Some(text("1.67")),
                mape: Some(text("11.67")),
                excluded: 1,
            }
        );
        assert_eq!(
            accuracy(&amounts(&["0.00"]), &amounts(&["1.00"]), zero).expect("figures"),
            AccuracyFigures {
                forecast: text("0.00"),
                actual: text("1.00"),
                error: text("1.00"),
                error_percent: None,
                mape: None,
                excluded: 1,
            }
        );
    }
}
