//! Tests of S06: receipts and payments, allocation and un-allocation, the
//! reversal guard and the aged lists. The data are the sets SD, PD and CR of
//! 07_INVARIANTS.md section 3 in minor units; the expected figures are worked by
//! hand.

use aurion_l1_ledger::chart::{self, ChartFilter};
use aurion_l1_ledger::posting::{
    CommitReceipt, DateRange, DocumentDates, DocumentId, DocumentType, PeriodSelector,
    ProvenanceFacts, trial_balance,
};
use aurion_money::MoneyText;

use super::*;
use crate::documents::{
    ContactInput, ContactState, DocumentDraftInput, DraftLine, ManualTaxDeterminer, PriceMode,
    RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, list_contacts, list_tax_codes,
    post, reverse, save_contact, save_draft, save_tax_code,
};
use crate::ids::{AllocationId, DraftId, TaxCodeId};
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
    c1: ContactId,
    c2: ContactId,
    v1: ContactId,
    t20: TaxCodeId,
    t5: TaxCodeId,
    t20n: TaxCodeId,
    keys: u32,
}

fn contact(b: &mut Bench, name: &str) -> ContactId {
    let at = b.tick();
    let input = ContactInput {
        country: None,
        tax_identifier: None,
        tax_identifier_state: Default::default(),
        party_kind: Default::default(),
        contact_id: None,
        name: name.to_owned(),
        state: ContactState::Active,
    };
    save_contact(&mut b.ledger, &input, &b.actor, at).expect("saves");
    list_contacts(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .contact_id
}

fn code(b: &mut Bench, name: &str, rate: &str, recoverable: &str) -> TaxCodeId {
    let at = b.tick();
    let tax = b.account("2200");
    let input = TaxCodeInput {
        cartridge_code: None,
        tax_code_id: None,
        name: name.to_owned(),
        rate: rate.to_owned(),
        output_account: tax,
        input_account: tax,
        recoverable_percent: recoverable.to_owned(),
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
        let (c1, c2, v1) = (
            contact(&mut b, "C1"),
            contact(&mut b, "C2"),
            contact(&mut b, "V1"),
        );
        let (t20, t5, t20n) = (
            code(&mut b, "T20", "0.20", "100"),
            code(&mut b, "T5", "0.05", "100"),
            code(&mut b, "T20N", "0.20", "0"),
        );
        Fixture {
            b,
            c1,
            c2,
            v1,
            t20,
            t5,
            t20n,
            keys: 0,
        }
    }

    fn next_key(&mut self) -> aurion_l1_ledger::posting::IdempotencyKey {
        self.keys += 1;
        key(&format!("k-{}", self.keys))
    }

    fn draft(&mut self, input: DocumentDraftInput) -> DraftId {
        save_draft(&mut self.b.ledger, &input, &self.b.actor).expect("saves")
    }

    fn post(&mut self, draft: DraftId) -> Result<CommitReceipt, DocumentError> {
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

    fn sale_or_bill(
        &mut self,
        kind: DocumentType,
        on: &str,
        who: ContactId,
        code: TaxCodeId,
        net: &str,
    ) -> CommitReceipt {
        let account = self.b.account(if kind == DocumentType::SalesInvoice {
            "4000"
        } else {
            "5000"
        });
        let input = DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: Some(who),
            bank_account: None,
            to_bank_account: None,
            dates: DocumentDates::on(date(on)),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: account,
                description: String::new(),
                amount: gbp(net),
                tax_code_id: Some(code),
                quantity: None,
            }],
        };
        let draft = self.draft(input);
        self.post(draft).expect("posts")
    }

    fn settlement(
        &mut self,
        kind: DocumentType,
        on: &str,
        who: ContactId,
        amount: &str,
    ) -> Result<CommitReceipt, DocumentError> {
        let counter = self.b.account(if kind == DocumentType::CustomerReceipt {
            "1100"
        } else {
            "2000"
        });
        let bank = self.b.account("1000");
        let input = DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: Some(who),
            bank_account: Some(bank),
            to_bank_account: None,
            dates: DocumentDates::on(date(on)),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: counter,
                description: String::new(),
                amount: gbp(amount),
                tax_code_id: None,
                quantity: None,
            }],
        };
        let draft = self.draft(input);
        self.post(draft)
    }

    /// SD: SI-1 (C1, net 1000.00, T20, gross 1200.00) and SI-2 (C2, net 500.00, T5, gross 525.00).
    fn sd(&mut self) -> (CommitReceipt, CommitReceipt) {
        let (c1, c2, t20, t5) = (self.c1, self.c2, self.t20, self.t5);
        let one = self.sale_or_bill(DocumentType::SalesInvoice, "2030-02-01", c1, t20, "1000.00");
        let two = self.sale_or_bill(DocumentType::SalesInvoice, "2030-02-10", c2, t5, "500.00");
        (one, two)
    }

    fn allocate(
        &mut self,
        from: DocumentId,
        to: DocumentId,
        amount: &str,
        on: &str,
    ) -> Result<AllocationReceipt, DocumentError> {
        let k = self.next_key();
        let at = self.b.tick();
        let input = AllocationInput {
            from_line: None,
            to_line: None,
            from,
            to,
            amount: gbp(amount),
            date: date(on),
        };
        allocate(&mut self.b.ledger, &input, &self.b.actor, &k, at)
    }

    fn unallocate(&mut self, id: AllocationId) -> Result<AllocationReceipt, DocumentError> {
        let k = self.next_key();
        let at = self.b.tick();
        unallocate(&mut self.b.ledger, id, &self.b.actor, &k, at)
    }

    /// The open amount of each open item of a side, by journal and number.
    fn open(&self, side: OpenItemSide) -> Vec<(String, i64)> {
        let query = OpenItemQuery {
            side,
            contact_id: None,
            as_of: None,
        };
        list_open_items(&self.b.ledger, &query)
            .expect("lists")
            .iter()
            .map(|item| {
                (
                    format!("{}-{}", item.journal_code, item.number),
                    aurion_money::parse(&item.open).expect("an amount").minor,
                )
            })
            .collect()
    }

    fn open_of(&self, side: OpenItemSide, name: &str) -> i64 {
        self.open(side)
            .into_iter()
            .find(|(n, _)| n == name)
            .map_or(0, |(_, minor)| minor)
    }

    fn balance(&self, code: &str, end: &str) -> i64 {
        let book = chart::book(&self.b.ledger).expect("book").book_id;
        let range = DateRange {
            start: date("2030-01-01"),
            end: date(end),
        };
        let trial =
            trial_balance(&self.b.ledger, book, &PeriodSelector::Range(range)).expect("balances");
        let accounts =
            chart::list_accounts(&self.b.ledger, &ChartFilter::default()).expect("accounts");
        trial
            .rows
            .iter()
            .find(|row| {
                accounts
                    .iter()
                    .any(|a| a.account_id == row.account_id && a.code == code)
            })
            .map_or(0, |row| row.balance.minor)
    }

    fn aged(&self, side: OpenItemSide, as_of: &str, buckets: &str) -> AgedList {
        let query = AgedListQuery {
            side,
            as_of: date(as_of),
            buckets: AgedBuckets::parse(buckets).expect("buckets"),
            contact_id: None,
        };
        aged_list(&self.b.ledger, &query).expect("lists")
    }
}

