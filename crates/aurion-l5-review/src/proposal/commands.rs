//! The commands `list_queue`, `view_proposal`, `approve` and `reject` (S36). L5 registers them on
//! the L4 registry itself (D-149): their argument and result structs live here. Ids and amounts
//! cross the channel as text, so the UI does no arithmetic on money (INV-A04).

use aurion_l1_ledger::chart::{AccountFlag, ChartFilter, list_accounts};
use aurion_l2_subledger::matching::StatementLineView;
use aurion_l4_practice::commands::{
    Clock, CommandError, CommandHandler, CommandName, CommandOutcome, CommandPayload, CommandSpec,
    Commands, FeatureTag, ProposalSweeper, tax_determiner,
};
use aurion_l4_practice::permissions::{ActFacts, Role, Session, authorize_act, vault_setting};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    Colour, NewProposal, Proposal, ProposalError, ProposalId, ProposalPayload, ProposalState,
    Proposer, create_proposal, list_queue, refresh_states, view_proposal,
};
use crate::matcher::{
    CoderSettings, GuardrailResult, RuleIndexStats, check_guardrail, payload_from_rules,
    rebuild_rule_index,
};
use crate::signoff::{Approval, approve, blue_set, reject};
use aurion_l2_subledger::ids::StatementLineId;

pub(crate) fn refused(error: ProposalError) -> CommandError {
    CommandError::Other(error.code())
}

fn id_of(text: &str) -> Result<ProposalId, CommandError> {
    text.parse()
        .map_err(|_| CommandError::Other("ShapeInvalid".to_owned()))
}

/// `list_queue`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListQueueArgs {}

/// `view_proposal`: the proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ViewProposalArgs {
    /// The proposal, decimal text.
    pub proposal_id: String,
}

/// One proposal with its source line. The amount is the statement line's, read from the source
/// record; the proposal carries none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProposalView {
    /// The proposal, decimal text.
    pub proposal_id: String,
    /// Who made it.
    pub proposer: Proposer,
    /// Where it stands.
    pub state: ProposalState,
    /// The statement line, decimal text.
    pub line_id: String,
    /// The date of the line.
    pub date: String,
    /// The amount of the line, signed text.
    pub amount: String,
    /// The currency of the line.
    pub currency: String,
    /// The description on the line.
    pub description: String,
    /// The classification as proposed.
    pub payload: ProposalPayload,
    /// The classification as approved, when it was edited.
    pub final_payload: Option<ProposalPayload>,
    /// Why it was rejected.
    pub reason: Option<String>,
    /// The document an approval posted, decimal text.
    pub document_id: Option<String>,
    /// For a rule proposal: whether an unchanged approval would be Blue, and why not.
    pub guardrail: Option<GuardrailResult>,
}

fn view_of(
    proposal: Proposal,
    line: StatementLineView,
    guardrail: Option<GuardrailResult>,
) -> ProposalView {
    ProposalView {
        guardrail,
        proposal_id: proposal.proposal_id.to_string(),
        proposer: proposal.proposer,
        state: proposal.state,
        line_id: line.line_id.to_string(),
        date: line.date.to_string(),
        amount: line.amount.text,
        currency: line.amount.currency,
        description: line.description,
        payload: proposal.payload,
        final_payload: proposal.final_payload,
        reason: proposal.reason,
        document_id: proposal.document_id.map(|id| id.to_string()),
    }
}

/// The pending proposals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProposalQueue {
    /// The pending proposals, in date order.
    pub proposals: Vec<ProposalView>,
    /// The proposals that can be released together now, and the digest of that set.
    pub blue_set: BlueSetView,
}

/// The set of proposals a person is shown as releasable in one act.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BlueSetView {
    /// The proposals, decimal text, in id order.
    pub proposal_ids: Vec<String>,
    /// SHA-256 of the set; `batch_approve` takes it back.
    pub digest: String,
}

/// `approve`: the proposal, and the classification when the person changed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ApproveArgs {
    /// The proposal, decimal text.
    pub proposal_id: String,
    /// The classification typed instead; absent approves the proposal as it is.
    #[serde(default)]
    pub edit: Option<ProposalPayload>,
}

