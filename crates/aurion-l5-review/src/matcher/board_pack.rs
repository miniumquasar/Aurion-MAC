//! The board pack (v1): one month of a fiscal year, with a person's commentary held beside the
//! books. The figures are the existing statements, ratios and budget report, read live by the
//! screen through their own commands; L5 holds only the commentary. A save adds a draft version,
//! and a person marks the latest version final with a reason. Nothing here posts, drafts or
//! approves a document, and no version is edited.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::period::FiscalYearView;
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::{months_of, year_of};
use super::journal_audit::{name_of, user_names};
use crate::proposal::{ProposalError, add, digest_of, refused};

/// Where a version of the commentary stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BoardPackStatus {
    /// Saved, still open to change.
    Draft,
    /// Marked final by a person, with a reason.
    Final,
}

/// The five parts of the commentary, each free text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BoardSections {
    /// The summary.
    pub summary: String,
    /// Trading.
    pub trading: String,
    /// Cash.
    pub cash: String,
    /// Risks.
    pub risks: String,
    /// The decisions needed.
    pub decisions: String,
}

/// `board_pack`: a fiscal year and one of its months.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BoardPackArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// A label of the year's months, `YYYY-MM`; absent means the last month ended before today.
    #[serde(default)]
    pub month: Option<String>,
}

/// `save_board_commentary`: the commentary of a month, saved as a new draft version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveBoardCommentaryArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// A label of the year's months, `YYYY-MM`.
    pub month: String,
    /// The commentary.
    pub sections: BoardSections,
}

/// `mark_board_pack_final`: the version a person read, marked final with a reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct MarkBoardPackFinalArgs {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// A label of the year's months, `YYYY-MM`.
    pub month: String,
    /// The version read; it must still be the latest.
    pub version: u32,
    /// Why it is final; it may not be blank.
    pub reason: String,
}

/// One month of a fiscal year, clipped to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BoardPackMonth {
    /// `YYYY-MM`, from the first date.
    pub label: String,
    /// The first date.
    pub from: String,
    /// The last date.
    pub to: String,
}

/// One version of a month's commentary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BoardCommentary {
    /// Its version, from 1.
    pub version: u32,
    /// Draft or final.
    pub status: BoardPackStatus,
    /// The commentary.
    pub sections: BoardSections,
    /// Why it was marked final; absent on a draft.
    pub reason: Option<String>,
    /// The name of the user who saved it.
    pub saved_by: String,
    /// When it was saved.
    pub saved_at: String,
}

/// The answer of the three board pack commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BoardPackView {
    /// The fiscal year, decimal text.
    pub fiscal_year_id: String,
    /// Its first day.
    pub start: String,
    /// Its last day.
    pub end: String,
    /// Its months, oldest first.
    pub months: Vec<BoardPackMonth>,
    /// The month shown, one of `months`.
    pub month: BoardPackMonth,
    /// The highest version of the month's commentary.
    pub current: Option<BoardCommentary>,
    /// The highest final version.
    pub final_version: Option<BoardCommentary>,
}

/// What a write asks for.
enum Request {
    Save(BoardSections),
    Final { version: u32 },
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

pub(super) fn label_of(first: Date) -> String {
    first.to_string().chars().take(7).collect()
}

fn status_text(status: BoardPackStatus) -> &'static str {
    match status {
        BoardPackStatus::Draft => "draft",
        BoardPackStatus::Final => "final",
    }
}

/// The last month that ended before today; the first when none has.
fn default_month(months: &[(Date, Date)], today: Date) -> usize {
    months
        .iter()
        .rposition(|(_, last)| *last < today)
        .unwrap_or(0)
}

/// The status of the version a write adds, or `None` when it would add nothing.
fn next_status(
    latest: Option<&BoardCommentary>,
    request: &Request,
) -> Result<Option<BoardPackStatus>, ProposalError> {
    match request {
        Request::Save(sections) => {
            let unchanged = match latest {
                Some(latest) => latest.sections == *sections,
                None => *sections == BoardSections::default(),
            };
            Ok((!unchanged).then_some(BoardPackStatus::Draft))
        }
        Request::Final { version } => match latest {
            None => Err(ProposalError::NotFound),
            Some(latest) if latest.version != *version => Err(ProposalError::SetChanged),
            Some(latest) if latest.status == BoardPackStatus::Final => Ok(None),
            Some(_) => Ok(Some(BoardPackStatus::Final)),
        },
    }
}

/// The year's id, the year, its months and the position of the month asked for.
pub(super) type Place = (i64, FiscalYearView, Vec<(Date, Date)>, usize);

pub(super) fn place(
    ledger: &(impl LedgerRead + ?Sized),
    fiscal_year_id: &str,
    month: Option<&str>,
    today: Date,
) -> Result<Place, ProposalError> {
    let book = book(ledger)?;
    let (year_id, year) = year_of(ledger, book.book_id, fiscal_year_id)?;
    let months = months_of(year.start, year.end);
    let at = match month {
        Some(wanted) => months
            .iter()
            .position(|(first, _)| label_of(*first) == wanted)
            .ok_or(LedgerError::ShapeInvalid)?,
        None => default_month(&months, today),
    };
    Ok((year_id, year, months, at))
}

