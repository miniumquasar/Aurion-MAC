//! Recurring journals (v1): a journal a person wrote once, with the dates it falls on. A run makes
//! ordinary manual-journal drafts for the dates that are due; a person posts each one. Nothing
//! here posts, and no amount is computed: the lines are copied as typed. A save adds a version;
//! no version is edited.

use std::str::FromStr;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::journal::{self, LineInput, ManualJournalInput};
use aurion_l1_ledger::posting::{BookId, DocumentDates, LayerTag, with_unit};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use crate::proposal::{ProposalError, add, digest_of, refused};

/// The most drafts one run makes for one recurring journal; the next run continues after them.
pub const MAX_DUE_PER_RUN: usize = 24;

/// The dates a recurring journal falls on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum RecurringSchedule {
    /// Every month on this day (1 to 31); the last day of a shorter month.
    Monthly {
        /// The day of the month.
        day: u8,
    },
    /// Every seventh day from the first date.
    Weekly,
}

/// What one version of a recurring journal says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecurringDefinition {
    /// The narrative of each draft.
    pub narrative: String,
    /// The lines of each draft, as typed.
    pub lines: Vec<LineInput>,
    /// The dates it falls on.
    pub schedule: RecurringSchedule,
    /// No draft is dated before this.
    pub first_date: Date,
    /// No draft is dated after this, when given.
    #[serde(default)]
    pub last_date: Option<Date>,
    /// Whether a run makes drafts for it.
    pub enabled: bool,
}

/// `save_recurring_journal`: a new recurring journal, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveRecurringJournalArgs {
    /// The recurring journal to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub recurring_id: Option<String>,
    /// Its name.
    pub name: String,
    /// What it says.
    #[serde(flatten)]
    pub definition: RecurringDefinition,
}

/// The latest version of a recurring journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecurringJournalView {
    /// The recurring journal, decimal text.
    pub recurring_id: String,
    /// The version, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// When this version was saved.
    pub saved_at: String,
    /// What it says.
    #[serde(flatten)]
    pub definition: RecurringDefinition,
}

/// `list_recurring_journals`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListRecurringJournalsArgs {}

/// `run_recurring_journals`: report what is due, or report it and make the drafts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RunRecurringJournalsArgs {
    /// Dates up to this day are due, `YYYY-MM-DD`.
    pub as_at: String,
    /// `true` reports what is due and writes nothing.
    pub dry_run: bool,
}

/// One date a recurring journal is due on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RecurringDue {
    /// The recurring journal, decimal text.
    pub recurring_id: String,
    /// Its name.
    pub name: String,
    /// The version the draft is made from.
    pub version: u32,
    /// The date of the draft.
    pub date: String,
    /// The draft made, decimal text; absent on a dry run.
    pub draft_id: Option<String>,
}

/// What a run found, and what it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RecurringRunView {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// The day the run looked up to.
    pub as_at: String,
    /// Every due date, by recurring journal and date.
    pub due: Vec<RecurringDue>,
    /// The names of the recurring journals that have more due than one run makes.
    pub capped: Vec<String>,
}

/// The dates due from `lower = max(first, after + 1 day)` to `upper = min(as_at, last)`, ascending,
/// at most `cap` of them; the flag says one more is due. `after` is the latest date a draft was
/// already made for, so a new version never backfills.
// shortcut: moving the monthly day later inside a month that already has an occurrence makes one
// more draft that month; upgrade to a per-month guard when someone reports it.
fn due_dates(
    schedule: RecurringSchedule,
    first: Date,
    last: Option<Date>,
    after: Option<Date>,
    as_at: Date,
    cap: usize,
) -> (Vec<Date>, bool) {
    let upper = last.map_or(as_at, |last| last.min(as_at));
    let lower = match after {
        None => first,
        Some(done) => match done.add_days(1) {
            Some(next) => next.max(first),
            None => return (Vec::new(), false),
        },
    };
    let week_start = (lower.days_since(first) + 6).div_euclid(7) * 7;
    let month_start = lower.year() * 12 + i32::from(lower.month()) - 1;
    let candidate = |step: i32| -> Option<Date> {
        match schedule {
            RecurringSchedule::Weekly => first.add_days(week_start + i64::from(step) * 7),
            RecurringSchedule::Monthly { day } => {
                let index = month_start + step;
                let year = index.div_euclid(12);
                let month = u8::try_from(index.rem_euclid(12) + 1).ok()?;
                let last_day = Date::from_ymd(year, month, 1)?.month_end().day();
                Date::from_ymd(year, month, day.min(last_day))
            }
        }
    };
    let mut dates = Vec::new();
    for step in 0_i32.. {
        let Some(date) = candidate(step) else { break };
        if date > upper {
            break;
        }
        if date < lower {
            continue;
        }
        if dates.len() >= cap {
            return (dates, true);
        }
        dates.push(date);
    }
    (dates, false)
}

