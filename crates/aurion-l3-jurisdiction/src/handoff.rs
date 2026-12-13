//! `l3.handoff` (AC24): the VAT handoff record. AURION files nothing. It writes a handoff file
//! of a prepared return for the person's filing product, and records what that product gives
//! back: a file for another registration, period or return version is refused; one for this
//! return is received, and reconciled when all nine boxes and the direction agree. Every
//! attempt and check is kept, insert-only, as one handoff's history.

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::period::StatutoryPeriodId;
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp, chart};
use aurion_money::Money;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::report_maps::{ReturnDraft, ReturnError, period_view, raw};

/// The format name a handoff file carries.
pub const FORMAT: &str = "aurion.vat_handoff.v1";

/// One box of a handoff file: the exact amount in minor units, and whether the return shows
/// it in whole units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffBox {
    /// The box number.
    pub box_id: String,
    /// The exact amount, in minor units; box 5 is never negative.
    pub value_minor: i64,
    /// Whether the return shows the box in whole units.
    pub whole_units: bool,
    /// The direction of box 5: pay, repayment or nil.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

/// A handoff file: who, which period, which version of the return, and the boxes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffFile {
    /// Always `aurion.vat_handoff.v1`.
    pub format: String,
    /// The book's entity name.
    pub entity_name: String,
    /// The VAT registration number the person set.
    pub registration: String,
    /// The obligation.
    pub obligation: String,
    /// The period code, start and end.
    pub period_code: String,
    /// The first day of the period.
    pub start: String,
    /// The last day of the period.
    pub end: String,
    /// The prepared return this file carries (its stored version).
    pub source_version: i64,
    /// The SHA-256 of that prepared return as stored.
    pub source_digest: String,
    /// The attempt: 1 for the first file of this version, 2 for a retry, and so on.
    pub attempt: i64,
    /// The boxes the return shows.
    pub boxes: Vec<HandoffBox>,
    /// A plain statement that this is not a filing.
    pub notice: String,
}

/// One row of a handoff's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffEvent {
    /// generated, received, reconciled or refused.
    pub state: String,
    /// The attempt the row is about.
    pub attempt: i64,
    /// The prepared return's stored version.
    pub source_version: i64,
    /// The SHA-256 of the file written or read.
    pub file_digest: String,
    /// The differences found, one per line; empty when none.
    pub detail: String,
    /// When.
    pub utc: String,
}

/// What a check of a returned file found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffCheck {
    /// received, reconciled or refused.
    pub state: String,
    /// Each difference found.
    pub differences: Vec<String>,
}