/// Every version of a month's commentary, oldest first.
fn versions(
    ledger: &(impl LedgerRead + ?Sized),
    year_id: i64,
    label: &str,
    names: &BTreeMap<String, String>,
) -> Result<Vec<BoardCommentary>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT version, status, sections, reason, saved_by, saved_at FROM l5_board_pack_version \
         WHERE fiscal_year_id = ?1 AND month = ?2 ORDER BY version",
    )?;
    let rows = statement.query_map(params![year_id, label], |row| {
        Ok((
            row.get::<_, u32>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
        ))
    })?;
    let mut found = Vec::new();
    for row in rows {
        let (version, status, sections, reason, saved_by, saved_at) = row?;
        let status = match status.as_str() {
            "draft" => BoardPackStatus::Draft,
            "final" => BoardPackStatus::Final,
            _ => return Err(LedgerError::ShapeInvalid.into()),
        };
        found.push(BoardCommentary {
            version,
            status,
            sections: serde_json::from_str(&sections).map_err(shape)?,
            reason,
            saved_by: name_of(names, &saved_by),
            saved_at,
        });
    }
    Ok(found)
}

/// `board_pack`: a month of a fiscal year with its current and its final commentary. `names` is
/// the name of each user by id. Writes nothing.
///
/// # Errors
/// `NotFound` for an unknown fiscal year; `ShapeInvalid` for an id that is not a number or a
/// month that is not one of the year's; kernel errors.
pub fn board_pack(
    ledger: &(impl LedgerRead + ?Sized),
    input: &BoardPackArgs,
    today: Date,
    names: &BTreeMap<String, String>,
) -> Result<BoardPackView, ProposalError> {
    let (year_id, year, months, at) =
        place(ledger, &input.fiscal_year_id, input.month.as_deref(), today)?;
    let months: Vec<BoardPackMonth> = months
        .into_iter()
        .map(|(from, to)| BoardPackMonth {
            label: label_of(from),
            from: from.to_string(),
            to: to.to_string(),
        })
        .collect();
    let month = months.get(at).cloned().ok_or(ProposalError::NotFound)?;
    let all = versions(ledger, year_id, &month.label, names)?;
    let final_version = all
        .iter()
        .rev()
        .find(|version| version.status == BoardPackStatus::Final)
        .cloned();
    Ok(BoardPackView {
        fiscal_year_id: year_id.to_string(),
        start: year.start.to_string(),
        end: year.end.to_string(),
        months,
        month,
        current: all.last().cloned(),
        final_version,
    })
}

/// Adds the version a request asks for, or nothing. Answers the latest version, 0 for none.
fn write(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    fiscal_year_id: &str,
    month: &str,
    request: Request,
    reason: Option<String>,
    utc: UtcTimestamp,
) -> Result<u32, ProposalError> {
    let (year_id, _, months, at) = place(&*ledger, fiscal_year_id, Some(month), utc.date())?;
    let label = months
        .get(at)
        .map(|(first, _)| label_of(*first))
        .ok_or(ProposalError::NotFound)?;
    let all = versions(&*ledger, year_id, &label, &BTreeMap::new())?;
    let latest = all.last();
    let Some(status) = next_status(latest, &request)? else {
        return Ok(latest.map_or(0, |latest| latest.version));
    };
    let sections = match request {
        Request::Save(sections) => sections,
        Request::Final { .. } => latest
            .map(|latest| latest.sections.clone())
            .ok_or(ProposalError::NotFound)?,
    };
    let version = latest.map_or(1, |latest| latest.version + 1);
    let stored = serde_json::to_string(&sections).map_err(shape)?;
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        unit.sql().execute(
            "INSERT INTO l5_board_pack_version (fiscal_year_id, month, version, status, \
             sections, reason, saved_by, saved_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                year_id,
                label,
                version,
                status_text(status),
                stored,
                reason,
                actor.user_id().to_string(),
                utc.to_string()
            ],
        )?;
        let payload = json!({
            "version": version,
            "status": status,
            "sections": sections,
            "reason": reason,
        });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("board_pack:{year_id}:{label}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(version)
    })
}

/// `save_board_commentary`: the commentary of a month as a new draft version,
/// `MASTER_DATA_CHANGED`. Each part is trimmed. Commentary equal to the latest version (or all
/// blank, before any version) writes nothing. Answers the latest version, 0 for none.
///
/// # Errors
/// As `board_pack`. Nothing is written on a refusal.
pub fn save_board_commentary(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveBoardCommentaryArgs,
    utc: UtcTimestamp,
) -> Result<u32, ProposalError> {
    let typed = &input.sections;
    let sections = BoardSections {
        summary: typed.summary.trim().to_owned(),
        trading: typed.trading.trim().to_owned(),
        cash: typed.cash.trim().to_owned(),
        risks: typed.risks.trim().to_owned(),
        decisions: typed.decisions.trim().to_owned(),
    };
    write(
        ledger,
        actor,
        &input.fiscal_year_id,
        &input.month,
        Request::Save(sections),
        None,
        utc,
    )
}

