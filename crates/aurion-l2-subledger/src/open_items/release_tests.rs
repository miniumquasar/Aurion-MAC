//! Tests of S11 INV-S11: the release of deferred base and tax by allocation and
//! un-allocation is exact and reversible. The data are SI-9 and CR-A to CR-C of
//! 07_INVARIANTS.md section 3 in minor units; the figures are the invariant's own.

use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::period::{
    LockChange, StatutoryPeriodSpec, StatutoryPeriodState, StatutoryTransition,
    define_statutory_period, set_lock_date, transition_statutory_period, MANUAL_OBLIGATION,
};
use aurion_l1_ledger::posting::{
    DocumentDates, DocumentFilter, DocumentId, DocumentType, ObligationPeriod, ProvenanceFacts,
    TaxRole, list_documents,
};
use aurion_l1_ledger::audit::Reason;
use aurion_money::MoneyText;

use super::*;
use crate::documents::{
    ContactInput, ContactState, DeterminerError, DocumentDraftInput, DraftLine, LineComponent,
    ManualTaxDeterminer, PeriodRequest, PriceMode, ReleaseAccounts, RoundingLevel,
    RoundingModeName, TaxCodeInput, TaxCodeState, TaxDeterminer, TaxRequest, TaxResult,
    list_contacts, list_tax_codes, manual_tax_for_document, post, reverse, save_contact,
    save_draft, save_tax_code,
};
use crate::ids::{AllocationId, ContactId, DraftId, TaxCodeId};
use crate::testing::{Bench, bench, date, key, today, utc};

fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    }
}

/// A determiner that defers the output tax of a sale to the deferred account, as the UK
/// cartridge does under the cash scheme.
struct Deferring {
    deferred: AccountId,
    output: AccountId,
}

impl TaxDeterminer for Deferring {
    fn tax_for_document(&self, request: &TaxRequest) -> Result<TaxResult, DeterminerError> {
        let mut plain = request.clone();
        for line in &mut plain.lines {
            line.cartridge_code = None;
        }
        let mut result = manual_tax_for_document(&plain)?;
        for line in &mut result.lines {
            for entry in &mut line.components {
                if entry.component.role == TaxRole::Output {
                    entry.component.role = TaxRole::DeferredOutput;
                    entry.component.deferred = true;
                    entry.component.rule_version_ids = vec!["tp/1/tp.rate.standard/V1".to_owned()];
                    *entry = LineComponent {
                        component: entry.component.clone(),
                        account: Some(self.deferred),
                    };
                }
            }
        }
        Ok(result)
    }

    fn statutory_period_for(
        &self,
        request: &PeriodRequest,
    ) -> Result<Vec<ObligationPeriod>, DeterminerError> {
        ManualTaxDeterminer.statutory_period_for(request)
    }

    fn release_accounts(&self) -> Result<ReleaseAccounts, DeterminerError> {
        Ok(ReleaseAccounts {
            deferred_output: self.deferred,
            output: self.output,
            deferred_input: self.deferred,
            input: self.output,
        })
    }
}

struct Run {
    b: Bench,
    c1: ContactId,
    t20: TaxCodeId,
    det: Deferring,
    keys: u32,
}

impl Run {
    fn new() -> Run {
        let mut b = bench();
        let at = b.tick();
        save_contact(
            &mut b.ledger,
            &ContactInput {
                country: None,
                tax_identifier: None,
                tax_identifier_state: Default::default(),
                party_kind: Default::default(),
                contact_id: None,
                name: "C1".to_owned(),
                state: ContactState::Active,
            },
            &b.actor,
            at,
        )
        .expect("saves a contact");
        let c1 = list_contacts(&b.ledger).expect("lists").last().expect("one").contact_id;
        let output = b.account("2200");
        let at = b.tick();
        save_tax_code(
            &mut b.ledger,
            &TaxCodeInput {
                cartridge_code: None,
                tax_code_id: None,
                name: "T20".to_owned(),
                rate: "0.20".to_owned(),
                output_account: output,
                input_account: output,
                recoverable_percent: "100".to_owned(),
                rounding_mode: RoundingModeName::HalfUp,
                rounding_level: RoundingLevel::Line,
                state: TaxCodeState::Active,
            },
            &b.actor,
            at,
        )
        .expect("saves a code");
        let t20 = list_tax_codes(&b.ledger).expect("lists").last().expect("one").tax_code_id;
        let det = Deferring {
            deferred: b.account("2210"),
            output,
        };
        Run { b, c1, t20, det, keys: 0 }
    }

