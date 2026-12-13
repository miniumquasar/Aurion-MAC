use aurion_l1_ledger::chart;
use aurion_l1_ledger::posting::{CurrentDate, IdempotencyKey, ProvenanceFacts};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, LineCoding, ManualTaxDeterminer, code_statement_line,
    list_contacts, save_contact,
};
use aurion_l2_subledger::ids::{ContactId, StatementLineId, TaxCodeId};

use super::*;
use crate::close::testing::{Bench, bench, date};
use crate::proposal::tests::line;
use crate::proposal::{NewProposal, ProposalId, Proposer, create_proposal, view_proposal};
use crate::signoff::tests::zero_tax_code;

/// A bench with a known contact, a zero-rate tax code and the account codes of the CH-like chart.
pub(crate) struct Rig {
    pub(crate) b: Bench,
    pub(crate) contact: ContactId,
    pub(crate) tax: TaxCodeId,
    keys: u32,
}

pub(crate) fn save_named_contact(b: &mut Bench, name: &str) -> ContactId {
    let at = b.tick();
    save_contact(
        &mut b.ledger,
        &ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: name.to_owned(),
            state: ContactState::Active,
        },
        &b.actor,
        at,
    )
    .expect("saves");
    list_contacts(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .contact_id
}

pub(crate) fn rig() -> Rig {
    let mut b = bench();
    let contact = save_named_contact(&mut b, "Landlord");
    let tax = zero_tax_code(&mut b);
    Rig {
        b,
        contact,
        tax,
        keys: 0,
    }
}

impl Rig {
    /// A bank line and a human coding of it: one approval for the rule of `description`.
    pub(crate) fn approval(&mut self, on: &str, amount: &str, description: &str, account: &str) {
        self.approval_for(self.contact, on, amount, description, account, self.tax);
    }

    pub(crate) fn approval_for(
        &mut self,
        contact: ContactId,
        on: &str,
        amount: &str,
        description: &str,
        account: &str,
        tax: TaxCodeId,
    ) {
        let bank_line = line(&mut self.b, on, amount, description);
        self.keys += 1;
        let at = self.b.tick();
        let actor = aurion_l1_ledger::audit::testing::test_actor();
        let expense = self.b.account(account);
        code_statement_line(
            &mut self.b.ledger,
            &LineCoding {
                line: bank_line,
                account_id: expense,
                tax_code_id: Some(tax),
                contact_id: Some(contact),
                narrative: description.to_owned(),
                tracking: Vec::new(),
            },
            &ProvenanceFacts::authored(&actor, at),
            &actor,
            &IdempotencyKey::new(format!("approval-{}", self.keys)).expect("a key"),
            at,
            CurrentDate(date("2030-12-31")),
            &ManualTaxDeterminer,
        )
        .expect("codes");
    }

    /// A new bank line and a rule proposal for it from the rules, with the guardrail of it.
    pub(crate) fn proposal_for(
        &mut self,
        on: &str,
        amount: &str,
        description: &str,
    ) -> (StatementLineId, ProposalId) {
        let new_line = line(&mut self.b, on, amount, description);
        let payload = payload_from_rules(&self.b.ledger, new_line)
            .expect("reads")
            .expect("a rule proposes");
        let id = self.propose(new_line, payload);
        (new_line, id)
    }

    pub(crate) fn propose(
        &mut self,
        new_line: StatementLineId,
        payload: ProposalPayload,
    ) -> ProposalId {
        let at = self.b.tick();
        create_proposal(
            &mut self.b.ledger,
            &aurion_l1_ledger::audit::testing::test_actor(),
            &NewProposal {
                proposer: Proposer::Rule,
                line: new_line,
                payload,
                pin_set_id: None,
            },
            at,
        )
        .expect("creates")
    }

    pub(crate) fn guardrail(&self, id: ProposalId) -> GuardrailResult {
        let (proposal, _) = view_proposal(&self.b.ledger, id).expect("views");
        check_guardrail(&self.b.ledger, &proposal, &CoderSettings::default()).expect("checks")
    }

