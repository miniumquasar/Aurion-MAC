//! Treatment skills (v1): rules a person wrote. When a bank line's description contains a text,
//! a rule proposes an account and a tax code, for a stated reason. A skill only makes a
//! `proposer:rule` proposal with `rule_id = "skill:{skill_id}:{version}:{rule_no}"`; nothing here
//! approves or posts, and no amount is computed. A save adds a version; no version is edited.

use std::collections::BTreeSet;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{AccountFlag, AccountId, ChartFilter, list_accounts};
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::list_tax_codes;
use aurion_l2_subledger::ids::{StatementLineId, TaxCodeId};
use aurion_l2_subledger::matching::{MatchState, StatementLineFilter, list_statement_lines};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use crate::proposal::{
    NewProposal, ProposalError, ProposalPayload, Proposer, add, create_proposal_in, digest_of,
    refused,
};

/// Which way the money of a bank line must go for a rule to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SkillDirection {
    /// Either way.
    Any,
    /// Money in: a positive line.
    MoneyIn,
    /// Money out: a negative line.
    MoneyOut,
}

/// One rule of a skill. Its number is its 1-based position in the skill version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SkillRule {
    /// The text the line's description must contain (case and spacing are ignored).
    pub contains: String,
    /// Which way the money must go.
    pub direction: SkillDirection,
    /// The account to propose, decimal text.
    pub account_id: String,
    /// The tax code to propose, decimal text.
    #[serde(default)]
    pub tax_code_id: Option<String>,
    /// Why: the reason the person gave.
    pub because: String,
    /// Whether the rule is switched on.
    pub enabled: bool,
}

/// The latest version of a skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SkillView {
    /// The skill, decimal text.
    pub skill_id: String,
    /// The version, from 1.
    pub version: u32,
    /// Its name.
    pub name: String,
    /// When this version was saved.
    pub saved_at: String,
    /// Its rules, in order.
    pub rules: Vec<SkillRule>,
}

/// `save_skill`: a new skill, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveSkillArgs {
    /// The skill to save a new version of, decimal text; absent makes a new skill.
    #[serde(default)]
    pub skill_id: Option<String>,
    /// Its name.
    pub name: String,
    /// Its rules, in order.
    pub rules: Vec<SkillRule>,
}

/// `list_skills`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListSkillsArgs {}

/// The skills.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SkillListView {
    /// The latest version of each skill, in id order.
    pub skills: Vec<SkillView>,
}

/// `propose_from_skills`: report only, or report and make the proposals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ProposeFromSkillsArgs {
    /// `true` reports what the skills would propose and writes nothing.
    pub dry_run: bool,
}

/// How many lines one rule covers in a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SkillCoverage {
    /// `skill:{skill_id}:{version}:{rule_no}`.
    pub rule_id: String,
    /// The name of the rule's skill.
    pub skill_name: String,
    /// The rule's 1-based position in its skill.
    pub rule_no: u32,
    /// How many open lines it proposes (or would propose) a coding for.
    pub lines: u32,
}

/// An open line that rules with different codings match: nothing is proposed for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SkillContradiction {
    /// The statement line, decimal text.
    pub line_id: String,
    /// Its date.
    pub date: String,
    /// Its description.
    pub description: String,
    /// Every rule that matches it.
    pub rule_ids: Vec<String>,
}

/// What a run of the skills found, and what it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SkillRunView {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// The open bank lines the skills looked at.
    pub open_lines: u32,
    /// The rules that cover a line, in skill and rule order.
    pub covered: Vec<SkillCoverage>,
    /// The open lines no rule makes a new proposal for.
    pub uncovered: u32,
    /// The open lines that rules disagree on.
    pub contradictions: Vec<SkillContradiction>,
    /// How many open lines get (or on a dry run would get) a proposal.
    pub proposed_lines: u32,
    /// The proposals made, decimal text; empty on a dry run.
    pub proposals: Vec<String>,
}

fn fold(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn rule_matches(rule: &SkillRule, description: &str, amount_minor: i64) -> bool {
    rule.enabled
        && fold(description).contains(&fold(&rule.contains))
        && match rule.direction {
            SkillDirection::Any => true,
            SkillDirection::MoneyIn => amount_minor > 0,
            SkillDirection::MoneyOut => amount_minor < 0,
        }
}

/// What the rules say about one line.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Decision {
    /// No rule matches.
    None,
    /// The rule at this position proposes its coding.
    Propose(usize),
    /// The rules at these positions match and disagree on the coding.
    Contradiction(Vec<usize>),
}