/// `mark_board_pack_final`: the latest version of a month's commentary, copied as a new final
/// version with a reason, `MASTER_DATA_CHANGED`. A latest version already final writes nothing.
/// Answers the latest version.
///
/// # Errors
/// As `board_pack`; `ReasonRequired` for a blank reason; `NotFound` when the month has no
/// version; `SetChanged` when `version` is no longer the latest. Nothing is written on a refusal.
pub fn mark_board_pack_final(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &MarkBoardPackFinalArgs,
    utc: UtcTimestamp,
) -> Result<u32, ProposalError> {
    let reason = input.reason.trim();
    if reason.is_empty() {
        return Err(ProposalError::ReasonRequired);
    }
    write(
        ledger,
        actor,
        &input.fiscal_year_id,
        &input.month,
        Request::Final {
            version: input.version,
        },
        Some(reason.to_owned()),
        utc,
    )
}

/// The view of the month a write named, after it.
fn answer(
    session: &Session,
    fiscal_year_id: String,
    month: String,
    today: Date,
) -> Result<BoardPackView, CommandError> {
    let names = user_names(session)?;
    let input = BoardPackArgs {
        fiscal_year_id,
        month: Some(month),
    };
    board_pack(session.connection(), &input, today, &names).map_err(refused)
}

fn pack_command(
    session: &mut Session,
    arguments: BoardPackArgs,
    clock: &dyn Clock,
) -> Result<BoardPackView, CommandError> {
    let names = user_names(session)?;
    board_pack(session.connection(), &arguments, clock.now().date(), &names).map_err(refused)
}

fn save_command(
    session: &mut Session,
    arguments: SaveBoardCommentaryArgs,
    clock: &dyn Clock,
) -> Result<BoardPackView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_board_commentary(ledger, actor, &arguments, utc).map_err(refused)?;
    answer(
        session,
        arguments.fiscal_year_id,
        arguments.month,
        utc.date(),
    )
}

fn mark_command(
    session: &mut Session,
    arguments: MarkBoardPackFinalArgs,
    clock: &dyn Clock,
) -> Result<BoardPackView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    mark_board_pack_final(ledger, actor, &arguments, utc).map_err(refused)?;
    answer(
        session,
        arguments.fiscal_year_id,
        arguments.month,
        utc.date(),
    )
}

/// Registers the three board pack commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_board_pack(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::BoardPack,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        pack_command,
    )?;
    add(
        commands,
        CommandName::SaveBoardCommentary,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add(
        commands,
        CommandName::MarkBoardPackFinal,
        &[Role::Owner, Role::Reviewer],
        mark_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> Date {
        text.parse().expect("a date")
    }

    fn commentary(version: u32, status: BoardPackStatus, summary: &str) -> BoardCommentary {
        BoardCommentary {
            version,
            status,
            sections: BoardSections {
                summary: summary.to_owned(),
                ..BoardSections::default()
            },
            reason: None,
            saved_by: String::new(),
            saved_at: String::new(),
        }
    }

    #[test]
    fn board_pack_versions_and_default_month() {
        let months = months_of(date("2027-04-06"), date("2028-04-05"));
        assert_eq!(default_month(&months, date("2026-01-01")), 0);
        assert_eq!(default_month(&months, date("2027-05-31")), 0);
        assert_eq!(default_month(&months, date("2027-06-01")), 1);
        assert_eq!(default_month(&months, date("2029-01-01")), 12);

        let text = |summary: &str| {
            Request::Save(BoardSections {
                summary: summary.to_owned(),
                ..BoardSections::default()
            })
        };
        assert_eq!(next_status(None, &text("")), Ok(None));
        assert_eq!(
            next_status(None, &text("Sales up")),
            Ok(Some(BoardPackStatus::Draft))
        );

        let final_v3 = commentary(3, BoardPackStatus::Final, "Sales up");
        assert_eq!(next_status(Some(&final_v3), &text("Sales up")), Ok(None));
        assert_eq!(
            next_status(Some(&final_v3), &text("Sales down")),
            Ok(Some(BoardPackStatus::Draft))
        );
        assert_eq!(
            next_status(Some(&final_v3), &Request::Final { version: 2 }),
            Err(ProposalError::SetChanged)
        );
        assert_eq!(
            next_status(Some(&final_v3), &Request::Final { version: 3 }),
            Ok(None)
        );

        let draft_v3 = commentary(3, BoardPackStatus::Draft, "Sales up");
        assert_eq!(
            next_status(Some(&draft_v3), &Request::Final { version: 3 }),
            Ok(Some(BoardPackStatus::Final))
        );
        assert_eq!(
            next_status(None, &Request::Final { version: 1 }),
            Err(ProposalError::NotFound)
        );
    }
}