fn minor(text: &MoneyText) -> i64 {
    aurion_money::parse(text).expect("an amount").minor
}

fn minors(texts: &[MoneyText]) -> Vec<i64> {
    texts.iter().map(minor).collect()
}

#[test]
fn a_bank_account_has_its_journal_and_a_receipt_is_numbered_in_it() {
    let mut f = Fixture::new();
    assert_eq!(
        f.b.count("l1_journal WHERE code = 'BK-1000'"),
        1,
        "saving 1000 with the Bank flag created BK-1000"
    );
    let c1 = f.c1;
    let receipt = f
        .settlement(DocumentType::CustomerReceipt, "2030-02-15", c1, "1000.00")
        .expect("posts");
    assert_eq!(
        (receipt.journal_code.as_str(), receipt.number),
        ("BK-1000", 1)
    );
    // CR-1 posts Dr 1000 100000, Cr 1100 100000.
    assert_eq!(
        (
            f.balance("1000", "2030-12-31"),
            f.balance("1100", "2030-12-31")
        ),
        (100_000, -100_000)
    );
}

#[test]
fn a_receipt_or_payment_of_the_wrong_shape_is_refused_and_writes_nothing() {
    let mut f = Fixture::new();
    let (c1, ar, cash) = (f.c1, f.b.account("1100"), f.b.account("1010"));
    let before = f.b.count("l1_document");
    let shape = |lines: Vec<DraftLine>, bank, who, kind| DocumentDraftInput {
        supplier_reference: None,
        draft_id: None,
        document_type: kind,
        contact_id: who,
        bank_account: bank,
        to_bank_account: None,
        dates: DocumentDates::on(date("2030-02-15")),
        price_mode: PriceMode::Exclusive,
        narrative: String::new(),
        lines,
    };
    let line = |account, amount: &str, tax| DraftLine {
        reference_date_override: None,
        original_line: None,
        tracking: Vec::new(),
        account_id: account,
        description: String::new(),
        amount: gbp(amount),
        tax_code_id: tax,
        quantity: None,
    };
    let bank = Some(f.b.account("1000"));
    let t20 = Some(f.t20);
    let receipt = DocumentType::CustomerReceipt;
    let cases = [
        (
            "no contact",
            shape(vec![line(ar, "10.00", None)], bank, None, receipt),
        ),
        (
            "no bank account",
            shape(vec![line(ar, "10.00", None)], None, Some(c1), receipt),
        ),
        (
            "a bank account without the Bank flag",
            shape(vec![line(ar, "10.00", None)], Some(cash), Some(c1), receipt),
        ),
        (
            "a tax code",
            shape(vec![line(ar, "10.00", t20)], bank, Some(c1), receipt),
        ),
        (
            "a zero amount",
            shape(vec![line(ar, "0.00", None)], bank, Some(c1), receipt),
        ),
        (
            "two lines",
            shape(
                vec![line(ar, "5.00", None), line(ar, "5.00", None)],
                bank,
                Some(c1),
                receipt,
            ),
        ),
        (
            "the wrong counter account",
            shape(vec![line(cash, "10.00", None)], bank, Some(c1), receipt),
        ),
        (
            "a payment on the AR account",
            shape(
                vec![line(ar, "10.00", None)],
                bank,
                Some(c1),
                DocumentType::SupplierPayment,
            ),
        ),
    ];
    for (name, input) in cases {
        let draft = f.draft(input);
        assert_eq!(
            f.post(draft).expect_err(name).code(),
            "ShapeInvalid",
            "{name}"
        );
    }
    assert_eq!(f.b.count("l1_document"), before);
}

