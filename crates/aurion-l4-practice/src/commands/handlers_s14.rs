//! The handlers of the S14 commands that need L4's own facts: the audit-trail export, and the
//! facts the month-end checklist and close need that only L4 knows (the backup-age setting, the
//! pinned pack's checklist rules, the result of the last closing snapshot). `build_checklist` and
//! `close_month` are registered by `aurion-l5-review`, which reads those facts through
//! [`close_facts`].

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use aurion_l1_ledger::audit::{
    self, ActorRef, AuditEvent, AuditPageQuery, AuditRange, UserId, detached_sha256,
};
use aurion_l1_ledger::{Date, UtcTimestamp};
use aurion_l3_jurisdiction::book_data::ChecklistItem;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::handlers::add;
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::{self, CloseSnapshotRecord, Role, Session, vault_setting};

/// The vault setting that holds the backup age limit, in days.
pub const BACKUP_MAX_AGE_KEY: &str = "close.backup_max_age_days";
/// The PRODUCT default of the backup age limit, in days.
pub const BACKUP_MAX_AGE_DEFAULT_DAYS: i64 = 31;

/// `export_audit_trail`: where to write the trail. The detached SHA-256 goes beside it as
/// `<save_to>.sha256`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ExportAuditTrailArgs {
    /// A path that does not exist yet.
    pub save_to: String,
}

/// What `export_audit_trail` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditTrailExportView {
    /// The trail file.
    pub saved_to: String,
    /// The detached SHA-256 file.
    pub sha256_saved_to: String,
    /// How many audit rows the trail holds.
    pub row_count: u32,
    /// The hash of the last row.
    pub head_hash: String,
    /// The SHA-256 of the trail file.
    pub file_sha256: String,
}

/// What L4 knows that the month-end checklist needs and the ledger does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseFacts {
    /// The newest backup may be this many days old.
    pub backup_max_age_days: i64,
    /// How the last closing snapshot went.
    pub last_close: CloseSnapshotRecord,
    /// The checklist rules of the newest pin set.
    pub rules: Vec<ChecklistItem>,
    /// The settings saved for the pinned cartridge; empty when the vault pins none.
    pub configuration: aurion_cartridge_api::ConfigurationValues,
}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

/// The facts for the checklist of `session`'s vault. Reads only.
pub fn close_facts(session: &Session) -> Result<CloseFacts, CommandError> {
    let backup_max_age_days = vault_setting(session, BACKUP_MAX_AGE_KEY)?
        .and_then(|text| text.parse::<i64>().ok())
        .filter(|days| *days >= 1)
        .unwrap_or(BACKUP_MAX_AGE_DEFAULT_DAYS);
    let mut rules = aurion_l3_jurisdiction::pin::pinned_checklist_rules(session.connection())
        .map_err(|_| other("Store"))?;
    // A rule the pack ties to a cartridge setting applies only while the setting has that
    // value; a condition that cannot be read leaves the rule in force (D-106).
    let cartridge = super::cartridge_tax::pinned_for(session)
        .ok()
        .map(|pinned| pinned.cartridge_id().to_owned());
    let mut kept = Vec::with_capacity(rules.len());
    for rule in rules.drain(..) {
        if rule_applies(session, cartridge.as_deref(), &rule)? {
            kept.push(rule);
        }
    }
    let rules = kept;
    let configuration = match &cartridge {
        Some(cartridge) => super::cartridge_tax::configuration_of(session.connection().sqlite(), cartridge)?,
        None => aurion_cartridge_api::ConfigurationValues::default(),
    };
    Ok(CloseFacts {
        backup_max_age_days,
        last_close: session.last_close().clone(),
        rules,
        configuration,
    })
}

/// Whether a pack's checklist rule is in force in this vault: a rule whose parameters carry
/// `"when": {"setting": <key>, "equals": <value>}` applies only while that setting of the
/// pinned cartridge holds that value.
// shortcut: an unset setting never equals, so a pack cannot condition on a schema default;
// read the default from the pinned schema here when one needs to.
fn rule_applies(
    session: &Session,
    cartridge: Option<&str>,
    rule: &ChecklistItem,
) -> Result<bool, CommandError> {
    let when = rule.params.as_ref().and_then(|params| params.get("when"));
    let condition = when.and_then(|when| {
        Some((when.get("setting")?.as_str()?, when.get("equals")?.as_str()?))
    });
    let (Some((setting, equals)), Some(cartridge)) = (condition, cartridge) else {
        return Ok(true);
    };
    let saved = vault_setting(session, &format!("cartridge.{cartridge}.{setting}"))?;
    Ok(saved.as_deref() == Some(equals))
}