    pub(crate) fn guardrail_with(
        &self,
        id: ProposalId,
        settings: CoderSettings,
    ) -> GuardrailResult {
        let (proposal, _) = view_proposal(&self.b.ledger, id).expect("views");
        check_guardrail(&self.b.ledger, &proposal, &settings).expect("checks")
    }
}

#[test]
fn descriptions_that_differ_only_in_case_digits_punctuation_or_spacing_share_one_key() {
    let keys: Vec<String> = [
        "Rent March 12",
        "RENT  march 34",
        "rent, march 56!",
        " Rent\tMarch  7 ",
    ]
    .iter()
    .map(|text| narrative_key(text))
    .collect();
    assert!(
        keys.iter()
            .all(|key| *key == "RENT MARCH ##" || *key == "RENT MARCH #"),
        "{keys:?}"
    );
    assert_eq!(
        narrative_key("Rent March 12"),
        narrative_key("RENT  march 34")
    );
    assert_eq!(
        narrative_key("rent, march 56!"),
        narrative_key("Rent March 56")
    );
    let long = narrative_key(&"A VERY LONG DESCRIPTION OF A CARD PAYMENT TO A SHOP ".repeat(3));
    assert!(long.chars().count() <= 40, "{long}");
    assert_eq!(
        narrative_key("Rent 2030-03 / Flat 4B!"),
        "RENT ###### FLAT #B"
    );
}

#[test]
fn approvals_become_a_rule_with_a_count_and_the_latest_narrative() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT JANUARY", "5000");
    assert_eq!(
        rebuild_rule_index(&rig.b.ledger)
            .expect("stats")
            .rules_with_history,
        0
    );
    rig.approval("2030-02-05", "-450.00", "RENT FEBRUARY", "5000");
    let rules = rule_index(&rig.b.ledger).expect("rules");
    // January and February differ in their words, so they are two rules of one approval each.
    assert_eq!(rules.len(), 2);
    rig.approval("2030-03-05", "-450.00", "RENT JANUARY", "5000");
    let rules = rule_index(&rig.b.ledger).expect("rules");
    let january = rules
        .iter()
        .find(|rule| rule.key == "RENT JANUARY")
        .expect("a rule");
    assert_eq!(january.approvals, 2);
    assert_eq!(january.contact_id, Some(rig.contact));
    let stats = rebuild_rule_index(&rig.b.ledger).expect("stats");
    assert_eq!(
        (stats.rules, stats.rules_with_history, stats.approvals),
        (2, 1, 3)
    );
}

#[test]
fn a_rule_proposes_its_coding_for_a_new_line_with_the_same_key() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    let new_line = line(&mut rig.b, "2030-03-05", "-451.00", "rent");
    let payload = payload_from_rules(&rig.b.ledger, new_line)
        .expect("reads")
        .expect("proposes");
    assert_eq!(payload.account_id, rig.b.account("5000"));
    assert_eq!(payload.contact_id, Some(rig.contact));
    assert_eq!(
        payload.rule_id.as_deref(),
        Some(format!("coder:{}:RENT", rig.contact).as_str())
    );
    // A line with another key, or the other direction, gets no proposal.
    let other = line(&mut rig.b, "2030-03-06", "-12.00", "SOMETHING ELSE");
    assert!(
        payload_from_rules(&rig.b.ledger, other)
            .expect("reads")
            .is_none()
    );
    let receipt = line(&mut rig.b, "2030-03-07", "450.00", "RENT");
    assert!(
        payload_from_rules(&rig.b.ledger, receipt)
            .expect("reads")
            .is_none()
    );
}

#[test]
fn the_base_case_is_clear() {
    let mut rig = rig();
    let (_, id) = rig.rent_rule_same_words();
    assert_eq!(
        rig.guardrail(id),
        GuardrailResult {
            clear: true,
            failed: Vec::new()
        }
    );
}