/// What an approval did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApprovedView {
    /// The proposal, decimal text.
    pub proposal_id: String,
    /// Approved or ApprovedEdited.
    pub state: ProposalState,
    /// The colour of the posted document.
    pub colour: Colour,
    /// The posted document, decimal text.
    pub document_id: String,
    /// The code of its journal.
    pub journal_code: String,
    /// Its number in that journal.
    pub number: i64,
}

/// `reject`: the proposal and the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RejectArgs {
    /// The proposal, decimal text.
    pub proposal_id: String,
    /// Why; required.
    pub reason: String,
}

/// What a rejection did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RejectedView {
    /// The proposal, decimal text.
    pub proposal_id: String,
    /// Rejected.
    pub state: ProposalState,
}

pub(super) fn list(
    session: &mut Session,
    _arguments: ListQueueArgs,
    _clock: &dyn Clock,
) -> Result<ProposalQueue, CommandError> {
    let settings = coder_settings(session)?;
    let queue = list_queue(session.connection()).map_err(refused)?;
    let set = blue_set(session.connection(), &settings).map_err(refused)?;
    let mut proposals = Vec::new();
    for (proposal, line) in queue {
        let guardrail = guardrail_of(session, &proposal, &settings)?;
        proposals.push(view_of(proposal, line, guardrail));
    }
    Ok(ProposalQueue {
        proposals,
        blue_set: BlueSetView {
            proposal_ids: set.proposal_ids.iter().map(ToString::to_string).collect(),
            digest: set.digest,
        },
    })
}

/// The guardrail result of a rule proposal that is still Pending; none for any other.
fn guardrail_of(
    session: &Session,
    proposal: &Proposal,
    settings: &CoderSettings,
) -> Result<Option<GuardrailResult>, CommandError> {
    if proposal.state != ProposalState::Pending || proposal.proposer != Proposer::Rule {
        return Ok(None);
    }
    check_guardrail(session.connection(), proposal, settings)
        .map(Some)
        .map_err(refused)
}

pub(super) fn view(
    session: &mut Session,
    arguments: ViewProposalArgs,
    _clock: &dyn Clock,
) -> Result<ProposalView, CommandError> {
    let settings = coder_settings(session)?;
    let (proposal, line) =
        view_proposal(session.connection(), id_of(&arguments.proposal_id)?).map_err(refused)?;
    let guardrail = guardrail_of(session, &proposal, &settings)?;
    Ok(view_of(proposal, line, guardrail))
}

/// Whether the classification books to an account with the restricted-equity flag: such a posting
/// is for a Reviewer or the Owner (the red-line table).
fn touches_restricted(session: &Session, payload: &ProposalPayload) -> Result<bool, CommandError> {
    let accounts = list_accounts(session.connection(), &ChartFilter::default())?;
    Ok(accounts.iter().any(|account| {
        account.account_id == payload.account_id
            && account.flags.contains(&AccountFlag::RestrictedEquity)
    }))
}

pub(super) fn approve_command(
    session: &mut Session,
    arguments: ApproveArgs,
    clock: &dyn Clock,
) -> Result<ApprovedView, CommandError> {
    let id = id_of(&arguments.proposal_id)?;
    let (proposal, line) = view_proposal(session.connection(), id).map_err(refused)?;
    let booked = arguments.edit.as_ref().unwrap_or(&proposal.payload);
    let mut facts = ActFacts::of(CommandName::Approve);
    facts.restricted_equity = touches_restricted(session, booked)?;
    authorize_act(session, &facts)?;
    let settings = coder_settings(session)?;
    let determiner = tax_determiner(session, clock, &[line.date])?;
    let (utc, today) = (clock.now(), clock.today());
    let (ledger, actor) = session.parts();
    let approved = approve(
        ledger,
        &Approval {
            proposal_id: id,
            edit: arguments.edit,
            settings,
        },
        actor,
        utc,
        today,
        &determiner,
    )
    .map_err(refused)?;
    Ok(ApprovedView {
        proposal_id: id.to_string(),
        state: approved.state,
        colour: approved.colour,
        document_id: approved.coding.commit.document_id.to_string(),
        journal_code: approved.coding.commit.journal_code,
        number: approved.coding.commit.number,
    })
}

pub(super) fn reject_command(
    session: &mut Session,
    arguments: RejectArgs,
    clock: &dyn Clock,
) -> Result<RejectedView, CommandError> {
    let id = id_of(&arguments.proposal_id)?;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    reject(ledger, id, &arguments.reason, actor, utc).map_err(refused)?;
    Ok(RejectedView {
        proposal_id: id.to_string(),
        state: ProposalState::Rejected,
    })
}