/// `l4.commands.export_audit_trail`: reads the whole chain through `l1.audit.export_trail`,
/// writes the trail and its detached SHA-256 to paths that do not exist yet, then records
/// `AUDIT_EXPORTED`. A chain that does not verify exports nothing. The new row is not in the
/// file it announces; the next export holds it.
fn export_audit_trail(
    session: &mut Session,
    arguments: ExportAuditTrailArgs,
    clock: &dyn Clock,
) -> Result<AuditTrailExportView, CommandError> {
    let keep = session.vault().ok_or_else(|| other("NotAVault"))?;
    let vault_id = keep.vault_id.clone();
    let schema_version = keep.schema_version;
    let utc = clock.now();
    let export = audit::export_trail(session.connection(), &vault_id, schema_version, utc)?;
    let text = export.to_jsonl()?;
    let target = PathBuf::from(&arguments.save_to);
    let sha_target = PathBuf::from(format!("{}.sha256", arguments.save_to));
    if target.exists() || sha_target.exists() {
        return Err(other("TargetExists"));
    }
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| other("TargetUnwritable"))?;
    let detached = detached_sha256(&text, &file_name);
    let file_sha256 = detached.chars().take(64).collect::<String>();
    let write_new = |path: &PathBuf, bytes: &str| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(bytes.as_bytes()))
    };
    if write_new(&target, &text).is_err() || write_new(&sha_target, &detached).is_err() {
        let _ = fs::remove_file(&target);
        let _ = fs::remove_file(&sha_target);
        return Err(other("TargetUnwritable"));
    }
    permissions::record(
        session,
        "AUDIT_EXPORTED",
        format!("audit_trail:{}", export.header.row_count),
        &json!({
            "row_count": export.header.row_count,
            "head_hash": export.header.head_hash,
            "file_sha256": file_sha256,
        }),
        utc,
    )?;
    Ok(AuditTrailExportView {
        saved_to: arguments.save_to,
        sha256_saved_to: sha_target.display().to_string(),
        row_count: u32::try_from(export.header.row_count).unwrap_or(u32::MAX),
        head_hash: export.header.head_hash,
        file_sha256,
    })
}

/// `list_audit_events`: which audit rows to show. An empty text is no bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListAuditEventsArgs {
    /// The first day, `YYYY-MM-DD`, included.
    pub from: String,
    /// The last day, `YYYY-MM-DD`, included.
    pub to: String,
    /// The action code; empty for any.
    pub action: String,
    /// The `key` of an [`AuditActorOption`]; empty for anyone.
    pub actor: String,
    /// Only rows before this sequence number; absent for the newest page.
    pub before_seq: Option<String>,
}

/// One audit row, as the kernel recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditRowView {
    /// The sequence number.
    pub seq: String,
    /// The time, `YYYY-MM-DDTHH:MM:SSZ`.
    pub utc: String,
    /// Who acted: the user's name, or the non-human kind.
    pub actor: String,
    /// The action code.
    pub action: String,
    /// The object, as `<kind>:<id>`.
    pub object_ref: String,
    /// The row's hash.
    pub hash: String,
    /// The first characters of the hash.
    pub hash_short: String,
}

/// An actor the audit log can be filtered by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditActorOption {
    /// What `ListAuditEventsArgs::actor` takes.
    pub key: String,
    /// What a person reads.
    pub label: String,
}

/// Whether the whole chain verifies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditChainView {
    /// Whether every row verifies.
    pub ok: bool,
    /// The first row that does not verify.
    pub first_bad_seq: Option<String>,
    /// The first characters of the hash of the last row that verifies.
    pub head_hash_short: String,
}

