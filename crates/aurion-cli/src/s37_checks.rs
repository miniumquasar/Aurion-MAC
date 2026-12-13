//! The checks of S37: INV-R04 and the scenarios of `s37-blue-guardrail`, `s37-narrative-key`,
//! `s37-batch-approve-reverse` and `s37-index-rebuild`. Every command goes through
//! `l4.commands.dispatch`; the earlier human approvals a rule needs are written by the kernel
//! functions a person's coding goes through, with a clock that moves forward at each step. The
//! golden files are worked by hand (never from the program's output).

use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::posting::{
    CurrentDate, DocumentDates, DocumentType, IdempotencyKey, ProvenanceFacts,
};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, DocumentDraftInput, DraftLine, LineCoding, ManualTaxDeterminer,
    PriceMode, code_statement_line, list_contacts, post, save_contact, save_draft,
};
use aurion_l2_subledger::ids::{ContactId, StatementLineId};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::SetLockDateArgs;
use aurion_l5_review::matcher::{narrative_key, rebuild_rule_index, rule_index};
use aurion_l5_review::proposal::{
    ApproveArgs, ApprovedView, BatchApproveArgs, BatchApprovedView, BatchReversedView, Colour,
    ListQueueArgs, ProposalId, ProposalPayload, ProposalQueue, Proposer, ReverseBatchArgs,

};
use serde_json::{Value, json};

use crate::harness::{Binding, Slice};
use crate::s36_checks::{World, audit_count, date_of, documents, propose, world};

/// The bindings of the rows first due at S37.
pub const BINDINGS: &[Binding] = &[Binding {
    id: "INV-R04",
    check: inv_r04,
}];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

/// A vault in which the rent rule stands on `approvals` human approvals of the contact
/// "Landlord", each of 450.00 on the expense account 5000, coded by hand on a clock that moves
/// forward at each step.
struct Rig {
    w: World,
    contact: ContactId,
    ticks: i64,
    keys: u32,
}

fn rig(approvals: u32) -> Result<Rig, String> {
    let w = world()?;
    let mut rig = Rig {
        w,
        contact: ContactId::from_row(0),
        ticks: 0,
        keys: 0,
    };
    rig.contact = rig.contact("Landlord", None)?;
    for index in 0..approvals {
        let on = format!("2030-0{}-05", index + 1);
        rig.human_coding(&on, "-450.00", "RENT", "5000", rig.contact)?;
    }
    Ok(rig)
}

impl Rig {
    fn tick(&mut self) -> Result<UtcTimestamp, String> {
        self.ticks += 1;
        let text = format!("2030-03-05T10:{:02}:{:02}Z", self.ticks / 60, self.ticks % 60);
        text.parse().map_err(|error| format!("{text}: {error}"))
    }

    /// Saves a contact (a new one, or a new version of `again`).
    fn contact(&mut self, name: &str, again: Option<ContactId>) -> Result<ContactId, String> {
        let at = self.tick()?;
        let session = self.w.lab.fresh.session()?;
        let (ledger, actor) = session.parts();
        save_contact(
            ledger,
            &ContactInput {
                country: None,
                tax_identifier: None,
                tax_identifier_state: Default::default(),
                party_kind: Default::default(),
                contact_id: again,
                name: name.to_owned(),
                state: ContactState::Active,
            },
            actor,
            at,
        )
        .map_err(|error| format!("saves the contact: {error}"))?;
        let all = list_contacts(session.connection()).map_err(|error| format!("lists: {error}"))?;
        match again {
            Some(id) => Ok(id),
            None => all
                .last()
                .map(|contact| contact.contact_id)
                .ok_or_else(|| "no contact".to_owned()),
        }
    }

