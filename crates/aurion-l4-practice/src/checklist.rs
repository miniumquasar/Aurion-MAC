//! G: the accountant's checklist page (plan section 35). Live checks computed from the book, in
//! the plan's groups, and the decisions the books depend on. Each decision is a versioned record
//! (`decision.<key>`, written only by `record_decision`) with its choice, reason, evidence and
//! effective date; the person and time are those of its `POLICY_CHANGED` row. A decision with an
//! engine setting writes that setting first, through the cartridge's own check, so every later
//! draft, preview and return reads it. Posted figures never change: the receipt counts the posted
//! documents dated from the effective date. A decision effective on or before the lock date needs
//! the person's own password (the locked-period rule, A4).
//!
//! shortcut: affected posted documents are counted, not drafted into an adjustment; add the
//! reviewed adjustment draft when a decision with posted effect is first changed on a live book.

use aurion_l1_ledger::{Date, UtcTimestamp};
use aurion_l1_ledger::period::{self, StatutoryPeriodFilter, StatutoryPeriodState};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::commands::CommandError;
use crate::permissions::{Session, VaultSettingChange, passphrase_checked, save_vault_setting, vault_setting, write_vault_setting};

/// The key prefix of a decision record.
pub const DECISION: &str = "decision.";

/// One decision the books depend on: its key, question, choices (value, label) and the UK
/// cartridge setting it writes, if the engine has one.
struct Spec {
    key: &'static str,
    question: &'static str,
    choices: &'static [(&'static str, &'static str)],
    setting: Option<&'static str>,
}

const DECISIONS: [Spec; 4] = [
    Spec {
        key: "vat_rounding",
        question: "How is UK VAT rounded on documents?",
        choices: &[("line", "Per line"), ("document_down", "Per document, rounded down")],
        setting: Some("vat.rounding"),
    },
    Spec {
        key: "box_conversion",
        question: "How are UK return boxes 6 to 9 presented?",
        choices: &[("whole_pounds_toward_zero", "Whole pounds, pence left out toward zero")],
        setting: None,
    },
    Spec {
        key: "cash_exit",
        question: "How is VAT still deferred treated when leaving the cash accounting scheme?",
        choices: &[("guided_release_at_period_end", "Released into the return of a VAT period end, by the guided exit")],
        setting: None,
    },
    Spec {
        key: "locked_period_allocations",
        question: "May payments be allocated to documents inside a locked period?",
        choices: &[("refuse", "No; move the lock date back first, with your password")],
        setting: None,
    },
];

/// A decision as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct DecisionRecord {
    pub choice: String,
    pub reason: String,
    pub evidence: String,
    pub effective_from: String,
}

/// One choice of a decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DecisionChoice {
    pub value: String,
    pub label: String,
}

/// A decision with its newest record, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DecisionView {
    pub key: String,
    pub question: String,
    pub choices: Vec<DecisionChoice>,
    /// The engine setting it writes and the value the engine reads now.
    pub engine_setting: Option<String>,
    pub engine_value: Option<String>,
    pub current: Option<DecisionRecord>,
    pub version: u32,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
}

/// One live check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChecklistCheck {
    /// opening_and_imports, periods_and_locks, vat_and_return, backups_and_restores,
    /// practice_controls or decisions.
    pub group: String,
    pub id: String,
    pub label: String,
    /// passed, failed or decide.
    pub state: String,
    pub detail: String,
    /// The screen that holds the figure behind it.
    pub screen: String,
}

/// The page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AccountantChecklistView {
    pub lock_date: Option<String>,
    pub checks: Vec<ChecklistCheck>,
    pub decisions: Vec<DecisionView>,
}

/// `record_decision`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RecordDecisionArgs {
    pub key: String,
    pub choice: String,
    pub reason: String,
    pub evidence: String,
    pub effective_from: String,
    /// Needed when `effective_from` is on or before the lock date.
    #[ts(optional)]
    pub passphrase: Option<String>,
}

/// What `record_decision` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DecisionReceipt {
    pub key: String,
    pub version: u32,
    pub engine_setting_written: bool,
    /// Posted sales and purchase documents dated from `effective_from`: their figures stay.
    pub affected_posted_documents: u32,
}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

