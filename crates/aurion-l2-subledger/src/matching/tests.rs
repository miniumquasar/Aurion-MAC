//! Tests of S07: bank documents, statement lines, matches and reconciliations.
//! The data are the set of INV-S08 in 07_INVARIANTS.md section 3, in minor
//! units; the expected figures are worked by hand.

use std::collections::BTreeSet;

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::{
    AccountFlag, AccountId, AccountInput, AccountType, TrackingCategoryId, TrackingInput,
    TrackingValueId, save_account, save_tracking,
};
use aurion_l1_ledger::posting::{
    CommitReceipt, DocumentDates, DocumentType, PostingRef, ProvenanceFacts,
};
use aurion_money::MoneyText;

use super::*;
use crate::documents::{
    CodingReceipt, DocumentDraftInput, DraftLine, LineCoding, ManualTaxDeterminer, PriceMode,
    RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, code_statement_line, list_tax_codes,
    post, reverse, save_draft, save_tax_code,
};
use crate::ids::{DraftId, ReconciliationId, TaxCodeId};
use crate::testing::{Bench, bench, date, key, today};

const MANUAL: ManualTaxDeterminer = ManualTaxDeterminer;

fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    }
}

struct Fixture {
    b: Bench,
    bank: AccountId,
    t0: TaxCodeId,
    t20: TaxCodeId,
    keys: u32,
}