    /// A bank line a person codes by hand: one human approval of a rule.
    fn human_coding(
        &mut self,
        on: &str,
        amount: &str,
        description: &str,
        account: &str,
        contact: ContactId,
    ) -> Result<(), String> {
        let line = self.w.line(on, amount, description)?;
        let at = self.tick()?;
        self.keys += 1;
        let account_id = self.w.lab.account(account)?;
        let tax = self.w.t0;
        let session = self.w.lab.fresh.session()?;
        let (ledger, actor) = session.parts();
        code_statement_line(
            ledger,
            &LineCoding {
                line,
                account_id,
                tax_code_id: Some(tax),
                contact_id: Some(contact),
                narrative: description.to_owned(),
                tracking: Vec::new(),
            },
            &ProvenanceFacts::authored(actor, at),
            actor,
            &IdempotencyKey::new(format!("s37-hand-{}", self.keys))
                .map_err(|error| format!("a key: {error}"))?,
            at,
            CurrentDate(date_of("2030-12-31")?),
            &ManualTaxDeterminer,
        )
        .map_err(|error| format!("codes by hand: {}", error.code()))?;
        Ok(())
    }

    /// A posted bank spend of `amount` on `on`: a ledger posting on the bank account that no
    /// statement line is matched to yet.
    fn bank_spend(&mut self, on: &str, amount: &str) -> Result<(), String> {
        let at = self.tick()?;
        self.keys += 1;
        let counter = self.w.lab.account("5000")?;
        let bank = self.w.lab.account("1000")?;
        let tax = self.w.t0;
        let key = IdempotencyKey::new(format!("s37-spend-{}", self.keys))
            .map_err(|error| format!("a key: {error}"))?;
        let on = date_of(on)?;
        let session = self.w.lab.fresh.session()?;
        let (ledger, actor) = session.parts();
        let draft = save_draft(
            ledger,
            &DocumentDraftInput {
                supplier_reference: None,
                draft_id: None,
                document_type: DocumentType::BankSpend,
                contact_id: None,
                bank_account: Some(bank),
                to_bank_account: None,
                dates: DocumentDates::on(on),
                price_mode: PriceMode::Inclusive,
                narrative: String::new(),
                lines: vec![DraftLine {
                    reference_date_override: None,
                    original_line: None,
                    tracking: Vec::new(),
                    account_id: counter,
                    description: String::new(),
                    amount: aurion_money::MoneyText {
                        text: amount.to_owned(),
                        currency: "GBP".to_owned(),
                    },
                    tax_code_id: Some(tax),
                    quantity: None,
                }],
            },
            actor,
        )
        .map_err(|error| format!("saves the spend: {}", error.code()))?;
        post(
            ledger,
            draft,
            &ProvenanceFacts::authored(actor, at),
            actor,
            &key,
            at,
            CurrentDate(date_of("2030-12-31")?),
            &ManualTaxDeterminer,
        )
        .map_err(|error| format!("posts the spend: {}", error.code()))?;
        Ok(())
    }

    /// A new bank line and a rule proposal for it.
    fn proposal(
        &mut self,
        on: &str,
        amount: &str,
        description: &str,
        contact: Option<ContactId>,
    ) -> Result<(StatementLineId, ProposalId), String> {
        let line = self.w.line(on, amount, description)?;
        let mut payload: ProposalPayload = self.w.payload("5000", description)?;
        payload.contact_id = contact;
        let id = propose(&mut self.w, Proposer::Rule, line, payload)?;
        Ok((line, id))
    }

    /// The clock the commands read, after everything the kernel functions wrote.
    fn commands_now(&mut self) -> Result<(), String> {
        self.w.lab.at("2030-03-06T12:00:00Z")
    }

    fn queue(&mut self) -> Result<ProposalQueue, String> {
        self.w.lab.send(CommandName::ListQueue, &ListQueueArgs {})
    }

    /// The failed conditions of a pending proposal, as the queue shows them.
    fn failed(&mut self, id: ProposalId) -> Result<Vec<String>, String> {
        let queue = self.queue()?;
        let shown = queue
            .proposals
            .into_iter()
            .find(|view| view.proposal_id == id.to_string())
            .ok_or_else(|| format!("proposal {id} is not in the queue"))?;
        let guardrail = shown.guardrail.ok_or("a rule proposal shows its guardrail")?;
        Ok(guardrail
            .failed
            .iter()
            .map(|condition| {
                serde_json::to_value(condition)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default()
            })
            .collect())
    }