/// The L5 side of the sweep hook of L4: after an act that can make a pending proposal stale, move
/// the stale ones to Superseded or Expired.
struct Sweeper;

impl ProposalSweeper for Sweeper {
    fn refresh(
        &self,
        session: &mut Session,
        _command: CommandName,
        clock: &dyn Clock,
    ) -> Result<(), CommandError> {
        let utc = clock.now();
        let (ledger, actor) = session.parts();
        refresh_states(ledger, actor, utc).map_err(refused)?;
        Ok(())
    }
}

struct Handler<A, R> {
    run: fn(&mut Session, A, &dyn Clock) -> Result<R, CommandError>,
}

impl<A, R> CommandHandler for Handler<A, R>
where
    A: for<'de> Deserialize<'de>,
    R: Serialize,
{
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &CommandPayload,
        clock: &dyn Clock,
    ) -> Result<CommandOutcome, CommandError> {
        let session = session.ok_or(CommandError::NoSession)?;
        let arguments: A = payload.read()?;
        CommandOutcome::of(&(self.run)(session, arguments, clock)?)
    }
}

pub(crate) fn add<A, R>(
    commands: &mut Commands,
    name: CommandName,
    roles: &'static [Role],
    run: fn(&mut Session, A, &dyn Clock) -> Result<R, CommandError>,
) -> Result<(), CommandError>
where
    A: for<'de> Deserialize<'de> + 'static,
    R: Serialize + 'static,
{
    let spec = CommandSpec {
        name,
        roles,
        feature_tag: FeatureTag::OfflineOk,
        pre_session: false,
    };
    commands
        .register(spec, Box::new(Handler { run }))
        .map(|_| ())
}

/// Registers the four proposal commands and the sweep hook on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of the commands is already registered.
pub fn register(commands: &mut Commands) -> Result<(), CommandError> {
    let readers = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
    let posting = &[Role::Owner, Role::Reviewer, Role::Preparer];
    add(commands, CommandName::ListQueue, readers, list)?;
    add(commands, CommandName::ViewProposal, readers, view)?;
    add(commands, CommandName::Approve, posting, approve_command)?;
    add(commands, CommandName::Reject, posting, reject_command)?;
    add(
        commands,
        CommandName::RebuildRuleIndex,
        readers,
        rebuild_command,
    )?;
    add(
        commands,
        CommandName::ProposeFromRules,
        posting,
        propose_command,
    )?;
    add(commands, CommandName::BatchApprove, posting, batch_command)?;
    add(
        commands,
        CommandName::ReverseBatch,
        posting,
        reverse_command,
    )?;
    commands.register_sweeper(Box::new(Sweeper));
    Ok(())
}

/// The vault settings of the coder, as the guardrail reads them: `coder_amount_band` is a whole
/// percentage (absent means the default band).
pub(super) fn coder_settings(
    session: &Session,
) -> Result<crate::matcher::CoderSettings, CommandError> {
    let band = vault_setting(session, "coder_amount_band")?;
    let percent = match band {
        None => None,
        Some(text) => Some(
            text.trim()
                .parse::<u32>()
                .map_err(|_| CommandError::Other("SettingInvalid".to_owned()))?,
        ),
    };
    Ok(crate::matcher::CoderSettings {
        amount_band_percent: percent,
    })
}

/// `rebuild_rule_index`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RebuildRuleIndexArgs {}

/// `propose_from_rules`: the bank lines to propose for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ProposeFromRulesArgs {
    /// The statement lines, decimal text.
    pub line_ids: Vec<String>,
}

/// What `propose_from_rules` made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProposedView {
    /// The new proposals, decimal text.
    pub proposals: Vec<String>,
    /// How many lines no rule covers, or that are coded already.
    pub skipped: u32,
}

/// `batch_approve`: the set that was shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct BatchApproveArgs {
    /// The proposals, decimal text.
    pub proposal_ids: Vec<String>,
    /// The digest of the set as it was shown.
    pub digest: String,
}

/// What a batch approval did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BatchApprovedView {
    /// The batch, decimal text.
    pub batch_id: String,
    /// The digest of its members.
    pub digest: String,
    /// What each member did.
    pub members: Vec<ApprovedView>,
}

