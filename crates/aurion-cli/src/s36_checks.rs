//! The checks of S36: INV-R01, R02, R03, R05 and R06, the "From S36" parts of INV-L13, C12 and
//! A05, and the scenario of `aurion-cli script s36-queue-colours`. Every command goes through
//! `l4.commands.dispatch`; a proposal is made by the development-only fixture
//! [`propose`], which stands for `proposer:rule` or `proposer:model` (no command makes one).

use aurion_l1_ledger::posting::{Decision, DocumentFilter, DocumentView, Origin, list_documents};
use aurion_l2_subledger::documents::{
    LineCoding, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, list_tax_codes,
    save_tax_code,
};
use aurion_l2_subledger::ids::{StatementLineId, TaxCodeId};
use aurion_l2_subledger::matching::{
    self, MatchState, StatementLineBatch, StatementLineFilter, StatementLineInput,
    store_statement_lines,
};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{CodeStatementLineArgs, SetLockDateArgs};
use aurion_l5_review::proposal::{
    ApproveArgs, ApprovedView, Colour, ListQueueArgs, NewProposal, ProposalId, ProposalPayload,
    ProposalQueue, ProposalState, ProposalView, Proposer, RejectArgs, RejectedView, colour_of,
    create_proposal,
};
use aurion_money::MoneyText;
use serde_json::{Value, json};

use crate::harness::{Binding, Slice};
use crate::period_checks::Lab;

/// The bindings of the rows first due at S36.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-R01",
        check: inv_r01,
    },
    Binding {
        id: "INV-R02",
        check: inv_r02,
    },
    Binding {
        id: "INV-R03",
        check: inv_r03,
    },
    Binding {
        id: "INV-R05",
        check: inv_r05,
    },
    Binding {
        id: "INV-R06",
        check: inv_r06,
    },
];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

fn money(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: crate::test_data::CURRENCY.to_owned(),
    }
}

pub(crate) fn date_of(text: &str) -> Result<aurion_l1_ledger::Date, String> {
    text.parse().map_err(|error| format!("{text} is not a date: {error}"))
}

fn key(text: &str) -> Result<aurion_l1_ledger::posting::IdempotencyKey, String> {
    aurion_l1_ledger::posting::IdempotencyKey::new(text).map_err(|error| format!("{text}: {error}"))
}

/// A vault with the chart CH, a zero-rate tax code T0 and the Owner signed in, on 2030-03-05.
pub(crate) struct World {
    pub(crate) lab: Lab,
    pub(crate) t0: TaxCodeId,
}

pub(crate) fn world() -> Result<World, String> {
    let mut lab = Lab::new(None)?;
    lab.at("2030-03-05T09:00:00Z")?;
    let tax = lab.account("2200")?;
    let utc = "2030-03-05T09:00:00Z"
        .parse()
        .map_err(|error| format!("a time: {error}"))?;
    let session = lab.fresh.session()?;
    let (ledger, actor) = session.parts();
    save_tax_code(
        ledger,
        &TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: "T0".to_owned(),
            rate: "0.00".to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: RoundingLevel::Line,
            state: TaxCodeState::Active,
        },
        actor,
        utc,
    )
    .map_err(|error| format!("saves T0: {error}"))?;
    let t0 = list_tax_codes(session.connection())
        .map_err(|error| format!("lists tax codes: {error}"))?
        .last()
        .ok_or("no tax code")?
        .tax_code_id;
    Ok(World { lab, t0 })
}