/// Whether `as_at` is after today. A draft cannot be discarded, so a real run never reaches ahead.
/// The clock is UTC and a person's local date can be one day ahead of it, so one day is allowed.
pub(super) fn past_today(as_at: Date, utc: UtcTimestamp) -> bool {
    as_at.days_since(utc.date()) > 1
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

/// The latest version of each recurring journal, in id order.
///
/// # Errors
/// Kernel errors.
pub fn list_recurring_journals(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<RecurringJournalView>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT v.recurring_id, v.version, v.name, v.saved_at, v.definition \
         FROM l5_recurring_journal_version AS v \
         WHERE v.version = (SELECT MAX(version) FROM l5_recurring_journal_version \
             WHERE recurring_id = v.recurring_id) \
         ORDER BY v.recurring_id",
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
        .map(|(recurring_id, version, name, saved_at, definition)| {
            Ok(RecurringJournalView {
                recurring_id: recurring_id.to_string(),
                version,
                name,
                saved_at,
                definition: serde_json::from_str(&definition).map_err(shape)?,
            })
        })
        .collect()
}

/// `save_recurring_journal`: a new version of a recurring journal (version 1 of a new one),
/// `MASTER_DATA_CHANGED`. A save equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, a monthly day outside 1 to 31, a last date before the first,
/// no lines or an id that is not a number; `Unbalanced` and the money errors of
/// `build_manual_journal` for the lines; `NotFound` for an unknown recurring journal or book.
/// Nothing is written on a refusal.
pub fn save_recurring_journal(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    book_id: BookId,
    input: &SaveRecurringJournalArgs,
    utc: UtcTimestamp,
) -> Result<RecurringJournalView, ProposalError> {
    let name = input.name.trim();
    let definition = &input.definition;
    let day_ok = match definition.schedule {
        RecurringSchedule::Monthly { day } => (1..=31).contains(&day),
        RecurringSchedule::Weekly => true,
    };
    if name.is_empty()
        || !day_ok
        || definition
            .last_date
            .is_some_and(|last| last < definition.first_date)
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    // The balance check of a manual journal, reused; the intent is not kept.
    journal::build_manual_journal(
        &*ledger,
        &ManualJournalInput {
            book_id,
            dates: DocumentDates::on(definition.first_date),
            adjustment: false,
            lines: definition.lines.clone(),
            narrative: definition.narrative.clone(),
        },
    )?;
    let before = match &input.recurring_id {
        Some(text) => {
            let wanted = text.parse::<i64>().map_err(shape)?.to_string();
            Some(
                list_recurring_journals(&*ledger)?
                    .into_iter()
                    .find(|recurring| recurring.recurring_id == wanted)
                    .ok_or(ProposalError::NotFound)?,
            )
        }
        None => None,
    };
    if let Some(latest) = &before
        && latest.name == name
        && latest.definition == *definition
    {
        return Ok(latest.clone());
    }
    let stored = serde_json::to_string(definition).map_err(shape)?;
    let saved_at = utc.to_string();
    let record = |view: &RecurringJournalView| digest_of(&json!(view));
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let (recurring_id, version) = match &before {
            Some(latest) => (
                latest.recurring_id.parse::<i64>().map_err(shape)?,
                latest.version.saturating_add(1),
            ),
            None => (
                unit.sql().query_row(
                    "SELECT COALESCE(MAX(recurring_id), 0) + 1 FROM l5_recurring_journal_version",
                    [],
                    |row| row.get::<_, i64>(0),
                )?,
                1,
            ),
        };
        unit.sql().execute(
            "INSERT INTO l5_recurring_journal_version \
             (recurring_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                recurring_id,
                version,
                name,
                stored,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let view = RecurringJournalView {
            recurring_id: recurring_id.to_string(),
            version,
            name: name.to_owned(),
            saved_at: saved_at.clone(),
            definition: definition.clone(),
        };
        let payload = match &before {
            Some(old) => json!({"before": record(old), "after": record(&view)}),
            None => json!({"after": record(&view)}),
        };
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("recurring_journal:{recurring_id}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(view)
    })
}

/// `run_recurring_journals`: the dates each switched-on recurring journal is due on up to `as_at`,
/// after the latest date a draft was already made for. With `dry_run` nothing is written;
/// otherwise each due date gets one manual-journal draft and one occurrence row, all in one unit.
/// The run writes no audit row, as a draft save writes none: the insert-only occurrence row (who,
/// when, version, draft) is the record, and posting a draft is audited when a person posts it.
///
/// # Errors
/// `ShapeInvalid` when `as_at` is not a date, or a real run reaches past today; kernel errors.
/// Nothing is written on an error.
pub fn run_recurring_journals(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    book_id: BookId,
    input: &RunRecurringJournalsArgs,
    utc: UtcTimestamp,
) -> Result<RecurringRunView, ProposalError> {
    let as_at = Date::from_str(&input.as_at).map_err(shape)?;
    if !input.dry_run && past_today(as_at, utc) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let mut due: Vec<RecurringDue> = Vec::new();
    let mut drafts: Vec<(i64, ManualJournalInput)> = Vec::new();
    let mut capped = Vec::new();
    for recurring in list_recurring_journals(&*ledger)? {
        let definition = &recurring.definition;
        if !definition.enabled {
            continue;
        }
        let recurring_id = recurring.recurring_id.parse::<i64>().map_err(shape)?;
        let after = ledger
            .read_sql()
            .query_row(
                "SELECT MAX(occurrence_date) FROM l5_recurring_occurrence WHERE recurring_id = ?1",
                [recurring_id],
                |row| row.get::<_, Option<String>>(0),
            )?
            .map(|text| Date::from_str(&text).map_err(shape))
            .transpose()?;
        let (dates, more) = due_dates(
            definition.schedule,
            definition.first_date,
            definition.last_date,
            after,
            as_at,
            MAX_DUE_PER_RUN,
        );
        if more {
            capped.push(recurring.name.clone());
        }
        for date in dates {
            due.push(RecurringDue {
                recurring_id: recurring.recurring_id.clone(),
                name: recurring.name.clone(),
                version: recurring.version,
                date: date.to_string(),
                draft_id: None,
            });
            drafts.push((
                recurring_id,
                ManualJournalInput {
                    book_id,
                    dates: DocumentDates::on(date),
                    adjustment: false,
                    lines: definition.lines.clone(),
                    narrative: definition.narrative.clone(),
                },
            ));
        }
    }
    if !input.dry_run && !due.is_empty() {
        let created_at = utc.to_string();
        with_unit(ledger, actor, LayerTag::L5, |unit| {
            for (entry, (recurring_id, draft)) in due.iter_mut().zip(&drafts) {
                let draft_id = unit.with_layer(LayerTag::L1, |unit| {
                    journal::insert_manual_journal_draft_in(unit, draft)
                })?;
                unit.sql().execute(
                    "INSERT INTO l5_recurring_occurrence \
                     (recurring_id, occurrence_date, version, draft_id, created_by, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        recurring_id,
                        entry.date,
                        entry.version,
                        draft_id.to_string().parse::<i64>().map_err(shape)?,
                        actor.user_id().to_string(),
                        created_at
                    ],
                )?;
                entry.draft_id = Some(draft_id.to_string());
            }
            Ok::<_, ProposalError>(())
        })?;
    }
    Ok(RecurringRunView {
        dry_run: input.dry_run,
        as_at: as_at.to_string(),
        due,
        capped,
    })
}