/// `reverse_batch`: the batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReverseBatchArgs {
    /// The batch, decimal text.
    pub batch_id: String,
}

/// What a batch reversal did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BatchReversedView {
    /// The batch, decimal text.
    pub batch_id: String,
    /// The reversal documents, decimal text, one per member.
    pub reversal_ids: Vec<String>,
}

pub(super) fn rebuild_command(
    session: &mut Session,
    _arguments: RebuildRuleIndexArgs,
    _clock: &dyn Clock,
) -> Result<RuleIndexStats, CommandError> {
    rebuild_rule_index(session.connection()).map_err(refused)
}

pub(super) fn propose_command(
    session: &mut Session,
    arguments: ProposeFromRulesArgs,
    clock: &dyn Clock,
) -> Result<ProposedView, CommandError> {
    let utc = clock.now();
    let mut made = Vec::new();
    let mut skipped = 0;
    for text in &arguments.line_ids {
        let line: StatementLineId = text
            .parse()
            .map_err(|_| CommandError::Other("ShapeInvalid".to_owned()))?;
        let Some(payload) = payload_from_rules(session.connection(), line).map_err(refused)? else {
            skipped += 1;
            continue;
        };
        let (ledger, actor) = session.parts();
        let id = create_proposal(
            ledger,
            actor,
            &NewProposal {
                proposer: Proposer::Rule,
                line,
                payload,
                pin_set_id: None,
            },
            utc,
        )
        .map_err(refused)?;
        made.push(id.to_string());
    }
    Ok(ProposedView {
        proposals: made,
        skipped,
    })
}

pub(super) fn batch_command(
    session: &mut Session,
    arguments: BatchApproveArgs,
    clock: &dyn Clock,
) -> Result<BatchApprovedView, CommandError> {
    let ids = arguments
        .proposal_ids
        .iter()
        .map(|text| id_of(text))
        .collect::<Result<Vec<_>, _>>()?;
    let settings = coder_settings(session)?;
    let mut facts = ActFacts::of(CommandName::BatchApprove);
    for id in &ids {
        let (proposal, _) = view_proposal(session.connection(), *id).map_err(refused)?;
        facts.restricted_equity |= touches_restricted(session, &proposal.payload)?;
    }
    authorize_act(session, &facts)?;
    let dates = ids
        .iter()
        .filter_map(|id| view_proposal(session.connection(), *id).ok())
        .map(|(_, line)| line.date)
        .collect::<Vec<_>>();
    let determiner = tax_determiner(session, clock, &dates)?;
    let (utc, today) = (clock.now(), clock.today());
    let (ledger, actor) = session.parts();
    let done = crate::signoff::batch_approve(
        ledger,
        &ids,
        &arguments.digest,
        &settings,
        actor,
        utc,
        today,
        &determiner,
    )
    .map_err(|error| match error {
        ProposalError::Ledger(aurion_l1_ledger::LedgerError::UnitRefused(blockers)) => {
            CommandError::Vault {
                code: "UnitRefused".to_owned(),
                detail: blockers
                    .iter()
                    .map(|blocker| format!("{} {}", blocker.object_ref, blocker.code))
                    .collect::<Vec<_>>()
                    .join("; "),
            }
        }
        other => refused(other),
    })?;
    Ok(BatchApprovedView {
        batch_id: done.batch_id.to_string(),
        digest: done.digest,
        members: done
            .members
            .into_iter()
            .map(|member| ApprovedView {
                proposal_id: member.proposal_id.to_string(),
                state: member.state,
                colour: member.colour,
                document_id: member.coding.commit.document_id.to_string(),
                journal_code: member.coding.commit.journal_code,
                number: member.coding.commit.number,
            })
            .collect(),
    })
}

pub(super) fn reverse_command(
    session: &mut Session,
    arguments: ReverseBatchArgs,
    clock: &dyn Clock,
) -> Result<BatchReversedView, CommandError> {
    let batch_id: i64 = arguments
        .batch_id
        .parse()
        .map_err(|_| CommandError::Other("ShapeInvalid".to_owned()))?;
    let determiner = tax_determiner(session, clock, &[])?;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let done = crate::signoff::reverse_batch(ledger, batch_id, actor, utc, &determiner)
        .map_err(refused)?;
    Ok(BatchReversedView {
        batch_id: done.batch_id.to_string(),
        reversal_ids: done.reversals.iter().map(ToString::to_string).collect(),
    })
}
