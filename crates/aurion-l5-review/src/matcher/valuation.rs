//! Valuation (v1): the assumptions a person records to value the business as at a date: the net
//! debt (typed, or read from the treasury records), a discounted cash flow (the result of a
//! forecast version or typed yearly flows, at the WACC or a typed rate) and a multiple of revenue
//! or of the operating result. They are held beside the books: nothing here posts, drafts or
//! approves. A save adds a version; no version is edited. The range is worked out in L6.

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{CurrencyCode, Money, add};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::capital::two_places;
use super::forecast::{
    ForecastDefinition, Stored, Table, capped, inputs, named, projected, save_version, shape,
    signed_hundredths, stored, versions,
};
use super::returns::rate_text;
use super::scenarios::{ALL_VERSIONS, ForecastVersionRef, version_of, version_ref};
use crate::proposal::{ProposalError, add as add_command, refused};

/// The most typed yearly cash flows.
const MAX_FLOWS: usize = 10;

/// The widest spread either side of the rate: 10.00 percent, in hundredths of a percent.
const MAX_SPREAD: i64 = 1_000;

/// The largest terminal growth either way: 100.00 percent, in hundredths of a percent.
const MAX_GROWTH: i64 = 10_000;

/// The months of a year of a forecast.
const YEAR: usize = 12;

/// Where the cash flows of a discounted cash flow come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum FlowSource {
    /// The result of a forecast version, per twelve months.
    Forecast,
    /// Yearly flows as typed.
    Typed,
}

/// Where the discount rate comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RateSource {
    /// The WACC of the capital structure at the valuation date.
    Wacc,
    /// A rate as typed.
    Typed,
}

/// Where the net debt comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum NetDebtSource {
    /// What is drawn on the facilities in use, less cash, at the valuation date.
    Treasury,
    /// An amount as typed.
    Typed,
}

/// What a multiple is applied to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ValuationMetric {
    /// The total income of the twelve months to the date.
    Revenue,
    /// The profit and loss result of the twelve months to the date.
    OperatingResult,
}

/// The discounted cash flow of a valuation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DcfInput {
    /// Where the cash flows come from.
    pub flow_source: FlowSource,
    /// The forecast, decimal text; for the forecast source only.
    #[serde(default)]
    pub forecast_id: Option<String>,
    /// Its version, decimal text, one of 12 or 24 months; for the forecast source only.
    #[serde(default)]
    pub forecast_version: Option<String>,
    /// The yearly cash flows, year 1 first, 1 to 10 of them; for the typed source only, else empty.
    pub flows: Vec<String>,
    /// Where the discount rate comes from.
    pub rate_source: RateSource,
    /// The discount rate, a percent from 0 to 100 with up to two decimals; for the typed source
    /// only.
    #[serde(default)]
    pub rate: Option<String>,
    /// How far either side of the rate the low and the high are taken, a percent from 0 to 10.
    pub rate_spread: String,
    /// The growth after the last year, a percent from -100 to 100 with up to two decimals.
    pub terminal_growth: String,
}

/// The multiple of a valuation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct MultipleInput {
    /// What the multiple is applied to.
    pub metric: ValuationMetric,
    /// The low multiple, above 0 and up to 100 with up to two decimals.
    pub low: String,
    /// The high multiple, not below the low one.
    pub high: String,
}

/// `save_valuation`: a new valuation, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveValuationArgs {
    /// The valuation to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub valuation_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The valuation date, `YYYY-MM-DD`.
    pub as_at: String,
    /// Where the net debt comes from.
    pub net_debt_source: NetDebtSource,
    /// The net debt, below nil for net cash; for the typed source only.
    #[serde(default)]
    pub net_debt: Option<String>,
    /// The discounted cash flow; absent when it is not used.
    #[serde(default)]
    pub dcf: Option<DcfInput>,
    /// The multiple; absent when it is not used. At least one method is given.
    #[serde(default)]
    pub multiple: Option<MultipleInput>,
}

/// `list_valuations`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListValuationsArgs {}

/// The latest version of a valuation; amounts are two-decimal text, rates percents with two
/// decimals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ValuationRecord {
    /// The valuation, decimal text.
    pub valuation_id: String,
    /// Its name.
    pub name: String,
    /// The valuation date.
    pub as_at: String,
    /// Where the net debt comes from.
    pub net_debt_source: NetDebtSource,
    /// The typed net debt.
    pub net_debt: Option<String>,
    /// The discounted cash flow, when used.
    pub dcf: Option<DcfInput>,
    /// The multiple, when used.
    pub multiple: Option<MultipleInput>,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

/// The answer of `list_valuations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ValuationsView {
    /// The latest version of each valuation, in id order.
    pub valuations: Vec<ValuationRecord>,
    /// The forecast versions of 12 or 24 months, by forecast and version.
    pub forecasts: Vec<ForecastVersionRef>,
}

