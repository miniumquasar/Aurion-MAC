use aurion_l1_ledger::posting::{Decision, Origin, ProvenanceFacts};
use aurion_l2_subledger::ids::StatementLineId;
use aurion_l2_subledger::matching::{
    StatementLineBatch, StatementLineInput, store_statement_lines,
};

use super::*;
use crate::close::testing::{Bench, bench, date, gbp, utc};

/// A statement line of 1000 minor units out on the first bank account, and the id it got.
pub(crate) fn line(
    bench: &mut Bench,
    on: &str,
    amount: &str,
    description: &str,
) -> StatementLineId {
    let batch = StatementLineBatch {
        bank_account: bench.account("1000"),
        source: format!("test-{on}-{description}"),
        lines: vec![StatementLineInput {
            date: date(on),
            amount: gbp(amount),
            description: description.to_owned(),
            reference: None,
        }],
    };
    let at = bench.tick();
    store_statement_lines(&mut bench.ledger, &batch, &bench.actor, at).expect("stores");
    let views = matching::list_statement_lines(
        &bench.ledger,
        &matching::StatementLineFilter {
            bank_account: bench.account("1000"),
            state: matching::MatchState::All,
        },
    )
    .expect("lists");
    views
        .into_iter()
        .filter(|view| view.description == description)
        .max_by_key(|view| view.line_id.raw())
        .expect("the stored line")
        .line_id
}

pub(crate) fn payload(bench: &Bench) -> ProposalPayload {
    ProposalPayload {
        account_id: bench.account("5000"),
        tax_code_id: None,
        contact_id: None,
        narrative: "Stationery".to_owned(),
        rule_id: None,
        tracking: Vec::new(),
    }
}

fn audit_count(bench: &Bench, code: &str) -> i64 {
    bench
        .ledger
        .sqlite()
        .query_row(
            "SELECT COUNT(*) FROM l1_audit_event WHERE action = ?1",
            [code],
            |row| row.get(0),
        )
        .expect("counts")
}

fn make(bench: &mut Bench, line: StatementLineId) -> ProposalId {
    let input = NewProposal {
        proposer: Proposer::Rule,
        line,
        payload: payload(bench),
        pin_set_id: None,
    };
    let at = bench.tick();
    create_proposal(&mut bench.ledger, &bench.actor, &input, at).expect("creates")
}

#[test]
fn a_payload_holds_a_classification_and_nothing_else() {
    let b = bench();
    let value = serde_json::to_value(payload(&b)).expect("serialises");
    let keys: Vec<&str> = value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    for forbidden in [
        "amount",
        "confidence",
        "score",
        "probability",
        "reference_date",
        "date",
    ] {
        assert!(!keys.contains(&forbidden), "{forbidden} is a payload field");
    }
}

#[test]
fn a_payload_carrying_an_amount_a_score_or_a_reference_date_is_refused() {
    let b = bench();
    let account = b.account("5000").to_string();
    for extra in [
        r#""amount":"10.00""#,
        r#""confidence":0.9"#,
        r#""score":1"#,
        r#""probability":0.5"#,
        r#""reference_date":"2030-01-01""#,
    ] {
        let text = format!(r#"{{"account_id":"{account}","narrative":"x",{extra}}}"#);
        assert!(
            serde_json::from_str::<ProposalPayload>(&text).is_err(),
            "{extra} was accepted"
        );
    }
    let plain = format!(r#"{{"account_id":"{account}","narrative":"x"}}"#);
    assert!(serde_json::from_str::<ProposalPayload>(&plain).is_ok());
}

#[test]
fn a_proposal_is_pending_with_the_date_of_its_line_and_is_audited() {
    let mut b = bench();
    let line = line(&mut b, "2030-03-04", "-10.00", "Paper");
    let id = make(&mut b, line);
    let (proposal, source) = view_proposal(&b.ledger, id).expect("views");
    assert_eq!(proposal.state, ProposalState::Pending);
    assert_eq!(proposal.proposer, Proposer::Rule);
    assert_eq!(proposal.target_date, date("2030-03-04"));
    assert_eq!(proposal.payload, payload(&b));
    assert_eq!(source.description, "Paper");
    assert_eq!(source.amount, gbp("-10.00"));
    assert_eq!(audit_count(&b, "PROPOSAL_CREATED"), 1);
    assert_eq!(list_queue(&b.ledger).expect("lists").len(), 1);
}

#[test]
fn a_newer_proposal_for_the_same_line_supersedes_the_older() {
    let mut b = bench();
    let line = line(&mut b, "2030-03-04", "-10.00", "Paper");
    let first = make(&mut b, line);
    let second = make(&mut b, line);
    let (older, _) = view_proposal(&b.ledger, first).expect("views");
    assert_eq!(older.state, ProposalState::Superseded);
    let queue = list_queue(&b.ledger).expect("lists");
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].0.proposal_id, second);
    assert_eq!(audit_count(&b, "PROPOSAL_CREATED"), 2);
    assert_eq!(audit_count(&b, "PROPOSAL_DECIDED"), 1);
}

