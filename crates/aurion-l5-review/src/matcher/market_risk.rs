//! Market risk (v1): which facilities bear a fixed rate and which a floating one, as one map a
//! person keeps, and the yearly cost of a rate shock on the floating debt in use. The shock is the
//! person's; no rate is fetched. The books are single-currency, so there is no currency exposure.
//! Nothing here posts, drafts or approves. A save adds a version of the map; no version is edited.

use std::collections::BTreeMap;
use std::str::FromStr;

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{Money, MoneyError, add};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::flux::hundredths;
use super::forecast::{Table, save_version, scaled, shape, stored};
use super::treasury::{FacilityRecord, stored_treasury};
use crate::proposal::{ProposalError, add as add_command, refused};

/// The name of the one map.
const NAME: &str = "Facility rate basis";

/// The largest shock: 10,000 basis points, a hundred percent.
const MAX_SHOCK: u64 = 10_000;

/// Whether a facility's rate is fixed or moves with the market.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RateBasis {
    /// The rate does not move with the market.
    Fixed,
    /// The rate moves with the market; it is shocked.
    Floating,
}

/// `save_rate_basis`: mark one facility fixed or floating, as a new version of the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveRateBasisArgs {
    /// The facility, decimal text.
    pub facility_id: String,
    /// Its basis.
    pub basis: RateBasis,
}

/// The answer of `save_rate_basis`: the current version of the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RateBasisSavedView {
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

/// `market_risk`: the date and the shock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct MarketRiskArgs {
    /// `YYYY-MM-DD`.
    pub as_at: String,
    /// The rate shock in basis points, whole, 0 to 10,000.
    pub shock_bp: String,
}

/// One facility with its basis and, when counted, its yearly cost of the shock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RateLine {
    /// The facility, decimal text.
    pub facility_id: String,
    /// Its name.
    pub name: String,
    /// Who lends.
    pub lender: String,
    /// Its basis; absent when not marked.
    pub basis: Option<RateBasis>,
    /// What is drawn, as typed under Treasury.
    pub drawn: String,
    /// The interest rate, a percent with two decimals.
    pub interest_rate: String,
    /// The yearly cost if rates rise by the shock; present when counted.
    pub up: Option<String>,
    /// The yearly cost if rates fall by the shock, stopping at a nil rate; present when counted.
    pub down: Option<String>,
}

/// The answer of `market_risk`. Every amount is in `currency`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MarketRiskView {
    /// The date read at, `YYYY-MM-DD`.
    pub as_at: String,
    /// The shock in basis points.
    pub shock_bp: String,
    /// The book's base currency.
    pub currency: String,
    /// The current version of the basis map; 0 when none is saved.
    pub basis_version: u32,
    /// The drawn amounts of the counted facilities: floating, enabled and not matured.
    pub floating_drawn: String,
    /// The counted lines' `up`, added.
    pub up: String,
    /// The counted lines' `down`, added.
    pub down: String,
    /// The enabled facilities not matured whose basis is not marked.
    pub unmarked: u32,
    /// Every facility, in id order.
    pub facilities: Vec<RateLine>,
    /// Why there is no currency exposure.
    pub currency_note: String,
}

/// What one version of the map says: the basis of each marked facility, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct BasisDefinition {
    bases: BTreeMap<String, RateBasis>,
}

const BASES: Table = Table {
    latest: "SELECT v.map_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_rate_basis_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_rate_basis_version \
                 WHERE map_id = v.map_id) \
             ORDER BY v.map_id",
    next_id: "SELECT COALESCE(MAX(map_id), 0) + 1 FROM l5_rate_basis_version",
    insert: "INSERT INTO l5_rate_basis_version \
             (map_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "rate_basis",
};

/// The yearly cost of a rise and of a fall of `shock` basis points on `drawn`, at `rate`
/// hundredths of a percent (a basis point each): each the exact product rounded once to the minor
/// unit, the midpoint away from zero. The fall stops at a nil rate.
fn shocked(drawn: Money, rate: u64, shock: u64) -> Result<[Money; 2], MoneyError> {
    let points = |value: u64| i64::try_from(value).map_err(|_| MoneyError::Overflow);
    Ok([
        scaled(drawn, points(shock)?)?,
        scaled(drawn, -points(shock.min(rate))?)?,
    ])
}