#[test]
fn inv_s04_an_allocation_never_exceeds_the_open_amount_of_either_side() {
    let mut f = Fixture::new();
    let (si1, si2) = f.sd();
    let c1 = f.c1;
    let cr1 = f
        .settlement(DocumentType::CustomerReceipt, "2030-02-15", c1, "1000.00")
        .expect("posts");
    let cr2 = f
        .settlement(DocumentType::CustomerReceipt, "2030-02-18", c1, "300.00")
        .expect("posts");
    let postings = f.b.count("l1_posting");
    // 100001 is above CR-1's open 100000; 100000 is accepted.
    assert_eq!(
        f.allocate(cr1.document_id, si1.document_id, "1000.01", "2030-02-15")
            .expect_err("refused")
            .code(),
        "ExceedsOpenAmount"
    );
    f.allocate(cr1.document_id, si1.document_id, "1000.00", "2030-02-15")
        .expect("allocates");
    assert_eq!(
        (
            f.open_of(OpenItemSide::Receivable, "SJ-1"),
            f.open_of(OpenItemSide::Receivable, "BK-1000-1")
        ),
        (20_000, 0)
    );
    // CR-2 to SI-1: 20001 is above SI-1's open 20000; 20000 is accepted.
    assert_eq!(
        f.allocate(cr2.document_id, si1.document_id, "200.01", "2030-02-18")
            .expect_err("refused")
            .code(),
        "ExceedsOpenAmount"
    );
    f.allocate(cr2.document_id, si1.document_id, "200.00", "2030-02-18")
        .expect("allocates");
    assert_eq!(
        (
            f.open_of(OpenItemSide::Receivable, "SJ-1"),
            f.open_of(OpenItemSide::Receivable, "BK-1000-2")
        ),
        (0, -10_000)
    );
    // An allocation writes no posting and one ALLOCATION_MADE row each; a refusal writes no row.
    assert_eq!(f.b.count("l1_posting"), postings);
    assert_eq!(
        f.b.count("l1_audit_event WHERE action = 'ALLOCATION_MADE'"),
        2
    );
    assert_eq!(f.b.count("l2_allocation"), 2);
    // Sides must match and the contacts must be the same.
    let v1 = f.v1;
    let sp = f
        .settlement(DocumentType::SupplierPayment, "2030-02-20", v1, "10.00")
        .expect("posts");
    assert_eq!(
        f.allocate(sp.document_id, si2.document_id, "10.00", "2030-02-20")
            .expect_err("refused")
            .code(),
        "SideMismatch"
    );
    assert_eq!(
        f.allocate(cr2.document_id, si2.document_id, "10.00", "2030-02-20")
            .expect_err("refused")
            .code(),
        "ShapeInvalid"
    );
    assert_eq!(
        f.allocate(cr2.document_id, si2.document_id, "0.00", "2030-02-20")
            .expect_err("refused")
            .code(),
        "ShapeInvalid"
    );
    assert_eq!(f.open_of(OpenItemSide::Receivable, "SJ-2"), 52_500);
    let figures = ar_control(&f.b.ledger).expect("figures");
    assert!(figures.matches(), "{figures:?}");
}

