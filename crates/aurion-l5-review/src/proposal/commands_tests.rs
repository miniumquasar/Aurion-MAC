//! The proposal commands, run on a session over the test ledger.

use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::posting::CurrentDate;
use aurion_l4_practice::commands::{Clock, CommandName};
use aurion_l4_practice::permissions::{Role, roles_of};

use super::commands::{approve_command, list, reject_command, view};
use super::*;
use crate::close::testing::{date, utc};
use crate::signoff::tests::proposed;

struct FixedClock;

impl Clock for FixedClock {
    fn today(&self) -> CurrentDate {
        CurrentDate(date("2030-12-31"))
    }
    fn now(&self) -> UtcTimestamp {
        utc("2030-03-05T09:00:00Z")
    }
}

#[test]
fn the_queue_shows_the_amount_of_the_line_and_a_payload_with_none() {
    let (b, line, id, _) = proposed(Proposer::Rule);
    let mut session = b.into_session();
    let queue = list(&mut session, ListQueueArgs {}, &FixedClock).expect("lists");
    assert_eq!(queue.proposals.len(), 1);
    let shown = &queue.proposals[0];
    assert_eq!(shown.proposal_id, id.to_string());
    assert_eq!(shown.line_id, line.to_string());
    assert_eq!(shown.amount, "-10.00");
    assert_eq!(shown.currency, "GBP");
    assert_eq!(shown.state, ProposalState::Pending);
    let text = serde_json::to_string(&shown.payload).expect("serialises");
    assert!(!text.contains("amount"), "{text}");
    let one = view(
        &mut session,
        ViewProposalArgs {
            proposal_id: id.to_string(),
        },
        &FixedClock,
    )
    .expect("views");
    assert_eq!(&one, shown);
}

#[test]
fn approve_posts_the_proposal_and_the_queue_empties() {
    let (b, _, id, _) = proposed(Proposer::Rule);
    let mut session = b.into_session();
    let done = approve_command(
        &mut session,
        ApproveArgs {
            proposal_id: id.to_string(),
            edit: None,
        },
        &FixedClock,
    )
    .expect("approves");
    assert_eq!(done.state, ProposalState::Approved);
    assert_eq!(done.colour, Colour::Green);
    assert!(!done.document_id.is_empty());
    let queue = list(&mut session, ListQueueArgs {}, &FixedClock).expect("lists");
    assert!(queue.proposals.is_empty());
    let again = approve_command(
        &mut session,
        ApproveArgs {
            proposal_id: id.to_string(),
            edit: None,
        },
        &FixedClock,
    );
    assert_eq!(again.expect_err("refused").code(), "ProposalNotPending");
}

#[test]
fn reject_needs_a_reason_through_the_command_too() {
    let (b, _, id, _) = proposed(Proposer::Rule);
    let mut session = b.into_session();
    let blank = reject_command(
        &mut session,
        RejectArgs {
            proposal_id: id.to_string(),
            reason: " ".to_owned(),
        },
        &FixedClock,
    );
    assert_eq!(blank.expect_err("refused").code(), "ReasonRequired");
    let done = reject_command(
        &mut session,
        RejectArgs {
            proposal_id: id.to_string(),
            reason: "Not ours".to_owned(),
        },
        &FixedClock,
    )
    .expect("rejects");
    assert_eq!(done.state, ProposalState::Rejected);
}

#[test]
fn a_malformed_id_is_a_shape_error() {
    let (b, _, _, _) = proposed(Proposer::Rule);
    let mut session = b.into_session();
    let refused = view(
        &mut session,
        ViewProposalArgs {
            proposal_id: "0".to_owned(),
        },
        &FixedClock,
    );
    assert_eq!(refused.expect_err("refused").code(), "ShapeInvalid");
}

#[test]
fn readers_see_the_queue_and_only_posting_roles_decide() {
    let readers = [Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
    let posting = [Role::Owner, Role::Reviewer, Role::Preparer];
    for name in [CommandName::ListQueue, CommandName::ViewProposal] {
        assert_eq!(roles_of(name), readers, "{name}");
    }
    for name in [CommandName::Approve, CommandName::Reject] {
        assert_eq!(roles_of(name), posting, "{name}");
    }
}