    fn batch(&mut self, ids: &[ProposalId]) -> Result<Result<BatchApprovedView, String>, String> {
        let digest = {
            let queue = self.queue()?;
            // The digest of exactly these ids, as `batch_approve` computes it.
            let _ = queue;
            aurion_l5_review::signoff::digest_of_ids(ids)
        };
        match self.w.lab.fresh.dispatch::<_, BatchApprovedView>(
            CommandName::BatchApprove,
            &BatchApproveArgs {
                proposal_ids: ids.iter().map(ToString::to_string).collect(),
                digest,
            },
        ) {
            Ok(done) => Ok(Ok(done)),
            Err(error) => Ok(Err(format!("{} {error}", error.code()))),
        }
    }
}

fn colour_name(colour: Colour) -> &'static str {
    match colour {
        Colour::Purple => "purple",
        Colour::Amber => "amber",
        Colour::Green => "green",
        Colour::Blue => "blue",
    }
}

/// One fault of the guardrail, the condition it breaks and what follows.
struct Fault {
    name: &'static str,
    condition: &'static str,
}

const FAULTS: [Fault; 6] = [
    Fault {
        name: "one prior approval",
        condition: "rule_history",
    },
    Fault {
        name: "a later approval to another account",
        condition: "rule_history",
    },
    Fault {
        name: "a new contact",
        condition: "known_contact",
    },
    Fault {
        name: "the contact changed after the last approval",
        condition: "tax_treatment",
    },
    Fault {
        name: "an amount outside the band",
        condition: "amount",
    },
    Fault {
        name: "a duplicate",
        condition: "no_duplicate",
    },
];

/// Builds the vault of one case: the base (two approvals, a new rent line proposed from the rule)
/// with `fault` applied. Returns the rig and the proposal under test, and a clear companion.
fn case(fault: Option<usize>) -> Result<(Rig, ProposalId, ProposalId), String> {
    let approvals = if fault == Some(0) { 1 } else { 2 };
    let mut rig = rig(approvals)?;
    if fault == Some(1) {
        rig.human_coding("2030-02-20", "-450.00", "RENT", "4000", rig.contact)?;
    }
    let mut contact = Some(rig.contact);
    let mut amount = "-455.00";
    let mut on = "2030-03-05";
    if fault == Some(2) {
        contact = Some(rig.contact("New landlord", None)?);
    }
    if fault == Some(3) {
        rig.contact("Landlord Ltd", Some(rig.contact))?;
    }
    if fault == Some(4) {
        amount = "-900.00";
    }
    if fault == Some(5) {
        on = "2030-02-05";
        amount = "-450.00";
    }
    let description = if fault == Some(5) { "Rent" } else { "RENT" };
    let (_, under_test) = rig.proposal(on, amount, description, contact)?;
    // A clear companion for the batch cases: the same rule, another date and size, base contact.
    let (_, companion) = rig.proposal("2030-03-09", "-460.00", "rent", Some(rig.contact))?;
    Ok((rig, under_test, companion))
}

/// The conditions a case breaks, the colour an unchanged approval gives, and what a batch holding
/// the proposal with the clear companion does.
fn run_case(fault: Option<usize>) -> Result<(Vec<String>, String, String), String> {
    let (mut rig, under_test, companion) = case(fault)?;
    rig.commands_now()?;
    let failed = rig.failed(under_test)?;
    // The batch holds the proposal under test and the clear companion.
    let before = (
        documents(&mut rig.w)?.len(),
        audit_count(&rig.w, "PROPOSAL_DECIDED")?,
        audit_count(&rig.w, "BATCH_APPROVED")?,
    );
    let batch = rig.batch(&[under_test, companion])?;
    let batch_text = match &batch {
        Ok(_) => "released".to_owned(),
        Err(refusal) => refusal
            .split_whitespace()
            .next()
            .unwrap_or("refused")
            .to_owned(),
    };
    if fault.is_some() {
        let after = (
            documents(&mut rig.w)?.len(),
            audit_count(&rig.w, "PROPOSAL_DECIDED")?,
            audit_count(&rig.w, "BATCH_APPROVED")?,
        );
        ensure!(before == after, "a refused batch wrote rows: {before:?} then {after:?}");
    }
    // Then the proposal under test alone, approved unchanged, when the batch released nothing.
    let colour = if batch.is_ok() {
        "released in the batch".to_owned()
    } else {
        let done: ApprovedView = rig.w.lab.send(
            CommandName::Approve,
            &ApproveArgs {
                proposal_id: under_test.to_string(),
                edit: None,
            },
        )?;
        colour_name(done.colour).to_owned()
    };
    Ok((failed, colour, batch_text))
}