impl Rig {
    /// Two approvals of "RENT" and a new "RENT" line proposed from the rule.
    pub(crate) fn rent_rule_same_words(&mut self) -> (StatementLineId, ProposalId) {
        self.approval("2030-01-05", "-450.00", "RENT", "5000");
        self.approval("2030-02-05", "-450.00", "RENT", "5000");
        self.proposal_for("2030-03-05", "-460.00", "RENT")
    }
}

#[test]
fn one_prior_approval_is_not_a_rule_history() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    let (_, id) = rig.proposal_for("2030-03-05", "-460.00", "RENT");
    assert_eq!(rig.guardrail(id).failed, vec![Condition::RuleHistory]);
}

#[test]
fn a_later_approval_to_another_account_contradicts_the_rule() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-20", "-450.00", "RENT", "4000");
    let new_line = line(&mut rig.b, "2030-03-05", "-460.00", "RENT");
    let payload = ProposalPayload {
        account_id: rig.b.account("5000"),
        tax_code_id: Some(rig.tax),
        contact_id: Some(rig.contact),
        narrative: "Rent".to_owned(),
        tracking: Vec::new(),
        rule_id: None,
    };
    let id = rig.propose(new_line, payload);
    assert_eq!(rig.guardrail(id).failed, vec![Condition::RuleHistory]);
}

#[test]
fn a_new_contact_is_never_blue() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    let stranger = save_named_contact(&mut rig.b, "New landlord");
    let new_line = line(&mut rig.b, "2030-03-05", "-460.00", "RENT");
    let payload = ProposalPayload {
        account_id: rig.b.account("5000"),
        tax_code_id: Some(rig.tax),
        contact_id: Some(stranger),
        narrative: "Rent".to_owned(),
        tracking: Vec::new(),
        rule_id: None,
    };
    let id = rig.propose(new_line, payload);
    let failed = rig.guardrail(id).failed;
    assert!(
        failed.contains(&Condition::RuleHistory) && failed.contains(&Condition::KnownContact),
        "{failed:?}"
    );
}

#[test]
fn a_contact_saved_again_after_the_last_approval_changes_the_party_facts() {
    let mut rig = rig();
    let (_, id) = rig.rent_rule_same_words();
    let at = rig.b.tick();
    save_contact(
        &mut rig.b.ledger,
        &ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: Some(rig.contact),
            name: "Landlord Ltd".to_owned(),
            state: ContactState::Active,
        },
        &rig.b.actor,
        at,
    )
    .expect("saves");
    assert_eq!(rig.guardrail(id).failed, vec![Condition::TaxTreatment]);
}

#[test]
fn another_tax_code_is_a_new_tax_treatment() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    let tax = rig.b.account("2200");
    let at = rig.b.tick();
    aurion_l2_subledger::documents::save_tax_code(
        &mut rig.b.ledger,
        &aurion_l2_subledger::documents::TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: "Z-other".to_owned(),
            rate: "0.00".to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: "100".to_owned(),
            rounding_mode: aurion_l2_subledger::documents::RoundingModeName::HalfUp,
            rounding_level: aurion_l2_subledger::documents::RoundingLevel::Line,
            state: aurion_l2_subledger::documents::TaxCodeState::Active,
        },
        &rig.b.actor,
        at,
    )
    .expect("saves");
    let other = aurion_l2_subledger::documents::list_tax_codes(&rig.b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .tax_code_id;
    let new_line = line(&mut rig.b, "2030-03-05", "-460.00", "RENT");
    let payload = ProposalPayload {
        account_id: rig.b.account("5000"),
        tax_code_id: Some(other),
        contact_id: Some(rig.contact),
        narrative: "Rent".to_owned(),
        tracking: Vec::new(),
        rule_id: None,
    };
    let id = rig.propose(new_line, payload);
    assert!(rig.guardrail(id).failed.contains(&Condition::RuleHistory));
}