/// Every facility as a line, the counted totals (drawn, up, down) and how many facilities in use
/// are not marked. A facility is counted when it is floating, enabled and not matured at `as_at`.
// shortcut: a full year on the drawn amount as typed, whatever the maturity; pro-rate to maturity when asked.
fn exposure(
    facilities: &[FacilityRecord],
    bases: &BTreeMap<String, RateBasis>,
    as_at: Date,
    shock: u64,
    zero: Money,
) -> Result<(Vec<RateLine>, [Money; 3], u32), ProposalError> {
    let mut lines = Vec::with_capacity(facilities.len());
    let mut totals = [zero; 3];
    let mut unmarked = 0_u32;
    for facility in facilities {
        let basis = bases.get(&facility.facility_id).copied();
        let in_use =
            facility.enabled && Date::from_str(&facility.maturity).map_err(shape)? >= as_at;
        if in_use && basis.is_none() {
            unmarked = unmarked.saturating_add(1);
        }
        let (mut up, mut down) = (None, None);
        if in_use && basis == Some(RateBasis::Floating) {
            let drawn = amount_of(&facility.drawn, zero.currency)?;
            let rate = hundredths(&facility.interest_rate).ok_or(LedgerError::ShapeInvalid)?;
            let [rise, fall] = shocked(drawn, rate, shock).map_err(money)?;
            for (total, amount) in totals.iter_mut().zip([drawn, rise, fall]) {
                *total = add(*total, amount).map_err(money)?;
            }
            up = Some(money_text(rise).text);
            down = Some(money_text(fall).text);
        }
        lines.push(RateLine {
            facility_id: facility.facility_id.clone(),
            name: facility.name.clone(),
            lender: facility.lender.clone(),
            basis,
            drawn: facility.drawn.clone(),
            interest_rate: facility.interest_rate.clone(),
            up,
            down,
        });
    }
    Ok((lines, totals, unmarked))
}

/// `save_rate_basis`: a new version of the map with the facility marked (version 1 of the first),
/// `MASTER_DATA_CHANGED` on `rate_basis:1`. A save equal to the current version writes nothing.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number; `NotFound` for an unknown facility. Nothing is
/// written on a refusal.
fn save_rate_basis(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveRateBasisArgs,
    utc: UtcTimestamp,
) -> Result<RateBasisSavedView, ProposalError> {
    let id = input.facility_id.trim().parse::<i64>().map_err(shape)?.to_string();
    if !stored_treasury(&*ledger)?
        .facilities
        .iter()
        .any(|facility| facility.facility_id == id)
    {
        return Err(ProposalError::NotFound);
    }
    let all = stored::<BasisDefinition>(&*ledger, &BASES)?;
    let mut definition = all
        .first()
        .map(|current| current.definition.clone())
        .unwrap_or_default();
    definition.bases.insert(id, input.basis);
    save_version(ledger, actor, utc, &BASES, all.first(), NAME, &definition)?;
    stored::<BasisDefinition>(&*ledger, &BASES)?
        .into_iter()
        .next()
        .map(|current| RateBasisSavedView {
            version: current.version,
            saved_at: current.saved_at,
        })
        .ok_or(ProposalError::NotFound)
}