/// INV-R04 blue_needs_rule_history_and_clear_guardrail.
fn inv_r04(_slice: Slice) -> Result<(), String> {
    let (failed, colour, batch) = run_case(None)?;
    ensure!(failed.is_empty(), "the base case fails {failed:?}");
    ensure!(
        batch == "released",
        "the base case batch was {batch}, not released"
    );
    let _ = colour;
    for (index, fault) in FAULTS.iter().enumerate() {
        let (failed, colour, batch) = run_case(Some(index))?;
        ensure!(
            failed.iter().any(|name| name == fault.condition),
            "{}: the conditions failed are {failed:?}, not {}",
            fault.name,
            fault.condition
        );
        ensure!(colour == "green", "{}: the colour is {colour}, not green", fault.name);
        ensure!(batch == "UnitRefused", "{}: the batch was {batch}", fault.name);
    }
    Ok(())
}

/// The scenario of `s37-blue-guardrail`.
pub(crate) fn blue_guardrail() -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s37-blue-guardrail"));
    out.insert("note".to_owned(), json!("The rent rule: two human approvals of the contact Landlord, each 450.00 to account 5000, then a new RENT line of 455.00 proposed from the rule. The base case is Blue and its batch is released. Each fault breaks one condition of the guardrail: the approved document is Green, not Blue, and a batch holding it with a clear companion is refused whole."));
    let (failed, _, batch) = run_case(None)?;
    out.insert("base_failed".to_owned(), json!(failed));
    out.insert("base_batch".to_owned(), json!(batch));
    // The base case alone approved unchanged is Blue.
    let (mut rig, under_test, _) = case(None)?;
    rig.commands_now()?;
    let done: ApprovedView = rig.w.lab.send(
        CommandName::Approve,
        &ApproveArgs {
            proposal_id: under_test.to_string(),
            edit: None,
        },
    )?;
    out.insert("base_colour".to_owned(), json!(colour_name(done.colour)));
    let mut cases = serde_json::Map::new();
    for (index, fault) in FAULTS.iter().enumerate() {
        let (failed, colour, batch) = run_case(Some(index))?;
        cases.insert(
            fault.name.to_owned(),
            json!({"failed": failed, "colour": colour, "batch": batch}),
        );
    }
    out.insert("faults".to_owned(), Value::Object(cases));
    // A period locked over the date.
    let (mut rig, under_test, _) = case(None)?;
    rig.commands_now()?;
    let _: Value = rig.w.lab.send(
        CommandName::SetLockDate,
        &SetLockDateArgs {
            date: date_of("2030-03-31")?,
            reason: None,
            passphrase: None,
        },
    )?;
    let state = crate::s36_checks::state_of(&mut rig.w, under_test)?;
    out.insert("locked_period".to_owned(), json!(format!("{state:?}")));
    Ok(Value::Object(out))
}

/// The scenario of `s37-narrative-key`.
pub(crate) fn narrative_keys() -> Result<Value, String> {
    let same = [
        "Rent March 12",
        "RENT  march 34",
        "rent, march 56!",
        " Rent\tMarch  79",
    ];
    let keys: Vec<String> = same.iter().map(|text| narrative_key(text)).collect();
    let distinct: std::collections::BTreeSet<&String> = keys.iter().collect();
    let long = narrative_key(&"A VERY LONG DESCRIPTION OF A CARD PAYMENT TO A SHOP ".repeat(3));
    Ok(json!({
        "script": "s37-narrative-key",
        "note": "Descriptions that differ only in case, digits, punctuation or spacing share one key; the key is at most 40 characters.",
        "keys": keys,
        "distinct": distinct.len(),
        "mixed_example": narrative_key("Rent 2030-03 / Flat 4B!"),
        "long_key": long,
        "long_key_length": long.chars().count(),
    }))
}