impl World {
    /// A statement line on the bank account 1000.
    pub(crate) fn line(&mut self, on: &str, amount: &str, description: &str) -> Result<StatementLineId, String> {
        let bank = self.lab.account("1000")?;
        let utc = "2030-03-05T09:00:00Z"
            .parse()
            .map_err(|error| format!("a time: {error}"))?;
        let session = self.lab.fresh.session()?;
        let (ledger, actor) = session.parts();
        store_statement_lines(
            ledger,
            &StatementLineBatch {
                bank_account: bank,
                source: format!("s36-{on}-{description}"),
                lines: vec![StatementLineInput {
                    date: date_of(on)?,
                    amount: money(amount),
                    description: description.to_owned(),
                    reference: None,
                }],
            },
            actor,
            utc,
        )
        .map_err(|error| format!("stores the line: {error}"))?;
        matching::list_statement_lines(
            session.connection(),
            &StatementLineFilter {
                bank_account: bank,
                state: MatchState::All,
            },
        )
        .map_err(|error| format!("lists the lines: {error}"))?
        .into_iter()
        .filter(|view| view.description == description)
        .max_by_key(|view| view.line_id.raw())
        .map(|view| view.line_id)
        .ok_or_else(|| format!("line {description} is not stored"))
    }

    pub(crate) fn payload(&mut self, code: &str, narrative: &str) -> Result<ProposalPayload, String> {
        Ok(ProposalPayload {
            account_id: self.lab.account(code)?,
            tax_code_id: Some(self.t0),
            contact_id: None,
            narrative: narrative.to_owned(),
            tracking: Vec::new(),
            rule_id: None,
        })
    }
}

/// The development-only fixture of S36: a proposal made as `proposer:rule` or `proposer:model`.
pub(crate) fn propose(
    world: &mut World,
    proposer: Proposer,
    line: StatementLineId,
    payload: ProposalPayload,
) -> Result<ProposalId, String> {
    let utc = "2030-03-05T09:00:00Z"
        .parse()
        .map_err(|error| format!("a time: {error}"))?;
    let session = world.lab.fresh.session()?;
    let (ledger, actor) = session.parts();
    create_proposal(
        ledger,
        actor,
        &NewProposal {
            proposer,
            line,
            payload,
            pin_set_id: None,
        },
        utc,
    )
    .map_err(|error| format!("proposes: {}", error.code()))
}