/// One page of the audit log, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditLogView {
    /// The rows of this page.
    pub rows: Vec<AuditRowView>,
    /// The cursor of the next older page; absent when there are no more rows.
    pub older_before_seq: Option<String>,
    /// The chain check; on the newest page only.
    pub chain: Option<AuditChainView>,
    /// Every action code in the chain; on the newest page only.
    pub actions: Vec<String>,
    /// Every actor in the chain; on the newest page only.
    pub actors: Vec<AuditActorOption>,
}

/// How many rows one page of the audit log holds.
pub const PAGE_ROWS: u32 = 200;
const SHORT_HASH: usize = 12;

fn short_hash(hash: &str) -> String {
    hash.chars().take(SHORT_HASH).collect()
}

/// The first second of `from` and the last second of `to`; an empty text is no bound.
fn day_bounds(
    from: &str,
    to: &str,
) -> Result<(Option<UtcTimestamp>, Option<UtcTimestamp>), CommandError> {
    let day = |text: &str| -> Result<Option<Date>, CommandError> {
        match text.trim() {
            "" => Ok(None),
            text => text
                .parse::<Date>()
                .map(Some)
                .map_err(|_| CommandError::ShapeInvalid),
        }
    };
    let (from, to) = (day(from)?, day(to)?);
    if matches!((from, to), (Some(from), Some(to)) if from > to) {
        return Err(CommandError::ShapeInvalid);
    }
    let at = |date: Option<Date>, hour, minute, second| {
        date.map(|date| {
            UtcTimestamp::from_date_and_time(date, hour, minute, second)
                .ok_or(CommandError::ShapeInvalid)
        })
        .transpose()
    };
    Ok((at(from, 0, 0, 0)?, at(to, 23, 59, 59)?))
}

/// At most `page` events, in the order given, and the cursor of the next page when more came in.
fn cut_page(mut events: Vec<AuditEvent>, page: usize) -> (Vec<AuditEvent>, Option<i64>) {
    let more = events.len() > page;
    events.truncate(page);
    let older = more.then(|| events.last().map(|event| event.seq)).flatten();
    (events, older)
}

fn actor_key(actor: &ActorRef) -> String {
    match actor {
        ActorRef::Human(user_id) => user_id.to_string(),
        ActorRef::NonHuman(kind) => kind.clone(),
    }
}

fn actor_of(key: &str) -> Option<ActorRef> {
    if key.is_empty() {
        return None;
    }
    Some(match key.parse::<UserId>() {
        Ok(user_id) => ActorRef::Human(user_id),
        Err(_) => ActorRef::NonHuman(key.to_owned()),
    })
}

fn actor_label(actor: &ActorRef, names: &[(String, String)]) -> String {
    match actor {
        ActorRef::Human(user_id) => {
            let id = user_id.to_string();
            names
                .iter()
                .find(|(user, _)| *user == id)
                .map_or_else(|| format!("User {id}"), |(_, name)| name.clone())
        }
        ActorRef::NonHuman(kind) => kind.clone(),
    }
}