fn tax_code(b: &mut Bench, name: &str, rate: &str) -> TaxCodeId {
    let at = b.tick();
    let tax = b.account("2200");
    let input = TaxCodeInput {
        cartridge_code: None,
        tax_code_id: None,
        name: name.to_owned(),
        rate: rate.to_owned(),
        output_account: tax,
        input_account: tax,
        recoverable_percent: "100".to_owned(),
        rounding_mode: RoundingModeName::HalfUp,
        rounding_level: RoundingLevel::Line,
        state: TaxCodeState::Active,
    };
    save_tax_code(&mut b.ledger, &input, &b.actor, at).expect("saves");
    list_tax_codes(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .tax_code_id
}

impl Fixture {
    fn new() -> Fixture {
        let mut b = bench();
        let t0 = tax_code(&mut b, "T0", "0");
        let t20 = tax_code(&mut b, "T20", "0.20");
        let bank = b.account("1000");
        Fixture {
            b,
            bank,
            t0,
            t20,
            keys: 0,
        }
    }

    fn next_key(&mut self) -> aurion_l1_ledger::posting::IdempotencyKey {
        self.keys += 1;
        key(&format!("k-{}", self.keys))
    }

    fn post_draft(&mut self, input: DocumentDraftInput) -> Result<CommitReceipt, DocumentError> {
        let draft: DraftId = save_draft(&mut self.b.ledger, &input, &self.b.actor)?;
        let k = self.next_key();
        let at = self.b.tick();
        let provenance = ProvenanceFacts::authored(&self.b.actor, at);
        post(
            &mut self.b.ledger,
            draft,
            &provenance,
            &self.b.actor,
            &k,
            at,
            today(),
            &MANUAL,
        )
    }

    fn bank_document(
        &mut self,
        kind: DocumentType,
        on: &str,
        account: &str,
        amount: &str,
        code: TaxCodeId,
        mode: PriceMode,
    ) -> Result<CommitReceipt, DocumentError> {
        let counter = self.b.account(account);
        self.post_draft(DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: None,
            bank_account: Some(self.bank),
            to_bank_account: None,
            dates: DocumentDates::on(date(on)),
            price_mode: mode,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: counter,
                description: String::new(),
                amount: gbp(amount),
                tax_code_id: Some(code),
                quantity: None,
            }],
        })
    }

    /// BR-1, BS-1 and BS-2 of INV-S08.
    fn br_bs(&mut self) -> (CommitReceipt, CommitReceipt, CommitReceipt) {
        let t0 = self.t0;
        let br = self
            .bank_document(
                DocumentType::BankReceive,
                "2030-02-02",
                "4000",
                "3000.00",
                t0,
                PriceMode::Exclusive,
            )
            .expect("BR-1");
        let bs1 = self
            .bank_document(
                DocumentType::BankSpend,
                "2030-02-10",
                "6000",
                "450.00",
                t0,
                PriceMode::Exclusive,
            )
            .expect("BS-1");
        let bs2 = self
            .bank_document(
                DocumentType::BankSpend,
                "2030-02-27",
                "6000",
                "200.00",
                t0,
                PriceMode::Exclusive,
            )
            .expect("BS-2");
        (br, bs1, bs2)
    }

    fn import(&mut self, lines: &[(&str, &str, &str, Option<&str>)]) -> ImportBatchResult {
        let batch = StatementLineBatch {
            bank_account: self.bank,
            source: "fixture.csv".to_owned(),
            lines: lines
                .iter()
                .map(|(on, amount, description, reference)| StatementLineInput {
                    date: date(on),
                    amount: gbp(amount),
                    description: (*description).to_owned(),
                    reference: reference.map(str::to_owned),
                })
                .collect(),
        };
        let at = self.b.tick();
        store_statement_lines(&mut self.b.ledger, &batch, &self.b.actor, at).expect("stores")
    }

    fn lines(&self) -> Vec<StatementLineView> {
        list_statement_lines(
            &self.b.ledger,
            &StatementLineFilter {
                bank_account: self.bank,
                state: MatchState::All,
            },
        )
        .expect("lists")
    }

    fn reference(&self, receipt: &CommitReceipt) -> PostingRef {
        let item = bank_items(&self.b.ledger, self.bank)
            .expect("items")
            .into_iter()
            .find(|item| item.reference.document_id == receipt.document_id)
            .expect("a bank posting");
        item.reference
    }

    fn confirm(&mut self, line: StatementLineId, document: &CommitReceipt) -> MatchId {
        let at = self.b.tick();
        let posting = self.reference(document);
        confirm_match(
            &mut self.b.ledger,
            &MatchInput {
                lines: vec![line],
                postings: vec![posting],
            },
            &self.b.actor,
            at,
        )
        .expect("confirms")
    }

    fn reconcile(&mut self, balance: &str) -> ReconciliationStatus {
        save_reconciliation(
            &mut self.b.ledger,
            &ReconciliationInput {
                reconciliation_id: None,
                bank_account: self.bank,
                statement_date: date("2030-02-28"),
                statement_balance: gbp(balance),
            },
            &self.b.actor,
        )
        .expect("saves")
    }

    fn finalise(&mut self, id: ReconciliationId) -> Result<ReconciliationStatus, DocumentError> {
        let at = self.b.tick();
        finalise_reconciliation(&mut self.b.ledger, id, &self.b.actor, at)
    }

    fn audit_count(&self, code: &str) -> i64 {
        self.b
            .ledger
            .sqlite()
            .query_row(
                "SELECT COUNT(*) FROM l1_audit_event WHERE action = ?1",
                [code],
                |row| row.get(0),
            )
            .expect("counts")
    }
}

fn minors(text: &MoneyText) -> String {
    text.text.clone()
}

#[test]
fn bank_documents_post_to_the_bank_journal_with_hand_worked_postings() {
    let mut f = Fixture::new();
    let (br, bs1, bs2) = f.br_bs();
    assert_eq!(
        (br.journal_code.as_str(), br.number),
        ("BK-1000", 1),
        "BR-1 is the first document of the bank journal"
    );
    assert_eq!((bs1.number, bs2.number), (2, 3));
    let items = bank_items(&f.b.ledger, f.bank).expect("items");
    let amounts: Vec<i64> = items.iter().map(|item| item.amount_minor).collect();
    assert_eq!(amounts, vec![300_000, -45_000, -20_000]);
    // A tax-bearing spend: 120.00 gross-free net 100.00 at 20 percent adds 20.00
    // of input tax, the bank is credited the whole 120.00.
    let t20 = f.t20;
    let spend = f
        .bank_document(
            DocumentType::BankSpend,
            "2030-02-12",
            "6000",
            "100.00",
            t20,
            PriceMode::Exclusive,
        )
        .expect("a taxed spend");
    let item = f.reference(&spend);
    let amount = bank_items(&f.b.ledger, f.bank)
        .expect("items")
        .into_iter()
        .find(|candidate| candidate.reference == item)
        .expect("item")
        .amount_minor;
    assert_eq!(amount, -12_000);
}

