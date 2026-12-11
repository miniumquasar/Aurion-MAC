//! Controls (v1): the controls a person defined (objective, risk addressed, owner role, how often
//! it is tested, whether it is key, whether it is switched on), versioned; the tests a person
//! records against them, with their evidence and an optional attached file; and the Owner's
//! certification of a month once it has ended and no key control is overdue or failed. Nothing
//! here posts, drafts, approves or locks. A save adds a version, a test or a certification adds a
//! row; none is edited.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::board_pack::{BoardPackMonth, label_of, place};
use super::journal_audit::{name_of, user_names};
use super::recurring::past_today;
use crate::proposal::{ProposalError, add, digest_of, refused};

/// How often a control is tested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ControlFrequency {
    /// Once in each month.
    Monthly,
    /// Once in each quarter of the fiscal year.
    Quarterly,
    /// Once in the fiscal year.
    Yearly,
}

/// What a test of a control found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TestOutcome {
    /// The control worked.
    Passed,
    /// The control did not work.
    Failed,
}

/// Where a control stands in the period that holds the month shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ControlStatus {
    /// Its latest test of the period passed.
    Passed,
    /// Its latest test of the period failed.
    Failed,
    /// Not tested in the period, which has not ended.
    Due,
    /// Not tested in the period, which has ended.
    Overdue,
    /// Switched off.
    Off,
}

/// What a control is, as a person wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ControlDefinition {
    /// What it makes sure of.
    pub objective: String,
    /// The risk it addresses.
    pub risk: String,
    /// The role that owns it.
    pub owner_role: Role,
    /// How often it is tested.
    pub frequency: ControlFrequency,
    /// Whether a month cannot be certified while it is overdue or failed.
    pub key_control: bool,
    /// Whether it is switched on.
    pub enabled: bool,
}

/// One recorded test of a control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ControlTest {
    /// Its number for the control, from 1.
    pub test_no: u32,
    /// The version of the control it tested.
    pub control_version: u32,
    /// The month it was recorded for, `YYYY-MM`.
    pub month: String,
    /// The day it was done.
    pub tested_on: String,
    /// What was looked at.
    pub evidence: String,
    /// What it found.
    pub outcome: TestOutcome,
    /// The attached file, decimal text.
    pub attachment_id: Option<String>,
    /// The name of the attached file.
    pub file_name: Option<String>,
    /// For a failed test, the number of the first later test that passed.
    pub resolved_by: Option<u32>,
    /// The name of who recorded it.
    pub tested_by: String,
    /// When it was recorded.
    pub recorded_at: String,
}

/// One control at its current version, in the period that holds the month shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ControlEntry {
    /// The control, decimal text.
    pub control_id: String,
    /// Its name.
    pub name: String,
    /// The name of who saved the current version.
    pub saved_by: String,
    /// When the current version was saved.
    pub saved_at: String,
    /// The first day of the period.
    pub window_from: String,
    /// The last day of the period.
    pub window_to: String,
    /// The status as a sentence.
    pub status_text: String,
    /// The current version, from 1.
    pub version: u32,
    /// What it is.
    pub definition: ControlDefinition,
    /// Where it stands.
    pub status: ControlStatus,
    /// Its tests recorded for the months of the period, newest first.
    pub tests: Vec<ControlTest>,
}

/// The Owner's certification of a month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ControlCertification {
    /// What the Owner certified.
    pub statement: String,
    /// The name of the Owner.
    pub certified_by: String,
    /// When it was recorded.
    pub certified_at: String,
}

/// The answer of the four controls commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ControlsView {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// Its months, oldest first.
    pub months: Vec<BoardPackMonth>,
    /// The month shown, one of `months`.
    pub month: BoardPackMonth,
    /// Whether the month ended before today.
    pub month_ended: bool,
    /// The controls switched on.
    pub controls: u32,
    /// The controls passed.
    pub passed: u32,
    /// The controls failed.
    pub failed: u32,
    /// The controls overdue.
    pub overdue: u32,
    /// Every control, by id.
    pub entries: Vec<ControlEntry>,
    /// The names, by id, of the key controls that keep the month from being certified.
    pub blocking: Vec<String>,
    /// The month's certification.
    pub certification: Option<ControlCertification>,
}

/// `controls`: a fiscal year and one of its months.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ControlsArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// A label of the year's months, `YYYY-MM`; absent means the last month ended before today.
    #[serde(default)]
    pub month: Option<String>,
}