/// `l4.commands.list_audit_events`: one page of the audit chain, newest first. The newest page
/// also verifies the whole chain and lists the actions and actors to filter by; a chain that
/// does not verify shows no rows. Reads only.
fn list_audit_events(
    session: &mut Session,
    arguments: ListAuditEventsArgs,
    _clock: &dyn Clock,
) -> Result<AuditLogView, CommandError> {
    let (from_utc, to_utc) = day_bounds(&arguments.from, &arguments.to)?;
    let before_seq = arguments
        .before_seq
        .map(|text| text.parse::<i64>())
        .transpose()
        .map_err(|_| CommandError::ShapeInvalid)?;
    let names: Vec<(String, String)> = permissions::list_users(session)?
        .into_iter()
        .map(|user| (user.user_id.to_string(), user.name))
        .collect();
    let mut view = AuditLogView {
        rows: Vec::new(),
        older_before_seq: None,
        chain: None,
        actions: Vec::new(),
        actors: Vec::new(),
    };
    if before_seq.is_none() {
        let chain = audit::verify_chain(session.connection(), &AuditRange::ALL)?;
        view.chain = Some(AuditChainView {
            ok: chain.ok,
            first_bad_seq: chain.first_bad_seq.map(|seq| seq.to_string()),
            head_hash_short: short_hash(&chain.tail_hash),
        });
        if !chain.ok {
            return Ok(view);
        }
        let (actions, actors) = audit::facets(session.connection())?;
        view.actions = actions;
        view.actors = actors
            .iter()
            .map(|actor| AuditActorOption {
                key: actor_key(actor),
                label: actor_label(actor, &names),
            })
            .collect();
    }
    let events = audit::list_page(
        session.connection(),
        &AuditPageQuery {
            from_utc,
            to_utc,
            action: Some(arguments.action).filter(|action| !action.is_empty()),
            actor: actor_of(&arguments.actor),
            before_seq,
            limit: PAGE_ROWS + 1,
        },
    )?;
    let (events, older) = cut_page(events, PAGE_ROWS as usize);
    view.older_before_seq = older.map(|seq| seq.to_string());
    view.rows = events
        .into_iter()
        .map(|event| AuditRowView {
            seq: event.seq.to_string(),
            utc: event.utc.to_string(),
            actor: actor_label(&event.actor, &names),
            action: event.action.as_str().to_owned(),
            object_ref: event.object_ref,
            hash_short: short_hash(&event.hash),
            hash: event.hash,
        })
        .collect();
    Ok(view)
}

/// Registers the handlers of S14 that L4 owns.
/// `list_registers` (E2 to E4): no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListRegistersArgs {}

fn list_registers(
    session: &mut Session,
    _arguments: ListRegistersArgs,
    _clock: &dyn Clock,
) -> Result<crate::registers::RegistersView, CommandError> {
    crate::registers::registers(session)
}

/// `accountant_checklist` (G): no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AccountantChecklistArgs {}

fn accountant_checklist(
    session: &mut Session,
    _arguments: AccountantChecklistArgs,
    clock: &dyn Clock,
) -> Result<crate::checklist::AccountantChecklistView, CommandError> {
    crate::checklist::checklist(session, clock.today().0)
}

fn record_decision(
    session: &mut Session,
    arguments: crate::checklist::RecordDecisionArgs,
    clock: &dyn Clock,
) -> Result<crate::checklist::DecisionReceipt, CommandError> {
    crate::checklist::record_decision(session, &arguments, clock.now())
}

pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::ListRegisters, super::handlers::READERS, list_registers)?;
    add(commands, CommandName::AccountantChecklist, &[Role::Reviewer, Role::Owner], accountant_checklist)?;
    add(commands, CommandName::RecordDecision, &[Role::Reviewer, Role::Owner], record_decision)?;
    add(
        commands,
        CommandName::ExportAuditTrail,
        &[Role::Reviewer, Role::Owner],
        export_audit_trail,
    )?;
    add(
        commands,
        CommandName::ListAuditEvents,
        &[Role::Reviewer, Role::Owner],
        list_audit_events,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_page_cuts_and_bounds() {
        let event = |seq: i64| -> AuditEvent {
            serde_json::from_value(json!({
                "seq": seq,
                "utc": "2027-01-31T12:00:00Z",
                "actor": {"kind": "system"},
                "action": "AUDIT_EXPORTED",
                "object_ref": "audit_trail:1",
                "payload_digest": "",
                "prev_hash": "",
                "hash": "",
            }))
            .expect("an event")
        };
        let three = || vec![event(9), event(8), event(7)];
        let (kept, older) = cut_page(three(), 2);
        assert_eq!(kept.iter().map(|e| e.seq).collect::<Vec<_>>(), [9, 8]);
        assert_eq!(older, Some(8));
        assert_eq!(cut_page(three(), 3).1, None);

        let (from, to) = day_bounds("2027-01-31", "2027-01-31").expect("bounds");
        assert_eq!(from.expect("from").to_string(), "2027-01-31T00:00:00Z");
        assert_eq!(to.expect("to").to_string(), "2027-01-31T23:59:59Z");
        for (from, to) in [("2027-02-01", "2027-01-31"), ("31/01/2027", "")] {
            assert_eq!(day_bounds(from, to), Err(CommandError::ShapeInvalid));
        }
    }
}