fn sql_error(error: rusqlite::Error) -> CommandError {
    CommandError::Ledger(error.into())
}

fn check(group: &str, id: &str, label: &str, state: &str, detail: String, screen: &str) -> ChecklistCheck {
    ChecklistCheck {
        group: group.to_owned(),
        id: id.to_owned(),
        label: label.to_owned(),
        state: state.to_owned(),
        detail,
        screen: screen.to_owned(),
    }
}

/// A record's version, value, and the name and time of its audit row.
type Newest = (i64, String, Option<String>, String);

/// The newest record of `key`.
fn newest(session: &Session, key: &str) -> Result<Option<Newest>, CommandError> {
    use rusqlite::OptionalExtension;
    let sql = session.connection().sqlite();
    let row: Option<(i64, String)> = sql
        .query_row(
            "SELECT version, value FROM l4_vault_setting_version WHERE setting_key = ?1 ORDER BY version DESC LIMIT 1",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(sql_error)?;
    let Some((version, value)) = row else { return Ok(None) };
    let (actor, utc): (String, String) = sql
        .query_row(
            "SELECT actor, utc FROM l1_audit_event WHERE object_ref = ?1 ORDER BY seq DESC LIMIT 1",
            [format!("setting:{key}")],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(sql_error)?;
    let user = serde_json::from_str::<serde_json::Value>(&actor)
        .ok()
        .and_then(|actor| actor["user_id"].as_str().map(str::to_owned));
    let name = match user {
        Some(user) => sql
            .query_row("SELECT name FROM l4_user WHERE user_id = ?1", [user], |row| row.get(0))
            .optional()
            .map_err(sql_error)?,
        None => None,
    };
    Ok(Some((version, value, name, utc)))
}

fn decisions(session: &Session) -> Result<Vec<DecisionView>, CommandError> {
    DECISIONS
        .iter()
        .map(|spec| {
            let newest = newest(session, &format!("{DECISION}{}", spec.key))?;
            let engine_value = match spec.setting {
                Some(setting) => vault_setting(session, &format!("cartridge.uk.{setting}"))?,
                None => None,
            };
            let (version, current, decided_by, decided_at) = match newest {
                Some((version, value, name, utc)) => {
                    (version, serde_json::from_str::<DecisionRecord>(&value).ok(), name, Some(utc))
                }
                None => (0, None, None, None),
            };
            Ok(DecisionView {
                key: spec.key.to_owned(),
                question: spec.question.to_owned(),
                choices: spec
                    .choices
                    .iter()
                    .map(|(value, label)| DecisionChoice { value: (*value).to_owned(), label: (*label).to_owned() })
                    .collect(),
                engine_setting: spec.setting.map(|setting| format!("cartridge.uk.{setting}")),
                engine_value,
                current,
                version: u32::try_from(version).map_err(|_| CommandError::ShapeInvalid)?,
                decided_by,
                decided_at,
            })
        })
        .collect()
}

fn count(session: &Session, query: &str, parameter: &str) -> Result<i64, CommandError> {
    session.connection().sqlite().query_row(query, [parameter], |row| row.get(0)).map_err(sql_error)
}

/// `accountant_checklist`: every check computed now from the book, and every decision.
pub fn checklist(session: &Session, today: Date) -> Result<AccountantChecklistView, CommandError> {
    let ledger = session.connection();
    let book_id = session.book_id();
    let mut checks = Vec::new();

    let opening = aurion_l2_subledger::documents::has_live_opening(ledger)?;
    checks.push(if opening {
        check("opening_and_imports", "opening", "One live opening balance", "passed", "The book holds one live opening balance.".to_owned(), "opening_balances")
    } else {
        check("opening_and_imports", "opening", "One live opening balance", "decide", "No opening balance is posted. Import one, or record that the business started with none.".to_owned(), "opening_balances")
    });

    let lock = period::list_fiscal_years(ledger, book_id)?.lock_date;
    checks.push(match lock {
        Some(date) => check("periods_and_locks", "lock_date", "Lock date", "passed", format!("Locked up to {date}."), "periods"),
        None => check("periods_and_locks", "lock_date", "Lock date", "decide", "No lock date is set; finished periods can still change.".to_owned(), "periods"),
    });
    let periods = period::list_statutory_periods(
        ledger,
        &StatutoryPeriodFilter { book_id, obligation: None, containing: None, state: None },
    )?;
    let overdue: Vec<String> = periods
        .iter()
        .filter(|view| view.end < today && view.state != StatutoryPeriodState::Finalised)
        .map(|view| view.code.clone())
        .collect();
    checks.push(if overdue.is_empty() {
        check("periods_and_locks", "periods_finalised", "Ended statutory periods are finalised", "passed", "Every statutory period that has ended is finalised.".to_owned(), "return")
    } else {
        check("periods_and_locks", "periods_finalised", "Ended statutory periods are finalised", "failed", format!("Ended and not finalised: {}.", overdue.join(", ")), "return")
    });

    checks.push(match vault_setting(session, "vat_registration")? {
        Some(number) => check("vat_and_return", "vat_registration", "VAT registration recorded", "passed", format!("Registration {number}."), "return"),
        None => check("vat_and_return", "vat_registration", "VAT registration recorded", "decide", "No VAT registration is recorded; a handoff file cannot be written.".to_owned(), "return"),
    });
    let mut unreconciled = Vec::new();
    for view in periods.iter().filter(|view| view.state == StatutoryPeriodState::Finalised) {
        let state: Option<String> = {
            use rusqlite::OptionalExtension;
            session
                .connection()
                .sqlite()
                .query_row(
                    "SELECT state FROM l3_vat_handoff WHERE statutory_period_id = ?1 ORDER BY handoff_row_id DESC LIMIT 1",
                    [view.statutory_period_id.to_string()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sql_error)?
        };
        if state.as_deref() != Some("reconciled") {
            unreconciled.push(view.code.clone());
        }
    }
    checks.push(if unreconciled.is_empty() {
        check("vat_and_return", "handoff_reconciled", "Finalised returns match their handoff file", "passed", "Every finalised period's handoff file came back reconciled.".to_owned(), "return")
    } else {
        check("vat_and_return", "handoff_reconciled", "Finalised returns match their handoff file", "decide", format!("No reconciled handoff file for: {}. Check the filing product's copy.", unreconciled.join(", ")), "return")
    });

    let max_age = vault_setting(session, crate::commands::BACKUP_MAX_AGE_KEY)?
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(crate::commands::BACKUP_MAX_AGE_DEFAULT_DAYS);
    let newest_backup: Option<String> = session
        .connection()
        .sqlite()
        .query_row("SELECT substr(MAX(utc), 1, 10) FROM l1_audit_event WHERE action = 'BACKUP_MADE'", [], |row| row.get(0))
        .map_err(sql_error)?;
    let backup_date = newest_backup.as_deref().and_then(|text| text.parse::<Date>().ok());
    checks.push(match backup_date {
        Some(made) if made.add_days(max_age).is_some_and(|limit| limit >= today) => {
            check("backups_and_restores", "backup_age", "A recent backup", "passed", format!("Newest backup {made}; at most {max_age} days old is allowed."), "vault")
        }
        Some(made) => check("backups_and_restores", "backup_age", "A recent backup", "failed", format!("Newest backup {made} is more than {max_age} days old."), "vault"),
        None => check("backups_and_restores", "backup_age", "A recent backup", "failed", "No backup has been made.".to_owned(), "vault"),
    });

    checks.push(if vault_setting(session, crate::engagement::KEY)?.is_some() {
        check("practice_controls", "engagement", "Engagement recorded", "passed", "The engagement, its permitted work and conflict check are recorded.".to_owned(), "users")
    } else {
        check("practice_controls", "engagement", "Engagement recorded", "failed", "Tax-return work is held until the engagement is recorded.".to_owned(), "users")
    });
    let registers = crate::registers::registers(session)?;
    let open: Vec<String> = registers
        .risks
        .iter()
        .filter(|entry| entry.risk.impact == "critical" && entry.risk.state == "open")
        .map(|entry| entry.name.clone())
        .collect();
    checks.push(if open.is_empty() {
        check("practice_controls", "critical_risks", "No open critical risk", "passed", "No critical risk is open.".to_owned(), "registers")
    } else {
        check("practice_controls", "critical_risks", "No open critical risk", "failed", format!("Open critical risks: {}.", open.join(", ")), "registers")
    });
    let uncontained: Vec<String> = registers.incidents.iter().filter(|entry| !entry.incident.contained).map(|entry| entry.name.clone()).collect();
    checks.push(if uncontained.is_empty() {
        check("practice_controls", "incidents_contained", "Privacy incidents contained", "passed", "Every recorded incident is contained.".to_owned(), "registers")
    } else {
        check("practice_controls", "incidents_contained", "Privacy incidents contained", "failed", format!("Not contained: {}.", uncontained.join(", ")), "registers")
    });

    let decisions = decisions(session)?;
    for decision in &decisions {
        checks.push(match &decision.current {
            Some(record) => {
                let label = decision.choices.iter().find(|choice| choice.value == record.choice).map_or(record.choice.as_str(), |choice| choice.label.as_str());
                let by = decision.decided_by.as_deref().unwrap_or("an unknown user");
                check("decisions", &decision.key, &decision.question, "passed", format!("{label}, from {}; decided by {by}.", record.effective_from), "accountant_checklist")
            }
            None => check("decisions", &decision.key, &decision.question, "decide", "Not decided yet.".to_owned(), "accountant_checklist"),
        });
    }
    Ok(AccountantChecklistView { lock_date: lock.map(|date| date.to_string()), checks, decisions })
}

fn filled(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 500
}

/// `record_decision`: validates, applies the locked-period rule, writes the engine setting if the
/// decision has one, then the decision record.
pub fn record_decision(session: &mut Session, arguments: &RecordDecisionArgs, utc: UtcTimestamp) -> Result<DecisionReceipt, CommandError> {
    let spec = DECISIONS.iter().find(|spec| spec.key == arguments.key).ok_or_else(|| other("DecisionInvalid"))?;
    let effective: Date = arguments.effective_from.parse().map_err(|_| other("DecisionInvalid"))?;
    if !spec.choices.iter().any(|(value, _)| *value == arguments.choice) || !filled(&arguments.reason) || !filled(&arguments.evidence) {
        return Err(other("DecisionInvalid"));
    }
    if period::list_fiscal_years(session.connection(), session.book_id())?.lock_date.is_some_and(|lock| effective <= lock) {
        passphrase_checked(session, arguments.passphrase.as_deref().unwrap_or(""))?;
    }
    let engine_setting_written = match spec.setting {
        Some(setting) if vault_setting(session, &format!("cartridge.uk.{setting}"))?.as_deref() != Some(arguments.choice.as_str()) => {
            let change = VaultSettingChange::CartridgeSetting {
                cartridge_id: "uk".to_owned(),
                key: setting.to_owned(),
                value: arguments.choice.clone(),
            };
            save_vault_setting(session, &change, utc)?;
            true
        }
        _ => false,
    };
    let affected = if spec.setting.is_some() {
        count(
            session,
            "SELECT COUNT(*) FROM l1_document WHERE date >= ?1 AND reversal = 0 AND document_type IN \
             ('sales_invoice', 'purchase_bill', 'sales_credit_note', 'purchase_credit_note')",
            &arguments.effective_from,
        )?
    } else {
        0
    };
    let record = DecisionRecord {
        choice: arguments.choice.clone(),
        reason: arguments.reason.trim().to_owned(),
        evidence: arguments.evidence.trim().to_owned(),
        effective_from: effective.to_string(),
    };
    let value = serde_json::to_string(&record).map_err(|_| CommandError::ShapeInvalid)?;
    write_vault_setting(session, format!("{DECISION}{}", spec.key), value, utc)?;
    let version = newest(session, &format!("{DECISION}{}", spec.key))?.map_or(0, |(version, ..)| version);
    Ok(DecisionReceipt {
        key: spec.key.to_owned(),
        version: u32::try_from(version).map_err(|_| CommandError::ShapeInvalid)?,
        engine_setting_written,
        affected_posted_documents: u32::try_from(affected).map_err(|_| CommandError::ShapeInvalid)?,
    })
}