#[test]
fn inv_s05_unallocation_restores_the_open_items_and_a_live_allocation_blocks_a_reversal() {
    let mut f = Fixture::new();
    let (si1, _) = f.sd();
    let c1 = f.c1;
    let cr1 = f
        .settlement(DocumentType::CustomerReceipt, "2030-02-15", c1, "1000.00")
        .expect("posts");
    let made = f
        .allocate(cr1.document_id, si1.document_id, "1000.00", "2030-02-15")
        .expect("allocates");
    // The reversal of SI-1 is refused while the allocation is live; nothing is written.
    let (documents, events) = (f.b.count("l1_document"), f.b.count("l1_audit_event"));
    let at = f.b.tick();
    let k = f.next_key();
    let refused = reverse(
        &mut f.b.ledger,
        si1.document_id,
        None,
        &f.b.actor,
        &k,
        at,
        &MANUAL,
    )
    .expect_err("refused");
    assert_eq!(refused.code(), "LiveAllocations");
    assert_eq!(
        (f.b.count("l1_document"), f.b.count("l1_audit_event")),
        (documents, events)
    );
    // Un-allocation is a new row: the first is unchanged; one ALLOCATION_REMOVED row.
    let first_row =
        f.b.raw_dump("SELECT * FROM l2_allocation WHERE allocation_id = 1");
    f.unallocate(made.allocation_id).expect("unallocates");
    assert_eq!(
        f.b.raw_dump("SELECT * FROM l2_allocation WHERE allocation_id = 1"),
        first_row
    );
    assert_eq!(f.b.count("l2_allocation"), 2);
    assert_eq!(
        f.b.count("l1_audit_event WHERE action = 'ALLOCATION_REMOVED'"),
        1
    );
    assert_eq!(
        (
            f.open_of(OpenItemSide::Receivable, "SJ-1"),
            f.open_of(OpenItemSide::Receivable, "BK-1000-1")
        ),
        (120_000, -100_000)
    );
    assert_eq!(
        f.unallocate(made.allocation_id)
            .expect_err("refused")
            .code(),
        "AlreadyUnallocated"
    );
    // The raw rows are insert-only.
    let sql = f.b.ledger.sqlite();
    assert!(
        sql.execute(
            "UPDATE l2_allocation SET amount_minor = 1 WHERE allocation_id = 1",
            []
        )
        .is_err()
    );
    assert!(
        sql.execute("DELETE FROM l2_allocation WHERE allocation_id = 1", [])
            .is_err()
    );
    // The second reversal commits.
    let at = f.b.tick();
    let k = f.next_key();
    reverse(
        &mut f.b.ledger,
        si1.document_id,
        None,
        &f.b.actor,
        &k,
        at,
        &MANUAL,
    )
    .expect("reverses");
    assert!(ar_control(&f.b.ledger).expect("figures").matches());
}

