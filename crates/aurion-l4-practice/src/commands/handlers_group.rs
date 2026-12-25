//! The handlers of the group workspace (INV-X02): the Owner declares the vault's empty book a
//! group book, and a person posts eliminations in it. L1 refuses a book that has documents and
//! L3 refuses an elimination outside a group book. No arithmetic on money here.

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::posting::{self, CommitReceipt, CommitRequest, PostingLine, ProvenanceFacts};
use aurion_l1_ledger::{chart, group};
use aurion_l3_jurisdiction::unified_overlay;

use super::args::{GroupBookArgs, PostEliminationArgs};
use super::handlers::{READERS, WRITERS, add, touches_restricted};
use super::handlers_fx::overlay_switches;
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::{self, ActFacts, Session};

fn declare_group_book(
    session: &mut Session,
    _arguments: GroupBookArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(group::declare_group_book(ledger, actor, utc)?)
}

fn group_status(session: &mut Session, _arguments: GroupBookArgs, _clock: &dyn Clock) -> Result<bool, CommandError> {
    Ok(group::is_group_book(session.connection(), session.book_id())?)
}

fn post_elimination(
    session: &mut Session,
    arguments: PostEliminationArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let (today, utc) = (clock.today(), clock.now());
    let base = chart::book(session.connection())?.base_currency;
    let mut postings = Vec::with_capacity(arguments.lines.len());
    for line in &arguments.lines {
        let amount = aurion_money::parse(&line.amount).map_err(|error| CommandError::Other(error.code().to_owned()))?;
        if amount.currency != base {
            return Err(CommandError::ShapeInvalid);
        }
        postings.push(PostingLine {
            account_id: line.account_id,
            amount_minor: amount.minor,
        });
    }
    let accounts: Vec<_> = postings.iter().map(|posting| posting.account_id).collect();
    let intent = unified_overlay::build_elimination(
        overlay_switches(session)?,
        session.connection(),
        arguments.date,
        &arguments.narrative,
        postings,
    )
    .map_err(|error| match error {
        unified_overlay::OverlayError::Ledger(error) => CommandError::Ledger(error),
        other => CommandError::Other(other.code().to_owned()),
    })?;
    let mut act = ActFacts::of(CommandName::PostElimination);
    act.restricted_equity = touches_restricted(session, &accounts)?;
    permissions::authorize_act(session, &act)?;
    let (ledger, actor) = session.parts();
    let intent = posting::validate(ledger, intent, today)?;
    Ok(posting::commit(
        ledger,
        CommitRequest {
            intent,
            provenance: ProvenanceFacts::authored(actor, utc),
        },
        actor,
        &arguments.idempotency_key,
        utc,
    )?)
}

/// Registers the group workspace handlers.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::DeclareGroupBook, WRITERS, declare_group_book)?;
    add(commands, CommandName::GroupStatus, READERS, group_status)?;
    add(commands, CommandName::PostElimination, WRITERS, post_elimination)
}