/// `save_control`: a new control, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveControlArgs {
    /// The fiscal year shown, decimal text.
    pub fiscal_year_id: String,
    /// The month shown, `YYYY-MM`.
    pub month: String,
    /// The control to save a new version of, decimal text; absent makes a new control.
    #[serde(default)]
    pub control_id: Option<String>,
    /// Its name.
    pub name: String,
    /// What it is.
    pub definition: ControlDefinition,
}

/// `record_control_test`: a test of the current version of a control, for the month shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RecordControlTestArgs {
    /// The fiscal year shown, decimal text.
    pub fiscal_year_id: String,
    /// The month shown, `YYYY-MM`; the test is recorded for it.
    pub month: String,
    /// The control, decimal text.
    pub control_id: String,
    /// The day it was done, not more than a day after today (UTC) and not before the period that
    /// holds the month.
    pub tested_on: String,
    /// What it found.
    pub outcome: TestOutcome,
    /// What was looked at; it may not be blank.
    pub evidence: String,
    /// An attached file, decimal text.
    #[serde(default)]
    pub attachment_id: Option<String>,
}

/// `certify_controls`: the Owner's certification of the month shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CertifyControlsArgs {
    /// The fiscal year shown, decimal text.
    pub fiscal_year_id: String,
    /// The month shown, `YYYY-MM`.
    pub month: String,
    /// What the Owner certifies; it may not be blank.
    pub statement: String,
}

/// The current version of a control; `saved_by` is still a user id.
struct Saved {
    control_id: i64,
    version: u32,
    name: String,
    definition: ControlDefinition,
    saved_by: String,
    saved_at: String,
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

fn number(size: usize) -> u32 {
    u32::try_from(size).unwrap_or(u32::MAX)
}

/// The first and last position, among the year's `count` months, of the period of a control
/// tested at `frequency` that holds the month at `at`.
fn window(frequency: ControlFrequency, at: usize, count: usize) -> (usize, usize) {
    let last = count.saturating_sub(1);
    match frequency {
        ControlFrequency::Monthly => (at, at),
        ControlFrequency::Quarterly => {
            let first = at / 3 * 3;
            (first, first.saturating_add(2).min(last))
        }
        ControlFrequency::Yearly => (0, last),
    }
}

/// Where a control stands, from its tests of a period ending `window_to`. Marks each failed test
/// with the first later test that passed, and leaves the tests newest first.
fn assess(
    enabled: bool,
    tests: &mut [ControlTest],
    window_to: Date,
    today: Date,
) -> (ControlStatus, String) {
    tests.sort_by(|one, other| {
        (&one.tested_on, one.test_no).cmp(&(&other.tested_on, other.test_no))
    });
    let mut passed_later = None;
    for test in tests.iter_mut().rev() {
        match test.outcome {
            TestOutcome::Passed => passed_later = Some(test.test_no),
            TestOutcome::Failed => test.resolved_by = passed_later,
        }
    }
    let status = match tests.last() {
        _ if !enabled => (ControlStatus::Off, "Switched off".to_owned()),
        None if today > window_to => (
            ControlStatus::Overdue,
            format!("Overdue since {window_to}"),
        ),
        None => (ControlStatus::Due, format!("Due by {window_to}")),
        Some(last) if last.outcome == TestOutcome::Passed => (
            ControlStatus::Passed,
            format!("Passed on {}", last.tested_on),
        ),
        Some(last) => (
            ControlStatus::Failed,
            format!("Failed on {}, not resolved", last.tested_on),
        ),
    };
    tests.reverse();
    status
}

/// The names, by id, of the key controls switched on that are failed or overdue. A due control
/// does not block.
fn blocking_of(entries: &[ControlEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| {
            entry.definition.key_control
                && entry.definition.enabled
                && matches!(entry.status, ControlStatus::Failed | ControlStatus::Overdue)
        })
        .map(|entry| entry.name.clone())
        .collect()
}

/// The current version of each control, by id.
fn latest(ledger: &(impl LedgerRead + ?Sized)) -> Result<Vec<Saved>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT v.control_id, v.version, v.name, v.definition, v.saved_by, v.saved_at \
         FROM l5_control_version AS v WHERE v.version = \
         (SELECT MAX(version) FROM l5_control_version WHERE control_id = v.control_id) \
         ORDER BY v.control_id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(control_id, version, name, definition, saved_by, saved_at)| {
            Ok(Saved {
                control_id,
                version,
                name,
                definition: serde_json::from_str(&definition).map_err(shape)?,
                saved_by,
                saved_at,
            })
        })
        .collect()
}