#[test]
fn a_repeated_key_returns_the_first_allocation_receipt() {
    let mut f = Fixture::new();
    let (si1, _) = f.sd();
    let c1 = f.c1;
    let cr = f
        .settlement(DocumentType::CustomerReceipt, "2030-02-15", c1, "100.00")
        .expect("posts");
    let k = f.next_key();
    let at = f.b.tick();
    let input = AllocationInput {
        from_line: None,
        to_line: None,
        from: cr.document_id,
        to: si1.document_id,
        amount: gbp("40.00"),
        date: date("2030-02-15"),
    };
    let first = allocate(&mut f.b.ledger, &input, &f.b.actor, &k, at).expect("allocates");
    let again = allocate(&mut f.b.ledger, &input, &f.b.actor, &k, at).expect("replays");
    assert_eq!(first, again);
    assert_eq!(f.b.count("l2_allocation"), 1);
}

#[test]
fn inv_s06_aged_lists_sum_to_the_control_accounts_under_both_bucket_settings() {
    let mut f = Fixture::new();
    let (si1, _si2) = f.sd();
    let (c1, v1, t20, t20n) = (f.c1, f.v1, f.t20, f.t20n);
    // PD: PB-1 net 400.00 T20 (gross 480.00), PB-2 net 100.00 T20N (gross 120.00), supplier V1.
    let _pb1 = f.sale_or_bill(DocumentType::PurchaseBill, "2030-02-03", v1, t20, "400.00");
    let pb2 = f.sale_or_bill(DocumentType::PurchaseBill, "2030-02-05", v1, t20n, "100.00");
    let cr1 = f
        .settlement(DocumentType::CustomerReceipt, "2030-02-15", c1, "1000.00")
        .expect("posts");
    let _cr2 = f
        .settlement(DocumentType::CustomerReceipt, "2030-02-18", c1, "300.00")
        .expect("posts");
    f.allocate(cr1.document_id, si1.document_id, "1000.00", "2030-02-15")
        .expect("allocates");
    let sp1 = f
        .settlement(DocumentType::SupplierPayment, "2030-02-20", v1, "120.00")
        .expect("posts");
    f.allocate(sp1.document_id, pb2.document_id, "120.00", "2030-02-20")
        .expect("allocates");

    // At 2030-03-31, default buckets: not due, 1-30, 31-60, 61-90, over 90. Nothing has a due date.
    let ar = f.aged(OpenItemSide::Receivable, "2030-03-31", AgedBuckets::DEFAULT);
    assert_eq!(
        ar.bucket_labels,
        ["Not due", "1-30", "31-60", "61-90", "Over 90"]
    );
    // SI-1 open 20000 (58 days), SI-2 52500 (49 days), CR-2 -30000 (41 days): all in 31-60.
    assert_eq!(minors(&ar.bucket_totals), [0, 0, 42_500, 0, 0]);
    assert_eq!(
        (minor(&ar.total), minor(&ar.control_total)),
        (42_500, 42_500)
    );
    assert_eq!(f.balance("1100", "2030-03-31"), 42_500);
    let ap = f.aged(OpenItemSide::Payable, "2030-03-31", AgedBuckets::DEFAULT);
    // PB-1 open 48000 (56 days); PB-2 and SP-1 are settled.
    assert_eq!(minors(&ap.bucket_totals), [0, 0, 48_000, 0, 0]);
    assert_eq!(
        (minor(&ap.total), minor(&ap.control_total)),
        (48_000, 48_000)
    );
    assert_eq!(f.balance("2000", "2030-03-31"), -48_000);

    // The changed setting, 0,15,45: not due, 1-15, 16-45, over 45.
    let ar = f.aged(OpenItemSide::Receivable, "2030-03-31", "0,15,45");
    assert_eq!(ar.bucket_labels, ["Not due", "1-15", "16-45", "Over 45"]);
    // SI-1 20000 and SI-2 52500 are over 45 days; CR-2 -30000 is 41 days.
    assert_eq!(minors(&ar.bucket_totals), [0, 0, -30_000, 72_500]);
    // C1: SI-1 20000 (over 45) and CR-2 -30000 (16-45); C2: SI-2 52500 (over 45).
    let rows: Vec<Vec<i64>> = ar.rows.iter().map(|row| minors(&row.buckets)).collect();
    assert_eq!(rows, [vec![0, 0, -30_000, 20_000], vec![0, 0, 0, 52_500]]);
    let ap = f.aged(OpenItemSide::Payable, "2030-03-31", "0,15,45");
    assert_eq!(minors(&ap.bucket_totals), [0, 0, 0, 48_000]);

    // At three dates every list's total is the control balance and each row's buckets add up to its total.
    for (as_of, ar_total, ap_total) in [
        ("2030-02-14", 172_500, 60_000),
        ("2030-02-19", 172_500 - 100_000 - 30_000, 60_000),
        ("2030-03-31", 42_500, 48_000),
    ] {
        let ar = f.aged(OpenItemSide::Receivable, as_of, AgedBuckets::DEFAULT);
        assert_eq!(minor(&ar.total), ar_total, "receivables at {as_of}");
        assert_eq!(ar.total, ar.control_total, "receivables at {as_of}");
        for row in &ar.rows {
            assert_eq!(minors(&row.buckets).iter().sum::<i64>(), minor(&row.total));
        }
        let ap = f.aged(OpenItemSide::Payable, as_of, AgedBuckets::DEFAULT);
        assert_eq!(minor(&ap.total), ap_total, "payables at {as_of}");
        assert_eq!(ap.total, ap.control_total, "payables at {as_of}");
    }

    // An item with a due date is aged from it: not due before it, past due after it.
    let (c2, income, t20) = (f.c2, f.b.account("4000"), f.t20);
    let mut dates = DocumentDates::on(date("2030-04-01"));
    dates.due_date = Some(date("2030-04-30"));
    let input = DocumentDraftInput {
        supplier_reference: None,
        draft_id: None,
        document_type: DocumentType::SalesInvoice,
        contact_id: Some(c2),
        bank_account: None,
        to_bank_account: None,
        dates,
        price_mode: PriceMode::Exclusive,
        narrative: String::new(),
        lines: vec![DraftLine {
            reference_date_override: None,
            original_line: None,
            tracking: Vec::new(),
            account_id: income,
            description: String::new(),
            amount: gbp("100.00"),
            tax_code_id: Some(t20),
            quantity: None,
        }],
    };
    let draft = f.draft(input);
    f.post(draft).expect("posts");
    let list = f.aged(OpenItemSide::Receivable, "2030-05-15", AgedBuckets::DEFAULT);
    assert_eq!(
        list.items
            .iter()
            .find(|item| item.number == 3)
            .expect("SJ-3")
            .bucket,
        1,
        "15 days past its due date"
    );
    let list = f.aged(OpenItemSide::Receivable, "2030-04-15", AgedBuckets::DEFAULT);
    assert_eq!(
        list.items
            .iter()
            .find(|item| item.number == 3)
            .expect("SJ-3")
            .bucket,
        0,
        "before its due date it is not due"
    );
}

