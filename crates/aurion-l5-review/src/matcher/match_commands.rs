//! The commands `propose_from_matches`, `list_match_proposals` and `approve_match` (S37). L5
//! registers them on the L4 registry (D-149): their argument and result structs live here. Ids
//! cross the channel as text.

use aurion_l2_subledger::ids::StatementLineId;
use aurion_l2_subledger::matching::MatchWindow;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session, vault_setting};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::matches::{
    MatchProposal, MatchProposalView, approve_match, list_match_proposals, match_line,
    propose_from_matches,
};
use crate::proposal::{ProposalError, add, refused};

/// `propose_from_matches`: the statement lines to look at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ProposeFromMatchesArgs {
    /// The statement lines, decimal text.
    pub line_ids: Vec<String>,
}

/// What `propose_from_matches` made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MatchesProposedView {
    /// The new match proposals, decimal text.
    pub proposals: Vec<String>,
    /// How many lines are matched already or have no single candidate.
    pub skipped: u32,
}

/// `list_match_proposals`: one state, or all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListMatchProposalsArgs {
    /// `pending`, `approved`, `rejected` or `superseded`; absent lists all.
    #[serde(default)]
    #[ts(optional)]
    pub state: Option<String>,
}

/// The match proposals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MatchProposalList {
    /// The proposals, oldest first.
    pub proposals: Vec<MatchProposalView>,
}

/// `approve_match`: the proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ApproveMatchArgs {
    /// The match proposal, decimal text.
    pub match_proposal_id: String,
}

/// What `approve_match` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MatchApprovedView {
    /// The match proposal, decimal text.
    pub match_proposal_id: String,
    /// The match that was made, decimal text.
    pub match_id: String,
}

fn parse_id(text: &str) -> Result<i64, CommandError> {
    text.parse()
        .map_err(|_| CommandError::Other("ShapeInvalid".to_owned()))
}

fn view_of(session: &Session, proposal: &MatchProposal) -> Result<MatchProposalView, CommandError> {
    let line = match_line(session.connection(), proposal).map_err(refused)?;
    Ok(MatchProposalView {
        match_proposal_id: proposal.id.to_string(),
        line_id: proposal.line.to_string(),
        date: line.date.to_string(),
        amount: line.amount.text,
        currency: line.amount.currency,
        description: line.description,
        document_id: proposal.posting.document_id.to_string(),
        posting_index: proposal.posting.posting_index,
        criteria: proposal
            .criteria
            .iter()
            .map(|criterion| {
                serde_json::to_value(criterion)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default()
            })
            .collect(),
        state: proposal.state.clone(),
        match_id: proposal.match_id.map(|id| id.to_string()),
    })
}

fn window_of(session: &Session) -> Result<MatchWindow, CommandError> {
    match vault_setting(session, "match_window")? {
        Some(text) => MatchWindow::from_setting(&text)
            .ok_or_else(|| CommandError::Other("SettingInvalid".to_owned())),
        None => Ok(MatchWindow::default()),
    }
}

fn propose_command(
    session: &mut Session,
    arguments: ProposeFromMatchesArgs,
    clock: &dyn Clock,
) -> Result<MatchesProposedView, CommandError> {
    let window = window_of(session)?;
    let lines = arguments
        .line_ids
        .iter()
        .map(|text| {
            text.parse::<StatementLineId>()
                .map_err(|_| CommandError::Other("ShapeInvalid".to_owned()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let made = propose_from_matches(ledger, actor, &lines, window, utc).map_err(refused)?;
    let skipped = u32::try_from(lines.len().saturating_sub(made.len())).unwrap_or(u32::MAX);
    Ok(MatchesProposedView {
        proposals: made.iter().map(ToString::to_string).collect(),
        skipped,
    })
}

fn list_command(
    session: &mut Session,
    arguments: ListMatchProposalsArgs,
    _clock: &dyn Clock,
) -> Result<MatchProposalList, CommandError> {
    let stored =
        list_match_proposals(session.connection(), arguments.state.as_deref()).map_err(refused)?;
    let proposals = stored
        .iter()
        .map(|proposal| view_of(session, proposal))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(MatchProposalList { proposals })
}

fn approve_command(
    session: &mut Session,
    arguments: ApproveMatchArgs,
    clock: &dyn Clock,
) -> Result<MatchApprovedView, CommandError> {
    let id = parse_id(&arguments.match_proposal_id)?;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let match_id = approve_match(ledger, id, actor, utc).map_err(|error| match error {
        ProposalError::Document(document) => CommandError::Other(document.code().to_owned()),
        other => refused(other),
    })?;
    Ok(MatchApprovedView {
        match_proposal_id: id.to_string(),
        match_id: match_id.to_string(),
    })
}

/// Registers the three match-proposal commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_matches(commands: &mut Commands) -> Result<(), CommandError> {
    let readers = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
    let posting = &[Role::Owner, Role::Reviewer, Role::Preparer];
    add(
        commands,
        CommandName::ProposeFromMatches,
        posting,
        propose_command,
    )?;
    add(
        commands,
        CommandName::ListMatchProposals,
        readers,
        list_command,
    )?;
    add(
        commands,
        CommandName::ApproveMatch,
        posting,
        approve_command,
    )
}