/// The scenario of `s37-batch-approve-reverse`.
pub(crate) fn batch_approve_reverse() -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s37-batch-approve-reverse"));
    out.insert("note".to_owned(), json!("The rent rule stands on two human approvals of 450.00. Two new rent lines (455.00 and 460.00) are Blue and a third (900.00) is not. The set of all three is refused whole; the set of the two releases them in one batch; reversing the batch takes the books back."));
    let mut rig = rig(2)?;
    let (_, first) = rig.proposal("2030-03-05", "-455.00", "RENT", Some(rig.contact))?;
    let (_, second) = rig.proposal("2030-03-06", "-460.00", "Rent", Some(rig.contact))?;
    let (_, loose) = rig.proposal("2030-03-07", "-900.00", "rent", Some(rig.contact))?;
    rig.commands_now()?;
    let queue = rig.queue()?;
    out.insert("blue_set".to_owned(), json!(queue.blue_set.proposal_ids.len()));
    let balances = |rig: &Rig| -> Result<Value, String> {
        let raw = rig.w.lab.fresh.raw()?;
        let mut statement = raw
            .prepare(
                "SELECT v.code, COALESCE(SUM(p.amount_minor), 0) FROM l1_account_version v \
                 LEFT JOIN l1_posting p ON p.account_id = v.account_id \
                 WHERE v.code IN ('1000', '5000') GROUP BY v.code ORDER BY v.code",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        Ok(json!(rows.into_iter().collect::<std::collections::BTreeMap<_, _>>()))
    };
    let before = balances(&rig)?;
    let counts = |rig: &Rig| -> Result<Value, String> {
        Ok(json!({
            "documents": documents_count(rig)?,
            "decided": audit_count(&rig.w, "PROPOSAL_DECIDED")?,
            "posted": audit_count(&rig.w, "DOCUMENT_POSTED")?,
            "batch_approved": audit_count(&rig.w, "BATCH_APPROVED")?,
        }))
    };
    let start = counts(&rig)?;
    let refused = rig.batch(&[first, second, loose])?;
    out.insert(
        "whole_set_refused".to_owned(),
        json!(refused.err().map(|text| text.split_whitespace().next().unwrap_or("").to_owned())),
    );
    out.insert("rows_unchanged_after_refusal".to_owned(), json!(counts(&rig)? == start));
    let done = rig.batch(&[first, second])?.map_err(|error| format!("the batch: {error}"))?;
    out.insert("members".to_owned(), json!(done.members.len()));
    out.insert(
        "member_colours".to_owned(),
        json!(done.members.iter().map(|member| colour_name(member.colour)).collect::<Vec<_>>()),
    );
    let after = counts(&rig)?;
    out.insert(
        "rows_added".to_owned(),
        json!({
            "decided": after["decided"].as_i64().unwrap_or(0) - start["decided"].as_i64().unwrap_or(0),
            "posted": after["posted"].as_i64().unwrap_or(0) - start["posted"].as_i64().unwrap_or(0),
            "batch_approved": after["batch_approved"].as_i64().unwrap_or(0) - start["batch_approved"].as_i64().unwrap_or(0),
        }),
    );
    let released = documents(&mut rig.w)?
        .iter()
        .filter(|view| view.provenance.group_ref.as_deref() == Some(format!("batch:{}", done.batch_id).as_str()))
        .count();
    out.insert("documents_in_the_batch".to_owned(), json!(released));
    out.insert("balances_moved".to_owned(), json!(balances(&rig)? != before));
    let reversed: BatchReversedView = rig.w.lab.send(
        CommandName::ReverseBatch,
        &ReverseBatchArgs {
            batch_id: done.batch_id.clone(),
        },
    )?;
    out.insert("reversals".to_owned(), json!(reversed.reversal_ids.len()));
    out.insert("balances_restored".to_owned(), json!(balances(&rig)? == before));
    out.insert("batch_reversed_rows".to_owned(), json!(audit_count(&rig.w, "BATCH_REVERSED")?));
    out.insert("trial_balance_sum".to_owned(), json!(crate::s36_checks::trial_balance_sum(&rig.w)?));
    let again = rig.w.lab.refused(
        CommandName::ReverseBatch,
        &ReverseBatchArgs {
            batch_id: done.batch_id,
        },
    )?;
    out.insert("second_reversal".to_owned(), json!(again));
    Ok(Value::Object(out))
}