#[test]
fn an_amount_outside_the_band_fails_and_the_setting_widens_it() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    let (_, high) = rig.proposal_for("2030-03-05", "-700.00", "RENT");
    assert_eq!(rig.guardrail(high).failed, vec![Condition::Amount]);
    // Ten percent each side of 450.00 is 405.00 to 495.00.
    assert_eq!(
        rig.guardrail_with(
            high,
            CoderSettings {
                amount_band_percent: Some(10)
            }
        )
        .failed,
        vec![Condition::Amount]
    );
    let (_, near) = rig.proposal_for("2030-03-06", "-490.00", "RENT");
    assert!(
        rig.guardrail_with(
            near,
            CoderSettings {
                amount_band_percent: Some(10)
            }
        )
        .clear
    );
    let (_, low) = rig.proposal_for("2030-03-07", "-200.00", "RENT");
    assert_eq!(rig.guardrail(low).failed, vec![Condition::Amount]);
}

#[test]
fn a_finalised_or_locked_period_fails_the_period_condition() {
    use aurion_l1_ledger::period::{
        MANUAL_OBLIGATION, StatutoryPeriodSpec, StatutoryPeriodState, StatutoryTransition,
        define_statutory_period, transition_statutory_period,
    };
    let mut rig = rig();
    let (_, id) = rig.rent_rule_same_words();
    let book = chart::book(&rig.b.ledger).expect("a book").book_id;
    // AC14: a Finalised VAT period fails the condition before any lock date is set.
    let at = rig.b.tick();
    let period = define_statutory_period(
        &mut rig.b.ledger,
        &StatutoryPeriodSpec {
            book_id: book,
            obligation: MANUAL_OBLIGATION.to_owned(),
            code: "2030-Q1".to_owned(),
            start: date("2030-01-01"),
            end: date("2030-03-31"),
        },
        &rig.b.actor,
        at,
    )
    .expect("defines the period");
    let at = rig.b.tick();
    transition_statutory_period(
        &mut rig.b.ledger,
        &StatutoryTransition {
            statutory_period_id: period,
            to: StatutoryPeriodState::Finalised,
            reason: None,
        },
        &rig.b.actor,
        at,
    )
    .expect("finalises");
    assert_eq!(rig.guardrail(id).failed, vec![Condition::Period]);
    let at = rig.b.tick();
    aurion_l1_ledger::period::set_lock_date(
        &mut rig.b.ledger,
        &aurion_l1_ledger::period::LockChange {
            book_id: book,
            date: date("2030-03-31"),
            reason: None,
        },
        &rig.b.actor,
        at,
    )
    .expect("locks");
    assert_eq!(rig.guardrail(id).failed, vec![Condition::Period]);
}

#[test]
fn a_document_of_the_same_date_contact_and_size_is_a_duplicate() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    let (_, id) = rig.proposal_for("2030-02-05", "-450.00", "Rent");
    assert_eq!(rig.guardrail(id).failed, vec![Condition::NoDuplicate]);
}

fn release(rig: &mut Rig, id: ProposalId) -> crate::signoff::Approved {
    let at = rig.b.tick();
    crate::signoff::approve(
        &mut rig.b.ledger,
        &crate::signoff::Approval {
            proposal_id: id,
            edit: None,
            settings: CoderSettings::default(),
        },
        &aurion_l1_ledger::audit::testing::test_actor(),
        at,
        CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    )
    .expect("approves")
}

#[test]
fn a_clear_rule_proposal_approved_unchanged_is_blue() {
    let mut rig = rig();
    let (_, id) = rig.rent_rule_same_words();
    let done = release(&mut rig, id);
    assert_eq!(done.colour, crate::proposal::Colour::Blue);
}

#[test]
fn a_rule_proposal_with_a_failed_condition_approved_unchanged_is_green() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    let (_, id) = rig.proposal_for("2030-03-05", "-700.00", "RENT");
    let done = release(&mut rig, id);
    assert_eq!(done.colour, crate::proposal::Colour::Green);
}

fn count(rig: &Rig, sql: &str) -> i64 {
    rig.b
        .ledger
        .sqlite()
        .query_row(sql, [], |row| row.get(0))
        .expect("counts")
}