fn save_command(
    session: &mut Session,
    arguments: SaveRecurringJournalArgs,
    clock: &dyn Clock,
) -> Result<RecurringJournalView, CommandError> {
    let utc = clock.now();
    let book_id = session.book_id();
    let (ledger, actor) = session.parts();
    save_recurring_journal(ledger, actor, book_id, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    _arguments: ListRecurringJournalsArgs,
    _clock: &dyn Clock,
) -> Result<Vec<RecurringJournalView>, CommandError> {
    list_recurring_journals(session.connection()).map_err(refused)
}

fn run_command(
    session: &mut Session,
    arguments: RunRecurringJournalsArgs,
    clock: &dyn Clock,
) -> Result<RecurringRunView, CommandError> {
    let utc = clock.now();
    let book_id = session.book_id();
    let (ledger, actor) = session.parts();
    run_recurring_journals(ledger, actor, book_id, &arguments, utc).map_err(refused)
}

/// Registers the three recurring-journal commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_recurring(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::SaveRecurringJournal,
        &[Role::Owner, Role::Reviewer],
        save_command,
    )?;
    add(
        commands,
        CommandName::ListRecurringJournals,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )?;
    add(
        commands,
        CommandName::RunRecurringJournals,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        run_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        Date::from_str(text).expect("a date")
    }

    fn texts(dates: &[Date]) -> Vec<String> {
        dates.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn due_dates_clamps_the_month_end_and_respects_the_bounds() {
        let monthly = RecurringSchedule::Monthly { day: 31 };
        let (dates, more) = due_dates(monthly, day("2027-01-31"), None, None, day("2027-04-30"), 24);
        assert_eq!(
            texts(&dates),
            ["2027-01-31", "2027-02-28", "2027-03-31", "2027-04-30"]
        );
        assert!(!more);
        let after = Some(day("2027-02-28"));
        let (dates, _) = due_dates(monthly, day("2027-01-31"), None, after, day("2027-04-30"), 24);
        assert_eq!(texts(&dates), ["2027-03-31", "2027-04-30"]);

        let weekly = RecurringSchedule::Weekly;
        let (first, as_at) = (day("2027-01-06"), day("2027-01-20"));
        let (dates, _) = due_dates(weekly, first, None, None, as_at, 24);
        assert_eq!(texts(&dates), ["2027-01-06", "2027-01-13", "2027-01-20"]);
        let (dates, _) = due_dates(weekly, first, Some(day("2027-01-13")), None, as_at, 24);
        assert_eq!(dates.len(), 2);
        let (dates, more) = due_dates(weekly, first, None, None, as_at, 2);
        assert_eq!((dates.len(), more), (2, true));

        let now = UtcTimestamp::from_date_and_time(day("2027-01-20"), 23, 0, 0).expect("an instant");
        assert!(!past_today(day("2027-01-21"), now));
        assert!(past_today(day("2027-01-22"), now));
        assert!(past_today(day("2062-12-10"), now));
    }
}