#[test]
fn the_bucket_setting_has_one_stored_form() {
    for good in ["0", "0,30,60,90", "0,15,45", "0,1,2,3,4,5,6,7,8,9,10,11"] {
        assert_eq!(AgedBuckets::parse(good).expect(good).stored(), good);
    }
    for bad in [
        "", "30,60", "0,30,30", "0,60,30", "0, 30", "0,a", "0,,30", "0,030", "-1,5", "0,30,",
        "1,2,3",
    ] {
        assert!(AgedBuckets::parse(bad).is_err(), "{bad:?}");
    }
    assert_eq!(AgedBuckets::default().stored(), AgedBuckets::DEFAULT);
}

#[test]
fn control_figures_as_of_a_date_ignore_what_is_posted_after_it() {
    let mut f = Fixture::new();
    let _ = f.sd();
    let now = ar_control(&f.b.ledger).expect("figures");
    assert!(now.matches(), "{now:?}");
    assert_ne!(now.control_minor, 0);
    let later = control_as_of(&f.b.ledger, OpenItemSide::Receivable, date("2031-01-01"))
        .expect("figures");
    assert_eq!(later, now);
    let before = control_as_of(&f.b.ledger, OpenItemSide::Receivable, date("2000-01-01"))
        .expect("figures");
    assert_eq!((before.control_minor, before.open_items_minor), (0, 0));
    let payable = control_as_of(&f.b.ledger, OpenItemSide::Payable, date("2000-01-01"))
        .expect("figures");
    assert!(payable.matches());
}