    fn next_key(&mut self) -> aurion_l1_ledger::posting::IdempotencyKey {
        self.keys += 1;
        key(&format!("k-{}", self.keys))
    }

    fn post_draft(&mut self, input: DocumentDraftInput) -> Result<DocumentId, DocumentError> {
        let draft: DraftId = save_draft(&mut self.b.ledger, &input, &self.b.actor).expect("saves");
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
            &self.det,
        )
        .map(|receipt| receipt.document_id)
    }

    fn si9(&mut self) -> DocumentId {
        let account = self.b.account("4000");
        self.post_draft(DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: DocumentType::SalesInvoice,
            contact_id: Some(self.c1),
            bank_account: None,
            to_bank_account: None,
            dates: DocumentDates::on(date("2030-02-01")),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: account,
                description: String::new(),
                amount: gbp("100.00"),
                tax_code_id: Some(self.t20),
                quantity: None,
            }],
        })
        .expect("posts SI-9")
    }

    fn receipt(&mut self, on: &str, amount: &str) -> DocumentId {
        let (counter, bank) = (self.b.account("1100"), self.b.account("1000"));
        self.post_draft(DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: DocumentType::CustomerReceipt,
            contact_id: Some(self.c1),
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
        })
        .expect("posts a receipt")
    }

    fn allocate(
        &mut self,
        from: DocumentId,
        to: DocumentId,
        amount: &str,
        on: &str,
    ) -> Result<AllocationReceipt, DocumentError> {
        let k = self.next_key();
        let at = utc(&format!("{on}T12:00:00Z"));
        allocate_with(
            &mut self.b.ledger,
            &AllocationInput {
                from_line: None,
                to_line: None,
                from,
                to,
                amount: gbp(amount),
                date: date(on),
            },
            &self.b.actor,
            &k,
            at,
            &self.det,
        )
    }

    fn unallocate(&mut self, id: AllocationId, on: &str) -> Result<AllocationReceipt, DocumentError> {
        let k = self.next_key();
        let at = utc(&format!("{on}T12:00:00Z"));
        unallocate_with(&mut self.b.ledger, id, &self.b.actor, &k, at, &self.det)
    }

    /// The balance of an account by code.
    fn balance(&self, code: &str) -> i64 {
        let account = self.b.account(code);
        self.b
            .ledger
            .sqlite()
            .query_row(
                "SELECT COALESCE(SUM(amount_minor), 0) FROM l1_posting WHERE account_id = ?1",
                [raw(account).expect("an id")],
                |row| row.get(0),
            )
            .expect("sums")
    }

    /// (base, tax) released by the allocation row, in component order.
    fn released_by(&self, allocation: AllocationId) -> Vec<(i64, i64)> {
        let mut statement = self
            .b
            .ledger
            .sqlite()
            .prepare(
                "SELECT base_minor, tax_minor FROM l2_tax_release WHERE allocation_id = ?1 \
                 ORDER BY release_row_id",
            )
            .expect("prepares");
        statement
            .query_map([allocation.raw()], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("queries")
            .map(|row| row.expect("reads"))
            .collect()
    }

    fn release_documents(&self) -> Vec<(String, String)> {
        list_documents(
            &self.b.ledger,
            &DocumentFilter {
                book_id: aurion_l1_ledger::chart::book(&self.b.ledger).expect("book").book_id,
                document_type: Some(DocumentType::TaxRelease),
                journal_code: None,
                range: None,
            },
        )
        .expect("lists")
        .into_iter()
        .map(|view| (view.journal_code, view.intent.header.dates.date.to_string()))
        .collect()
    }
}