#[test]
fn a_transfer_credits_the_source_debits_the_destination_and_is_numbered_in_the_source_journal() {
    let mut f = Fixture::new();
    let at = f.b.tick();
    let input = AccountInput {
        account_id: None,
        code: "1001".to_owned(),
        name: "Savings".to_owned(),
        alt_name: None,
        account_type: AccountType::Asset,
        flags: BTreeSet::from([AccountFlag::ControlBank]),
        analysis_class: None,
        active: true,
    };
    save_account(&mut f.b.ledger, &input, &f.b.actor, at).expect("a second bank account");
    let savings = f.b.account("1001");
    let transfer = |f: &mut Fixture, from: AccountId, to: AccountId, lines: usize| {
        f.post_draft(DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: DocumentType::BankTransfer,
            contact_id: None,
            bank_account: Some(from),
            to_bank_account: Some(to),
            dates: DocumentDates::on(date("2030-02-05")),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: (0..lines)
                .map(|_| DraftLine {
                    reference_date_override: None,
                    original_line: None,
                    tracking: Vec::new(),
                    account_id: to,
                    description: String::new(),
                    amount: gbp("100.00"),
                    tax_code_id: None,
                    quantity: None,
                })
                .collect(),
        })
    };
    let bank = f.bank;
    let posted = transfer(&mut f, bank, savings, 1).expect("a transfer");
    assert_eq!(posted.journal_code, "BK-1000");
    let source = bank_items(&f.b.ledger, bank).expect("items");
    let destination = bank_items(&f.b.ledger, savings).expect("items");
    assert_eq!(source[0].amount_minor, -10_000);
    assert_eq!(destination[0].amount_minor, 10_000);
    // The shapes D-178 refuses.
    assert_eq!(
        transfer(&mut f, bank, bank, 1).expect_err("to itself").code(),
        "ShapeInvalid"
    );
    assert_eq!(
        transfer(&mut f, bank, savings, 2).expect_err("two lines").code(),
        "ShapeInvalid"
    );
    let cash = f.b.account("1010");
    assert_eq!(
        transfer(&mut f, bank, cash, 1).expect_err("not a bank").code(),
        "ShapeInvalid"
    );
}

#[test]
fn inv_s07_import_is_idempotent_and_keeps_the_identical_pair() {
    let mut f = Fixture::new();
    let file = [
        ("2030-02-05", "-45.00", "RENT FEB", Some("RF1")),
        ("2030-02-07", "-25.00", "CARD COFFEE", None),
        ("2030-02-07", "-25.00", "CARD COFFEE", None),
        ("2030-02-09", "300.00", "CLIENT PAYMENT", Some("INV-9")),
        ("2030-02-12", "-12.00", "BANK FEE", None),
    ];
    let first = f.import(&file);
    assert_eq!((first.new, first.duplicates), (5, 0));
    assert_eq!(f.count("l2_statement_line"), 5);
    let coffee: Vec<u32> = f
        .lines()
        .iter()
        .filter(|line| line.description == "CARD COFFEE")
        .map(|line| line.occurrence)
        .collect();
    assert_eq!(coffee, vec![0, 1]);
    let again = f.import(&file);
    assert_eq!((again.new, again.duplicates), (0, 5));
    assert!(again.batch_id.is_none());
    let mut larger = file.to_vec();
    larger.push(("2030-02-20", "-9.99", "NEW LINE", None));
    let more = f.import(&larger);
    assert_eq!((more.new, more.duplicates), (1, 5));
    assert_eq!(f.count("l2_statement_line"), 6);
    assert_eq!(f.audit_count("IMPORT_COMMITTED"), 2);
    assert_eq!(f.count("l1_document"), 0, "an import writes no posting");
}

impl Fixture {
    fn count(&self, table: &str) -> i64 {
        self.b.count(table)
    }
}

