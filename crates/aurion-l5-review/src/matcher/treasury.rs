//! Treasury (v1): the borrowing facilities and the covenants a person records. They are held
//! beside the books: nothing here posts or drafts. A save adds a version; no version is edited.
//! The position (cash, headroom, covenant tests) is worked out in L6 from these records.

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{CurrencyCode, Money};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::amount_of;
use super::capital::two_places;
use super::flux::hundredths;
use super::forecast::{Stored, Table, named, save_version, shape, stored};
use crate::proposal::{ProposalError, add as add_command, refused};

/// The largest facility limit, in minor units.
const MAX_LIMIT_MINOR: i64 = 100_000_000_000_000;

/// The highest interest rate: 100.00 percent, in hundredths of a percent.
const MAX_RATE: u64 = 10_000;

/// The ratios a covenant may test: the ids of L6 `ratios::DEFS`. Keep in step with L6.
pub(super) const COVENANT_RATIOS: [&str; 8] = [
    "current_ratio",
    "quick_ratio",
    "cash_ratio",
    "receivable_days",
    "payable_days",
    "gross_margin",
    "net_margin",
    "debt_to_equity",
];

/// `save_facility`: a new facility, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveFacilityArgs {
    /// The facility to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub facility_id: Option<String>,
    /// Its name.
    pub name: String,
    /// Who lends.
    pub lender: String,
    /// The most that may be drawn, above zero.
    pub limit: String,
    /// What is drawn, as typed; blank means nothing. Not above the limit.
    pub drawn: String,
    /// The date the drawn amount was true, `YYYY-MM-DD`.
    pub drawn_as_at: String,
    /// The interest rate, a percent a year from 0 to 100 with up to two decimals.
    pub interest_rate: String,
    /// The last day of the facility, `YYYY-MM-DD`.
    pub maturity: String,
    /// Whether the facility counts in the position.
    pub enabled: bool,
}

/// How a covenant compares the ratio with its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CovenantComparison {
    /// The ratio must be the threshold or more.
    AtLeast,
    /// The ratio must be the threshold or less.
    AtMost,
}

/// `save_covenant`: a new covenant, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveCovenantArgs {
    /// The covenant to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub covenant_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The ratio it tests, an id of the ratio set.
    pub ratio_id: String,
    /// How the ratio is compared.
    pub comparison: CovenantComparison,
    /// The threshold, nil or above, with up to two decimals.
    pub threshold: String,
    /// Whether the covenant is tested.
    pub enabled: bool,
}

/// The latest version of a facility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FacilityRecord {
    /// The facility, decimal text.
    pub facility_id: String,
    /// Its name.
    pub name: String,
    /// Who lends.
    pub lender: String,
    /// The limit, two decimals.
    pub limit: String,
    /// What is drawn, two decimals.
    pub drawn: String,
    /// The date the drawn amount was true.
    pub drawn_as_at: String,
    /// The interest rate, a percent with two decimals.
    pub interest_rate: String,
    /// The last day of the facility.
    pub maturity: String,
    /// Whether the facility counts in the position.
    pub enabled: bool,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

/// The latest version of a covenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CovenantRecord {
    /// The covenant, decimal text.
    pub covenant_id: String,
    /// Its name.
    pub name: String,
    /// The ratio it tests.
    pub ratio_id: String,
    /// How the ratio is compared.
    pub comparison: CovenantComparison,
    /// The threshold, two decimals.
    pub threshold: String,
    /// Whether the covenant is tested.
    pub enabled: bool,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

/// The latest version of every facility and covenant, each in id order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreasuryRecords {
    /// The facilities.
    pub facilities: Vec<FacilityRecord>,
    /// The covenants.
    pub covenants: Vec<CovenantRecord>,
}

/// What one version of a facility says; amounts are `money_text` in the base currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FacilityDefinition {
    lender: String,
    limit: String,
    drawn: String,
    drawn_as_at: String,
    interest_rate: String,
    maturity: String,
    enabled: bool,
}

/// What one version of a covenant says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CovenantDefinition {
    ratio_id: String,
    comparison: CovenantComparison,
    threshold: String,
    enabled: bool,
}

const FACILITIES: Table = Table {
    latest: "SELECT v.facility_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_facility_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_facility_version \
                 WHERE facility_id = v.facility_id) \
             ORDER BY v.facility_id",
    next_id: "SELECT COALESCE(MAX(facility_id), 0) + 1 FROM l5_facility_version",
    insert: "INSERT INTO l5_facility_version \
             (facility_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "facility",
};

const COVENANTS: Table = Table {
    latest: "SELECT v.covenant_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_covenant_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_covenant_version \
                 WHERE covenant_id = v.covenant_id) \
             ORDER BY v.covenant_id",
    next_id: "SELECT COALESCE(MAX(covenant_id), 0) + 1 FROM l5_covenant_version",
    insert: "INSERT INTO l5_covenant_version \
             (covenant_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "covenant",
};

/// A date as typed, checked and written back in its one form.
fn date_text(text: &str) -> Result<String, ProposalError> {
    Ok(text.trim().parse::<Date>().map_err(shape)?.to_string())
}

/// An amount as typed; blank means nothing.
fn amount_or_nil(text: &str, currency: CurrencyCode) -> Result<Money, ProposalError> {
    match text.trim() {
        "" => Ok(Money { minor: 0, currency }),
        typed => amount_of(typed, currency),
    }
}