#[test]
fn inv_s11_payment_basis_release_is_exact_and_reversible() {
    let mut run = Run::new();
    let si9 = run.si9();
    // SI-9 defers its tax: Dr 1100 12000, Cr 4000 10000, Cr 2210 2000 (in pence, 120.00 etc.).
    assert_eq!((run.balance("1100"), run.balance("4000"), run.balance("2210")), (12_000, -10_000, -2_000));
    let cr_a = run.receipt("2030-02-10", "40.00");
    let cr_b = run.receipt("2030-02-20", "40.00");
    let cr_c = run.receipt("2030-04-10", "40.00");

    // (1) CR-A on 2030-02-10: base 3333, tax 667, Dr 2210 667, Cr 2200 667.
    let one = run.allocate(cr_a, si9, "40.00", "2030-02-10").expect("step 1");
    assert!(one.tax_release.is_some());
    assert_eq!(run.released_by(one.allocation_id), vec![(3_333, 667)]);
    assert_eq!((run.balance("2210"), run.balance("2200")), (-1_333, -667));
    assert_eq!(run.release_documents(), vec![("GJ".to_owned(), "2030-02-10".to_owned())]);

    // (2) CR-B on 2030-02-20: base 3334, tax 666.
    let two = run.allocate(cr_b, si9, "40.00", "2030-02-20").expect("step 2");
    assert_eq!(run.released_by(two.allocation_id), vec![(3_334, 666)]);

    // (3) Un-allocate CR-B on 2030-02-25: base -3334, tax -666, Dr 2200 666, Cr 2210 666.
    let three = run.unallocate(two.allocation_id, "2030-02-25").expect("step 3");
    assert_eq!(run.released_by(three.allocation_id), vec![(-3_334, -666)]);
    assert_eq!((run.balance("2210"), run.balance("2200")), (-1_333, -667));

    let book = aurion_l1_ledger::chart::book(&run.b.ledger).expect("book").book_id;
    // (4) The statutory period 2030-01-01 to 2030-03-31 is Finalised; the lock date is 2030-03-31.
    let period = define_statutory_period(
        &mut run.b.ledger,
        &StatutoryPeriodSpec {
            book_id: book,
            obligation: MANUAL_OBLIGATION.to_owned(),
            code: "2030-Q1".to_owned(),
            start: date("2030-01-01"),
            end: date("2030-03-31"),
        },
        &run.b.actor,
        utc("2030-04-01T08:00:00Z"),
    )
    .expect("defines the period");
    define_statutory_period(
        &mut run.b.ledger,
        &StatutoryPeriodSpec {
            book_id: book,
            obligation: MANUAL_OBLIGATION.to_owned(),
            code: "2030-Q2".to_owned(),
            start: date("2030-04-01"),
            end: date("2030-06-30"),
        },
        &run.b.actor,
        utc("2030-04-01T08:01:00Z"),
    )
    .expect("defines the next period");
    transition_statutory_period(
        &mut run.b.ledger,
        &StatutoryTransition {
            statutory_period_id: period,
            to: StatutoryPeriodState::Finalised,
            reason: None,
        },
        &run.b.actor,
        utc("2030-04-01T08:02:00Z"),
    )
    .expect("finalises");
    set_lock_date(
        &mut run.b.ledger,
        &LockChange {
            book_id: book,
            date: date("2030-03-31"),
            reason: Some(Reason::new("quarter close").expect("a reason")),
        },
        &run.b.actor,
        utc("2030-04-01T08:03:00Z"),
    )
    .expect("locks");

    // An allocation dated in the locked period is refused (AC30): the lock date must move back
    // first, which takes the person's passphrase.
    assert_eq!(
        run.allocate(cr_b, si9, "40.00", "2030-03-31").expect_err("locked").code(),
        "DateLocked"
    );

    // (5) Allocate CR-B on 2030-04-05: base 3334, tax 666; reference date 2030-02-20, accounting
    // date 2030-04-05 (the payment date is on or before the lock date).
    let five = run.allocate(cr_b, si9, "40.00", "2030-04-05").expect("step 5");
    assert_eq!(run.released_by(five.allocation_id), vec![(3_334, 666)]);
    let reference: String = run
        .b
        .ledger
        .sqlite()
        .query_row(
            "SELECT reference_date FROM l2_tax_release WHERE allocation_id = ?1",
            [five.allocation_id.raw()],
            |row| row.get(0),
        )
        .expect("a row");
    assert_eq!(reference, "2030-02-20");
    assert_eq!(run.release_documents().last().expect("one").1, "2030-04-05");

    // (6) Allocate CR-C on 2030-04-10: base 3333, tax 667; nothing is deferred any more.
    let six = run.allocate(cr_c, si9, "40.00", "2030-04-10").expect("step 6");
    assert_eq!(run.released_by(six.allocation_id), vec![(3_333, 667)]);
    assert_eq!((run.balance("2210"), run.balance("2200")), (0, -2_000));
    assert_eq!(run.release_documents().last().expect("one").1, "2030-04-10");

    // (7) One more minor unit from CR-C: ExceedsOpenAmount, nothing written.
    let before = run.release_documents().len();
    assert_eq!(
        run.allocate(cr_c, si9, "0.01", "2030-04-10").expect_err("nothing open").code(),
        "ExceedsOpenAmount"
    );
    assert_eq!(run.release_documents().len(), before);

    // (8) A TaxRelease is never reversed.
    let first_release = list_documents(
        &run.b.ledger,
        &DocumentFilter {
            book_id: aurion_l1_ledger::chart::book(&run.b.ledger).expect("book").book_id,
            document_type: Some(DocumentType::TaxRelease),
            journal_code: None,
            range: None,
        },
    )
    .expect("lists")[0]
        .document_id;
    let k = run.next_key();
    let at = run.b.tick();
    let refused = reverse(&mut run.b.ledger, first_release, None, &run.b.actor, &k, at, &run.det);
    assert_eq!(refused.expect_err("not reversible").code(), "TaxReleaseNotReversible");
}