#[test]
fn an_unknown_line_has_no_proposal() {
    let mut b = bench();
    let input = NewProposal {
        proposer: Proposer::Rule,
        line: StatementLineId::from_row(99),
        payload: payload(&b),
        pin_set_id: None,
    };
    let at = b.tick();
    let refused = create_proposal(&mut b.ledger, &b.actor, &input, at);
    assert_eq!(refused.expect_err("refused").code(), "NotFound");
    assert_eq!(audit_count(&b, "PROPOSAL_CREATED"), 0);
}

#[test]
fn a_decided_proposal_cannot_be_changed_in_the_table() {
    let mut b = bench();
    let line = line(&mut b, "2030-03-04", "-10.00", "Paper");
    let id = make(&mut b, line);
    let _second = make(&mut b, line);
    let refused = b.ledger.sqlite().execute(
        "UPDATE l5_proposal SET state = 'pending', decided_at = NULL WHERE proposal_id = ?1",
        [id.raw()],
    );
    assert!(
        refused.is_err(),
        "a Superseded proposal went back to Pending"
    );
    assert!(
        b.ledger
            .sqlite()
            .execute("DELETE FROM l5_proposal", [])
            .is_err()
    );
}

fn facts(by: &Bench, origin: Origin, decision: Decision) -> ProvenanceFacts {
    ProvenanceFacts {
        origin,
        source_ref: (origin != Origin::Human).then(|| "proposal:1".to_owned()),
        decision,
        approved_by: by.actor.user_id(),
        approved_at: utc("2030-03-05T09:00:00Z"),
        group_ref: None,
        guardrails_clear: (origin == Origin::Rule).then_some(false),
    }
}

#[test]
fn the_colour_comes_from_the_decision_alone() {
    let b = bench();
    assert_eq!(
        colour_of(&facts(&b, Origin::Human, Decision::Authored)),
        Colour::Purple
    );
    assert_eq!(
        colour_of(&facts(&b, Origin::Rule, Decision::AcceptedUnchanged)),
        Colour::Green
    );
    assert_eq!(
        colour_of(&facts(&b, Origin::Rule, Decision::AcceptedEdited)),
        Colour::Amber
    );
    assert_eq!(
        colour_of(&facts(&b, Origin::Model, Decision::AcceptedUnchanged)),
        Colour::Green
    );
}

#[test]
fn from_json_names_every_forbidden_field_and_accepts_the_classification_fields() {
    let b = bench();
    let account = b.account("5000").to_string();
    for extra in [
        r#""amount_minor":"1000""#,
        r#""confidence":0.9"#,
        r#""score":1"#,
        r#""probability":0.5"#,
        r#""reference_date":"2030-01-01""#,
        r#""reference_date_override":"2030-01-01""#,
    ] {
        let text = format!(r#"{{"account_id":"{account}",{extra}}}"#);
        assert_eq!(
            ProposalPayload::from_json(&text)
                .expect_err("refused")
                .code(),
            "ForbiddenField",
            "{extra}"
        );
    }
    let ok = format!(r#"{{"account_id":"{account}","narrative":"x","rule_id":"r1"}}"#);
    assert_eq!(
        ProposalPayload::from_json(&ok)
            .expect("reads")
            .rule_id
            .as_deref(),
        Some("r1")
    );
    assert_eq!(
        ProposalPayload::from_json("[1]")
            .expect_err("refused")
            .code(),
        "ShapeInvalid"
    );
}
