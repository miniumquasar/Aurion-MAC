//! Capital projects (v1): the appraisal of a project a person recorded as yearly cash flows and a
//! discount rate. The net present value, the internal rate of return, the payback and the
//! profitability index are worked out here, with `Decimal` and integers only. It is held beside
//! the books: nothing here posts or drafts. A save adds a version; no version is edited.

use std::cmp::Ordering;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{
    CurrencyCode, Decimal, Money, MoneyError, RoundingMode, RoundingUnit, add, mul, round,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::flux::hundredths;
use crate::proposal::{ProposalError, add as add_command, digest_of, refused};

/// The highest discount rate: 100.00 percent, in hundredths of a percent.
const MAX_RATE: u64 = 10_000;

/// The most periods a project has, period 0 included.
const MAX_FLOWS: usize = 51;

/// The largest cash flow of one period, in minor units. With the rate and period caps it keeps
/// every product and sum exact.
const MAX_FLOW_MINOR: u64 = 100_000_000_000;

/// The upper bound of the search for the internal rate, in millionths: 1000.00 percent.
const MAX_IRR: i64 = 10_000_000;

/// `save_capital_project`: a new project, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveCapitalProjectArgs {
    /// The project to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub project_id: Option<String>,
    /// Its name.
    pub name: String,
    /// The discount rate, a percent a year from 0 to 100 with up to two decimals.
    pub discount_rate: String,
    /// The cash flow of each period, period 0 first; 2 to 51 of them. Period 0 is the outlay,
    /// below zero; blank means nothing.
    pub flows: Vec<String>,
    /// Whether the project is ranked.
    pub enabled: bool,
}

/// `list_capital_projects`: every project, appraised, and the ranking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListCapitalProjectsArgs {}

/// One figure of an appraisal, with the assumption it rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CapitalResult {
    /// The figure, as text.
    pub value: String,
    /// The assumption, as a sentence.
    pub basis: String,
}

/// One period of an appraisal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CapitalFlowRow {
    /// The period, from 0.
    pub period: u32,
    /// The cash flow of the period.
    pub cash_flow: String,
    /// The discount factor, to six decimals.
    pub factor: String,
    /// The cash flow at the factor, rounded to the minor unit.
    pub present_value: String,
    /// The cash flows up to the period, not discounted.
    pub cumulative: String,
}

/// The latest version of a project, appraised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CapitalProjectView {
    /// The project, decimal text.
    pub project_id: String,
    /// Its name.
    pub name: String,
    /// The discount rate, a percent with two decimals.
    pub discount_rate: String,
    /// The cash flow of each period, period 0 first.
    pub flows: Vec<String>,
    /// Whether the project is ranked.
    pub enabled: bool,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
    /// The sum of the present values.
    pub npv: CapitalResult,
    /// The rate at which the net present value is nil.
    pub irr: CapitalResult,
    /// The years until the cash flows, not discounted, cover the outlay.
    pub payback: CapitalResult,
    /// The present value of periods 1 onward for each unit of the outlay.
    pub profitability_index: CapitalResult,
    /// One row a period.
    pub table: Vec<CapitalFlowRow>,
}

/// One project in the ranking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CapitalRankRow {
    /// The place, from 1.
    pub rank: u32,
    /// The project, decimal text.
    pub project_id: String,
    /// Its name.
    pub name: String,
    /// Its profitability index.
    pub profitability_index: String,
    /// Its net present value.
    pub npv: String,
    /// Its internal rate of return.
    pub irr: String,
}

/// The answer of `list_capital_projects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CapitalProjectsView {
    /// The latest version of each project, in id order.
    pub projects: Vec<CapitalProjectView>,
    /// The switched-on projects, by profitability index, then net present value.
    pub ranking: Vec<CapitalRankRow>,
}

/// What one version of a project says. Each flow is `money_text` in the book's base currency;
/// the rate is a percent with two decimals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CapitalDefinition {
    discount_rate: String,
    flows: Vec<String>,
    enabled: bool,
}