/// The scenario of `s37-match-proposal`.
pub(crate) fn match_proposal() -> Result<Value, String> {
    use aurion_l5_review::matcher::{
        ApproveMatchArgs, ListMatchProposalsArgs, MatchApprovedView, MatchProposalList,
        MatchesProposedView, ProposeFromMatchesArgs,
    };
    let mut rig = rig(0)?;
    // Three bank spends: one of 10.00, two of 20.00 a day apart.
    rig.bank_spend("2030-03-04", "10.00")?;
    rig.bank_spend("2030-03-04", "20.00")?;
    rig.bank_spend("2030-03-05", "20.00")?;
    let single = rig.w.line("2030-03-05", "-10.00", "STATIONERY")?;
    let twice = rig.w.line("2030-03-05", "-20.00", "TWO CANDIDATES")?;
    let none = rig.w.line("2030-03-05", "-77.00", "NO POSTING")?;
    rig.commands_now()?;
    let documents_before = documents_count(&rig)?;
    let matches = |rig: &Rig| rig.w.lab.count("SELECT COUNT(*) FROM l2_match");
    let matches_before = matches(&rig)?;
    let made: MatchesProposedView = rig.w.lab.send(
        CommandName::ProposeFromMatches,
        &ProposeFromMatchesArgs {
            line_ids: [single, twice, none].iter().map(ToString::to_string).collect(),
        },
    )?;
    let pending: MatchProposalList = rig.w.lab.send(
        CommandName::ListMatchProposals,
        &ListMatchProposalsArgs {
            state: Some("pending".to_owned()),
        },
    )?;
    let shown = pending.proposals.first().ok_or("one pending proposal")?;
    let proposed_for_the_single_line = shown.line_id == single.to_string();
    let criteria = shown.criteria.clone();
    let id = shown.match_proposal_id.clone();
    let match_made_before = audit_count(&rig.w, "MATCH_MADE")?;
    let decided_before = audit_count(&rig.w, "PROPOSAL_DECIDED")?;
    let approved: MatchApprovedView = rig.w.lab.send(
        CommandName::ApproveMatch,
        &ApproveMatchArgs {
            match_proposal_id: id.clone(),
        },
    )?;
    let after: MatchProposalList = rig.w.lab.send(
        CommandName::ListMatchProposals,
        &ListMatchProposalsArgs { state: None },
    )?;
    let again = rig.w.lab.refused(
        CommandName::ApproveMatch,
        &ApproveMatchArgs {
            match_proposal_id: id,
        },
    )?;
    Ok(json!({
        "script": "s37-match-proposal",
        "note": "Three bank spends stand in the ledger: 10.00 once and 20.00 twice. A line of 10.00 has one candidate and gets a match proposal; a line of 20.00 has two candidates and a line of 77.00 has none, and neither gets one. Approving the proposal confirms the match and writes MATCH_MADE beside PROPOSAL_DECIDED; no document is posted; approving it a second time is refused.",
        "proposed": made.proposals.len(),
        "skipped": made.skipped,
        "pending": pending.proposals.len(),
        "proposed_for_the_single_line": proposed_for_the_single_line,
        "criteria": criteria,
        "match_made_before": match_made_before,
        "match_made_after": audit_count(&rig.w, "MATCH_MADE")?,
        "decided_added": audit_count(&rig.w, "PROPOSAL_DECIDED")? - decided_before,
        "matches_before": matches_before,
        "matches_after": matches(&rig)?,
        "match_id_given": !approved.match_id.is_empty(),
        "state_after": after.proposals.first().map(|view| view.state.clone()),
        "documents_unchanged": documents_count(&rig)? == documents_before,
        "second_approval": again,
    }))
}

fn documents_count(rig: &Rig) -> Result<i64, String> {
    rig.w.lab.count("SELECT COUNT(*) FROM l1_document")
}