/// The tests recorded in a fiscal year with their control id; `tested_by` is still a user id.
fn tests_of(
    ledger: &(impl LedgerRead + ?Sized),
    year_id: i64,
) -> Result<Vec<(i64, ControlTest)>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT control_id, test_no, control_version, month, tested_on, outcome = 'passed', \
         evidence, attachment_id, file_name, tested_by, recorded_at \
         FROM l5_control_test LEFT JOIN l2_attachment USING (attachment_id) \
         WHERE fiscal_year_id = ?1 ORDER BY control_id, test_no",
    )?;
    let rows = statement
        .query_map([year_id], |row| {
            let outcome = if row.get::<_, bool>(5)? {
                TestOutcome::Passed
            } else {
                TestOutcome::Failed
            };
            Ok((
                row.get::<_, i64>(0)?,
                ControlTest {
                    test_no: row.get(1)?,
                    control_version: row.get(2)?,
                    month: row.get(3)?,
                    tested_on: row.get(4)?,
                    evidence: row.get(6)?,
                    outcome,
                    attachment_id: row.get::<_, Option<i64>>(7)?.map(|id| id.to_string()),
                    file_name: row.get(8)?,
                    resolved_by: None,
                    tested_by: row.get(9)?,
                    recorded_at: row.get(10)?,
                },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// `controls`: every control in the period of its frequency that holds a month of a fiscal year,
/// with its tests, the month's certification and the key controls that block it. `names` is the
/// name of each user by id. Writes nothing.
///
/// # Errors
/// `NotFound` for an unknown fiscal year; `ShapeInvalid` for an id that is not a number or a
/// month that is not one of the year's; kernel errors.
pub fn controls(
    ledger: &(impl LedgerRead + ?Sized),
    input: &ControlsArgs,
    today: Date,
    names: &BTreeMap<String, String>,
) -> Result<ControlsView, ProposalError> {
    let (year_id, _, dates, at) =
        place(ledger, &input.fiscal_year_id, input.month.as_deref(), today)?;
    let months: Vec<BoardPackMonth> = dates
        .iter()
        .map(|(from, to)| BoardPackMonth {
            label: label_of(*from),
            from: from.to_string(),
            to: to.to_string(),
        })
        .collect();
    let (month, (_, month_end)) = months
        .get(at)
        .cloned()
        .zip(dates.get(at).copied())
        .ok_or(ProposalError::NotFound)?;
    let tests = tests_of(ledger, year_id)?;
    let mut entries = Vec::new();
    for saved in latest(ledger)? {
        // shortcut: the current version's frequency governs every period, so changing it regroups
        // the tests recorded before, keep each version's frequency when past periods must stand.
        let (first, last) = window(saved.definition.frequency, at, dates.len());
        let (Some((from, _)), Some((_, to))) = (dates.get(first), dates.get(last)) else {
            return Err(ProposalError::NotFound);
        };
        let labels = label_of(*from)..=label_of(*to);
        let mut mine: Vec<ControlTest> = tests
            .iter()
            .filter(|(id, test)| *id == saved.control_id && labels.contains(&test.month))
            .map(|(_, test)| ControlTest {
                tested_by: name_of(names, &test.tested_by),
                ..test.clone()
            })
            .collect();
        let (status, status_text) = assess(saved.definition.enabled, &mut mine, *to, today);
        entries.push(ControlEntry {
            control_id: saved.control_id.to_string(),
            name: saved.name,
            saved_by: name_of(names, &saved.saved_by),
            saved_at: saved.saved_at,
            window_from: from.to_string(),
            window_to: to.to_string(),
            status_text,
            version: saved.version,
            definition: saved.definition,
            status,
            tests: mine,
        });
    }
    let certification = ledger
        .read_sql()
        .query_row(
            "SELECT statement, certified_by, certified_at FROM l5_control_certification \
             WHERE fiscal_year_id = ?1 AND month = ?2",
            params![year_id, month.label],
            |row| {
                Ok(ControlCertification {
                    statement: row.get(0)?,
                    certified_by: row.get(1)?,
                    certified_at: row.get(2)?,
                })
            },
        )
        .optional()?
        .map(|found| ControlCertification {
            certified_by: name_of(names, &found.certified_by),
            ..found
        });
    let tally = |wanted: ControlStatus| {
        number(entries.iter().filter(|entry| entry.status == wanted).count())
    };
    Ok(ControlsView {
        fiscal_year_id: year_id.to_string(),
        months,
        month,
        month_ended: today > month_end,
        controls: number(entries.iter().filter(|entry| entry.definition.enabled).count()),
        passed: tally(ControlStatus::Passed),
        failed: tally(ControlStatus::Failed),
        overdue: tally(ControlStatus::Overdue),
        blocking: blocking_of(&entries),
        entries,
        certification,
    })
}

/// `save_control`: a new version of a control (version 1 of a new one), `MASTER_DATA_CHANGED`.
/// The name, objective and risk are trimmed. A save equal to the latest version writes nothing.
///
/// # Errors
/// As `controls` for the year and month shown; `ShapeInvalid` for a blank name, objective or risk
/// or an id that is not a number; `NotFound` for an unknown control. Nothing is written on a
/// refusal.
pub fn save_control(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveControlArgs,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    place(&*ledger, &input.fiscal_year_id, Some(&input.month), utc.date())?;
    let name = input.name.trim();
    let definition = ControlDefinition {
        objective: input.definition.objective.trim().to_owned(),
        risk: input.definition.risk.trim().to_owned(),
        ..input.definition.clone()
    };
    if name.is_empty() || definition.objective.is_empty() || definition.risk.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let before = match &input.control_id {
        Some(text) => {
            let wanted = text.parse::<i64>().map_err(shape)?;
            Some(
                latest(&*ledger)?
                    .into_iter()
                    .find(|saved| saved.control_id == wanted)
                    .ok_or(ProposalError::NotFound)?,
            )
        }
        None => None,
    };
    if let Some(latest) = &before
        && latest.name == name
        && latest.definition == definition
    {
        return Ok(());
    }
    let stored = serde_json::to_string(&definition).map_err(shape)?;
    let saved_at = utc.to_string();
    let record = |control_id: i64, version: u32, name: &str, definition: &ControlDefinition| {
        digest_of(&json!({
            "control_id": control_id,
            "version": version,
            "name": name,
            "definition": definition,
        }))
    };
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let (control_id, version) = match &before {
            Some(latest) => (latest.control_id, latest.version.saturating_add(1)),
            None => (
                unit.sql().query_row(
                    "SELECT COALESCE(MAX(control_id), 0) + 1 FROM l5_control_version",
                    [],
                    |row| row.get::<_, i64>(0),
                )?,
                1,
            ),
        };
        unit.sql().execute(
            "INSERT INTO l5_control_version (control_id, version, name, definition, saved_by, \
             saved_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                control_id,
                version,
                name,
                stored,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let after = record(control_id, version, name, &definition);
        let payload = match &before {
            Some(old) => json!({
                "before": record(old.control_id, old.version, &old.name, &old.definition),
                "after": after,
            }),
            None => json!({"after": after}),
        };
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("control:{control_id}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(())
    })
}

/// `record_control_test`: a test of the current version of a control for the month shown, as a
/// new row, `MASTER_DATA_CHANGED`. The evidence is trimmed.
///
/// # Errors
/// As `controls` for the year and month shown; `NotFound` for an unknown control or attachment;
/// `ShapeInvalid` for an id that is not a number, or a day that does not read, is more than a day
/// after today (UTC) or is before the period that holds the month shown (so a period not yet
/// begun is refused; a late test is not); `ReasonRequired` for blank evidence. Nothing is written
/// on a refusal.
pub fn record_control_test(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &RecordControlTestArgs,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    let (year_id, _, months, at) =
        place(&*ledger, &input.fiscal_year_id, Some(&input.month), utc.date())?;
    let month = months
        .get(at)
        .map(|(first, _)| label_of(*first))
        .ok_or(ProposalError::NotFound)?;
    let control_id = input.control_id.parse::<i64>().map_err(shape)?;
    let saved = latest(&*ledger)?
        .into_iter()
        .find(|saved| saved.control_id == control_id)
        .ok_or(ProposalError::NotFound)?;
    let version = saved.version;
    let (first, _) = window(saved.definition.frequency, at, months.len());
    let window_from = months
        .get(first)
        .map(|(from, _)| *from)
        .ok_or(ProposalError::NotFound)?;
    let tested_on = input.tested_on.trim().parse::<Date>().map_err(shape)?;
    if past_today(tested_on, utc) || tested_on < window_from {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let evidence = input.evidence.trim();
    if evidence.is_empty() {
        return Err(ProposalError::ReasonRequired);
    }
    let attachment_id = match &input.attachment_id {
        Some(text) => {
            let wanted = text.parse::<i64>().map_err(shape)?;
            ledger
                .read_sql()
                .query_row(
                    "SELECT attachment_id FROM l2_attachment WHERE attachment_id = ?1",
                    [wanted],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .ok_or(ProposalError::NotFound)?;
            Some(wanted)
        }
        None => None,
    };
    let outcome = match input.outcome {
        TestOutcome::Passed => "passed",
        TestOutcome::Failed => "failed",
    };
    let tested_on = tested_on.to_string();
    let recorded_at = utc.to_string();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let test_no: u32 = unit.sql().query_row(
            "SELECT COALESCE(MAX(test_no), 0) + 1 FROM l5_control_test WHERE control_id = ?1",
            [control_id],
            |row| row.get(0),
        )?;
        unit.sql().execute(
            "INSERT INTO l5_control_test (control_id, test_no, fiscal_year_id, month, \
             control_version, tested_on, outcome, evidence, attachment_id, tested_by, \
             recorded_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                control_id,
                test_no,
                year_id,
                month,
                version,
                tested_on,
                outcome,
                evidence,
                attachment_id,
                actor.user_id().to_string(),
                recorded_at
            ],
        )?;
        let payload = json!({
            "fiscal_year_id": year_id,
            "month": month,
            "control_version": version,
            "tested_on": tested_on,
            "outcome": outcome,
            "evidence": digest_of(&json!(evidence)),
            "attachment_id": attachment_id,
        });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("control_test:{control_id}:{test_no}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(())
    })
}

/// The view of the month a write named, after it.
fn answer(
    session: &Session,
    fiscal_year_id: String,
    month: String,
    today: Date,
) -> Result<ControlsView, CommandError> {
    let names = user_names(session)?;
    let input = ControlsArgs {
        fiscal_year_id,
        month: Some(month),
    };
    controls(session.connection(), &input, today, &names).map_err(refused)
}

fn controls_command(
    session: &mut Session,
    arguments: ControlsArgs,
    clock: &dyn Clock,
) -> Result<ControlsView, CommandError> {
    let names = user_names(session)?;
    controls(session.connection(), &arguments, clock.now().date(), &names).map_err(refused)
}

fn save_command(
    session: &mut Session,
    arguments: SaveControlArgs,
    clock: &dyn Clock,
) -> Result<ControlsView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_control(ledger, actor, &arguments, utc).map_err(refused)?;
    answer(
        session,
        arguments.fiscal_year_id,
        arguments.month,
        utc.date(),
    )
}

fn record_command(
    session: &mut Session,
    arguments: RecordControlTestArgs,
    clock: &dyn Clock,
) -> Result<ControlsView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    record_control_test(ledger, actor, &arguments, utc).map_err(refused)?;
    answer(
        session,
        arguments.fiscal_year_id,
        arguments.month,
        utc.date(),
    )
}

/// `certify_controls`: reads the month again, then records the Owner's certification of it,
/// `MASTER_DATA_CHANGED`. A month already certified writes nothing.
///
/// # Errors
/// As `controls`; `ReasonRequired` for a blank statement; `ShapeInvalid` for a month not ended;
/// `KeyControlsOpen`, naming them, while a key control is overdue or failed. Nothing is written on
/// a refusal.
fn certify_command(
    session: &mut Session,
    arguments: CertifyControlsArgs,
    clock: &dyn Clock,
) -> Result<ControlsView, CommandError> {
    let utc = clock.now();
    let view = answer(session, arguments.fiscal_year_id, arguments.month, utc.date())?;
    let statement = arguments.statement.trim();
    if statement.is_empty() {
        return Err(refused(ProposalError::ReasonRequired));
    }
    if view.certification.is_some() {
        return Ok(view);
    }
    if !view.month_ended {
        return Err(refused(LedgerError::ShapeInvalid.into()));
    }
    if !view.blocking.is_empty() {
        return Err(CommandError::Vault {
            code: "KeyControlsOpen".to_owned(),
            detail: view.blocking.join(", "),
        });
    }
    let year_id = view.fiscal_year_id.parse::<i64>().map_err(|_| CommandError::ShapeInvalid)?;
    let label = view.month.label;
    let (ledger, actor) = session.parts();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        unit.sql().execute(
            "INSERT INTO l5_control_certification (fiscal_year_id, month, statement, \
             certified_by, certified_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                year_id,
                label,
                statement,
                actor.user_id().to_string(),
                utc.to_string()
            ],
        )?;
        let payload = json!({
            "fiscal_year_id": year_id,
            "month": label,
            "statement": digest_of(&json!(statement)),
        });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("control_certification:{year_id}:{label}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(())
    })
    .map_err(refused)?;
    answer(session, view.fiscal_year_id, label, utc.date())
}