#[test]
fn a_vault_with_nothing_deferred_posts_no_release() {
    let mut run = Run::new();
    // A receipt and an invoice under the manual determiner: no deferred component.
    let account = run.b.account("4000");
    let plain = Deferring {
        deferred: run.b.account("2210"),
        output: run.b.account("2200"),
    };
    let draft = save_draft(
        &mut run.b.ledger,
        &DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: DocumentType::SalesInvoice,
            contact_id: Some(run.c1),
            bank_account: None,
            to_bank_account: None,
            dates: DocumentDates::on(date("2030-02-01")),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: account,
                description: String::new(),
                amount: gbp("100.00"),
                tax_code_id: Some(run.t20),
                quantity: None,
            }],
        },
        &run.b.actor,
    )
    .expect("saves");
    let k = run.next_key();
    let at = run.b.tick();
    let provenance = ProvenanceFacts::authored(&run.b.actor, at);
    let si = post(
        &mut run.b.ledger,
        draft,
        &provenance,
        &run.b.actor,
        &k,
        at,
        today(),
        &ManualTaxDeterminer,
    )
    .expect("posts")
    .document_id;
    run.det = plain;
    let cr = run.receipt("2030-02-10", "40.00");
    let made = run.allocate(cr, si, "40.00", "2030-02-10").expect("allocates");
    assert!(made.tax_release.is_none());
    assert!(run.release_documents().is_empty());
}

/// A determiner with no release accounts: a deferred document cannot post its release.
struct Broken;

impl TaxDeterminer for Broken {
    fn tax_for_document(&self, _request: &TaxRequest) -> Result<TaxResult, DeterminerError> {
        Err(DeterminerError::UnsupportedTreatment)
    }

