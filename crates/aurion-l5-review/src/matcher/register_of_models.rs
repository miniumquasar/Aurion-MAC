//! Model register (v1): every saved model of the eleven kinds, with its current version, who
//! saved it first (its owner) and last, and where its review stands. A person records a review
//! of the current version, approved or changes needed, with a note held beside the books.
//! Nothing here posts, drafts, approves a document or locks. A review adds a row; none is edited.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::journal_audit::{name_of, user_names};
use crate::proposal::{ProposalError, add, digest_of, refused};

/// The kinds of saved model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ModelKind {
    /// A forecast.
    Forecast,
    /// A forecast driver.
    Driver,
    /// A scenario.
    Scenario,
    /// The budget of a fiscal year.
    Budget,
    /// A capital project.
    CapitalProject,
    /// The loss rates by aged bucket.
    CreditLossMatrix,
    /// The capital structure.
    CapitalStructure,
    /// A valuation.
    Valuation,
    /// A corporate tax computation.
    TaxComputation,
    /// A treatment skill.
    TreatmentSkill,
    /// A recurring journal.
    RecurringJournal,
}

/// What a person found when reviewing a version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ReviewOutcome {
    /// The version is fit for use.
    Approved,
    /// The version needs changes.
    ChangesNeeded,
}

/// Where the review of a model stands against its current version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ModelStanding {
    /// The latest review approved the current version.
    Approved,
    /// The latest review asked for changes to the current version.
    ChangesNeeded,
    /// The latest review is of an earlier version.
    NotReviewedSince,
    /// No review yet.
    NotReviewed,
}

/// One review of a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ModelReview {
    /// Its number for the model, from 1.
    pub review_no: u32,
    /// The version of the model it reviewed.
    pub model_version: u32,
    /// What the reviewer found.
    pub outcome: ReviewOutcome,
    /// The reviewer's note.
    pub note: String,
    /// The name of the reviewer.
    pub reviewed_by: String,
    /// When it was recorded.
    pub reviewed_at: String,
}

/// One saved model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ModelEntry {
    /// Its kind.
    pub kind: ModelKind,
    /// Its id within the kind, decimal text.
    pub object_id: String,
    /// Its name.
    pub name: String,
    /// Its current version.
    pub version: u32,
    /// The name of who saved version 1.
    pub owner: String,
    /// The name of who saved the current version.
    pub saved_by: String,
    /// When the current version was saved.
    pub saved_at: String,
    /// Where its review stands.
    pub standing: ModelStanding,
    /// The standing as a sentence.
    pub standing_text: String,
    /// Its reviews, newest first.
    pub reviews: Vec<ModelReview>,
}

/// `model_register`: one kind, or every kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ModelRegisterArgs {
    /// The kind; absent means every kind.
    #[serde(default)]
    pub kind: Option<ModelKind>,
}

/// The answer of `model_register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ModelRegisterView {
    /// The kind asked for, if one was.
    pub kind: Option<ModelKind>,
    /// The models listed.
    pub models: u32,
    /// Those whose latest review is of the current version.
    pub reviewed: u32,
    /// The rest.
    pub not_reviewed: u32,
    /// The models, by kind and then id.
    pub entries: Vec<ModelEntry>,
}

/// `review_model`: a person's review of the current version of a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReviewModelArgs {
    /// The kind.
    pub kind: ModelKind,
    /// Its id within the kind, decimal text.
    pub object_id: String,
    /// The version reviewed; it must be the current one.
    pub version: u32,
    /// What the reviewer found.
    pub outcome: ReviewOutcome,
    /// The note; it may not be blank.
    pub note: String,
}

/// The answer of `review_model`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ModelReviewedView {
    /// The kind.
    pub kind: ModelKind,
    /// Its id within the kind, decimal text.
    pub object_id: String,
    /// The number of the review, from 1.
    pub review_no: u32,
    /// The version it reviewed.
    pub model_version: u32,
    /// When it was recorded.
    pub reviewed_at: String,
}