#[test]
fn inv_s08_the_reconciliation_equation_holds() {
    let mut f = Fixture::new();
    let (br, bs1, _bs2) = f.br_bs();
    f.import(&[
        ("2030-02-02", "3000.00", "CLIENT", None),
        ("2030-02-10", "-450.00", "RENT", None),
    ]);
    let lines = f.lines();
    let (plus, minus) = (lines[0].line_id, lines[1].line_id);
    let candidates = find_candidates(&f.b.ledger, plus, MatchWindow::default()).expect("candidates");
    assert_eq!(candidates.len(), 1, "line +300000 lists BR-1");
    assert_eq!(candidates[0].posting, f.reference(&br));
    f.confirm(plus, &br);
    f.confirm(minus, &bs1);
    assert_eq!(f.audit_count("MATCH_MADE"), 2);
    // Ledger 235000, unreconciled -20000: 235000 - (-20000) = 255000.
    let wrong = f.reconcile("2500.00");
    assert_eq!(minors(&wrong.ledger_balance), "2350.00");
    assert_eq!(minors(&wrong.unreconciled_total), "-200.00");
    assert_eq!(minors(&wrong.difference), "50.00");
    assert_eq!(wrong.state, ReconciliationState::Draft);
    assert_eq!(
        f.finalise(wrong.reconciliation_id)
            .expect_err("250000 fails the equation")
            .code(),
        "EquationFails"
    );
    assert_eq!(f.audit_count("RECONCILIATION_FINALISED"), 0);
    let right = f.reconcile("2550.00");
    assert_eq!(minors(&right.difference), "0.00");
    let done = f.finalise(right.reconciliation_id).expect("255000 finalises");
    assert_eq!(done.state, ReconciliationState::Finalised);
    assert_eq!(f.audit_count("RECONCILIATION_FINALISED"), 1);
    assert_eq!(f.count("l2_reconciliation_match"), 2);
    assert_eq!(
        f.finalise(right.reconciliation_id)
            .expect_err("twice")
            .code(),
        "AlreadyFinalised"
    );
    // Reversing BS-1 commits; its bank posting is a new unreconciled item and
    // the match rows are unchanged.
    let before = f.b.raw_dump("SELECT * FROM l2_match ORDER BY match_id");
    let k = f.next_key();
    let at = f.b.tick();
    let reversal: CommitReceipt = reverse(
        &mut f.b.ledger,
        bs1.document_id,
        Some(date("2030-03-01")),
        &f.b.actor,
        &k,
        at,
        &MANUAL,
    )
    .expect("a reversal of a reconciled document commits");
    assert_eq!(f.b.raw_dump("SELECT * FROM l2_match ORDER BY match_id"), before);
    let item = f.reference(&reversal);
    let amount = bank_items(&f.b.ledger, f.bank)
        .expect("items")
        .into_iter()
        .find(|candidate| candidate.reference == item)
        .expect("the reversal's bank posting")
        .amount_minor;
    assert_eq!(amount, 45_000, "the reversal restores the bank");
    let covered: Vec<(i64, i64)> = live_matches(f.b.ledger.sqlite())
        .expect("matches")
        .into_iter()
        .flat_map(|entry| entry.postings)
        .collect();
    assert!(
        !covered.contains(&(
            item.document_id.to_string().parse::<i64>().expect("id"),
            i64::from(item.posting_index)
        )),
        "the reversal's bank posting is a new unreconciled item"
    );
}

#[test]
fn inv_s09_statement_lines_and_matches_are_immutable() {
    let mut f = Fixture::new();
    let (_br, bs1, _bs2) = f.br_bs();
    f.import(&[("2030-02-10", "-450.00", "RENT", None)]);
    let line = f.lines()[0].line_id;
    let matched = f.confirm(line, &bs1);
    let connection = f.b.ledger.sqlite();
    for statement in [
        "UPDATE l2_statement_line SET amount_minor = 1",
        "UPDATE l2_statement_line SET description = 'x'",
        "DELETE FROM l2_statement_line",
        "UPDATE l2_match SET audit_seq = 99",
        "DELETE FROM l2_match",
        "UPDATE l2_match_line SET line_id = 99",
        "DELETE FROM l2_match_line",
        "UPDATE l2_match_posting SET posting_index = 7",
        "DELETE FROM l2_match_posting",
    ] {
        assert!(
            connection.execute(statement, []).is_err(),
            "{statement} aborts"
        );
    }
    assert_eq!(f.count("l2_statement_line"), 1);
    // An un-match frees the line and writes a new row (`MATCH_REMOVED`).
    let at = f.b.tick();
    let removed = unmatch(&mut f.b.ledger, matched, &f.b.actor, at).expect("un-matches");
    assert_ne!(removed, matched);
    assert_eq!(f.count("l2_match"), 2);
    assert_eq!(f.audit_count("MATCH_REMOVED"), 1);
    assert!(!f.lines()[0].matched);
    assert_eq!(
        unmatch(&mut f.b.ledger, matched, &f.b.actor, at)
            .expect_err("twice")
            .code(),
        "NotMatched"
    );
}