fn decide(rules: &[(String, SkillRule)], description: &str, amount_minor: i64) -> Decision {
    let matching: Vec<usize> = rules
        .iter()
        .enumerate()
        .filter(|(_, (_, rule))| rule_matches(rule, description, amount_minor))
        .map(|(position, _)| position)
        .collect();
    let Some(first) = matching.first().copied() else {
        return Decision::None;
    };
    let outcome = |position: usize| (&rules[position].1.account_id, &rules[position].1.tax_code_id);
    if matching
        .iter()
        .all(|position| outcome(*position) == outcome(first))
    {
        Decision::Propose(first)
    } else {
        Decision::Contradiction(matching)
    }
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

fn count(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

/// The latest version of each skill, in id order.
///
/// # Errors
/// Kernel errors.
pub fn list_skills(ledger: &(impl LedgerRead + ?Sized)) -> Result<Vec<SkillView>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT v.skill_id, v.version, v.name, v.saved_at, v.rules FROM l5_skill_version AS v \
         WHERE v.version = (SELECT MAX(version) FROM l5_skill_version WHERE skill_id = v.skill_id) \
         ORDER BY v.skill_id",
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
        .map(|(skill_id, version, name, saved_at, rules)| {
            Ok(SkillView {
                skill_id: skill_id.to_string(),
                version,
                name,
                saved_at,
                rules: serde_json::from_str(&rules).map_err(shape)?,
            })
        })
        .collect()
}

/// `save_skill`: a new version of a skill (version 1 of a new one), `MASTER_DATA_CHANGED`. A save
/// equal to the latest version writes nothing and returns it.
///
/// # Errors
/// `ShapeInvalid` for a blank name, no rules, a blank `contains` or an id that is not a number;
/// `ReasonRequired` for a blank `because`; `NotFound` for an unknown skill or tax code, or an
/// account that is unknown, inactive or a bank account (an account the latest version already
/// uses is kept). Ids are stored in their canonical text.
/// Nothing is written on a refusal.
pub fn save_skill(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveSkillArgs,
    utc: UtcTimestamp,
) -> Result<SkillView, ProposalError> {
    let name = input.name.trim();
    if name.is_empty()
        || input.rules.is_empty()
        || input.rules.iter().any(|rule| rule.contains.trim().is_empty())
    {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if input.rules.iter().any(|rule| rule.because.trim().is_empty()) {
        return Err(ProposalError::ReasonRequired);
    }
    let before = match &input.skill_id {
        Some(text) => {
            let wanted = text.parse::<i64>().map_err(shape)?.to_string();
            Some(
                list_skills(&*ledger)?
                    .into_iter()
                    .find(|skill| skill.skill_id == wanted)
                    .ok_or(ProposalError::NotFound)?,
            )
        }
        None => None,
    };
    let active = ChartFilter {
        active: Some(true),
        ..ChartFilter::default()
    };
    // A bank line is never coded to a bank account; an account retired after a rule used it stays.
    let accounts: BTreeSet<String> = list_accounts(&*ledger, &active)?
        .iter()
        .filter(|account| !account.flags.contains(&AccountFlag::ControlBank))
        .map(|account| account.account_id.to_string())
        .chain(
            before
                .iter()
                .flat_map(|latest| latest.rules.iter().map(|rule| rule.account_id.clone())),
        )
        .collect();
    let tax_codes: BTreeSet<String> = list_tax_codes(ledger)?
        .iter()
        .map(|code| code.tax_code_id.to_string())
        .collect();
    // The rules as stored: every id in its canonical text, so equal codings compare equal.
    let mut canonical: Vec<SkillRule> = Vec::with_capacity(input.rules.len());
    for rule in &input.rules {
        let account = rule.account_id.parse::<AccountId>().map_err(shape)?.to_string();
        if !accounts.contains(&account) {
            return Err(ProposalError::NotFound);
        }
        let tax_code = match &rule.tax_code_id {
            Some(text) => {
                let tax_code = text.parse::<TaxCodeId>().map_err(shape)?.to_string();
                if !tax_codes.contains(&tax_code) {
                    return Err(ProposalError::NotFound);
                }
                Some(tax_code)
            }
            None => None,
        };
        canonical.push(SkillRule {
            account_id: account,
            tax_code_id: tax_code,
            ..rule.clone()
        });
    }
    if let Some(latest) = &before
        && latest.name == name
        && latest.rules == canonical
    {
        return Ok(latest.clone());
    }
    let rules = serde_json::to_string(&canonical).map_err(shape)?;
    let saved_at = utc.to_string();
    let record = |skill_id: &str, version: u32, name: &str, rules: &[SkillRule]| {
        digest_of(&json!({"skill_id": skill_id, "version": version, "name": name, "rules": rules}))
    };
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let (skill_id, version) = match &before {
            Some(latest) => (
                latest.skill_id.parse::<i64>().map_err(shape)?,
                latest.version.saturating_add(1),
            ),
            None => (
                unit.sql().query_row(
                    "SELECT COALESCE(MAX(skill_id), 0) + 1 FROM l5_skill_version",
                    [],
                    |row| row.get::<_, i64>(0),
                )?,
                1,
            ),
        };
        unit.sql().execute(
            "INSERT INTO l5_skill_version (skill_id, version, name, rules, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                skill_id,
                version,
                name,
                rules,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let view = SkillView {
            skill_id: skill_id.to_string(),
            version,
            name: name.to_owned(),
            saved_at: saved_at.clone(),
            rules: canonical.clone(),
        };
        let after = record(&view.skill_id, version, name, &canonical);
        let payload = match &before {
            Some(old) => json!({
                "before": record(&old.skill_id, old.version, &old.name, &old.rules),
                "after": after,
            }),
            None => json!({"after": after}),
        };
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("skill:{skill_id}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(view)
    })
}

/// `propose_from_skills`: what every skill's latest rules say about the open bank lines (the
/// lines with an amount that are unmatched and have no pending proposal). With `dry_run` nothing
/// is written; otherwise each covered line gets one `proposer:rule` proposal, in one unit. A line
/// that already had a skill proposal with the same account and tax code (in any state, from any
/// skill version) is not proposed again.
///
/// # Errors
/// Kernel errors, and the errors of `create_proposal_in`.
pub fn propose_from_skills(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    dry_run: bool,
    utc: UtcTimestamp,
) -> Result<SkillRunView, ProposalError> {
    // Every rule of every skill's latest version, with its rule id, by skill id and rule number.
    let mut rules: Vec<(String, SkillRule)> = Vec::new();
    let mut covered: Vec<SkillCoverage> = Vec::new();
    for skill in list_skills(&*ledger)? {
        for (position, rule) in skill.rules.into_iter().enumerate() {
            let rule_no = count(position).saturating_add(1);
            let rule_id = format!("skill:{}:{}:{rule_no}", skill.skill_id, skill.version);
            covered.push(SkillCoverage {
                rule_id: rule_id.clone(),
                skill_name: skill.name.clone(),
                rule_no,
                lines: 0,
            });
            rules.push((rule_id, rule));
        }
    }

    let connection = ledger.read_sql();
    let banks: Vec<i64> = connection
        .prepare("SELECT DISTINCT bank_account_id FROM l2_statement_line")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut unmatched: BTreeSet<StatementLineId> = BTreeSet::new();
    for bank in banks {
        let filter = StatementLineFilter {
            bank_account: bank.to_string().parse().map_err(shape)?,
            state: MatchState::Unmatched,
        };
        unmatched.extend(
            list_statement_lines(&*ledger, &filter)?
                .iter()
                .map(|line| line.line_id),
        );
    }
    // Keyed on the coding, not the rule id: the id carries the version, which every save changes.
    let mut already: BTreeSet<(i64, String, Option<String>)> = BTreeSet::new();
    for (line_id, payload) in connection
        .prepare(
            "SELECT source_line_id, payload FROM l5_proposal \
             WHERE json_extract(payload, '$.rule_id') LIKE 'skill:%'",
        )?
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?
    {
        let payload: ProposalPayload = serde_json::from_str(&payload).map_err(shape)?;
        already.insert((
            line_id,
            payload.account_id.to_string(),
            payload.tax_code_id.map(|code| code.to_string()),
        ));
    }
    let lines: Vec<(i64, String, String, i64)> = connection
        .prepare(
            "SELECT sl.line_id, sl.date, sl.description, sl.amount_minor FROM l2_statement_line sl \
             WHERE sl.amount_minor <> 0 AND NOT EXISTS (SELECT 1 FROM l5_proposal p \
                 WHERE p.source_line_id = sl.line_id AND p.state = 'pending') \
             ORDER BY sl.date, sl.line_id",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;

    let mut open_lines = 0_usize;
    let mut uncovered = 0_usize;
    let mut contradictions = Vec::new();
    let mut to_propose: Vec<NewProposal> = Vec::new();
    for (line_id, date, description, amount_minor) in lines {
        let line = StatementLineId::from_row(line_id);
        if !unmatched.contains(&line) {
            continue;
        }
        open_lines += 1;
        match decide(&rules, &description, amount_minor) {
            Decision::None => uncovered += 1,
            Decision::Propose(position) => {
                let (rule_id, rule) = &rules[position];
                let account_id: AccountId = rule.account_id.parse().map_err(shape)?;
                let tax_code_id: Option<TaxCodeId> = rule
                    .tax_code_id
                    .as_deref()
                    .map(str::parse)
                    .transpose()
                    .map_err(shape)?;
                let coding = (
                    line_id,
                    account_id.to_string(),
                    tax_code_id.map(|code| code.to_string()),
                );
                if already.contains(&coding) {
                    uncovered += 1;
                    continue;
                }
                covered[position].lines = covered[position].lines.saturating_add(1);
                to_propose.push(NewProposal {
                    proposer: Proposer::Rule,
                    line,
                    payload: ProposalPayload {
                        account_id,
                        tax_code_id,
                        contact_id: None,
                        narrative: description,
                        tracking: Vec::new(),
                        rule_id: Some(rule_id.clone()),
                    },
                    pin_set_id: None,
                });
            }
            Decision::Contradiction(positions) => contradictions.push(SkillContradiction {
                line_id: line_id.to_string(),
                date,
                description,
                rule_ids: positions
                    .into_iter()
                    .map(|position| rules[position].0.clone())
                    .collect(),
            }),
        }
    }
    covered.retain(|coverage| coverage.lines > 0);

    let proposed_lines = count(to_propose.len());
    let proposals = if dry_run || to_propose.is_empty() {
        Vec::new()
    } else {
        with_unit(ledger, actor, LayerTag::L5, |unit| {
            to_propose
                .iter()
                .map(|input| create_proposal_in(unit, input, utc).map(|id| id.to_string()))
                .collect::<Result<Vec<_>, ProposalError>>()
        })?
    };
    Ok(SkillRunView {
        dry_run,
        open_lines: count(open_lines),
        covered,
        uncovered: count(uncovered),
        contradictions,
        proposed_lines,
        proposals,
    })
}

fn save_command(
    session: &mut Session,
    arguments: SaveSkillArgs,
    clock: &dyn Clock,
) -> Result<SkillView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    save_skill(ledger, actor, &arguments, utc).map_err(refused)
}

fn list_command(
    session: &mut Session,
    _arguments: ListSkillsArgs,
    _clock: &dyn Clock,
) -> Result<SkillListView, CommandError> {
    let skills = list_skills(session.connection()).map_err(refused)?;
    Ok(SkillListView { skills })
}

fn propose_command(
    session: &mut Session,
    arguments: ProposeFromSkillsArgs,
    clock: &dyn Clock,
) -> Result<SkillRunView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    propose_from_skills(ledger, actor, arguments.dry_run, utc).map_err(refused)
}

/// Registers the three treatment-skill commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_skills(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::SaveSkill,
        &[Role::Owner, Role::Reviewer],
        save_command,
    )?;
    add(
        commands,
        CommandName::ListSkills,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        list_command,
    )?;
    add(
        commands,
        CommandName::ProposeFromSkills,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        propose_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(contains: &str, direction: SkillDirection, account: &str) -> (String, SkillRule) {
        (
            format!("skill:1:1:{account}"),
            SkillRule {
                contains: contains.to_owned(),
                direction,
                account_id: account.to_owned(),
                tax_code_id: None,
                because: "rent is rent".to_owned(),
                enabled: true,
            },
        )
    }

    #[test]
    fn decide_proposes_skips_and_reports_a_contradiction() {
        let line = "Monthly RENT  payment";
        let any = rule("rent", SkillDirection::Any, "7");
        assert_eq!(decide(std::slice::from_ref(&any), line, -5000), Decision::Propose(0));
        let money_in = rule("rent", SkillDirection::MoneyIn, "7");
        assert_eq!(decide(&[money_in], line, -5000), Decision::None);
        let mut off = any.clone();
        off.1.enabled = false;
        assert_eq!(decide(&[off], line, -5000), Decision::None);
        let same = rule("monthly rent", SkillDirection::MoneyOut, "7");
        assert_eq!(
            decide(&[any.clone(), same], line, -5000),
            Decision::Propose(0)
        );
        let other = rule("payment", SkillDirection::Any, "8");
        assert_eq!(
            decide(&[any, other], line, -5000),
            Decision::Contradiction(vec![0, 1])
        );
    }
}