/// Each kind, its text in `l5_model_review`, and the read of its versions by id and version.
const KINDS: [(ModelKind, &str, &str); 11] = [
    (
        ModelKind::Forecast,
        "forecast",
        "SELECT forecast_id, version, name, saved_by, saved_at FROM l5_forecast_version \
         ORDER BY 1, 2",
    ),
    (
        ModelKind::Driver,
        "driver",
        "SELECT driver_id, version, name, saved_by, saved_at FROM l5_driver_version ORDER BY 1, 2",
    ),
    (
        ModelKind::Scenario,
        "scenario",
        "SELECT scenario_id, version, name, saved_by, saved_at FROM l5_scenario_version \
         ORDER BY 1, 2",
    ),
    (
        ModelKind::Budget,
        "budget",
        "SELECT fiscal_year_id, version, 'Fiscal year ' || start_date || ' to ' || end_date, \
         saved_by, saved_at FROM l5_budget_version JOIN l1_fiscal_year USING (fiscal_year_id) \
         ORDER BY 1, 2",
    ),
    (
        ModelKind::CapitalProject,
        "capital_project",
        "SELECT project_id, version, name, saved_by, saved_at FROM l5_capital_project_version \
         ORDER BY 1, 2",
    ),
    (
        ModelKind::CreditLossMatrix,
        "credit_loss_matrix",
        "SELECT 1, version, 'Loss rates by aged bucket', saved_by, saved_at \
         FROM l5_loss_rate_version ORDER BY 1, 2",
    ),
    (
        ModelKind::CapitalStructure,
        "capital_structure",
        "SELECT structure_id, version, name, saved_by, saved_at \
         FROM l5_capital_structure_version ORDER BY 1, 2",
    ),
    (
        ModelKind::Valuation,
        "valuation",
        "SELECT valuation_id, version, name, saved_by, saved_at FROM l5_valuation_version \
         ORDER BY 1, 2",
    ),
    (
        ModelKind::TaxComputation,
        "tax_computation",
        "SELECT computation_id, version, name, saved_by, saved_at \
         FROM l5_tax_computation_version ORDER BY 1, 2",
    ),
    (
        ModelKind::TreatmentSkill,
        "treatment_skill",
        "SELECT skill_id, version, name, saved_by, saved_at FROM l5_skill_version ORDER BY 1, 2",
    ),
    (
        ModelKind::RecurringJournal,
        "recurring_journal",
        "SELECT recurring_id, version, name, saved_by, saved_at \
         FROM l5_recurring_journal_version ORDER BY 1, 2",
    ),
];

/// One saved version of a model.
struct Saved {
    object_id: i64,
    version: u32,
    name: String,
    saved_by: String,
    saved_at: String,
}

/// One stored review; `reviewed_by` is still a user id.
struct Stored {
    object_id: i64,
    review: ModelReview,
}

fn count(size: usize) -> u32 {
    u32::try_from(size).unwrap_or(u32::MAX)
}

fn outcome_text(outcome: ReviewOutcome) -> &'static str {
    match outcome {
        ReviewOutcome::Approved => "approved",
        ReviewOutcome::ChangesNeeded => "changes_needed",
    }
}

/// The standing of a model at `version`, given the model version and outcome of its latest
/// review.
fn standing(version: u32, last: Option<(u32, ReviewOutcome)>) -> (ModelStanding, String) {
    match last {
        None => (ModelStanding::NotReviewed, "Not reviewed".to_owned()),
        Some((reviewed, ReviewOutcome::Approved)) if reviewed == version => (
            ModelStanding::Approved,
            format!("Approved at version {reviewed}"),
        ),
        Some((reviewed, ReviewOutcome::ChangesNeeded)) if reviewed == version => (
            ModelStanding::ChangesNeeded,
            format!("Changes needed at version {reviewed}"),
        ),
        Some((reviewed, _)) => (
            ModelStanding::NotReviewedSince,
            format!("Not reviewed since version {reviewed}"),
        ),
    }
}

