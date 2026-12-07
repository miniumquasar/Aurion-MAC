use aurion_l1_ledger::audit::testing::test_actor;
use aurion_l1_ledger::chart;
use aurion_l1_ledger::posting::{
    CurrentDate, DocumentFilter, DocumentView, Origin, list_documents,
};
use aurion_l2_subledger::documents::{
    ManualTaxDeterminer, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState,
    list_tax_codes, save_tax_code,
};
use aurion_l2_subledger::ids::{StatementLineId, TaxCodeId};

use super::*;
use crate::close::testing::{Bench, bench, date};
use crate::proposal::tests::{line, payload};
use crate::proposal::{NewProposal, ProposalPayload, create_proposal, view_proposal};

pub(crate) fn zero_tax_code(b: &mut Bench) -> TaxCodeId {
    let tax = b.account("2200");
    let at = b.tick();
    save_tax_code(
        &mut b.ledger,
        &TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: "Z-signoff".to_owned(),
            rate: "0.00".to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: RoundingLevel::Line,
            state: TaxCodeState::Active,
        },
        &b.actor,
        at,
    )
    .expect("saves");
    list_tax_codes(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .tax_code_id
}

/// A bench with a statement line and a Pending proposal for it, with a tax code.
pub(crate) fn proposed(proposer: Proposer) -> (Bench, StatementLineId, ProposalId, TaxCodeId) {
    let mut b = bench();
    let code = zero_tax_code(&mut b);
    let line = line(&mut b, "2030-03-04", "-10.00", "Paper");
    let input = NewProposal {
        proposer,
        line,
        payload: ProposalPayload {
            tax_code_id: Some(code),
            ..payload(&b)
        },
        pin_set_id: None,
    };
    let at = b.tick();
    let id = create_proposal(&mut b.ledger, &test_actor(), &input, at).expect("creates");
    (b, line, id, code)
}

fn count(b: &Bench, code: &str) -> i64 {
    b.ledger
        .sqlite()
        .query_row(
            "SELECT COUNT(*) FROM l1_audit_event WHERE action = ?1",
            [code],
            |row| row.get(0),
        )
        .expect("counts")
}