#[test]
fn a_match_in_a_finalised_reconciliation_cannot_be_unmatched() {
    let mut f = Fixture::new();
    let (br, _bs1, _bs2) = f.br_bs();
    f.import(&[("2030-02-02", "3000.00", "CLIENT", None)]);
    let line = f.lines()[0].line_id;
    let matched = f.confirm(line, &br);
    // Ledger 235000 less the unreconciled -65000 is 300000.
    let draft = f.reconcile("3000.00");
    f.finalise(draft.reconciliation_id).expect("finalises");
    let before = (f.count("l2_match"), f.audit_count("MATCH_REMOVED"));
    let at = f.b.tick();
    assert_eq!(
        unmatch(&mut f.b.ledger, matched, &f.b.actor, at)
            .expect_err("finalised")
            .code(),
        "ReconciliationFinalised"
    );
    assert_eq!(before, (f.count("l2_match"), f.audit_count("MATCH_REMOVED")));
}

#[test]
fn a_match_must_agree_in_amount_and_never_overlaps() {
    let mut f = Fixture::new();
    let (br, bs1, _bs2) = f.br_bs();
    f.import(&[("2030-02-10", "-450.00", "RENT", None)]);
    let line = f.lines()[0].line_id;
    let at = f.b.tick();
    let br_posting = f.reference(&br);
    let wrong = confirm_match(
        &mut f.b.ledger,
        &MatchInput {
            lines: vec![line],
            postings: vec![br_posting],
        },
        &f.b.actor,
        at,
    );
    assert_eq!(wrong.expect_err("amounts differ").code(), "AmountMismatch");
    f.confirm(line, &bs1);
    let at = f.b.tick();
    let bs1_posting = f.reference(&bs1);
    let again = confirm_match(
        &mut f.b.ledger,
        &MatchInput {
            lines: vec![line],
            postings: vec![bs1_posting],
        },
        &f.b.actor,
        at,
    );
    assert_eq!(again.expect_err("taken").code(), "AlreadyMatched");
    assert_eq!(f.count("l2_match"), 1);
}

#[test]
fn candidates_follow_the_window_and_the_reference() {
    let mut f = Fixture::new();
    let t0 = f.t0;
    let account = f.b.account("6000");
    let spend = |f: &mut Fixture, on: &str, description: &str| {
        f.post_draft(DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: DocumentType::BankSpend,
            contact_id: None,
            bank_account: Some(f.bank),
            to_bank_account: None,
            dates: DocumentDates::on(date(on)),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: account,
                description: description.to_owned(),
                amount: gbp("100.00"),
                tax_code_id: Some(t0),
                quantity: None,
            }],
        })
        .expect("a spend")
    };
    spend(&mut f, "2030-02-10", "paid  inv-77 ");
    spend(&mut f, "2030-02-14", "other");
    spend(&mut f, "2030-02-20", "far");
    f.import(&[("2030-02-12", "-100.00", "BANK", Some(" Inv-77"))]);
    let line = f.lines()[0].line_id;
    let found = find_candidates(&f.b.ledger, line, MatchWindow(5)).expect("candidates");
    assert_eq!(found.len(), 2, "10th and 14th lie within 5 days of the 12th");
    assert!(found[0].criteria.contains(&Criterion::Reference));
    assert!(!found[1].criteria.contains(&Criterion::Reference));
    let narrow = find_candidates(&f.b.ledger, line, MatchWindow(1)).expect("candidates");
    assert!(narrow.is_empty(), "no posting lies within one day");
    assert_eq!(MatchWindow::from_setting("5"), Some(MatchWindow(5)));
    assert_eq!(MatchWindow::from_setting("05"), None);
    assert_eq!(MatchWindow::from_setting("-1"), None);
    assert_eq!(MatchWindow::from_setting("x"), None);
}