/// Registers the four controls commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_controls(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::Controls,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        controls_command,
    )?;
    add(
        commands,
        CommandName::SaveControl,
        &[Role::Owner, Role::Reviewer],
        save_command,
    )?;
    add(
        commands,
        CommandName::RecordControlTest,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        record_command,
    )?;
    add(
        commands,
        CommandName::CertifyControls,
        &[Role::Owner],
        certify_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> Date {
        text.parse().expect("a date")
    }

    fn test(test_no: u32, tested_on: &str, outcome: TestOutcome) -> ControlTest {
        ControlTest {
            test_no,
            control_version: 1,
            month: "2027-03".to_owned(),
            tested_on: tested_on.to_owned(),
            evidence: "Seen".to_owned(),
            outcome,
            attachment_id: None,
            file_name: None,
            resolved_by: None,
            tested_by: "Ann".to_owned(),
            recorded_at: String::new(),
        }
    }

    fn entry(name: &str, key_control: bool, enabled: bool, status: ControlStatus) -> ControlEntry {
        ControlEntry {
            control_id: String::new(),
            name: name.to_owned(),
            saved_by: String::new(),
            saved_at: String::new(),
            window_from: String::new(),
            window_to: String::new(),
            status_text: String::new(),
            version: 1,
            definition: ControlDefinition {
                objective: "Bank reconciled".to_owned(),
                risk: "Misstated cash".to_owned(),
                owner_role: Role::Reviewer,
                frequency: ControlFrequency::Monthly,
                key_control,
                enabled,
            },
            status,
            tests: Vec::new(),
        }
    }

    #[test]
    fn controls_windows_status_and_blocking() {
        assert_eq!(window(ControlFrequency::Quarterly, 4, 12), (3, 5));
        assert_eq!(window(ControlFrequency::Quarterly, 12, 13), (12, 12));
        assert_eq!(window(ControlFrequency::Monthly, 4, 12), (4, 4));
        assert_eq!(window(ControlFrequency::Yearly, 4, 12), (0, 11));

        let end = date("2027-03-31");
        let after = date("2027-04-01");
        assert_eq!(
            assess(true, &mut [], end, end),
            (ControlStatus::Due, "Due by 2027-03-31".to_owned())
        );
        assert_eq!(
            assess(true, &mut [], end, after),
            (ControlStatus::Overdue, "Overdue since 2027-03-31".to_owned())
        );

        let (failed, passed) = (TestOutcome::Failed, TestOutcome::Passed);
        let mut tests = [test(1, "2027-03-10", failed), test(2, "2027-03-20", passed)];
        assert_eq!(
            assess(true, &mut tests, end, after),
            (ControlStatus::Passed, "Passed on 2027-03-20".to_owned())
        );
        let order: Vec<(u32, Option<u32>)> =
            tests.iter().map(|test| (test.test_no, test.resolved_by)).collect();
        assert_eq!(order, [(2, None), (1, Some(2))]);

        let mut more = [
            test(1, "2027-03-10", failed),
            test(2, "2027-03-20", passed),
            test(3, "2027-03-25", failed),
        ];
        assert_eq!(
            assess(true, &mut more, end, after),
            (
                ControlStatus::Failed,
                "Failed on 2027-03-25, not resolved".to_owned()
            )
        );

        let mut early = [test(1, "2027-03-10", failed), test(2, "2027-03-05", passed)];
        assert_eq!(assess(true, &mut early, end, after).0, ControlStatus::Failed);
        assert_eq!((early[0].test_no, early[0].resolved_by), (1, None));

        assert_eq!(
            assess(false, &mut tests, end, after),
            (ControlStatus::Off, "Switched off".to_owned())
        );

        let entries = [
            entry("A", true, true, ControlStatus::Overdue),
            entry("B", true, true, ControlStatus::Failed),
            entry("C", false, true, ControlStatus::Overdue),
            entry("D", true, true, ControlStatus::Due),
            entry("E", true, false, ControlStatus::Off),
        ];
        assert_eq!(blocking_of(&entries), ["A", "B"]);
    }
}