fn documents(b: &Bench) -> Vec<DocumentView> {
    let book = chart::book(&b.ledger).expect("a book").book_id;
    list_documents(
        &b.ledger,
        &DocumentFilter {
            book_id: book,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )
    .expect("lists")
}

fn approve_with(
    b: &mut Bench,
    id: ProposalId,
    edit: Option<ProposalPayload>,
) -> Result<Approved, ProposalError> {
    let at = b.tick();
    let actor = test_actor();
    approve(
        &mut b.ledger,
        &Approval {
            settings: Default::default(),
            proposal_id: id,
            edit,
        },
        &actor,
        at,
        CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    )
}

#[test]
fn an_unchanged_approval_posts_a_green_document_with_one_decision_row() {
    let (mut b, line, id, _) = proposed(Proposer::Rule);
    let done = approve_with(&mut b, id, None).expect("approves");
    assert_eq!(done.state, ProposalState::Approved);
    assert_eq!(done.colour, Colour::Green);
    let docs = documents(&b);
    assert_eq!(docs.len(), 1);
    let facts = &docs[0].provenance;
    assert_eq!(facts.origin, Origin::Rule);
    assert_eq!(facts.decision, Decision::AcceptedUnchanged);
    assert_eq!(
        facts.source_ref.as_deref(),
        Some(format!("proposal:{id}").as_str())
    );
    assert_eq!(facts.guardrails_clear, Some(false));
    assert_eq!(count(&b, "PROPOSAL_DECIDED"), 1);
    assert_eq!(count(&b, "DOCUMENT_POSTED"), 1);
    let (stored, source) = view_proposal(&b.ledger, id).expect("views");
    assert_eq!(stored.state, ProposalState::Approved);
    assert!(stored.document_id.is_some());
    assert!(source.matched);
    assert_eq!(source.line_id, line);
}

#[test]
fn an_edited_approval_posts_an_amber_document_and_one_learning_record() {
    let (mut b, _, id, code) = proposed(Proposer::Rule);
    let edit = ProposalPayload {
        account_id: b.account("4000"),
        tax_code_id: Some(code),
        contact_id: None,
        narrative: "Changed".to_owned(),
        rule_id: None,
        tracking: Vec::new(),
    };
    let done = approve_with(&mut b, id, Some(edit.clone())).expect("approves");
    assert_eq!(done.state, ProposalState::ApprovedEdited);
    assert_eq!(done.colour, Colour::Amber);
    let learned: i64 = b
        .ledger
        .sqlite()
        .query_row("SELECT COUNT(*) FROM l5_learning_record", [], |row| {
            row.get(0)
        })
        .expect("counts");
    assert_eq!(learned, 1);
    let (stored, _) = view_proposal(&b.ledger, id).expect("views");
    assert_eq!(stored.final_payload, Some(edit));
    assert_eq!(count(&b, "PROPOSAL_DECIDED"), 1);
    assert_eq!(count(&b, "DOCUMENT_POSTED"), 1);
}

#[test]
fn an_edit_equal_to_the_proposal_is_an_unchanged_approval() {
    let (mut b, _, id, _) = proposed(Proposer::Rule);
    let same = view_proposal(&b.ledger, id).expect("views").0.payload;
    let done = approve_with(&mut b, id, Some(same)).expect("approves");
    assert_eq!(done.state, ProposalState::Approved);
    let learned: i64 = b
        .ledger
        .sqlite()
        .query_row("SELECT COUNT(*) FROM l5_learning_record", [], |row| {
            row.get(0)
        })
        .expect("counts");
    assert_eq!(learned, 0);
}

#[test]
fn a_model_proposal_records_no_guardrail_result() {
    let (mut b, _, id, _) = proposed(Proposer::Model);
    approve_with(&mut b, id, None).expect("approves");
    let facts = documents(&b).remove(0).provenance;
    assert_eq!(facts.origin, Origin::Model);
    assert_eq!(facts.guardrails_clear, None);
}

#[test]
fn a_rejection_needs_a_reason_and_posts_nothing() {
    let (mut b, line, id, _) = proposed(Proposer::Rule);
    let at = b.tick();
    let actor = test_actor();
    assert_eq!(
        reject(&mut b.ledger, id, "   ", &actor, at),
        Err(ProposalError::ReasonRequired)
    );
    assert_eq!(
        view_proposal(&b.ledger, id).expect("views").0.state,
        ProposalState::Pending
    );
    reject(&mut b.ledger, id, "Wrong supplier", &actor, at).expect("rejects");
    let (stored, source) = view_proposal(&b.ledger, id).expect("views");
    assert_eq!(stored.state, ProposalState::Rejected);
    assert_eq!(stored.reason.as_deref(), Some("Wrong supplier"));
    assert!(!source.matched);
    assert_eq!(source.line_id, line);
    assert_eq!(documents(&b).len(), 0);
    assert_eq!(count(&b, "PROPOSAL_DECIDED"), 1);
    assert_eq!(count(&b, "DOCUMENT_POSTED"), 0);
}

#[test]
fn a_decided_or_superseded_proposal_cannot_be_approved() {
    let (mut b, line, id, code) = proposed(Proposer::Rule);
    approve_with(&mut b, id, None).expect("approves");
    assert_eq!(
        approve_with(&mut b, id, None).expect_err("refused"),
        ProposalError::ProposalNotPending
    );
    // A second line: its first proposal is superseded by a newer one.
    let other = crate::proposal::tests::line(&mut b, "2030-03-05", "-5.00", "Pens");
    let make = |b: &mut Bench| {
        let input = NewProposal {
            proposer: Proposer::Rule,
            line: other,
            payload: ProposalPayload {
                tax_code_id: Some(code),
                ..payload(b)
            },
            pin_set_id: None,
        };
        let at = b.tick();
        let actor = test_actor();
        create_proposal(&mut b.ledger, &actor, &input, at).expect("creates")
    };
    let old = make(&mut b);
    let _new = make(&mut b);
    assert_eq!(
        approve_with(&mut b, old, None).expect_err("refused"),
        ProposalError::ProposalNotPending
    );
    assert_ne!(line, other);
    assert_eq!(documents(&b).len(), 1);
}

#[test]
fn a_failed_learning_write_leaves_no_document_no_transition_and_no_audit_row() {
    let (mut b, line, id, code) = proposed(Proposer::Rule);
    b.ledger
        .sqlite()
        .execute_batch(
            "CREATE TRIGGER fail_learning BEFORE INSERT ON l5_learning_record \
             BEGIN SELECT RAISE(ABORT, 'learning write fails'); END;",
        )
        .expect("a fault");
    let edit = ProposalPayload {
        account_id: b.account("4000"),
        tax_code_id: Some(code),
        contact_id: None,
        narrative: "Changed".to_owned(),
        rule_id: None,
        tracking: Vec::new(),
    };
    assert!(approve_with(&mut b, id, Some(edit)).is_err());
    assert_eq!(documents(&b).len(), 0);
    assert_eq!(
        view_proposal(&b.ledger, id).expect("views").0.state,
        ProposalState::Pending
    );
    assert!(!view_proposal(&b.ledger, id).expect("views").1.matched);
    assert_eq!(count(&b, "PROPOSAL_DECIDED"), 0);
    assert_eq!(count(&b, "DOCUMENT_POSTED"), 0);
    assert_eq!(line, view_proposal(&b.ledger, id).expect("views").1.line_id);
}

#[test]
fn a_line_a_human_codes_directly_supersedes_its_pending_proposal() {
    let (mut b, line, id, code) = proposed(Proposer::Rule);
    let at = b.tick();
    let actor = test_actor();
    let expense = b.account("5000");
    aurion_l2_subledger::documents::code_statement_line(
        &mut b.ledger,
        &aurion_l2_subledger::documents::LineCoding {
            line,
            account_id: expense,
            tax_code_id: Some(code),
            contact_id: None,
            narrative: "By hand".to_owned(),
            tracking: Vec::new(),
        },
        &ProvenanceFacts::authored(&actor, at),
        &actor,
        &aurion_l1_ledger::posting::IdempotencyKey::new("by-hand").expect("a key"),
        at,
        CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    )
    .expect("codes");
    // Approving is refused even before the sweep runs: the line is matched.
    assert!(approve_with(&mut b, id, None).is_err());
    let at = b.tick();
    assert_eq!(
        crate::proposal::refresh_states(&mut b.ledger, &actor, at),
        Ok(1)
    );
    assert_eq!(
        view_proposal(&b.ledger, id).expect("views").0.state,
        ProposalState::Superseded
    );
    assert_eq!(
        approve_with(&mut b, id, None).expect_err("refused"),
        ProposalError::ProposalNotPending
    );
    assert_eq!(documents(&b).len(), 1);
    assert_eq!(documents(&b)[0].provenance.origin, Origin::Human);
}

#[test]
fn a_locked_target_date_expires_the_proposal_and_it_cannot_be_approved() {
    let (mut b, _, id, _) = proposed(Proposer::Rule);
    let book = chart::book(&b.ledger).expect("a book").book_id;
    let at = b.tick();
    aurion_l1_ledger::period::set_lock_date(
        &mut b.ledger,
        &aurion_l1_ledger::period::LockChange {
            book_id: book,
            date: date("2030-03-31"),
            reason: None,
        },
        &b.actor,
        at,
    )
    .expect("locks");
    // The books refuse the posting before the sweep runs.
    assert!(approve_with(&mut b, id, None).is_err());
    assert_eq!(documents(&b).len(), 0);
    let at = b.tick();
    assert_eq!(
        crate::proposal::refresh_states(&mut b.ledger, &test_actor(), at),
        Ok(1)
    );
    assert_eq!(
        view_proposal(&b.ledger, id).expect("views").0.state,
        ProposalState::Expired
    );
    assert_eq!(
        approve_with(&mut b, id, None).expect_err("refused"),
        ProposalError::ProposalNotPending
    );
    assert_eq!(count(&b, "PROPOSAL_DECIDED"), 1);
}

#[test]
fn a_proposal_made_under_another_pin_set_expires() {
    let mut b = bench();
    b.ledger
        .sqlite()
        .execute(
            "INSERT INTO l3_pin_set (pin_set_id, pinned_at, pinned_by) VALUES (7, '2030-01-01T09:00:00Z', 'x')",
            [],
        )
        .ok();
    let code = zero_tax_code(&mut b);
    let line = line(&mut b, "2030-03-04", "-10.00", "Paper");
    let input = NewProposal {
        proposer: Proposer::Rule,
        line,
        payload: ProposalPayload {
            tax_code_id: Some(code),
            ..payload(&b)
        },
        pin_set_id: Some(3),
    };
    let at = b.tick();
    let id = create_proposal(&mut b.ledger, &test_actor(), &input, at).expect("creates");
    let at = b.tick();
    let moved = crate::proposal::refresh_states(&mut b.ledger, &test_actor(), at).expect("sweeps");
    // The pin set in force is not 3 (it is 7 when the scratch row went in, none otherwise): expired.
    assert_eq!(moved, 1);
    assert_eq!(
        view_proposal(&b.ledger, id).expect("views").0.state,
        ProposalState::Expired
    );
}