pub(crate) fn documents(world: &mut World) -> Result<Vec<DocumentView>, String> {
    let session = world.lab.fresh.session()?;
    let book = session.book_id();
    list_documents(
        session.connection(),
        &DocumentFilter {
            book_id: book,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )
    .map_err(|error| format!("lists documents: {error}"))
}

pub(crate) fn approve(world: &mut World, id: ProposalId, edit: Option<ProposalPayload>) -> Result<ApprovedView, String> {
    world.lab.send(
        CommandName::Approve,
        &ApproveArgs {
            proposal_id: id.to_string(),
            edit,
        },
    )
}

pub(crate) fn audit_count(world: &World, action: &str) -> Result<i64, String> {
    Ok(world
        .lab
        .audit_actions()?
        .iter()
        .filter(|(_, name)| name == action)
        .count() as i64)
}

pub(crate) fn state_of(world: &mut World, id: ProposalId) -> Result<ProposalState, String> {
    let view: ProposalView = world.lab.send(
        CommandName::ViewProposal,
        &aurion_l5_review::proposal::ViewProposalArgs {
            proposal_id: id.to_string(),
        },
    )?;
    Ok(view.state)
}

/// One journal authored by hand on 2030-03-02, and the clock back on 2030-03-05.
fn hand_journal(world: &mut World) -> Result<(), String> {
    world
        .lab
        .journal("2030-03-02", "6000", "1010", "10.00", false)?
        .map_err(|code| format!("the hand journal: {code}"))?;
    world.lab.at("2030-03-05T09:00:00Z")
}

pub(crate) fn trial_balance_sum(world: &World) -> Result<i64, String> {
    world
        .lab
        .count("SELECT COALESCE(SUM(amount_minor), 0) FROM l1_posting")
}

/// INV-R01 approval_writes_provenance.
fn inv_r01(_slice: Slice) -> Result<(), String> {
    let mut w = world()?;
    let line = w.line("2030-03-05", "-450.00", "RENT MARCH")?;
    let payload = w.payload("6000", "Rent March")?;
    let p1 = propose(&mut w, Proposer::Rule, line, payload)?;
    ensure!(documents(&mut w)?.is_empty(), "a document exists before approval");
    let before = trial_balance_sum(&w)?;
    let done = approve(&mut w, p1, None)?;
    ensure!(done.colour == Colour::Green, "colour {:?}", done.colour);
    ensure!(done.state == ProposalState::Approved, "state {:?}", done.state);
    let docs = documents(&mut w)?;
    ensure!(docs.len() == 1, "{} documents after approval", docs.len());
    let facts = &docs[0].provenance;
    ensure!(facts.origin == Origin::Rule, "origin {:?}", facts.origin);
    ensure!(facts.decision == Decision::AcceptedUnchanged, "decision {:?}", facts.decision);
    ensure!(
        facts.source_ref.as_deref() == Some(format!("proposal:{p1}").as_str()),
        "source_ref {:?}",
        facts.source_ref
    );
    ensure!(facts.guardrails_clear == Some(false), "guardrails_clear {:?}", facts.guardrails_clear);
    ensure!(colour_of(facts) == Colour::Green, "colour_of is not Green");
    ensure!(state_of(&mut w, p1)? == ProposalState::Approved, "P1 is not Approved");
    ensure!(audit_count(&w, "PROPOSAL_DECIDED")? == 1, "PROPOSAL_DECIDED rows");
    ensure!(audit_count(&w, "DOCUMENT_POSTED")? == 1, "DOCUMENT_POSTED rows");
    ensure!(trial_balance_sum(&w)? == before, "postings do not sum to zero");
    // A hand-authored document: origin human, authored, no source, no guardrail result, Purple.
    hand_journal(&mut w)?;
    let docs = documents(&mut w)?;
    let hand = docs
        .iter()
        .find(|view| view.provenance.origin == Origin::Human)
        .ok_or("no hand-authored document")?;
    ensure!(
        hand.provenance.decision == Decision::Authored
            && hand.provenance.source_ref.is_none()
            && hand.provenance.guardrails_clear.is_none(),
        "the hand-authored facts are {:?}",
        hand.provenance
    );
    ensure!(colour_of(&hand.provenance) == Colour::Purple, "a hand-authored document is not Purple");
    // No column stores a colour.
    ensure!(
        w.lab.count("SELECT COUNT(*) FROM pragma_table_info('l1_document') WHERE name LIKE '%colo%'")? == 0,
        "l1_document has a colour column"
    );
    Ok(())
}

/// INV-R02 edit_writes_learning_record_not_posting.
fn inv_r02(_slice: Slice) -> Result<(), String> {
    let mut w = world()?;
    let line = w.line("2030-03-05", "-120.00", "STATIONERY")?;
    let payload = w.payload("6000", "Stationery")?;
    let p2 = propose(&mut w, Proposer::Model, line, payload)?;
    let edit = w.payload("5000", "Stationery")?;
    let done = approve(&mut w, p2, Some(edit))?;
    ensure!(done.colour == Colour::Amber, "colour {:?}", done.colour);
    ensure!(done.state == ProposalState::ApprovedEdited, "state {:?}", done.state);
    let docs = documents(&mut w)?;
    ensure!(docs.len() == 1, "{} documents", docs.len());
    let facts = &docs[0].provenance;
    ensure!(
        facts.origin == Origin::Model
            && facts.decision == Decision::AcceptedEdited
            && facts.guardrails_clear.is_none(),
        "the facts are {facts:?}"
    );
    ensure!(w.lab.count("SELECT COUNT(*) FROM l5_learning_record")? == 1, "learning records");
    ensure!(
        w.lab.count("SELECT COUNT(*) FROM pragma_table_info('l5_learning_record') WHERE name LIKE '%amount%'")? == 0,
        "the learning record has an amount column"
    );
    // Dr 5000 12000, Cr 1000 12000 (minor units), nothing else.
    ensure!(
        w.lab.count(
            "SELECT COUNT(*) FROM l1_posting WHERE amount_minor = 12000 AND account_id = (SELECT account_id FROM l1_account_version WHERE code = '5000')"
        )? == 1,
        "no debit of 12000 on 5000"
    );
    ensure!(
        w.lab.count(
            "SELECT COUNT(*) FROM l1_posting WHERE amount_minor = -12000 AND account_id = (SELECT account_id FROM l1_account_version WHERE code = '1000')"
        )? == 1,
        "no credit of 12000 on 1000"
    );
    ensure!(trial_balance_sum(&w)? == 0, "the books do not balance");
    Ok(())
}

/// INV-R03 proposal_has_no_amount_or_confidence_field.
fn inv_r03(_slice: Slice) -> Result<(), String> {
    let mut w = world()?;
    let payload = w.payload("6000", "x")?;
    let value = serde_json::to_value(&payload).map_err(|error| format!("serialises: {error}"))?;
    let mut names = Vec::new();
    collect_names(&value, &mut names);
    for name in &names {
        for word in ["amount", "confidence", "score", "probability"] {
            ensure!(!name.contains(word), "the field {name} contains {word}");
        }
    }
    let account = payload.account_id.to_string();
    for extra in ["amount_minor", "confidence", "score", "probability", "reference_date"] {
        let text = format!(r#"{{"account_id":"{account}","{extra}":"1"}}"#);
        let refused = ProposalPayload::from_json(&text)
            .err()
            .map(|error| error.code());
        ensure!(
            refused.as_deref() == Some("ForbiddenField"),
            "{extra}: {refused:?}"
        );
    }
    ensure!(w.lab.count("SELECT COUNT(*) FROM l5_proposal")? == 0, "a refused payload made a proposal");
    Ok(())
}

fn collect_names(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (name, inner) in map {
                names.push(name.clone());
                collect_names(inner, names);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_names(item, names)),
        _ => {}
    }
}

/// INV-R05 gold_has_no_writer.
fn inv_r05(_slice: Slice) -> Result<(), String> {
    use aurion_l1_ledger::posting::ProvenanceFacts;
    let user = {
        let mut w = world()?;
        w.lab.fresh.session()?.user_id()
    };
    let at = "2030-03-05T09:00:00Z".parse().map_err(|error| format!("a time: {error}"))?;
    for origin in [Origin::Human, Origin::Rule, Origin::Model] {
        for decision in [Decision::Authored, Decision::AcceptedUnchanged, Decision::AcceptedEdited] {
            for clear in [None, Some(false), Some(true)] {
                for batch in [None, Some("batch:1".to_owned())] {
                    let facts = ProvenanceFacts {
                        origin,
                        source_ref: Some("proposal:1".to_owned()),
                        decision,
                        approved_by: user,
                        approved_at: at,
                        group_ref: batch,
                        guardrails_clear: clear,
                    };
                    let colour = colour_of(&facts);
                    ensure!(
                        matches!(colour, Colour::Purple | Colour::Amber | Colour::Green | Colour::Blue),
                        "{facts:?} gave {colour:?}"
                    );
                }
            }
        }
    }
    // The type has no Gold, and the workspace source names none as a constructor.
    let names = ["Gold", "Colour::Gold"];
    let source = include_str!("../../aurion-l5-review/src/proposal.rs");
    for name in names {
        ensure!(
            !source.contains(&format!("Colour::{name}")) && !source.contains(&format!("    {name},")),
            "proposal.rs names {name} as a colour"
        );
    }
    ensure!(
        w_has_no_colour_column()?,
        "a table has a colour column"
    );
    Ok(())
}

fn w_has_no_colour_column() -> Result<bool, String> {
    let w = world()?;
    Ok(w.lab.count(
        "SELECT COUNT(*) FROM sqlite_master m, pragma_table_info(m.name) p WHERE m.type = 'table' AND p.name LIKE '%colo%'",
    )? == 0)
}

/// INV-R06 proposer_cannot_post.
fn inv_r06(_slice: Slice) -> Result<(), String> {
    r06()
}

fn r06() -> Result<(), String> {
    use aurion_l4_practice::permissions::proposer_may;
    let mut w = world()?;
    let line = w.line("2030-03-05", "-45.00", "SUNDRY")?;
    let payload = w.payload("6000", "Sundry")?;
    // Create proposal succeeds for each proposer (a library act, not a command).
    propose(&mut w, Proposer::Rule, line, payload.clone())?;
    propose(&mut w, Proposer::Model, line, payload)?;
    let count = documents(&mut w)?.len();
    for name in CommandName::ALL {
        ensure!(!proposer_may(*name), "a proposer may run {name}");
    }
    ensure!(
        documents(&mut w)?.len() == count && count == 0,
        "documents exist after proposing"
    );
    ensure!(
        w.lab.count("SELECT COUNT(*) FROM l5_proposal WHERE state = 'pending'")? == 1,
        "the newer proposal did not supersede the older"
    );
    Ok(())
}

/// The "From S36" part of INV-L13: a command in the name of a proposer is refused, nothing written.
pub(crate) fn l13_extension() -> Result<(), String> {
    r06()
}

/// The "From S36" part of INV-C12: a payload with a reference-date field is `ForbiddenField` and
/// makes no proposal; an approved document's line carries no override.
pub(crate) fn c12_extension() -> Result<(), String> {
    let mut w = world()?;
    let payload = w.payload("6000", "x")?;
    let account = payload.account_id.to_string();
    for field in ["reference_date", "reference_date_override", "in.pos_src"] {
        let text = format!(r#"{{"account_id":"{account}","{field}":"2030-01-01"}}"#);
        let refused = ProposalPayload::from_json(&text).err().map(|error| error.code());
        ensure!(refused.as_deref() == Some("ForbiddenField"), "{field}: {refused:?}");
    }
    let line = w.line("2030-03-05", "-10.00", "PAPER")?;
    let id = propose(&mut w, Proposer::Rule, line, payload)?;
    approve(&mut w, id, None)?;
    // The approved document's line carries no override: the header holds no override list.
    let docs = documents(&mut w)?;
    ensure!(docs.len() == 1, "{} documents", docs.len());
    ensure!(
        docs[0].intent.header.reference_date_overrides.is_none(),
        "the approved document carries a reference-date override"
    );
    Ok(())
}

/// The "From S36" part of INV-A05: inside a unit tagged L5, a write to an `l1_` table is refused.
pub(crate) fn a05_extension() -> Result<(), String> {
    use aurion_l1_ledger::posting::{LayerTag, with_unit};
    let mut w = world()?;
    let session = w.lab.fresh.session()?;
    let (ledger, actor) = session.parts();
    let before = aurion_l1_ledger::fixtures::ledger_digest(&*ledger)
        .map_err(|error| format!("digest: {error}"))?;
    let refused = with_unit(ledger, actor, LayerTag::L5, |unit| {
        unit.sql().execute("UPDATE l1_account SET book_id = book_id", [])?;
        Ok::<_, aurion_l1_ledger::LedgerError>(())
    });
    ensure!(
        matches!(refused, Err(aurion_l1_ledger::LedgerError::UnitRefused(_))),
        "an L5 unit wrote to an l1_ table: {refused:?}"
    );
    let after = aurion_l1_ledger::fixtures::ledger_digest(&*ledger)
        .map_err(|error| format!("digest: {error}"))?;
    ensure!(before == after, "the refused write changed the ledger");
    Ok(())
}

/// The scenario of `aurion-cli script s36-queue-colours`: its observations, compared with the
/// golden file worked by hand.
pub(crate) fn queue_colours() -> Result<Value, String> {
    let mut w = world()?;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s36-queue-colours"));
    out.insert("note".to_owned(), json!("A vault with the chart CH and a zero-rate tax code T0, on 2030-03-05. One journal by hand (Purple). Five uncoded bank lines, each with one proposal: A rent 450.00 (rule) approved unchanged, B stationery 120.00 (model) edited to account 5000 then approved, C parking 30.00 rejected with a reason, D coffee 10.00 coded by hand (its proposal is superseded), E pens 5.00 dated 2030-02-10 (the lock date moves to 2030-02-28 and its proposal expires)."));

    // A hand-authored document is Purple.
    hand_journal(&mut w)?;
    let hand: Vec<String> = documents(&mut w)?
        .iter()
        .filter(|view| view.provenance.origin == Origin::Human)
        .map(|view| format!("{:?}", colour_of(&view.provenance)))
        .collect();
    out.insert("authored_colours".to_owned(), json!(hand));

    // Four lines, four proposals.
    let a = w.line("2030-03-04", "-450.00", "RENT MARCH")?;
    let b = w.line("2030-03-05", "-120.00", "STATIONERY")?;
    let c = w.line("2030-03-06", "-30.00", "PARKING")?;
    let d = w.line("2030-03-07", "-10.00", "COFFEE")?;
    let e = w.line("2030-02-10", "-5.00", "PENS")?;
    let rent = w.payload("6000", "Rent March")?;
    let stationery = w.payload("6000", "Stationery")?;
    let parking = w.payload("6000", "Parking")?;
    let coffee = w.payload("6000", "Coffee")?;
    let pens = w.payload("6000", "Pens")?;
    let pa = propose(&mut w, Proposer::Rule, a, rent)?;
    let pb = propose(&mut w, Proposer::Model, b, stationery)?;
    let pc = propose(&mut w, Proposer::Rule, c, parking)?;
    let pd = propose(&mut w, Proposer::Rule, d, coffee)?;
    let pe = propose(&mut w, Proposer::Rule, e, pens)?;
    let queue: ProposalQueue = w.lab.send(CommandName::ListQueue, &ListQueueArgs {})?;
    out.insert(
        "queue_at_start".to_owned(),
        json!(queue
            .proposals
            .iter()
            .map(|view| format!("{} {} {}", view.date, view.amount, view.description))
            .collect::<Vec<_>>()),
    );

    // A is approved unchanged (Green), B is edited then approved (Amber), C is rejected.
    let done_a = approve(&mut w, pa, None)?;
    let edit = w.payload("5000", "Stationery")?;
    let done_b = approve(&mut w, pb, Some(edit))?;
    out.insert("approved_unchanged".to_owned(), json!(format!("{:?} {:?}", done_a.state, done_a.colour)));
    out.insert("approved_edited".to_owned(), json!(format!("{:?} {:?}", done_b.state, done_b.colour)));
    let blank = w.lab.refused(
        CommandName::Reject,
        &RejectArgs {
            proposal_id: pc.to_string(),
            reason: "  ".to_owned(),
        },
    )?;
    let rejected: RejectedView = w.lab.send(
        CommandName::Reject,
        &RejectArgs {
            proposal_id: pc.to_string(),
            reason: "Not a company cost".to_owned(),
        },
    )?;
    out.insert("reject_without_reason".to_owned(), json!(blank));
    out.insert("rejected".to_owned(), json!(format!("{:?}", rejected.state)));
    out.insert("documents_after_three_decisions".to_owned(), json!(documents(&mut w)?.len()));

    // D: a human codes the line directly; the proposal becomes Superseded and cannot be approved.
    let coding = LineCoding {
        line: d,
        account_id: w.lab.account("6000")?,
        tax_code_id: Some(w.t0),
        contact_id: None,
        narrative: "By hand".to_owned(),
        tracking: Vec::new(),
    };
    let _: Value = w.lab.send(
        CommandName::CodeStatementLine,
        &CodeStatementLineArgs {
            coding,
            idempotency_key: key("s36-by-hand")?,
        },
    )?;
    out.insert("posted_directly".to_owned(), json!(format!("{:?}", state_of(&mut w, pd)?)));
    let stale = w.lab.refused(
        CommandName::Approve,
        &ApproveArgs {
            proposal_id: pd.to_string(),
            edit: None,
        },
    )?;
    out.insert("approve_superseded".to_owned(), json!(stale));

    // E: the lock date moves over its date; the proposal expires and cannot be approved.
    let _: Value = w.lab.send(
        CommandName::SetLockDate,
        &SetLockDateArgs {
            date: date_of("2030-02-28")?,
            reason: None,
            passphrase: None,
        },
    )?;
    out.insert("locked_date".to_owned(), json!(format!("{:?}", state_of(&mut w, pe)?)));
    let expired = w.lab.refused(
        CommandName::Approve,
        &ApproveArgs {
            proposal_id: pe.to_string(),
            edit: None,
        },
    )?;
    out.insert("approve_expired".to_owned(), json!(expired));

    // A payload that carries a reference date is refused and makes no proposal.
    let account = w.lab.account("6000")?.to_string();
    let text = format!(r#"{{"account_id":"{account}","reference_date":"2030-03-01"}}"#);
    let refusal = ProposalPayload::from_json(&text).err().map(|error| error.code());
    out.insert("reference_date_payload".to_owned(), json!(refusal));

    // One decision row and one posting row per approved document; no Blue, no Gold.
    out.insert("proposal_decided_rows".to_owned(), json!(audit_count(&w, "PROPOSAL_DECIDED")?));
    let mut colours = std::collections::BTreeMap::<String, u32>::new();
    for view in documents(&mut w)? {
        *colours
            .entry(format!("{:?}", colour_of(&view.provenance)))
            .or_default() += 1;
    }
    out.insert("colours".to_owned(), json!(colours));
    out.insert("trial_balance_sum".to_owned(), json!(trial_balance_sum(&w)?));
    out.insert("learning_records".to_owned(), json!(w.lab.count("SELECT COUNT(*) FROM l5_learning_record")?));
    let pending: ProposalQueue = w.lab.send(CommandName::ListQueue, &ListQueueArgs {})?;
    out.insert("pending_at_end".to_owned(), json!(pending.proposals.len()));
    Ok(Value::Object(out))
}

/// The passphrase of the demo vault.
pub const DEMO_PASSPHRASE: &str = crate::compose::TEST_PASSPHRASE;

/// Copies a folder and everything under it.
pub(crate) fn copy_folder(from: &std::path::Path, to: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| format!("{}: {error}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|error| format!("{}: {error}", from.display()))? {
        let entry = entry.map_err(|error| error.to_string())?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .map_err(|error| format!("{}: {error}", target.display()))?;
        }
    }
    Ok(())
}

/// A demonstration vault for a person to open in the application (development only): the chart CH
/// in pounds, one journal by hand (Purple), one proposal approved unchanged (Green), one edited
/// then approved (Amber), and three proposals waiting in the queue. It is written to `destination`,
/// which must not exist, and opens with [`DEMO_PASSPHRASE`].
///
/// # Errors
/// A text saying what failed.
pub fn write_demo_vault(destination: &std::path::Path) -> Result<(), String> {
    ensure!(!destination.exists(), "{} exists already", destination.display());
    let mut w = world()?;
    hand_journal(&mut w)?;
    let rent = w.line("2030-03-04", "-450.00", "RENT MARCH")?;
    let stationery = w.line("2030-03-05", "-120.00", "STATIONERY")?;
    let parking = w.line("2030-03-06", "-30.00", "CITY PARKING")?;
    let software = w.line("2030-03-07", "-60.00", "SOFTWARE SUBSCRIPTION")?;
    let courier = w.line("2030-03-08", "-18.50", "COURIER")?;
    let payload = |w: &mut World, code: &str, text: &str| w.payload(code, text);
    let p_rent = {
        let p = payload(&mut w, "6000", "Rent March")?;
        propose(&mut w, Proposer::Rule, rent, p)?
    };
    let p_stationery = {
        let p = payload(&mut w, "6000", "Stationery")?;
        propose(&mut w, Proposer::Model, stationery, p)?
    };
    for (line, code, text, who) in [
        (parking, "6000", "Parking", Proposer::Rule),
        (software, "5000", "Software", Proposer::Model),
        (courier, "5000", "Courier", Proposer::Rule),
    ] {
        let p = payload(&mut w, code, text)?;
        propose(&mut w, who, line, p)?;
    }
    approve(&mut w, p_rent, None)?;
    let edit = w.payload("5000", "Stationery")?;
    approve(&mut w, p_stationery, Some(edit))?;
    let _: aurion_l4_practice::commands::vault::CloseReportView = w.lab.send(
        CommandName::CloseVault,
        &aurion_l4_practice::commands::vault::CloseVaultArgs {},
    )?;
    copy_folder(&w.lab.fresh.vault_path(), destination)
}