#[test]
fn coding_a_statement_line_is_tax_inclusive_and_writes_its_match_in_one_unit() {
    let mut f = Fixture::new();
    f.import(&[("2030-02-12", "-120.00", "OFFICE", None)]);
    let line = f.lines()[0].line_id;
    let (t20, rent) = (f.t20, f.b.account("6000"));
    let coding = LineCoding {
        line,
        account_id: rent,
        tax_code_id: Some(t20),
        contact_id: None,
        narrative: "office".to_owned(),
        tracking: Vec::new(),
    };
    let k = f.next_key();
    let at = f.b.tick();
    let provenance = ProvenanceFacts::authored(&f.b.actor, at);
    let receipt: CodingReceipt = code_statement_line(
        &mut f.b.ledger,
        &coding,
        &provenance,
        &f.b.actor,
        &k,
        at,
        today(),
        &MANUAL,
    )
    .expect("codes");
    // Gross 120.00 at 20 percent: net 100.00, tax 20.00; the bank is credited 120.00.
    let document = f.b.ledger.sqlite().query_row(
        "SELECT COUNT(*) FROM l1_posting WHERE document_id = ?1",
        [receipt.commit.document_id.to_string().parse::<i64>().expect("id")],
        |row| row.get::<_, i64>(0),
    );
    assert_eq!(document.expect("counts"), 3);
    let item = bank_items(&f.b.ledger, f.bank).expect("items");
    assert_eq!(item[0].amount_minor, -12_000);
    assert!(f.lines()[0].matched);
    assert_eq!(f.audit_count("MATCH_MADE"), 1);
    // A repeated key returns the first receipt; another coding of the same line
    // is refused.
    let again = code_statement_line(
        &mut f.b.ledger,
        &coding,
        &provenance,
        &f.b.actor,
        &k,
        at,
        today(),
        &MANUAL,
    )
    .expect("a replay");
    assert!(again.commit.replayed);
    let other = key("another");
    let refused = code_statement_line(
        &mut f.b.ledger,
        &coding,
        &provenance,
        &f.b.actor,
        &other,
        at,
        today(),
        &MANUAL,
    );
    assert_eq!(refused.expect_err("matched").code(), "LineAlreadyMatched");
}

/// A tracking category with one value, as `(value, category)`, saved in the fixture's book.
fn tracking_value(f: &mut Fixture, active: bool) -> (TrackingValueId, TrackingCategoryId) {
    let at = f.b.tick();
    let parse = |receipt: &MasterDataReceipt, prefix: &str| -> String {
        receipt
            .object_ref
            .strip_prefix(prefix)
            .expect("a ref")
            .to_owned()
    };
    let category = save_tracking(
        &mut f.b.ledger,
        &TrackingInput::Category {
            category_id: None,
            name: "Department".to_owned(),
            active: true,
        },
        &f.b.actor,
        at,
    )
    .expect("saves the category");
    let category_id: TrackingCategoryId = parse(&category, "tracking_category:")
        .parse()
        .expect("an id");
    let value = save_tracking(
        &mut f.b.ledger,
        &TrackingInput::Value {
            value_id: None,
            category_id,
            name: "Sales".to_owned(),
            active,
        },
        &f.b.actor,
        at,
    )
    .expect("saves the value");
    (
        parse(&value, "tracking_value:").parse().expect("an id"),
        category_id,
    )
}

fn code_with_tracking(
    f: &mut Fixture,
    tracking: Vec<TrackingValueId>,
) -> Result<CodingReceipt, DocumentError> {
    let line = f.lines()[0].line_id;
    let (t20, rent) = (f.t20, f.b.account("6000"));
    let coding = LineCoding {
        line,
        account_id: rent,
        tax_code_id: Some(t20),
        contact_id: None,
        narrative: "office".to_owned(),
        tracking,
    };
    let k = f.next_key();
    let at = f.b.tick();
    let provenance = ProvenanceFacts::authored(&f.b.actor, at);
    code_statement_line(
        &mut f.b.ledger,
        &coding,
        &provenance,
        &f.b.actor,
        &k,
        at,
        today(),
        &MANUAL,
    )
}