/// What one version of a valuation says: the arguments less the id and the name, normalised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ValuationDefinition {
    as_at: String,
    net_debt_source: NetDebtSource,
    net_debt: Option<String>,
    dcf: Option<DcfInput>,
    multiple: Option<MultipleInput>,
}

const VALUATIONS: Table = Table {
    latest: "SELECT v.valuation_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_valuation_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_valuation_version \
                 WHERE valuation_id = v.valuation_id) \
             ORDER BY v.valuation_id",
    next_id: "SELECT COALESCE(MAX(valuation_id), 0) + 1 FROM l5_valuation_version",
    insert: "INSERT INTO l5_valuation_version \
             (valuation_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "valuation",
};

fn record_of(stored: Stored<ValuationDefinition>) -> ValuationRecord {
    let Stored {
        id,
        version,
        name,
        saved_at,
        definition: d,
    } = stored;
    ValuationRecord {
        valuation_id: id.to_string(),
        name,
        as_at: d.as_at,
        net_debt_source: d.net_debt_source,
        net_debt: d.net_debt,
        dcf: d.dcf,
        multiple: d.multiple,
        version,
        saved_at,
    }
}

/// Whether a forecast version runs whole years: 12 or 24 months.
fn yearly(definition: &ForecastDefinition) -> bool {
    matches!(definition.months.as_str(), "12" | "24")
}

/// An amount as typed, signed, no larger than the cap either way, as `money_text`.
fn amount_text(text: &str, currency: CurrencyCode) -> Result<String, ProposalError> {
    Ok(money_text(capped(amount_of(text.trim(), currency)?)?).text)
}

/// A rate as typed, in hundredths of a percent, and written back with two decimals.
pub(super) fn rate_of(text: &str) -> Result<(i64, String), ProposalError> {
    let written = rate_text(text)?;
    let q = signed_hundredths(&written).ok_or(LedgerError::ShapeInvalid)?;
    Ok((q, written))
}

