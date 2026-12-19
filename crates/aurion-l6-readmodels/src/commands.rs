//! The commands `compute_ratios`, `activity_statistics` and `rebuild_read_models` (S40). L6
//! registers them on the L4 registry itself (D-149). They read the ledger and write only
//! `cache/cache.db`.

use aurion_l1_ledger::Date;
use aurion_l4_practice::commands::{
    Clock, CommandError, CommandHandler, CommandName, CommandOutcome, CommandPayload, CommandSpec,
    Commands, FeatureTag,
};
use aurion_l4_practice::permissions::{Role, Session};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::activity::{ActivityStats, activity_statistics};
use crate::benchmarks::{BenchmarksArgs, benchmarks};
use crate::bridges::{BridgeArgs, revenue_bridge};
use crate::cache::{self, CacheError, CacheStats, Table};
use crate::command_centre::{ClientStatusArgs, CommandCentreArgs, client_status, command_centre};
use crate::earnings_quality::{EarningsQualityArgs, earnings_quality};
use crate::mergers::{MergersArgs, mergers};
use crate::pricing::{PricingArgs, pricing_margins};
use crate::ratios::{RatioReport, compute_ratios};
use crate::search::{SearchPostingsArgs, search_postings};
use crate::spend::{SpendReviewArgs, spend_review};
use crate::unit_economics::{UnitEconomicsArgs, unit_economics};
use crate::valuation::{ValuationRangeArgs, valuation_range};

/// `compute_ratios` and `activity_statistics`: the period, both dates included, `YYYY-MM-DD`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PeriodArgs {
    /// The first date.
    pub from: String,
    /// The last date.
    pub to: String,
}

/// `rebuild_read_models`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RebuildArgs {}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

fn dates(arguments: &PeriodArgs) -> Result<(Date, Date), CommandError> {
    let parse = |text: &str| text.parse::<Date>().map_err(|_| CommandError::ShapeInvalid);
    Ok((parse(&arguments.from)?, parse(&arguments.to)?))
}

fn keep_of(
    session: &Session,
) -> Result<&aurion_l0_platform::vault_container::VaultKeep, CommandError> {
    session
        .vault()
        .ok_or_else(|| other(CacheError::CacheUnwritable.code()))
}

fn ratios_report(session: &Session, from: Date, to: Date) -> Result<RatioReport, CommandError> {
    compute_ratios(session.connection(), from, to).map_err(|error| other(&error.code()))
}

fn activity_report(session: &Session, from: Date, to: Date) -> Result<ActivityStats, CommandError> {
    activity_statistics(session.connection(), from, to).map_err(|error| other(error.code()))
}

fn keep_report<T: Serialize>(session: &Session, table: Table, from: &str, to: &str, report: &T) {
    // The cache is an aid: a report is shown whether or not it could be kept.
    if let (Some(keep), Ok(text)) = (session.vault(), serde_json::to_string(report)) {
        let _ = cache::store(keep, table, from, to, &text);
    }
}

struct Handler {
    name: CommandName,
}

impl CommandHandler for Handler {
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &CommandPayload,
        _clock: &dyn Clock,
    ) -> Result<CommandOutcome, CommandError> {
        let session = session.ok_or(CommandError::NoSession)?;
        match self.name {
            CommandName::ComputeRatios => {
                let arguments: PeriodArgs = payload.read()?;
                let (from, to) = dates(&arguments)?;
                let report = ratios_report(session, from, to)?;
                keep_report(session, Table::Ratios, &report.from, &report.to, &report);
                CommandOutcome::of(&report)
            }
            CommandName::ActivityStatistics => {
                let arguments: PeriodArgs = payload.read()?;
                let (from, to) = dates(&arguments)?;
                let report = activity_report(session, from, to)?;
                keep_report(session, Table::Activity, &report.from, &report.to, &report);
                CommandOutcome::of(&report)
            }
            CommandName::RebuildReadModels => {
                let _: RebuildArgs = payload.read()?;
                rebuild(session).and_then(|stats| CommandOutcome::of(&stats))
            }
            _ => Err(CommandError::UnknownCommand),
        }
    }
}

/// `l6.ratios.rebuild_read_models`: empties the cache and builds again every entry it held.
///
/// # Errors
/// `CacheUnwritable`.
pub fn rebuild(session: &Session) -> Result<CacheStats, CommandError> {
    let keep = keep_of(session)?;
    let unwritable = |_: CacheError| other("CacheUnwritable");
    let ratio_periods = cache::periods(keep, Table::Ratios).map_err(unwritable)?;
    let activity_periods = cache::periods(keep, Table::Activity).map_err(unwritable)?;
    cache::clear(keep).map_err(unwritable)?;
    let parse = |text: &str| text.parse::<Date>().map_err(|_| CommandError::ShapeInvalid);
    for (from, to) in &ratio_periods {
        let report = ratios_report(session, parse(from)?, parse(to)?)?;
        let text = serde_json::to_string(&report).map_err(|_| CommandError::ShapeInvalid)?;
        cache::store(keep, Table::Ratios, from, to, &text).map_err(unwritable)?;
    }
    for (from, to) in &activity_periods {
        let report = activity_report(session, parse(from)?, parse(to)?)?;
        let text = serde_json::to_string(&report).map_err(|_| CommandError::ShapeInvalid)?;
        cache::store(keep, Table::Activity, from, to, &text).map_err(unwritable)?;
    }
    cache::counts(keep).map_err(unwritable)
}