/// The models of one kind. `saved` ascends by id and version; `reviews` are this kind's.
fn fold(
    kind: ModelKind,
    saved: &[Saved],
    reviews: &[Stored],
    names: &BTreeMap<String, String>,
) -> Vec<ModelEntry> {
    saved
        .chunk_by(|one, other| one.object_id == other.object_id)
        .filter_map(|versions| {
            let (first, last) = (versions.first()?, versions.last()?);
            let mut mine: Vec<ModelReview> = reviews
                .iter()
                .filter(|stored| stored.object_id == last.object_id)
                .map(|stored| ModelReview {
                    reviewed_by: name_of(names, &stored.review.reviewed_by),
                    ..stored.review.clone()
                })
                .collect();
            mine.sort_by_key(|review| Reverse(review.review_no));
            let (standing, standing_text) = standing(
                last.version,
                mine.first()
                    .map(|review| (review.model_version, review.outcome)),
            );
            Some(ModelEntry {
                kind,
                object_id: last.object_id.to_string(),
                name: last.name.clone(),
                version: last.version,
                owner: name_of(names, &first.saved_by),
                saved_by: name_of(names, &last.saved_by),
                saved_at: last.saved_at.clone(),
                standing,
                standing_text,
                reviews: mine,
            })
        })
        .collect()
}

fn view_of(kind: Option<ModelKind>, entries: Vec<ModelEntry>) -> ModelRegisterView {
    let reviewed = entries
        .iter()
        .filter(|entry| {
            matches!(
                entry.standing,
                ModelStanding::Approved | ModelStanding::ChangesNeeded
            )
        })
        .count();
    ModelRegisterView {
        kind,
        models: count(entries.len()),
        reviewed: count(reviewed),
        not_reviewed: count(entries.len() - reviewed),
        entries,
    }
}

fn saved_of(connection: &Connection, sql: &str) -> Result<Vec<Saved>, ProposalError> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement
        .query_map([], |row| {
            Ok(Saved {
                object_id: row.get(0)?,
                version: row.get(1)?,
                name: row.get(2)?,
                saved_by: row.get(3)?,
                saved_at: row.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// `model_register`: the saved models of one kind or of every kind, each with its reviews.
/// `names` is the name of each user by id. Writes nothing.
///
/// # Errors
/// Kernel errors.
pub fn model_register(
    ledger: &LedgerConnection,
    input: &ModelRegisterArgs,
    names: &BTreeMap<String, String>,
) -> Result<ModelRegisterView, ProposalError> {
    let connection = ledger.read_sql();
    let mut statement = connection.prepare(
        "SELECT kind, object_id, review_no, model_version, outcome = 'approved', note, \
         reviewed_by, reviewed_at FROM l5_model_review ORDER BY kind, object_id, review_no",
    )?;
    let found = statement.query_map([], |row| {
        let outcome = if row.get::<_, bool>(4)? {
            ReviewOutcome::Approved
        } else {
            ReviewOutcome::ChangesNeeded
        };
        Ok((
            row.get::<_, String>(0)?,
            Stored {
                object_id: row.get(1)?,
                review: ModelReview {
                    review_no: row.get(2)?,
                    model_version: row.get(3)?,
                    outcome,
                    note: row.get(5)?,
                    reviewed_by: row.get(6)?,
                    reviewed_at: row.get(7)?,
                },
            },
        ))
    })?;
    let mut reviews: BTreeMap<String, Vec<Stored>> = BTreeMap::new();
    for row in found {
        let (kind, stored) = row?;
        reviews.entry(kind).or_default().push(stored);
    }
    let mut entries = Vec::new();
    for (kind, text, sql) in KINDS {
        if input.kind.is_some_and(|asked| asked != kind) {
            continue;
        }
        let mine = reviews.remove(text).unwrap_or_default();
        entries.extend(fold(kind, &saved_of(connection, sql)?, &mine, names));
    }
    Ok(view_of(input.kind, entries))
}

/// `review_model`: a person's review of the current version of a saved model, as a new row.
/// `MASTER_DATA_CHANGED`. The model itself is not touched.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number; `ReasonRequired` for a blank note; `NotFound`
/// for a model that was never saved; `SetChanged` when `version` is not the current one. Nothing
/// is written on a refusal.
pub fn review_model(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &ReviewModelArgs,
    utc: UtcTimestamp,
) -> Result<ModelReviewedView, ProposalError> {
    let object_key = input
        .object_id
        .parse::<i64>()
        .map_err(|_| ProposalError::Ledger(LedgerError::ShapeInvalid))?;
    let note = input.note.trim();
    if note.is_empty() {
        return Err(ProposalError::ReasonRequired);
    }
    let (_, text, sql) = KINDS
        .into_iter()
        .find(|(kind, _, _)| *kind == input.kind)
        .ok_or(ProposalError::NotFound)?;
    let current = saved_of(ledger.read_sql(), sql)?
        .iter()
        .filter(|saved| saved.object_id == object_key)
        .map(|saved| saved.version)
        .max()
        .ok_or(ProposalError::NotFound)?;
    if input.version != current {
        return Err(ProposalError::SetChanged);
    }
    let reviewed_at = utc.to_string();
    let outcome = outcome_text(input.outcome);
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let review_no: u32 = unit.sql().query_row(
            "SELECT COALESCE(MAX(review_no), 0) + 1 FROM l5_model_review \
             WHERE kind = ?1 AND object_id = ?2",
            params![text, object_key],
            |row| row.get(0),
        )?;
        unit.sql().execute(
            "INSERT INTO l5_model_review (kind, object_id, review_no, model_version, outcome, \
             note, reviewed_by, reviewed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                text,
                object_key,
                review_no,
                current,
                outcome,
                note,
                actor.user_id().to_string(),
                reviewed_at
            ],
        )?;
        let payload = json!({
            "review_no": review_no,
            "model_version": current,
            "outcome": outcome,
            "note": digest_of(&json!(note)),
        });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("model_review:{text}:{object_key}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(ModelReviewedView {
            kind: input.kind,
            object_id: object_key.to_string(),
            review_no,
            model_version: current,
            reviewed_at: reviewed_at.clone(),
        })
    })
}