/// The scenario of `s37-index-rebuild`.
pub(crate) fn index_rebuild() -> Result<Value, String> {
    let mut rig = rig(3)?;
    // A second rule on one approval only.
    rig.human_coding("2030-03-10", "-30.00", "PARKING", "5000", rig.contact)?;
    let lines = [
        rig.w.line("2030-03-20", "-452.00", "rent")?,
        rig.w.line("2030-03-21", "-31.00", "Parking")?,
        rig.w.line("2030-03-22", "-12.00", "UNKNOWN SHOP")?,
    ];
    rig.commands_now()?;
    let digest_before = {
        let session = rig.w.lab.fresh.session()?;
        aurion_l1_ledger::fixtures::ledger_digest(session.connection())
            .map_err(|error| format!("digest: {error}"))?
    };
    let stats: aurion_l5_review::matcher::RuleIndexStats = rig.w.lab.send(
        CommandName::RebuildRuleIndex,
        &aurion_l5_review::proposal::RebuildRuleIndexArgs {},
    )?;
    let proposals = |rig: &mut Rig| -> Result<Value, String> {
        let made: aurion_l5_review::proposal::ProposedView = rig.w.lab.send(
            CommandName::ProposeFromRules,
            &aurion_l5_review::proposal::ProposeFromRulesArgs {
                line_ids: lines.iter().map(ToString::to_string).collect(),
            },
        )?;
        let queue = rig.queue()?;
        Ok(json!({
            "made": made.proposals.len(),
            "skipped": made.skipped,
            "accounts": queue.proposals.len(),
            "rule_ids": queue.proposals.iter().filter_map(|view| view.payload.rule_id.clone()).map(|id| id.split(':').skip(2).collect::<Vec<_>>().join(":")).collect::<Vec<_>>(),
        }))
    };
    let first = proposals(&mut rig)?;
    let digest_after = {
        let session = rig.w.lab.fresh.session()?;
        aurion_l1_ledger::fixtures::ledger_digest(session.connection())
            .map_err(|error| format!("digest: {error}"))?
    };
    let direct = {
        let session = rig.w.lab.fresh.session()?;
        rebuild_rule_index(session.connection()).map_err(|error| error.code())?
    };
    let twice = {
        let session = rig.w.lab.fresh.session()?;
        rule_index(session.connection()).map_err(|error| error.code())? == rule_index(session.connection()).map_err(|error| error.code())?
    };
    Ok(json!({
        "script": "s37-index-rebuild",
        "note": "Three human approvals of RENT and one of PARKING make two rules. The index is derived from the approvals on every call and never stored, so a rebuild writes nothing: rebuilding gives the same rules, proposing from them twice gives the same proposals, and the ledger digest does not move.",
        "rules": stats.rules,
        "rules_with_history": stats.rules_with_history,
        "approvals": stats.approvals,
        "rebuild_equals_stats": direct.rules == stats.rules && direct.approvals == stats.approvals,
        "index_is_a_function_of_the_ledger": twice,
        "proposed": first,
        "ledger_unchanged_by_rebuild": digest_before == digest_after,
    }))
}

/// A demonstration vault for the application (development only): the rent rule stands on two
/// human approvals; two rent lines are proposed from it and are Blue-ready; a third, far
/// outside the usual amount, is not; a model proposes a fourth. Written to `destination`, which
/// must not exist; it opens with the passphrase of the S36 demo.
///
/// # Errors
/// A text saying what failed.
pub fn write_demo_vault(destination: &std::path::Path) -> Result<(), String> {
    ensure!(!destination.exists(), "{} exists already", destination.display());
    let mut rig = rig(2)?;
    let contact = Some(rig.contact);
    rig.proposal("2030-03-05", "-455.00", "RENT MARCH", contact)?;
    rig.proposal("2030-03-06", "-460.00", "Rent march", contact)?;
    rig.proposal("2030-03-07", "-900.00", "rent MARCH", contact)?;
    let line = rig.w.line("2030-03-08", "-18.50", "COURIER")?;
    let payload = rig.w.payload("5000", "Courier")?;
    propose(&mut rig.w, Proposer::Model, line, payload)?;
    let _: aurion_l4_practice::commands::vault::CloseReportView = rig.w.lab.send(
        CommandName::CloseVault,
        &aurion_l4_practice::commands::vault::CloseVaultArgs {},
    )?;
    crate::s36_checks::copy_folder(&rig.w.lab.fresh.vault_path(), destination)
}