/// The discounted cash flow, normalised; each field only for its source.
fn dcf_of(
    ledger: &(impl LedgerRead + ?Sized),
    input: &DcfInput,
    currency: CurrencyCode,
) -> Result<DcfInput, ProposalError> {
    let (forecast_id, forecast_version, flows) = match (
        input.flow_source,
        &input.forecast_id,
        &input.forecast_version,
    ) {
        (FlowSource::Forecast, Some(id), Some(version)) if input.flows.is_empty() => {
            let all = versions::<ForecastDefinition>(ledger, ALL_VERSIONS, [])?;
            let found = version_of(&all, id.trim(), version.trim())?;
            if !yearly(&found.definition) {
                return Err(LedgerError::ShapeInvalid.into());
            }
            (
                Some(found.id.to_string()),
                Some(found.version.to_string()),
                Vec::new(),
            )
        }
        (FlowSource::Typed, None, None) if (1..=MAX_FLOWS).contains(&input.flows.len()) => {
            let flows = input
                .flows
                .iter()
                .map(|flow| amount_text(flow, currency))
                .collect::<Result<Vec<_>, _>>()?;
            (None, None, flows)
        }
        _ => return Err(LedgerError::ShapeInvalid.into()),
    };
    let rate = match (input.rate_source, &input.rate) {
        (RateSource::Wacc, None) => None,
        (RateSource::Typed, Some(rate)) => Some(rate_text(rate)?),
        _ => return Err(LedgerError::ShapeInvalid.into()),
    };
    let (spread, rate_spread) = rate_of(&input.rate_spread)?;
    let growth = signed_hundredths(&input.terminal_growth)
        .filter(|growth| (-MAX_GROWTH..=MAX_GROWTH).contains(growth))
        .ok_or(LedgerError::ShapeInvalid)?;
    if spread > MAX_SPREAD {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(DcfInput {
        flow_source: input.flow_source,
        forecast_id,
        forecast_version,
        flows,
        rate_source: input.rate_source,
        rate,
        rate_spread,
        terminal_growth: two_places(i128::from(growth)),
    })
}

/// The multiple, normalised: the low above nil and not above the high.
fn multiple_of(input: &MultipleInput) -> Result<MultipleInput, ProposalError> {
    let (low, low_text) = rate_of(&input.low)?;
    let (high, high_text) = rate_of(&input.high)?;
    if low <= 0 || low > high {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(MultipleInput {
        metric: input.metric,
        low: low_text,
        high: high_text,
    })
}

/// The latest version of a valuation. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number or a stored definition that does not read;
/// `NotFound` for an unknown valuation; kernel errors.
pub fn stored_valuation(
    ledger: &(impl LedgerRead + ?Sized),
    valuation_id: &str,
) -> Result<ValuationRecord, ProposalError> {
    let wanted = valuation_id.trim().parse::<i64>().map_err(shape)?;
    stored::<ValuationDefinition>(ledger, &VALUATIONS)?
        .into_iter()
        .find(|valuation| valuation.id == wanted)
        .map(record_of)
        .ok_or(ProposalError::NotFound)
}

/// The name of a forecast version and its result summed per twelve months, year 1 first, worked
/// out with the current drivers as Scenarios works out a base. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for text that is not a number or a version that does not run whole years;
/// `NotFound` for no such version; the errors of a projection that does not compute.
pub fn forecast_years(
    ledger: &LedgerConnection,
    forecast_id: &str,
    version: &str,
) -> Result<(String, Vec<Money>), ProposalError> {
    let all = versions::<ForecastDefinition>(ledger, ALL_VERSIONS, [])?;
    let found = version_of(&all, forecast_id, version)?;
    let inputs = inputs(ledger)?;
    let worked = projected(ledger, &inputs, &found.definition, None)?;
    let [_, _, result] = &worked.totals;
    if result.is_empty() || !result.len().is_multiple_of(YEAR) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let years = result
        .chunks(YEAR)
        .map(|months| {
            months
                .iter()
                .try_fold(worked.zero, |sum, month| add(sum, *month))
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(money)?;
    Ok((found.name.clone(), years))
}

/// `list_valuations`: the latest version of each valuation, and the forecast versions of 12 or
/// 24 months a discounted cash flow may read. Writes nothing.
///
/// # Errors
/// Kernel errors; `ShapeInvalid` for a stored definition that does not read.
pub fn list_valuations(
    ledger: &(impl LedgerRead + ?Sized),
    _input: &ListValuationsArgs,
) -> Result<ValuationsView, ProposalError> {
    let all = versions::<ForecastDefinition>(ledger, ALL_VERSIONS, [])?;
    Ok(ValuationsView {
        valuations: stored(ledger, &VALUATIONS)?
            .into_iter()
            .map(record_of)
            .collect(),
        forecasts: all
            .iter()
            .filter(|version| yearly(&version.definition))
            .map(version_ref)
            .collect(),
    })
}

/// `save_valuation`: a new version of a valuation (version 1 of a new one),
/// `MASTER_DATA_CHANGED`. A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, an `as_at` that is not a date, no method, a field given for a
/// source that does not use it or missing for one that does, a forecast version that does not run
/// 12 or 24 months, no typed flow or more than 10, an amount larger than the cap, a rate that is
/// not a percent from 0 to 100 with up to two decimals, a spread above 10.00, a growth outside
/// -100.00 to 100.00, a low multiple not above nil or above the high, or an id that is not a
/// number; the money error of an amount that does not parse in the book's base currency;
/// `NotFound` for an unknown valuation or forecast version. Nothing is written on a refusal.
pub fn save_valuation(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveValuationArgs,
    utc: UtcTimestamp,
) -> Result<ValuationRecord, ProposalError> {
    let currency = book(&*ledger)?.base_currency;
    let name = input.name.trim();
    let as_at = input.as_at.trim().parse::<Date>().map_err(shape)?;
    if name.is_empty() || (input.dcf.is_none() && input.multiple.is_none()) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let net_debt = match (input.net_debt_source, &input.net_debt) {
        (NetDebtSource::Treasury, None) => None,
        (NetDebtSource::Typed, Some(typed)) => Some(amount_text(typed, currency)?),
        _ => return Err(LedgerError::ShapeInvalid.into()),
    };
    let definition = ValuationDefinition {
        as_at: as_at.to_string(),
        net_debt_source: input.net_debt_source,
        net_debt,
        dcf: input
            .dcf
            .as_ref()
            .map(|dcf| dcf_of(&*ledger, dcf, currency))
            .transpose()?,
        multiple: input.multiple.as_ref().map(multiple_of).transpose()?,
    };
    let all = stored::<ValuationDefinition>(&*ledger, &VALUATIONS)?;
    let before = named(&all, input.valuation_id.as_ref())?;
    let id = save_version(ledger, actor, utc, &VALUATIONS, before, name, &definition)?;
    stored(&*ledger, &VALUATIONS)?
        .into_iter()
        .find(|valuation| valuation.id == id)
        .map(record_of)
        .ok_or(ProposalError::NotFound)
}

fn save_command(
    session: &mut Session,
    arguments: SaveValuationArgs,
    clock: &dyn Clock,
) -> Result<ValuationRecord, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_valuation(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    arguments: ListValuationsArgs,
    _clock: &dyn Clock,
) -> Result<ValuationsView, CommandError> {
    list_valuations(session.connection(), &arguments).map_err(refused)
}

/// Registers `save_valuation` and `list_valuations` on the L4 registry. `valuation_range` is
/// L6's.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_valuation(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveValuation,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::ListValuations,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )
}