fn audit(rig: &Rig, action: &str) -> i64 {
    count(
        rig,
        &format!("SELECT COUNT(*) FROM l1_audit_event WHERE action = '{action}'"),
    )
}

fn batch(
    rig: &mut Rig,
    set: &crate::signoff::BlueSet,
) -> Result<crate::signoff::BatchApproved, ProposalError> {
    let at = rig.b.tick();
    crate::signoff::batch_approve(
        &mut rig.b.ledger,
        &set.proposal_ids,
        &set.digest,
        &CoderSettings::default(),
        &aurion_l1_ledger::audit::testing::test_actor(),
        at,
        CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    )
}

/// The rent rule with two new rent lines proposed from it.
fn two_blue(rig: &mut Rig) -> (ProposalId, ProposalId) {
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    let (_, first) = rig.proposal_for("2030-03-05", "-455.00", "RENT");
    let (_, second) = rig.proposal_for("2030-03-06", "-460.00", "Rent");
    (first, second)
}

#[test]
fn a_batch_releases_every_blue_proposal_in_one_act() {
    let mut rig = rig();
    let (first, second) = two_blue(&mut rig);
    let set = crate::signoff::blue_set(&rig.b.ledger, &CoderSettings::default()).expect("set");
    assert_eq!(set.proposal_ids, vec![first, second]);
    let posted_before = audit(&rig, "DOCUMENT_POSTED");
    let decided_before = audit(&rig, "PROPOSAL_DECIDED");
    let done = batch(&mut rig, &set).expect("approves");
    assert_eq!(done.members.len(), 2);
    assert!(
        done.members
            .iter()
            .all(|m| m.colour == crate::proposal::Colour::Blue)
    );
    assert_eq!(audit(&rig, "BATCH_APPROVED"), 1);
    assert_eq!(audit(&rig, "DOCUMENT_POSTED") - posted_before, 2);
    assert_eq!(audit(&rig, "PROPOSAL_DECIDED") - decided_before, 2);
    assert_eq!(
        count(
            &rig,
            &format!(
                "SELECT COUNT(*) FROM l1_document WHERE group_ref = 'batch:{}'",
                done.batch_id
            )
        ),
        2
    );
    assert_eq!(
        count(
            &rig,
            "SELECT COALESCE(SUM(amount_minor), 0) FROM l1_posting"
        ),
        0
    );
}

#[test]
fn a_set_that_is_not_the_one_shown_is_refused_with_set_changed() {
    let mut rig = rig();
    let (first, second) = two_blue(&mut rig);
    let set = crate::signoff::blue_set(&rig.b.ledger, &CoderSettings::default()).expect("set");
    let before = count(&rig, "SELECT COUNT(*) FROM l1_document");
    let at = rig.b.tick();
    let refused = crate::signoff::batch_approve(
        &mut rig.b.ledger,
        &[first],
        &set.digest,
        &CoderSettings::default(),
        &aurion_l1_ledger::audit::testing::test_actor(),
        at,
        CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    );
    assert_eq!(refused.expect_err("refused").code(), "SetChanged");
    assert_eq!(count(&rig, "SELECT COUNT(*) FROM l1_document"), before);
    let _ = second;
}