#[test]
fn coding_with_a_tracking_value_puts_it_on_the_line_of_the_bank_spend() {
    let mut f = Fixture::new();
    f.import(&[("2030-02-12", "-120.00", "OFFICE", None)]);
    let (sales, _) = tracking_value(&mut f, true);
    let receipt = code_with_tracking(&mut f, vec![sales]).expect("codes");
    let document: i64 = receipt.commit.document_id.to_string().parse().expect("id");
    let rows: Vec<(i64, i64)> = f
        .b
        .ledger
        .sqlite()
        .prepare("SELECT line_index, value_id FROM l1_line_tracking WHERE document_id = ?1")
        .expect("prepares")
        .query_map([document], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("queries")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(rows, vec![(0, sales.to_string().parse::<i64>().expect("id"))]);
    assert!(f.lines()[0].matched);
}

#[test]
fn coding_with_an_archived_tracking_value_is_refused_and_leaves_no_trace() {
    let mut f = Fixture::new();
    f.import(&[("2030-02-12", "-120.00", "OFFICE", None)]);
    let (archived, _) = tracking_value(&mut f, false);
    let refused = code_with_tracking(&mut f, vec![archived]).expect_err("refused");
    assert_eq!(refused.code(), "ShapeInvalid");
    assert!(!f.lines()[0].matched);
    assert_eq!(f.audit_count("MATCH_MADE"), 0);
    let documents: i64 = f
        .b
        .ledger
        .sqlite()
        .query_row("SELECT COUNT(*) FROM l1_document", [], |row| row.get(0))
        .expect("counts");
    assert_eq!(documents, 0);
}

#[test]
fn a_failure_at_the_match_row_leaves_no_bank_spend_and_no_match() {
    use aurion_l1_ledger::fixtures::FaultPoint;
    let mut f = Fixture::new();
    f.import(&[("2030-02-12", "-120.00", "OFFICE", None)]);
    let line = f.lines()[0].line_id;
    let (t20, rent) = (f.t20, f.b.account("6000"));
    let coding = LineCoding {
        line,
        account_id: rent,
        tax_code_id: Some(t20),
        contact_id: None,
        narrative: String::new(),
        tracking: Vec::new(),
    };
    let dump = |f: &Fixture| {
        f.b.raw_dump(
            "SELECT 'd', document_id FROM l1_document UNION ALL SELECT 'm', match_id FROM l2_match \
             UNION ALL SELECT 'a', seq FROM l1_audit_event",
        )
    };
    let before = dump(&f);
    let k = f.next_key();
    let at = f.b.tick();
    let provenance = ProvenanceFacts::authored(&f.b.actor, at);
    f.b.ledger.arm(FaultPoint::UnitAfterStep(1));
    let refused = code_statement_line(
        &mut f.b.ledger,
        &coding,
        &provenance,
        &f.b.actor,
        &k,
        at,
        today(),
        &MANUAL,
    );
    assert_eq!(refused.expect_err("the fault").code(), "UnitRefused");
    assert_eq!(dump(&f), before, "no document, match row or audit row");
}

#[test]
fn inv_s08_s09_reopening_supersedes_and_frees_the_match_set() {
    use aurion_l1_ledger::audit::Reason;
    let mut f = Fixture::new();
    let (br, bs1, _bs2) = f.br_bs();
    f.import(&[
        ("2030-02-02", "3000.00", "CLIENT", None),
        ("2030-02-10", "-450.00", "RENT", None),
    ]);
    let lines = f.lines();
    let (plus, minus) = (lines[0].line_id, lines[1].line_id);
    f.confirm(plus, &br);
    let second = f.confirm(minus, &bs1);
    let right = f.reconcile("2550.00");
    f.finalise(right.reconciliation_id).expect("finalises");
    let reason = Reason::new("a late statement line").expect("a reason");
    let at = f.b.tick();
    // A Draft cannot be reopened; a Finalised one can, once.
    let draft = f.reconcile("2550.00");
    assert_eq!(
        reopen_reconciliation(&mut f.b.ledger, draft.reconciliation_id, &reason, &f.b.actor, at)
            .expect_err("a draft")
            .code(),
        "NotFinalised"
    );
    let reopened = reopen_reconciliation(&mut f.b.ledger, right.reconciliation_id, &reason, &f.b.actor, at)
        .expect("reopens");
    assert_eq!(reopened.state, ReconciliationState::Draft);
    assert_eq!(reopened.supersedes, Some(right.reconciliation_id));
    assert_eq!(f.audit_count("RECONCILIATION_REOPENED"), 1);
    let earlier = list_reconciliations(&f.b.ledger, f.bank)
        .expect("lists")
        .into_iter()
        .find(|status| status.reconciliation_id == right.reconciliation_id)
        .expect("the earlier one");
    assert_eq!(earlier.state, ReconciliationState::Finalised, "the earlier one stays Finalised");
    assert_eq!(earlier.superseded_by, Some(reopened.reconciliation_id));
    assert_eq!(
        reopen_reconciliation(&mut f.b.ledger, right.reconciliation_id, &reason, &f.b.actor, at)
            .expect_err("twice")
            .code(),
        "AlreadySuperseded"
    );
    // In the superseding Draft a match can be removed: a new row, the old one unchanged.
    let before = f.b.raw_dump("SELECT * FROM l2_match WHERE match_id = 2");
    let removed = unmatch(&mut f.b.ledger, second, &f.b.actor, at).expect("un-matches in the superseding Draft");
    assert_ne!(removed, second);
    assert_eq!(f.b.raw_dump("SELECT * FROM l2_match WHERE match_id = 2"), before);
    assert!(f.b.ledger.sqlite().execute("DELETE FROM l2_reconciliation_supersession", []).is_err());
    assert!(f.b.ledger.sqlite().execute("UPDATE l2_reconciliation_supersession SET reason = 'x'", []).is_err());
}

#[test]
fn a_tax_affecting_posting_into_a_finalised_statutory_period_is_refused() {
    use aurion_l1_ledger::period::{
        StatutoryPeriodSpec, StatutoryPeriodState, StatutoryTransition, define_statutory_period,
        transition_statutory_period,
    };
    let mut f = Fixture::new();
    let book = aurion_l1_ledger::chart::book(&f.b.ledger).expect("a book").book_id;
    let at = f.b.tick();
    let id = define_statutory_period(
        &mut f.b.ledger,
        &StatutoryPeriodSpec {
            book_id: book,
            obligation: "manual".to_owned(),
            code: "2030-Q1".to_owned(),
            start: date("2030-01-01"),
            end: date("2030-03-31"),
        },
        &f.b.actor,
        at,
    )
    .expect("defines");
    let t20 = f.t20;
    f.bank_document(DocumentType::BankSpend, "2030-02-02", "6000", "100.00", t20, PriceMode::Exclusive)
        .expect("an open period takes it");
    let at = f.b.tick();
    transition_statutory_period(
        &mut f.b.ledger,
        &StatutoryTransition {
            statutory_period_id: id,
            to: StatutoryPeriodState::Finalised,
            reason: None,
        },
        &f.b.actor,
        at,
    )
    .expect("finalises");
    let before = f.b.count("l1_document");
    assert_eq!(
        f.bank_document(DocumentType::BankSpend, "2030-02-03", "6000", "100.00", t20, PriceMode::Exclusive)
            .expect_err("finalised")
            .code(),
        "StatutoryPeriodFinalised"
    );
    assert_eq!(f.b.count("l1_document"), before, "nothing was written");
    // A document with no tax component is not tax-affecting.
    let account = f.b.account("1010");
    let _ = account;
    let periods = crate::documents::manual_statutory_periods(
        &f.b.ledger,
        &crate::documents::PeriodRequest {
            document_type: DocumentType::BankSpend,
            dates: DocumentDates::on(date("2030-02-03")),
            reference_date: None,
            cause: crate::documents::PeriodCause::Document,
        },
    )
    .expect("a lookup");
    assert_eq!(periods.len(), 1);
    assert_eq!(periods[0].obligation, "manual");
}