fn facility_record(stored: Stored<FacilityDefinition>) -> FacilityRecord {
    let Stored {
        id,
        version,
        name,
        saved_at,
        definition: d,
    } = stored;
    FacilityRecord {
        facility_id: id.to_string(),
        name,
        lender: d.lender,
        limit: d.limit,
        drawn: d.drawn,
        drawn_as_at: d.drawn_as_at,
        interest_rate: d.interest_rate,
        maturity: d.maturity,
        enabled: d.enabled,
        version,
        saved_at,
    }
}

fn covenant_record(stored: Stored<CovenantDefinition>) -> CovenantRecord {
    let Stored {
        id,
        version,
        name,
        saved_at,
        definition: d,
    } = stored;
    CovenantRecord {
        covenant_id: id.to_string(),
        name,
        ratio_id: d.ratio_id,
        comparison: d.comparison,
        threshold: d.threshold,
        enabled: d.enabled,
        version,
        saved_at,
    }
}

/// The latest version of every facility and covenant. Writes nothing.
///
/// # Errors
/// Kernel errors; `ShapeInvalid` for a stored definition that does not read.
pub fn stored_treasury(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<TreasuryRecords, ProposalError> {
    Ok(TreasuryRecords {
        facilities: stored(ledger, &FACILITIES)?
            .into_iter()
            .map(facility_record)
            .collect(),
        covenants: stored(ledger, &COVENANTS)?
            .into_iter()
            .map(covenant_record)
            .collect(),
    })
}

/// `save_facility`: a new version of a facility (version 1 of a new one), `MASTER_DATA_CHANGED`.
/// A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name or lender, a limit not above zero or above the cap, a drawn
/// amount below zero or above the limit, a date that does not parse, a blank rate or one that is
/// not a percent from 0 to 100 with up to two decimals, or an id that is not a number; the money
/// error of an amount that does not parse in the book's base currency; `NotFound` for an unknown
/// facility. Nothing is written on a refusal.
pub fn save_facility(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveFacilityArgs,
    utc: UtcTimestamp,
) -> Result<FacilityRecord, ProposalError> {
    let currency = book(&*ledger)?.base_currency;
    let name = input.name.trim();
    let limit = amount_or_nil(&input.limit, currency)?;
    let drawn = amount_or_nil(&input.drawn, currency)?;
    let rate = hundredths(&input.interest_rate).ok_or(LedgerError::ShapeInvalid)?;
    if name.is_empty()
        || input.lender.trim().is_empty()
        || !(1..=MAX_LIMIT_MINOR).contains(&limit.minor)
        || !(0..=limit.minor).contains(&drawn.minor)
        // A blank rate parses as nil for flux; here it is a missing rate.
        || input.interest_rate.trim().is_empty()
        || rate > MAX_RATE
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let definition = FacilityDefinition {
        lender: input.lender.trim().to_owned(),
        limit: money_text(limit).text,
        drawn: money_text(drawn).text,
        drawn_as_at: date_text(&input.drawn_as_at)?,
        interest_rate: two_places(i128::from(rate)),
        maturity: date_text(&input.maturity)?,
        enabled: input.enabled,
    };
    let all = stored::<FacilityDefinition>(&*ledger, &FACILITIES)?;
    let before = named(&all, input.facility_id.as_ref())?;
    let id = save_version(ledger, actor, utc, &FACILITIES, before, name, &definition)?;
    stored(&*ledger, &FACILITIES)?
        .into_iter()
        .find(|facility| facility.id == id)
        .map(facility_record)
        .ok_or(ProposalError::NotFound)
}

/// `save_covenant`: a new version of a covenant (version 1 of a new one), `MASTER_DATA_CHANGED`.
/// A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, a ratio outside the ratio set, a blank threshold or one that is
/// not a number with up to two decimals, or an id that is not a number; `NotFound` for an unknown
/// covenant. Nothing is written on a refusal.
// shortcut: thresholds below nil are refused; allow a sign when a covenant needs one.
pub fn save_covenant(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveCovenantArgs,
    utc: UtcTimestamp,
) -> Result<CovenantRecord, ProposalError> {
    let name = input.name.trim();
    let threshold = hundredths(&input.threshold).ok_or(LedgerError::ShapeInvalid)?;
    if name.is_empty()
        || !COVENANT_RATIOS.contains(&input.ratio_id.as_str())
        || input.threshold.trim().is_empty()
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let definition = CovenantDefinition {
        ratio_id: input.ratio_id.clone(),
        comparison: input.comparison,
        threshold: two_places(i128::from(threshold)),
        enabled: input.enabled,
    };
    let all = stored::<CovenantDefinition>(&*ledger, &COVENANTS)?;
    let before = named(&all, input.covenant_id.as_ref())?;
    let id = save_version(ledger, actor, utc, &COVENANTS, before, name, &definition)?;
    stored(&*ledger, &COVENANTS)?
        .into_iter()
        .find(|covenant| covenant.id == id)
        .map(covenant_record)
        .ok_or(ProposalError::NotFound)
}

fn save_facility_command(
    session: &mut Session,
    arguments: SaveFacilityArgs,
    clock: &dyn Clock,
) -> Result<FacilityRecord, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_facility(ledger, actor, &arguments, utc).map_err(refused)
}

fn save_covenant_command(
    session: &mut Session,
    arguments: SaveCovenantArgs,
    clock: &dyn Clock,
) -> Result<CovenantRecord, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_covenant(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers `save_facility` and `save_covenant` on the L4 registry. `treasury_position` is L6's.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_treasury(commands: &mut Commands) -> Result<(), CommandError> {
    let writers: &'static [Role] = &[Role::Owner, Role::Reviewer, Role::Preparer];
    add_command(
        commands,
        CommandName::SaveFacility,
        writers,
        save_facility_command,
    )?;
    add_command(
        commands,
        CommandName::SaveCovenant,
        writers,
        save_covenant_command,
    )
}