#[test]
fn one_member_that_is_not_blue_refuses_the_whole_batch_and_names_it() {
    let mut rig = rig();
    let (first, second) = two_blue(&mut rig);
    // A third proposal whose amount is far outside the band is not Blue.
    let (_, loose) = rig.proposal_for("2030-03-07", "-900.00", "RENT");
    let ids = [first, second, loose];
    let before = (
        count(&rig, "SELECT COUNT(*) FROM l1_document"),
        audit(&rig, "PROPOSAL_DECIDED"),
        audit(&rig, "BATCH_APPROVED"),
        count(&rig, "SELECT COUNT(*) FROM l5_batch"),
    );
    let at = rig.b.tick();
    let refused = crate::signoff::batch_approve(
        &mut rig.b.ledger,
        &ids,
        &crate::signoff::digest_of_ids(&ids),
        &CoderSettings::default(),
        &aurion_l1_ledger::audit::testing::test_actor(),
        at,
        CurrentDate(date("2030-12-31")),
        &ManualTaxDeterminer,
    );
    match refused.expect_err("refused") {
        ProposalError::Ledger(aurion_l1_ledger::LedgerError::UnitRefused(blockers)) => {
            assert_eq!(blockers.len(), 1, "{blockers:?}");
            assert_eq!(blockers[0].object_ref, format!("proposal:{loose}"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        before,
        (
            count(&rig, "SELECT COUNT(*) FROM l1_document"),
            audit(&rig, "PROPOSAL_DECIDED"),
            audit(&rig, "BATCH_APPROVED"),
            count(&rig, "SELECT COUNT(*) FROM l5_batch"),
        )
    );
    assert_eq!(
        view_proposal(&rig.b.ledger, first).expect("views").0.state,
        crate::proposal::ProposalState::Pending
    );
}

#[test]
fn a_member_an_earlier_member_makes_unclear_refuses_the_whole_batch() {
    let mut rig = rig();
    rig.approval("2030-01-05", "-450.00", "RENT", "5000");
    rig.approval("2030-02-05", "-450.00", "RENT", "5000");
    // Two lines of the same date and size: each is clear alone; once one is posted, the other
    // duplicates it.
    let (_, first) = rig.proposal_for("2030-03-05", "-455.00", "RENT");
    let (_, second) = rig.proposal_for("2030-03-05", "-455.00", "Rent");
    let set = crate::signoff::blue_set(&rig.b.ledger, &CoderSettings::default()).expect("set");
    assert_eq!(set.proposal_ids.len(), 2);
    let before = count(&rig, "SELECT COUNT(*) FROM l1_document");
    let refused = batch(&mut rig, &set);
    assert!(refused.is_err());
    assert_eq!(count(&rig, "SELECT COUNT(*) FROM l1_document"), before);
    assert_eq!(audit(&rig, "BATCH_APPROVED"), 0);
    let _ = (first, second);
}

#[test]
fn reversing_a_batch_restores_the_position_and_cannot_be_done_twice() {
    let mut rig = rig();
    let (_, _) = two_blue(&mut rig);
    let position = count(
        &rig,
        "SELECT COALESCE(SUM(amount_minor), 0) FROM l1_posting WHERE amount_minor > 0",
    );
    let lines = count(&rig, "SELECT COUNT(*) FROM l1_document WHERE reversal = 0");
    let set = crate::signoff::blue_set(&rig.b.ledger, &CoderSettings::default()).expect("set");
    let done = batch(&mut rig, &set).expect("approves");
    assert_eq!(
        count(&rig, "SELECT COUNT(*) FROM l1_document WHERE reversal = 0"),
        lines + 2
    );
    let at = rig.b.tick();
    let reversed = crate::signoff::reverse_batch(
        &mut rig.b.ledger,
        done.batch_id,
        &aurion_l1_ledger::audit::testing::test_actor(),
        at,
        &ManualTaxDeterminer,
    )
    .expect("reverses");
    assert_eq!(reversed.reversals.len(), 2);
    assert_eq!(audit(&rig, "BATCH_REVERSED"), 1);
    // The reversals negate the batch: its postings net to nothing.
    assert_eq!(
        count(
            &rig,
            &format!(
                "SELECT COALESCE(SUM(p.amount_minor), 0) FROM l1_posting p JOIN l1_document d ON d.document_id = p.document_id \
                 WHERE d.group_ref = 'batch:{}' OR d.reverses_document_id IN (SELECT document_id FROM l1_document WHERE group_ref = 'batch:{}')",
                done.batch_id, done.batch_id
            )
        ),
        0
    );
    let _ = position;
    let at = rig.b.tick();
    let again = crate::signoff::reverse_batch(
        &mut rig.b.ledger,
        done.batch_id,
        &aurion_l1_ledger::audit::testing::test_actor(),
        at,
        &ManualTaxDeterminer,
    );
    assert_eq!(again.expect_err("refused").code(), "BatchAlreadyReversed");
}