/// Registers the three commands: offline, for every role (they only read).
///
/// # Errors
/// `DuplicateCommand` when one is already registered.
pub fn register(commands: &mut Commands) -> Result<(), CommandError> {
    let readers: &'static [Role] = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
    for name in [
        CommandName::ComputeRatios,
        CommandName::ActivityStatistics,
        CommandName::RebuildReadModels,
    ] {
        let spec = CommandSpec {
            name,
            roles: readers,
            feature_tag: FeatureTag::OfflineOk,
            pre_session: false,
        };
        commands.register(spec, Box::new(Handler { name }))?;
    }
    Ok(())
}

fn chart_and_compare(
    session: &Session,
    name: CommandName,
    payload: &CommandPayload,
) -> Result<CommandOutcome, CommandError> {
    match name {
        CommandName::ComparePeriods => {
            let spec: crate::compare::ComparisonSpec = payload.read()?;
            let table = crate::compare::compare_periods(session.connection(), &spec)
                .map_err(|error| other(&error.code()))?;
            CommandOutcome::of(&table)
        }
        CommandName::CashFlowStatement => {
            let arguments: PeriodArgs = payload.read()?;
            let (from, to) = dates(&arguments)?;
            let report = crate::cash_flow::cash_flow(session.connection(), from, to)
                .map_err(|error| other(&error.code()))?;
            CommandOutcome::of(&report)
        }
        CommandName::TreasuryPosition => {
            let arguments: crate::treasury::TreasuryPositionArgs = payload.read()?;
            let as_at = arguments
                .as_at
                .parse::<Date>()
                .map_err(|_| CommandError::ShapeInvalid)?;
            let position = crate::treasury::treasury_position(session.connection(), as_at)?;
            CommandOutcome::of(&position)
        }
        _ => {
            let spec: crate::charts::ChartSpec = payload.read()?;
            let series = crate::charts::chart_series(session.connection(), &spec)
                .map_err(|error| other(&error.code()))?;
            CommandOutcome::of(&series)
        }
    }
}

struct ChartHandler {
    name: CommandName,
}

impl CommandHandler for ChartHandler {
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &CommandPayload,
        clock: &dyn Clock,
    ) -> Result<CommandOutcome, CommandError> {
        let session = session.ok_or(CommandError::NoSession)?;
        if self.name == CommandName::CommandCentre {
            let _: CommandCentreArgs = payload.read()?;
            return CommandOutcome::of(&command_centre(session, clock)?);
        }
        if self.name == CommandName::SpendReview {
            let arguments: SpendReviewArgs = payload.read()?;
            return CommandOutcome::of(&spend_review(
                session.connection(),
                &arguments,
                clock.today().0,
            )?);
        }
        if self.name == CommandName::EarningsQuality {
            let arguments: EarningsQualityArgs = payload.read()?;
            return CommandOutcome::of(&earnings_quality(session.connection(), &arguments)?);
        }
        if self.name == CommandName::ValuationRange {
            let arguments: ValuationRangeArgs = payload.read()?;
            return CommandOutcome::of(&valuation_range(session.connection(), &arguments)?);
        }
        if self.name == CommandName::UnitEconomics {
            let arguments: UnitEconomicsArgs = payload.read()?;
            return CommandOutcome::of(&unit_economics(
                session.connection(),
                &arguments,
                clock.today().0,
            )?);
        }
        if self.name == CommandName::Mergers {
            let arguments: MergersArgs = payload.read()?;
            return CommandOutcome::of(&mergers(
                session.connection(),
                &arguments,
                clock.today().0,
            )?);
        }
        if self.name == CommandName::PricingMargins {
            let arguments: PricingArgs = payload.read()?;
            return CommandOutcome::of(&pricing_margins(
                session.connection(),
                &arguments,
                clock.today().0,
            )?);
        }
        if self.name == CommandName::RevenueBridge {
            let arguments: BridgeArgs = payload.read()?;
            return CommandOutcome::of(&revenue_bridge(
                session.connection(),
                &arguments,
                clock.today().0,
            )?);
        }
        if self.name == CommandName::Benchmarks {
            let arguments: BenchmarksArgs = payload.read()?;
            return CommandOutcome::of(&benchmarks(session.connection(), &arguments)?);
        }
        if self.name == CommandName::SearchPostings {
            let arguments: SearchPostingsArgs = payload.read()?;
            return CommandOutcome::of(&search_postings(session.connection(), &arguments)?);
        }
        if self.name == CommandName::ClientStatus {
            let _: ClientStatusArgs = payload.read()?;
            return CommandOutcome::of(&client_status(session, clock)?);
        }
        chart_and_compare(session, self.name, payload)
    }
}

/// Registers `compare_periods`, `chart_series` (S41), `cash_flow_statement`, `treasury_position`,
/// `command_centre`, `spend_review`, `earnings_quality`, `valuation_range`, `unit_economics`,
/// `mergers`, `pricing_margins`, `revenue_bridge`, `benchmarks`, `client_status` and
/// `search_postings`: offline, for every role.
///
/// # Errors
/// `DuplicateCommand` when one is already registered.
pub fn register_charts(commands: &mut Commands) -> Result<(), CommandError> {
    let readers: &'static [Role] = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
    for name in [
        CommandName::ComparePeriods,
        CommandName::ChartSeries,
        CommandName::CashFlowStatement,
        CommandName::TreasuryPosition,
        CommandName::CommandCentre,
        CommandName::SpendReview,
        CommandName::EarningsQuality,
        CommandName::ValuationRange,
        CommandName::UnitEconomics,
        CommandName::Mergers,
        CommandName::PricingMargins,
        CommandName::RevenueBridge,
        CommandName::Benchmarks,
        CommandName::ClientStatus,
        CommandName::SearchPostings,
    ] {
        let spec = CommandSpec {
            name,
            roles: readers,
            feature_tag: FeatureTag::OfflineOk,
            pre_session: false,
        };
        commands.register(spec, Box::new(ChartHandler { name }))?;
    }
    Ok(())
}