    fn statutory_period_for(
        &self,
        request: &PeriodRequest,
    ) -> Result<Vec<ObligationPeriod>, DeterminerError> {
        ManualTaxDeterminer.statutory_period_for(request)
    }
}

/// INV-L17 from S11: an allocation whose TaxRelease cannot be committed writes no allocation
/// row, no release and no audit row, and the open amounts do not move.
#[test]
fn inv_l17_an_allocation_whose_release_fails_writes_nothing() {
    let mut run = Run::new();
    let si9 = run.si9();
    let cr = run.receipt("2030-02-10", "40.00");
    let count = |run: &Run, table: &str| -> i64 {
        run.b
            .ledger
            .sqlite()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0))
            .expect("counts")
    };
    let (allocations, releases, audit) = (
        count(&run, "l2_allocation"),
        count(&run, "l2_tax_release"),
        count(&run, "l1_audit_event"),
    );
    let k = run.next_key();
    let at = utc("2030-02-10T12:00:00Z");
    let refused = allocate_with(
        &mut run.b.ledger,
        &AllocationInput {
            from_line: None,
            to_line: None,
            from: cr,
            to: si9,
            amount: gbp("40.00"),
            date: date("2030-02-10"),
        },
        &run.b.actor,
        &k,
        at,
        &Broken,
    );
    assert_eq!(refused.expect_err("no release accounts").code(), "UnsupportedTreatment");
    assert_eq!(count(&run, "l2_allocation"), allocations);
    assert_eq!(count(&run, "l2_tax_release"), releases);
    assert_eq!(count(&run, "l1_audit_event"), audit);
    // The same allocation then works with the real determiner and takes the next numbers.
    let made = run.allocate(cr, si9, "40.00", "2030-02-10").expect("allocates");
    assert!(made.tax_release.is_some());
}

#[test]
fn ac23_the_cash_scheme_exit_releases_what_is_outstanding_once() {
    let mut run = Run::new();
    let si9 = run.si9();
    let cr_a = run.receipt("2030-02-10", "40.00");
    run.allocate(cr_a, si9, "40.00", "2030-02-10").expect("part paid");
    let book = aurion_l1_ledger::chart::book(&run.b.ledger).expect("book").book_id;
    define_statutory_period(
        &mut run.b.ledger,
        &StatutoryPeriodSpec {
            book_id: book,
            obligation: MANUAL_OBLIGATION.to_owned(),
            code: "2030-Q1".to_owned(),
            start: date("2030-01-01"),
            end: date("2030-03-31"),
        },
        &run.b.actor,
        utc("2030-04-01T08:00:00Z"),
    )
    .expect("defines the period");
    let key = run.next_key();
    let at = run.b.tick();
    assert_eq!(
        exit_cash_scheme(&mut run.b.ledger, &run.det, date("2030-03-30"), &run.b.actor, &key, at)
            .expect_err("not a period end")
            .code(),
        "ExitNotAtPeriodEnd"
    );
    // On the period end the 1333 of output tax still deferred moves from 2210 to 2200.
    assert_eq!(exit_cash_scheme(&mut run.b.ledger, &run.det, date("2030-03-31"), &run.b.actor, &key, at), Ok(1));
    assert_eq!((run.balance("2210"), run.balance("2200")), (0, -2_000));
    // A later payment releases nothing more, and a second exit finds nothing outstanding.
    let cr_b = run.receipt("2030-04-10", "40.00");
    assert!(run.allocate(cr_b, si9, "40.00", "2030-04-10").expect("paid more").tax_release.is_none());
    assert_eq!((run.balance("2210"), run.balance("2200")), (0, -2_000));
    let key = run.next_key();
    let at = run.b.tick();
    assert_eq!(exit_cash_scheme(&mut run.b.ledger, &run.det, date("2030-03-31"), &run.b.actor, &key, at), Ok(0));
}