/// The latest version of a project as stored, with its rate in hundredths of a percent and its
/// flows parsed.
struct StoredProject {
    project_id: i64,
    version: u32,
    name: String,
    saved_at: String,
    definition: CapitalDefinition,
    rate: u64,
    flows: Vec<Money>,
}

/// The figures of an appraisal that the view and the ranking are both made from.
struct Figures {
    factors: Vec<Decimal>,
    present: Vec<Money>,
    npv: Money,
    /// The present values of periods 1 onward, in minor units.
    inflows: i128,
    /// The outlay of period 0 as a positive number of minor units.
    outlay: i128,
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

/// A count of hundredths as text with two decimals.
#[must_use]
pub fn two_places(q: i128) -> String {
    let sign = if q < 0 { "-" } else { "" };
    let size = q.unsigned_abs();
    format!("{sign}{}.{:02}", size / 100, size % 100)
}

/// The discount factor of each period: 1 for period 0, then the one before divided by one plus
/// the rate, kept to 16 decimal places, half-even, at each step.
#[must_use]
pub fn factors(rate: Decimal, periods: usize) -> Option<Vec<Decimal>> {
    let divisor = Decimal::ONE.checked_add(rate)?;
    let mut all = Vec::with_capacity(periods);
    let mut factor = Decimal::ONE;
    for period in 0..periods {
        if period > 0 {
            factor = factor.checked_div(divisor)?.round_dp(16);
        }
        all.push(factor);
    }
    Some(all)
}

/// The net present value before any rounding to the minor unit.
fn unrounded_npv(flows: &[Money], factors: &[Decimal]) -> Result<Decimal, MoneyError> {
    flows
        .iter()
        .zip(factors)
        .try_fold(Decimal::ZERO, |sum, (flow, factor)| {
            sum.checked_add(mul(*flow, *factor)?.amount())
                .ok_or(MoneyError::Overflow)
        })
}

/// How many times the flows change sign, the nil ones left out.
fn sign_changes(flows: &[Money]) -> usize {
    let signs: Vec<bool> = flows
        .iter()
        .filter(|flow| flow.minor != 0)
        .map(|flow| flow.minor > 0)
        .collect();
    signs.windows(2).filter(|pair| pair[0] != pair[1]).count()
}

/// The internal rate of return as text: the rate at which the net present value is nil, found
/// by bisection on millionths to 0.0001 of a percentage point.
// shortcut: a rate below nil is reported as "below 0.00%", not found; widen the lower bound when asked.
fn irr_text(flows: &[Money]) -> Result<String, MoneyError> {
    if sign_changes(flows) != 1 {
        return Ok("no single rate".to_owned());
    }
    let sign = |k: i64| -> Result<Ordering, MoneyError> {
        let factors = factors(Decimal::new(k, 6), flows.len()).ok_or(MoneyError::Overflow)?;
        Ok(unrounded_npv(flows, &factors)?.cmp(&Decimal::ZERO))
    };
    match sign(0)? {
        Ordering::Less => return Ok("below 0.00%".to_owned()),
        Ordering::Equal => return Ok("0.00%".to_owned()),
        Ordering::Greater => {}
    }
    if sign(MAX_IRR)? == Ordering::Greater {
        return Ok("above 1000.00%".to_owned());
    }
    let (mut lo, mut hi) = (0, MAX_IRR);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if sign(mid)? == Ordering::Greater {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(format!("{}%", two_places(i128::from((hi + 50) / 100))))
}

/// `n` over `d` in hundredths, the midpoint away from zero. `d` is above zero.
fn hundredths_of(n: i128, d: i128) -> i128 {
    let q = (200 * n.abs() + d) / (2 * d);
    if n < 0 { -q } else { q }
}

/// The payback as text: the years until the running total of the flows, not discounted, is no
/// longer below zero, the last year taken in proportion.
fn payback_text(flows: &[Money]) -> String {
    let mut before = 0_i128;
    for (period, flow) in flows.iter().enumerate() {
        let after = before + i128::from(flow.minor);
        if period >= 1 && after >= 0 {
            let years = i128::try_from(period - 1).unwrap_or(i128::MAX);
            let q = years * 100 + hundredths_of(-before, i128::from(flow.minor));
            return format!("{} years", two_places(q));
        }
        before = after;
    }
    "not paid back".to_owned()
}

/// The better project first: the higher profitability index, compared by cross-multiplying,
/// then the higher net present value.
fn rank_order(a: &Figures, b: &Figures) -> Ordering {
    (b.inflows * a.outlay)
        .cmp(&(a.inflows * b.outlay))
        .then(b.npv.minor.cmp(&a.npv.minor))
}

/// The factors, the present value of each period rounded half-up to the minor unit, and their
/// sum: the net present value is the sum of the rounded values, so the table adds up.
fn figures(project: &StoredProject) -> Result<Figures, MoneyError> {
    let rate = Decimal::new(
        i64::try_from(project.rate).map_err(|_| MoneyError::Overflow)?,
        4,
    );
    let factors = factors(rate, project.flows.len()).ok_or(MoneyError::Overflow)?;
    let present = project
        .flows
        .iter()
        .zip(&factors)
        .map(|(flow, factor)| {
            round(
                mul(*flow, *factor)?,
                RoundingMode::HalfUp,
                RoundingUnit::MinorUnit,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let first = present.first().copied().ok_or(MoneyError::InvalidAmount)?;
    let npv = present.iter().skip(1).try_fold(first, |sum, value| add(sum, *value))?;
    Ok(Figures {
        factors,
        inflows: i128::from(npv.minor) - i128::from(first.minor),
        outlay: -i128::from(first.minor),
        present,
        npv,
    })
}

/// The view of a project from its figures.
fn view(project: &StoredProject, figures: &Figures) -> Result<CapitalProjectView, MoneyError> {
    let definition = &project.definition;
    let mut cumulative = Money {
        minor: 0,
        currency: figures.npv.currency,
    };
    let mut table = Vec::with_capacity(project.flows.len());
    for (period, ((flow, factor), present)) in project
        .flows
        .iter()
        .zip(&figures.factors)
        .zip(&figures.present)
        .enumerate()
    {
        cumulative = add(cumulative, *flow)?;
        table.push(CapitalFlowRow {
            period: u32::try_from(period).map_err(|_| MoneyError::Overflow)?,
            cash_flow: money_text(*flow).text,
            factor: format!("{:.6}", factor.round_dp(6)),
            present_value: money_text(*present).text,
            cumulative: money_text(cumulative).text,
        });
    }
    let changes = sign_changes(&project.flows);
    let irr_basis = if changes == 1 {
        "The rate at which the net present value is nil, sought between 0.00% and 1000.00%; \
         it assumes each cash flow is reinvested at that rate."
            .to_owned()
    } else {
        format!("The cash flows change sign {changes} times, so no single rate exists.")
    };
    Ok(CapitalProjectView {
        project_id: project.project_id.to_string(),
        name: project.name.clone(),
        discount_rate: definition.discount_rate.clone(),
        flows: definition.flows.clone(),
        enabled: definition.enabled,
        version: project.version,
        saved_at: project.saved_at.clone(),
        npv: CapitalResult {
            value: money_text(figures.npv).text,
            basis: format!(
                "Each cash flow falls at the end of its year and is discounted at {}% a year; \
                 period 0 is not discounted.",
                definition.discount_rate
            ),
        },
        irr: CapitalResult {
            value: irr_text(&project.flows)?,
            basis: irr_basis,
        },
        payback: CapitalResult {
            value: payback_text(&project.flows),
            basis: "Not discounted; each year's cash flow arrives evenly through the year."
                .to_owned(),
        },
        profitability_index: CapitalResult {
            value: if figures.outlay > 0 {
                two_places(hundredths_of(figures.inflows, figures.outlay))
            } else {
                String::new()
            },
            basis: "The present value of periods 1 onward for each 1.00 of the period 0 outlay; \
                    above 1.00 adds value."
                .to_owned(),
        },
        table,
    })
}

/// The appraisal of a project.
fn appraise(project: &StoredProject) -> Result<CapitalProjectView, MoneyError> {
    view(project, &figures(project)?)
}

/// The latest version of each project, in id order.
fn stored_projects(
    ledger: &(impl LedgerRead + ?Sized),
    currency: CurrencyCode,
) -> Result<Vec<StoredProject>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT v.project_id, v.version, v.name, v.saved_at, v.definition \
         FROM l5_capital_project_version AS v \
         WHERE v.version = (SELECT MAX(version) FROM l5_capital_project_version \
             WHERE project_id = v.project_id) \
         ORDER BY v.project_id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(project_id, version, name, saved_at, definition)| {
            let definition: CapitalDefinition =
                serde_json::from_str(&definition).map_err(shape)?;
            Ok(StoredProject {
                project_id,
                version,
                name,
                saved_at,
                rate: hundredths(&definition.discount_rate).ok_or(LedgerError::ShapeInvalid)?,
                flows: definition
                    .flows
                    .iter()
                    .map(|flow| amount_of(flow, currency))
                    .collect::<Result<_, _>>()?,
                definition,
            })
        })
        .collect()
}

/// `list_capital_projects`: the latest version of each project, appraised, and the switched-on
/// ones ranked by profitability index, then net present value, then name, then id. Writes
/// nothing.
///
/// # Errors
/// Kernel errors.
pub fn list_capital_projects(
    ledger: &(impl LedgerRead + ?Sized),
    _input: &ListCapitalProjectsArgs,
) -> Result<CapitalProjectsView, ProposalError> {
    let currency = book(ledger)?.base_currency;
    let stored = stored_projects(ledger, currency)?;
    let mut projects = Vec::with_capacity(stored.len());
    let mut ranked = Vec::new();
    for project in &stored {
        let figures = figures(project).map_err(money)?;
        let appraised = view(project, &figures).map_err(money)?;
        if project.definition.enabled {
            ranked.push((project.project_id, figures, appraised.clone()));
        }
        projects.push(appraised);
    }
    ranked.sort_by(|a, b| {
        rank_order(&a.1, &b.1)
            .then_with(|| a.2.name.cmp(&b.2.name))
            .then(a.0.cmp(&b.0))
    });
    let ranking = ranked
        .into_iter()
        .zip(1_u32..)
        .map(|((_, _, project), rank)| CapitalRankRow {
            rank,
            project_id: project.project_id,
            name: project.name,
            profitability_index: project.profitability_index.value,
            npv: project.npv.value,
            irr: project.irr.value,
        })
        .collect();
    Ok(CapitalProjectsView { projects, ranking })
}

/// `save_capital_project`: a new version of a project (version 1 of a new one),
/// `MASTER_DATA_CHANGED`. A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, a rate that is not a percent from 0 to 100 with up to two
/// decimals, fewer than 2 or more than 51 flows, a flow larger than the cap, a period 0 that is
/// not below zero, or an id that is not a number; the money error of a flow that does not parse
/// in the book's base currency; `NotFound` for an unknown project. Nothing is written on a
/// refusal.
pub fn save_capital_project(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveCapitalProjectArgs,
    utc: UtcTimestamp,
) -> Result<CapitalProjectView, ProposalError> {
    let currency = book(&*ledger)?.base_currency;
    let name = input.name.trim();
    let rate = hundredths(&input.discount_rate).ok_or(LedgerError::ShapeInvalid)?;
    let flows = input
        .flows
        .iter()
        .map(|flow| match flow.trim() {
            "" => Ok(Money { minor: 0, currency }),
            typed => amount_of(typed, currency),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if name.is_empty()
        // A blank rate parses as nil for flux; here it is a missing rate.
        || input.discount_rate.trim().is_empty()
        || rate > MAX_RATE
        || !(2..=MAX_FLOWS).contains(&flows.len())
        || flows
            .iter()
            .any(|flow| flow.minor.unsigned_abs() > MAX_FLOW_MINOR)
        || flows.first().is_none_or(|outlay| outlay.minor >= 0)
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let definition = CapitalDefinition {
        discount_rate: format!("{}.{:02}", rate / 100, rate % 100),
        flows: flows.iter().map(|flow| money_text(*flow).text).collect(),
        enabled: input.enabled,
    };

    let stored = stored_projects(&*ledger, currency)?;
    let before = match &input.project_id {
        Some(text) => {
            let wanted = text.parse::<i64>().map_err(shape)?;
            Some(
                stored
                    .iter()
                    .find(|project| project.project_id == wanted)
                    .ok_or(ProposalError::NotFound)?,
            )
        }
        None => None,
    };
    if let Some(latest) = before
        && latest.name == name
        && latest.definition == definition
    {
        return appraise(latest).map_err(money);
    }

    let text = serde_json::to_string(&definition).map_err(shape)?;
    let saved_at = utc.to_string();
    let record = |version: u32, name: &str, definition: &CapitalDefinition| {
        digest_of(&json!({"version": version, "name": name, "definition": definition}))
    };
    let project_id = with_unit(ledger, actor, LayerTag::L5, |unit| {
        let (project_id, version) = match before {
            Some(latest) => (latest.project_id, latest.version.saturating_add(1)),
            None => (
                unit.sql().query_row(
                    "SELECT COALESCE(MAX(project_id), 0) + 1 FROM l5_capital_project_version",
                    [],
                    |row| row.get::<_, i64>(0),
                )?,
                1,
            ),
        };
        unit.sql().execute(
            "INSERT INTO l5_capital_project_version \
             (project_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                project_id,
                version,
                name,
                text,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let after = record(version, name, &definition);
        let payload = match before {
            Some(old) => json!({
                "before": record(old.version, &old.name, &old.definition),
                "after": after,
            }),
            None => json!({"after": after}),
        };
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("capital_project:{project_id}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(project_id)
    })?;
    let stored = stored_projects(&*ledger, currency)?;
    let saved = stored
        .iter()
        .find(|project| project.project_id == project_id)
        .ok_or(ProposalError::NotFound)?;
    appraise(saved).map_err(money)
}

fn save_command(
    session: &mut Session,
    arguments: SaveCapitalProjectArgs,
    clock: &dyn Clock,
) -> Result<CapitalProjectView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_capital_project(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    arguments: ListCapitalProjectsArgs,
    _clock: &dyn Clock,
) -> Result<CapitalProjectsView, CommandError> {
    list_capital_projects(session.connection(), &arguments).map_err(refused)
}

/// Registers the two capital-project commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_capital(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveCapitalProject,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::ListCapitalProjects,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::MoneyText;

    fn project(flows: &[&str]) -> StoredProject {
        let definition = CapitalDefinition {
            discount_rate: "10.00".to_owned(),
            flows: flows.iter().map(|flow| (*flow).to_owned()).collect(),
            enabled: true,
        };
        StoredProject {
            project_id: 1,
            version: 1,
            name: "Press".to_owned(),
            saved_at: String::new(),
            rate: 1_000,
            flows: flows
                .iter()
                .map(|flow| {
                    aurion_money::parse(&MoneyText {
                        text: (*flow).to_owned(),
                        currency: "GBP".to_owned(),
                    })
                    .expect("an amount")
                })
                .collect(),
            definition,
        }
    }

    #[test]
    fn appraisal_of_a_plain_project() {
        let plain = appraise(&project(&["-1000.00", "500.00", "500.00", "500.00"]))
            .expect("an appraisal");
        let present: Vec<&str> = plain
            .table
            .iter()
            .map(|row| row.present_value.as_str())
            .collect();
        assert_eq!(present, ["-1000.00", "454.55", "413.22", "375.66"]);
        assert_eq!(plain.npv.value, "243.43");
        assert_eq!(plain.profitability_index.value, "1.24");
        assert_eq!(plain.payback.value, "2.00 years");
        assert_eq!(
            plain.table.get(1).map(|row| row.factor.as_str()),
            Some("0.909091")
        );

        let value = |flows: &[&str]| appraise(&project(flows)).expect("an appraisal");
        assert_eq!(
            value(&["-1000.00", "400.00", "400.00", "400.00"]).payback.value,
            "2.50 years"
        );
        assert_eq!(value(&["-1000.00", "400.00"]).payback.value, "not paid back");
        assert_eq!(value(&["-1000.00", "1100.00"]).irr.value, "10.00%");
        assert_eq!(
            value(&["-1000.00", "3000.00", "-2500.00"]).irr.value,
            "no single rate"
        );
    }
}