fn register_command(
    session: &mut Session,
    arguments: ModelRegisterArgs,
    _: &dyn Clock,
) -> Result<ModelRegisterView, CommandError> {
    let names = user_names(session)?;
    model_register(session.connection(), &arguments, &names).map_err(refused)
}

fn review_command(
    session: &mut Session,
    arguments: ReviewModelArgs,
    clock: &dyn Clock,
) -> Result<ModelReviewedView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    review_model(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers `model_register` and `review_model` on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_model_reviews(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::ModelRegister,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        register_command,
    )?;
    add(
        commands,
        CommandName::ReviewModel,
        &[Role::Owner, Role::Reviewer],
        review_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(object_id: i64, version: u32, saved_by: &str) -> Saved {
        Saved {
            object_id,
            version,
            name: format!("Model {object_id}"),
            saved_by: saved_by.to_owned(),
            saved_at: "2026-12-01T09:00:00Z".to_owned(),
        }
    }

    fn reviewed(object_id: i64, review_no: u32, outcome: ReviewOutcome) -> Stored {
        Stored {
            object_id,
            review: ModelReview {
                review_no,
                model_version: 1,
                outcome,
                note: "Checked".to_owned(),
                reviewed_by: "1".to_owned(),
                reviewed_at: "2026-12-02T09:00:00Z".to_owned(),
            },
        }
    }

    #[test]
    fn register_folds_owner_version_and_standing() {
        let names: BTreeMap<String, String> = [("1", "Ann"), ("2", "Ben")]
            .into_iter()
            .map(|(id, name)| (id.to_owned(), name.to_owned()))
            .collect();
        let versions = [saved(1, 1, "1"), saved(1, 2, "2"), saved(2, 1, "9"), saved(3, 1, "1")];
        let reviews = [
            reviewed(1, 1, ReviewOutcome::Approved),
            reviewed(2, 1, ReviewOutcome::ChangesNeeded),
            reviewed(2, 2, ReviewOutcome::Approved),
        ];
        let entries = fold(ModelKind::Forecast, &versions, &reviews, &names);
        let [first, second, third] = &entries[..] else {
            panic!("three models")
        };
        assert_eq!(
            (first.owner.as_str(), first.version, first.saved_by.as_str()),
            ("Ann", 2, "Ben")
        );
        assert_eq!(first.standing, ModelStanding::NotReviewedSince);
        assert_eq!(first.standing_text, "Not reviewed since version 1");

        assert_eq!(second.owner, "User 9");
        assert_eq!(second.standing, ModelStanding::Approved);
        assert_eq!(second.standing_text, "Approved at version 1");
        let order: Vec<u32> = second.reviews.iter().map(|review| review.review_no).collect();
        assert_eq!(order, [2, 1]);
        assert_eq!(second.reviews[0].reviewed_by, "Ann");

        assert_eq!(third.standing, ModelStanding::NotReviewed);

        let view = view_of(None, entries);
        assert_eq!((view.models, view.reviewed, view.not_reviewed), (3, 1, 2));
    }
}