/// `market_risk`: every facility with its basis, and the yearly cost of the shock on the floating
/// debt in use as at a date. Writes nothing.
fn market_risk(
    ledger: &LedgerConnection,
    input: &MarketRiskArgs,
) -> Result<MarketRiskView, ProposalError> {
    let as_at = Date::from_str(&input.as_at).map_err(shape)?;
    let shock = input.shock_bp.trim().parse::<u64>().map_err(shape)?;
    if shock > MAX_SHOCK {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let currency = book(ledger)?.base_currency;
    let facilities = stored_treasury(ledger)?.facilities;
    let (basis_version, bases) = stored::<BasisDefinition>(ledger, &BASES)?
        .into_iter()
        .next()
        .map_or((0, BTreeMap::new()), |current| {
            (current.version, current.definition.bases)
        });
    let zero = Money { minor: 0, currency };
    let (facilities, [floating_drawn, up, down], unmarked) =
        exposure(&facilities, &bases, as_at, shock, zero)?;
    let code = currency.alpha3();
    // shortcut: documents refuse a non-base currency and txn_currency is never written; add exposure from open items, with typed rates, when foreign-currency documents land.
    Ok(MarketRiskView {
        as_at: as_at.to_string(),
        shock_bp: shock.to_string(),
        currency: code.to_owned(),
        basis_version,
        floating_drawn: money_text(floating_drawn).text,
        up: money_text(up).text,
        down: money_text(down).text,
        unmarked,
        facilities,
        currency_note: format!(
            "The books are single-currency: every amount is in {code}, so there is no currency exposure to shock."
        ),
    })
}

fn save_command(
    session: &mut Session,
    arguments: SaveRateBasisArgs,
    clock: &dyn Clock,
) -> Result<RateBasisSavedView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_rate_basis(ledger, actor, &arguments, utc).map_err(refused)
}

fn view_command(
    session: &mut Session,
    arguments: MarketRiskArgs,
    _clock: &dyn Clock,
) -> Result<MarketRiskView, CommandError> {
    market_risk(session.connection(), &arguments).map_err(refused)
}

/// Registers `save_rate_basis` and `market_risk` on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_market_risk(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveRateBasis,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::MarketRisk,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        view_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::MoneyText;

    fn facility(id: &str, drawn: &str, rate: &str, maturity: &str, enabled: bool) -> FacilityRecord {
        FacilityRecord {
            facility_id: id.to_owned(),
            name: format!("Facility {id}"),
            lender: "Bank".to_owned(),
            limit: "100000.00".to_owned(),
            drawn: drawn.to_owned(),
            drawn_as_at: "2030-01-01".to_owned(),
            interest_rate: rate.to_owned(),
            maturity: maturity.to_owned(),
            enabled,
            version: 1,
            saved_at: "2030-01-01T00:00:00Z".to_owned(),
        }
    }

    #[test]
    fn rate_exposure_figures() {
        let zero = aurion_money::parse(&MoneyText {
            text: "0.00".to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("an amount");
        let facilities = [
            facility("1", "1000.00", "0.40", "2031-12-31", true),
            facility("2", "0.50", "3.00", "2031-12-31", true),
            facility("3", "500.00", "5.00", "2031-12-31", true),
            facility("4", "800.00", "4.00", "2030-06-29", true),
            facility("5", "900.00", "4.00", "2031-12-31", false),
            facility("6", "700.00", "4.00", "2031-12-31", true),
        ];
        let bases = BTreeMap::from([
            ("1".to_owned(), RateBasis::Floating),
            ("2".to_owned(), RateBasis::Floating),
            ("3".to_owned(), RateBasis::Fixed),
            ("4".to_owned(), RateBasis::Floating),
            ("5".to_owned(), RateBasis::Floating),
        ]);
        let as_at = Date::from_str("2030-06-30").expect("a date");
        let (lines, totals, unmarked) =
            exposure(&facilities, &bases, as_at, 100, zero).expect("the exposure");
        let shocks: Vec<_> = lines
            .iter()
            .map(|line| (line.up.as_deref(), line.down.as_deref()))
            .collect();
        assert_eq!(
            shocks,
            [
                (Some("10.00"), Some("-4.00")),
                (Some("0.01"), Some("-0.01")),
                (None, None),
                (None, None),
                (None, None),
                (None, None),
            ]
        );
        assert_eq!(lines[5].basis, None);
        assert_eq!(
            totals.map(|total| money_text(total).text),
            ["1000.50", "10.01", "-4.01"]
        );
        assert_eq!(unmarked, 1);
    }
}