fn digest(text: &str) -> String {
    sha2::Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The newest prepared return of a period: its stored version, its text and the draft.
fn prepared(
    ledger: &(impl LedgerRead + ?Sized),
    period_id: StatutoryPeriodId,
) -> Result<(i64, String, ReturnDraft), ReturnError> {
    let row: Option<(i64, String)> = ledger
        .read_sql()
        .query_row(
            "SELECT return_draft_id, body FROM l3_return_draft WHERE statutory_period_id = ?1 \
             ORDER BY return_draft_id DESC LIMIT 1",
            [raw(period_id)?],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (version, body) = row.ok_or(ReturnError::ReturnNotPrepared)?;
    let draft = serde_json::from_str(&body).map_err(|_| ReturnError::Ledger(LedgerError::ShapeInvalid))?;
    Ok((version, body, draft))
}

/// The handoff file of a period's newest prepared return, as its next attempt. Writes nothing.
///
/// Errors: `ReturnNotPrepared`; `RegistrationMissing` for an empty registration.
pub fn handoff_file(
    ledger: &(impl LedgerRead + ?Sized),
    period_id: StatutoryPeriodId,
    registration: &str,
) -> Result<HandoffFile, ReturnError> {
    let registration = registration.trim();
    if registration.is_empty() {
        return Err(ReturnError::RegistrationMissing);
    }
    let (version, body, draft) = prepared(ledger, period_id)?;
    let written: i64 = ledger.read_sql().query_row(
        "SELECT COUNT(*) FROM l3_vat_handoff WHERE statutory_period_id = ?1 \
         AND return_draft_id = ?2 AND state = 'generated'",
        params![raw(period_id)?, version],
        |row| row.get(0),
    )?;
    Ok(HandoffFile {
        format: FORMAT.to_owned(),
        entity_name: chart::book(ledger)?.entity_name,
        registration: registration.to_owned(),
        obligation: draft.obligation,
        period_code: draft.period_code,
        start: draft.start,
        end: draft.end,
        source_version: version,
        source_digest: digest(&body),
        attempt: written + 1,
        boxes: draft
            .boxes
            .into_iter()
            .map(|entry| HandoffBox {
                box_id: entry.box_id,
                value_minor: entry.value_minor,
                whole_units: entry.whole_units,
                direction: entry.direction,
            })
            .collect(),
        notice: "A handoff file for the person's filing product. It is not a filing: AURION files nothing.".to_owned(),
    })
}

fn record(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    utc: UtcTimestamp,
    period_id: StatutoryPeriodId,
    row: (&str, i64, i64, &str, &str),
) -> Result<(), ReturnError> {
    let (state, attempt, version, file_digest, detail) = row;
    with_unit(ledger, actor, LayerTag::L3, |unit| {
        // shortcut: the closed audit vocabulary (05 section 6) has no handoff code, so the return's
        // own RETURN_PREPARED with a vat_handoff object stands in; a blueprint change adding
        // HANDOFF_GENERATED and HANDOFF_CHECKED would replace it.
        let appended = unit.append_audit(&AuditEventDraft {
            action: AuditAction::new("RETURN_PREPARED")?,
            object_ref: format!("vat_handoff:{period_id}:{state}:{attempt}"),
            payload_digest: file_digest.to_owned(),
            utc,
        })?;
        unit.sql().execute(
            "INSERT INTO l3_vat_handoff (statutory_period_id, return_draft_id, state, attempt, \
             file_digest, detail, utc, audit_seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![raw(period_id)?, version, state, attempt, file_digest, detail, utc.to_string(), appended.seq],
        )?;
        Ok::<(), ReturnError>(())
    })
}

/// Records that the handoff file `text` was written.
///
/// Errors: those of the unit.
pub fn record_generated(
    ledger: &mut LedgerConnection,
    file: &HandoffFile,
    text: &str,
    period_id: StatutoryPeriodId,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<(), ReturnError> {
    record(ledger, actor, utc, period_id, ("generated", file.attempt, file.source_version, &digest(text), ""))
}

/// Checks the file a filing product gave back against the period's newest prepared return and
/// the registration, and records the result: refused for another
/// registration, period or version, or a file AURION did not write; received when it is this
/// return's; reconciled when all nine boxes and the direction agree too.
///
/// Errors: `ReturnNotPrepared`; those of the unit.
pub fn check_returned(
    ledger: &mut LedgerConnection,
    period_id: StatutoryPeriodId,
    registration: &str,
    text: &str,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<HandoffCheck, ReturnError> {
    let (version, body, draft) = prepared(ledger, period_id)?;
    let view = period_view(ledger, period_id, &draft.obligation)?;
    let book = chart::book(ledger)?;
    let shown = |minor: i64, direction: &Option<String>| {
        let text = aurion_l2_subledger::documents::money_text(Money { minor, currency: book.base_currency }).text;
        direction.as_ref().map_or_else(|| text.clone(), |direction| format!("{text} ({direction})"))
    };
    let mut identity = Vec::new();
    let mut amounts = Vec::new();
    let mut attempt = 0;
    match serde_json::from_str::<HandoffFile>(text) {
        Err(_) => identity.push(format!("The file is not an {FORMAT} file.")),
        Ok(file) => {
            attempt = file.attempt;
            if file.format != FORMAT {
                identity.push(format!("The format is {}, not {FORMAT}.", file.format));
            }
            if file.entity_name != book.entity_name {
                identity.push(format!("The entity is {}; this book's is {}.", file.entity_name, book.entity_name));
            }
            if file.registration.trim() != registration.trim() {
                identity.push(format!(
                    "The registration is {}; this book's is {}.",
                    file.registration,
                    registration.trim()
                ));
            }
            if (file.start.as_str(), file.end.as_str()) != (view.start.to_string().as_str(), view.end.to_string().as_str()) {
                identity.push(format!(
                    "The period is {} to {}; this return's is {} to {}.",
                    file.start, file.end, view.start, view.end
                ));
            }
            if file.source_version != version {
                identity.push(format!(
                    "The file carries return version {}; the newest prepared version is {version}.",
                    file.source_version
                ));
            } else if file.source_digest != digest(&body) {
                identity.push(format!("The file's copy of return version {version} is not the one prepared."));
            }
            let written: i64 = ledger.read_sql().query_row(
                "SELECT COUNT(*) FROM l3_vat_handoff WHERE statutory_period_id = ?1 \
                 AND return_draft_id = ?2 AND state = 'generated' AND attempt = ?3",
                params![raw(period_id)?, file.source_version, file.attempt],
                |row| row.get(0),
            )?;
            if written == 0 {
                identity.push(format!("AURION wrote no attempt {} of this return.", file.attempt));
            }
            for entry in &draft.boxes {
                match file.boxes.iter().find(|given| given.box_id == entry.box_id) {
                    None => amounts.push(format!("Box {} is missing.", entry.box_id)),
                    Some(given) if given.value_minor != entry.value_minor || given.direction != entry.direction => {
                        amounts.push(format!(
                            "Box {} is {}; the return has {}.",
                            entry.box_id,
                            shown(given.value_minor, &given.direction),
                            shown(entry.value_minor, &entry.direction)
                        ));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    let state = if !identity.is_empty() {
        "refused"
    } else if amounts.is_empty() {
        "reconciled"
    } else {
        "received"
    };
    let differences: Vec<String> = identity.into_iter().chain(amounts).collect();
    record(ledger, actor, utc, period_id, (state, attempt, version, &digest(text), &differences.join("\n")))?;
    Ok(HandoffCheck { state: state.to_owned(), differences })
}

/// The history of a period's handoffs, oldest first.
///
/// Errors: `Ledger` for an unreadable row.
pub fn history(
    ledger: &(impl LedgerRead + ?Sized),
    period_id: StatutoryPeriodId,
) -> Result<Vec<HandoffEvent>, ReturnError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT state, attempt, return_draft_id, file_digest, detail, utc FROM l3_vat_handoff \
         WHERE statutory_period_id = ?1 ORDER BY handoff_row_id",
    )?;
    let rows = statement.query_map([raw(period_id)?], |row| {
        Ok(HandoffEvent {
            state: row.get(0)?,
            attempt: row.get(1)?,
            source_version: row.get(2)?,
            file_digest: row.get(3)?,
            detail: row.get(4)?,
            utc: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
