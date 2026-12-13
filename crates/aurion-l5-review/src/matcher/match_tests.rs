use aurion_l1_ledger::audit::testing::test_actor;
use aurion_l1_ledger::posting::{
    CurrentDate, DocumentDates, DocumentType, IdempotencyKey, ProvenanceFacts,
};
use aurion_l2_subledger::documents::{
    DocumentDraftInput, DraftLine, ManualTaxDeterminer, PriceMode, post, save_draft,
};
use aurion_l2_subledger::ids::TaxCodeId;
use aurion_l2_subledger::matching::MatchWindow;

use super::*;
use crate::close::testing::{Bench, bench, date, gbp};
use crate::proposal::ProposalError;
use crate::proposal::tests::line;
use crate::signoff::tests::zero_tax_code;

fn audit(bench: &Bench, action: &str) -> i64 {
    bench
        .ledger
        .sqlite()
        .query_row(
            "SELECT COUNT(*) FROM l1_audit_event WHERE action = ?1",
            [action],
            |row| row.get(0),
        )
        .expect("counts")
}

/// A posted bank spend of `amount` on `on`: a ledger posting on the bank account that no statement
/// line is matched to.
fn bank_spend(b: &mut Bench, tax: TaxCodeId, on: &str, amount: &str, key: &str) {
    let counter = b.account("5000");
    let bank = b.account("1000");
    let draft = save_draft(
        &mut b.ledger,
        &DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: DocumentType::BankSpend,
            contact_id: None,
            bank_account: Some(bank),
            to_bank_account: None,
            dates: DocumentDates::on(date(on)),
            price_mode: PriceMode::Inclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: counter,
                description: String::new(),
                amount: gbp(amount),
                tax_code_id: Some(tax),
                quantity: None,
            }],
        },
        &b.actor,
    )
    .expect("saves");
    let at = b.tick();
    post(
        &mut b.ledger,
        draft,
        &ProvenanceFacts::authored(&b.actor, at),
        &b.actor,
        &IdempotencyKey::new(key).expect("a key"),
        at,
        CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    )
    .expect("posts");
}

fn propose(bench: &mut Bench, lines: &[aurion_l2_subledger::ids::StatementLineId]) -> Vec<i64> {
    let at = bench.tick();
    propose_from_matches(
        &mut bench.ledger,
        &test_actor(),
        lines,
        MatchWindow::default(),
        at,
    )
    .expect("proposes")
}

#[test]
fn one_candidate_posting_gives_one_pending_proposal_with_the_criteria() {
    let mut b = bench();
    let tax = zero_tax_code(&mut b);
    bank_spend(&mut b, tax, "2030-02-04", "10.00", "pay");
    let bank_line = line(&mut b, "2030-02-05", "-10.00", "STATIONERY");
    let made = propose(&mut b, &[bank_line]);
    assert_eq!(made.len(), 1);
    let proposal = match_proposal(&b.ledger, made[0]).expect("reads");
    assert_eq!(proposal.state, "pending");
    assert_eq!(proposal.line, bank_line);
    assert_eq!(proposal.criteria.len(), 2, "amount and date");
    assert_eq!(audit(&b, "PROPOSAL_CREATED"), 1);
    assert_eq!(audit(&b, "MATCH_MADE"), 0, "a proposal confirms nothing");
}

#[test]
fn two_candidates_or_none_give_no_proposal() {
    let mut b = bench();
    let tax = zero_tax_code(&mut b);
    let none = line(&mut b, "2030-02-05", "-10.00", "NOTHING");
    assert!(propose(&mut b, &[none]).is_empty());
    bank_spend(&mut b, tax, "2030-02-04", "20.00", "a");
    bank_spend(&mut b, tax, "2030-02-05", "20.00", "b");
    let two = line(&mut b, "2030-02-05", "-20.00", "TWO");
    assert!(
        propose(&mut b, &[two]).is_empty(),
        "never a guess between two"
    );
}

#[test]
fn approving_confirms_the_match_and_writes_both_audit_rows() {
    let mut b = bench();
    let tax = zero_tax_code(&mut b);
    bank_spend(&mut b, tax, "2030-02-04", "10.00", "pay");
    let bank_line = line(&mut b, "2030-02-05", "-10.00", "STATIONERY");
    let made = propose(&mut b, &[bank_line]);
    let at = b.tick();
    let match_id = approve_match(&mut b.ledger, made[0], &test_actor(), at).expect("approves");
    let proposal = match_proposal(&b.ledger, made[0]).expect("reads");
    assert_eq!(proposal.state, "approved");
    assert_eq!(proposal.match_id, Some(match_id));
    assert_eq!(audit(&b, "MATCH_MADE"), 1);
    assert_eq!(audit(&b, "PROPOSAL_DECIDED"), 1);
    let view = matching::statement_line(&b.ledger, bank_line).expect("reads");
    assert!(view.matched);
}

#[test]
fn a_decided_proposal_cannot_be_approved_again() {
    let mut b = bench();
    let tax = zero_tax_code(&mut b);
    bank_spend(&mut b, tax, "2030-02-04", "10.00", "pay");
    let bank_line = line(&mut b, "2030-02-05", "-10.00", "STATIONERY");
    let made = propose(&mut b, &[bank_line]);
    let at = b.tick();
    approve_match(&mut b.ledger, made[0], &test_actor(), at).expect("approves");
    let at = b.tick();
    let again = approve_match(&mut b.ledger, made[0], &test_actor(), at);
    assert_eq!(again, Err(ProposalError::ProposalNotPending));
    assert_eq!(audit(&b, "MATCH_MADE"), 1, "no second match");
}

#[test]
fn a_new_proposal_for_the_line_supersedes_the_older_pending_one() {
    let mut b = bench();
    let tax = zero_tax_code(&mut b);
    bank_spend(&mut b, tax, "2030-02-04", "10.00", "pay");
    let bank_line = line(&mut b, "2030-02-05", "-10.00", "STATIONERY");
    let first = propose(&mut b, &[bank_line]);
    let second = propose(&mut b, &[bank_line]);
    assert_eq!(
        match_proposal(&b.ledger, first[0]).expect("reads").state,
        "superseded"
    );
    assert_eq!(
        match_proposal(&b.ledger, second[0]).expect("reads").state,
        "pending"
    );
}

#[test]
fn a_matched_line_gets_no_proposal() {
    let mut b = bench();
    let tax = zero_tax_code(&mut b);
    bank_spend(&mut b, tax, "2030-02-04", "10.00", "pay");
    let bank_line = line(&mut b, "2030-02-05", "-10.00", "STATIONERY");
    let made = propose(&mut b, &[bank_line]);
    let at = b.tick();
    approve_match(&mut b.ledger, made[0], &test_actor(), at).expect("approves");
    assert!(propose(&mut b, &[bank_line]).is_empty());
}
