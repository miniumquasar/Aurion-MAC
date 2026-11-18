//! The checks of S04: INV-A05, INV-L09, INV-L17, INV-S01, INV-S02 and INV-S10,
//! and the S04 cases of INV-L16, written from the rows of 07_INVARIANTS.md.
//!
//! Each check works on a fresh temporary vault with CH saved, as the built-in
//! Owner, with the current date 2030-12-31 (07 section 3). The data are the
//! contacts C1 and C2, the tax codes T20 and T5 (HalfUp, rounding level Line,
//! output and input account 2200) and the set SD: SI-1 2030-02-01, C1, net
//! 100000, T20 and SI-2 2030-02-10, C2, net 50000, T5. Every commit is followed
//! by the zero trial balance of INV-L02 and by INV-S02, which the blueprint
//! re-checks after every commit of S04 to S06.

use aurion_l1_ledger::audit::AuditAction;
use aurion_l1_ledger::fixtures::FaultPoint;
use aurion_l1_ledger::posting::{
    CommitReceipt, CommitRequest, DocumentDates, DocumentId, DocumentIntent, DocumentType, DocumentView, IntentHeader,
    IntentLine, LayerTag, PostingLine, ProvenanceFacts, validate, with_unit,
};
use aurion_l1_ledger::{LedgerError, UtcTimestamp};
use aurion_l2_subledger::documents::{
    self, ContactInput, ContactState, DocumentDraftInput, DraftLine, FlatRate, LineAmount, ManualTaxDeterminer,
    PriceMode, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, tax_for_lines,
};
use aurion_l2_subledger::ids::{ContactId, DraftId, TaxCodeId};
use aurion_l2_subledger::open_items::{ArControl, OpenItemQuery, OpenItemSide, ar_control, list_open_items};
use aurion_l2_subledger::DocumentError;
use aurion_money::{Decimal, Money, MoneyText};

use crate::harness::{Binding, Slice};
use crate::ledger_checks::{Bench, INSERT_ONLY, current, date, dump, key, must_abort, raw_id};
use crate::test_data;

/// The bindings of the S04 rows.
pub const BINDINGS: &[Binding] = &[
    Binding { id: "INV-A05", check: inv_a05 },
    Binding { id: "INV-L09", check: inv_l09 },
    Binding { id: "INV-L17", check: inv_l17 },
    Binding { id: "INV-S01", check: inv_s01 },
    Binding { id: "INV-S02", check: inv_s02 },
    Binding { id: "INV-S10", check: inv_s10 },
];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

const MANUAL: ManualTaxDeterminer = ManualTaxDeterminer;

fn gbp(text: &str) -> MoneyText {
    MoneyText { text: text.to_owned(), currency: test_data::CURRENCY.to_owned() }
}

fn code_of(error: &DocumentError) -> String {
    error.code().to_owned()
}

/// The data of S04 on a fresh ledger with CH.
struct Sales {
    bench: Bench,
    c1: ContactId,
    c2: ContactId,
    t20: TaxCodeId,
    t5: TaxCodeId,
    /// How many keys have been handed out.
    keys: u32,
}

impl Sales {
    fn new() -> Result<Sales, String> {
        let mut bench = Bench::with_ch()?;
        let c1 = Self::contact(&mut bench, "C1")?;
        let c2 = Self::contact(&mut bench, "C2")?;
        let t20 = Self::tax_code(&mut bench, "T20", "0.20", RoundingModeName::HalfUp, RoundingLevel::Line)?;
        let t5 = Self::tax_code(&mut bench, "T5", "0.05", RoundingModeName::HalfUp, RoundingLevel::Line)?;
        Ok(Sales { bench, c1, c2, t20, t5, keys: 0 })
    }

    fn contact(bench: &mut Bench, name: &str) -> Result<ContactId, String> {
        let utc = bench.tick()?;
        let (ledger, actor) = bench.session()?.parts();
        let input = ContactInput { contact_id: None, name: name.to_owned(), state: ContactState::Active };
        documents::save_contact(ledger, &input, actor, utc).map_err(|error| format!("saving contact {name}: {error}"))?;
        let all = documents::list_contacts(ledger).map_err(|error| format!("listing contacts: {error}"))?;
        all.last().map(|view| view.contact_id).ok_or_else(|| "no contact was saved".to_owned())
    }

    fn tax_code(
        bench: &mut Bench,
        name: &str,
        rate: &str,
        mode: RoundingModeName,
        level: RoundingLevel,
    ) -> Result<TaxCodeId, String> {
        let utc = bench.tick()?;
        let tax = bench.account("2200")?;
        let (ledger, actor) = bench.session()?.parts();
        let input = TaxCodeInput {
            tax_code_id: None,
            name: name.to_owned(),
            rate: rate.to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: "100".to_owned(),
            rounding_mode: mode,
            rounding_level: level,
            state: TaxCodeState::Active,
        };
        documents::save_tax_code(ledger, &input, actor, utc).map_err(|error| format!("saving tax code {name}: {error}"))?;
        let all = documents::list_tax_codes(ledger).map_err(|error| format!("listing tax codes: {error}"))?;
        all.last().map(|view| view.tax_code_id).ok_or_else(|| "no tax code was saved".to_owned())
    }

    fn next_key(&mut self, label: &str) -> String {
        self.keys += 1;
        format!("{label}-{}", self.keys)
    }

    /// A sales-invoice draft with one line per amount, all on 4000.
    fn draft(
        &mut self,
        on: &str,
        who: Option<ContactId>,
        mode: PriceMode,
        code: TaxCodeId,
        amounts: &[&str],
    ) -> Result<DraftId, String> {
        let sales = self.bench.account("4000")?;
        let lines = amounts
            .iter()
            .map(|amount| DraftLine {
                account_id: sales,
                description: String::new(),
                amount: gbp(amount),
                tax_code_id: Some(code),
            })
            .collect();
        let input = DocumentDraftInput {
            draft_id: None,
            document_type: DocumentType::SalesInvoice,
            contact_id: who,
            dates: DocumentDates::on(date(on)?),
            price_mode: mode,
            narrative: "Invoice".to_owned(),
            lines,
        };
        let (ledger, actor) = self.bench.session()?.parts();
        documents::save_draft(ledger, &input, actor).map_err(|error| format!("saving a draft: {error}"))
    }

    /// Posts a draft: the kernel's result; a commit is followed by the zero
    /// trial balance and by INV-S02.
    fn try_post(&mut self, draft: DraftId) -> Result<Result<CommitReceipt, DocumentError>, String> {
        let posting_key = key(&self.next_key("post"))?;
        let utc = self.bench.tick()?;
        let today = current()?;
        let (ledger, actor) = self.bench.session()?.parts();
        let provenance = ProvenanceFacts::authored(actor, utc);
        let result = documents::post(ledger, draft, &provenance, actor, &posting_key, utc, today, &MANUAL);
        if result.is_ok() {
            self.after_commit()?;
        }
        Ok(result)
    }

    fn post(&mut self, draft: DraftId) -> Result<CommitReceipt, String> {
        self.try_post(draft)?.map_err(|error| format!("posting a draft: {error}"))
    }

    fn try_reverse(&mut self, document: DocumentId) -> Result<Result<CommitReceipt, DocumentError>, String> {
        let reverse_key = key(&self.next_key("reverse"))?;
        let utc = self.bench.tick()?;
        let (ledger, actor) = self.bench.session()?.parts();
        let result = documents::reverse(ledger, document, None, actor, &reverse_key, utc, &MANUAL);
        if result.is_ok() {
            self.after_commit()?;
        }
        Ok(result)
    }

    fn after_commit(&mut self) -> Result<(), String> {
        self.bench.total_is_zero()?;
        let control = self.ar()?;
        ensure!(
            control.matches(),
            "INV-S02: the AR control account is {} and the open items sum to {}",
            control.control_minor,
            control.open_items_minor
        );
        Ok(())
    }

    fn ar(&mut self) -> Result<ArControl, String> {
        ar_control(self.bench.ledger()?).map_err(|error| format!("the AR control figures: {error}"))
    }

    /// SD: SI-1 and SI-2.
    fn sd(&mut self) -> Result<(CommitReceipt, CommitReceipt), String> {
        let (c1, c2, t20, t5) = (self.c1, self.c2, self.t20, self.t5);
        let one = self.draft("2030-02-01", Some(c1), PriceMode::Exclusive, t20, &["1000.00"])?;
        let first = self.post(one)?;
        let two = self.draft("2030-02-10", Some(c2), PriceMode::Exclusive, t5, &["500.00"])?;
        let second = self.post(two)?;
        Ok((first, second))
    }

    fn view(&mut self, receipt: &CommitReceipt) -> Result<DocumentView, String> {
        self.bench.document(receipt.document_id)
    }

    fn open_items(&mut self, who: Option<ContactId>) -> Result<Vec<(i64, i64)>, String> {
        let query = OpenItemQuery { side: OpenItemSide::Receivable, contact_id: who };
        let items = list_open_items(self.bench.ledger()?, &query).map_err(|error| format!("the open items: {error}"))?;
        items
            .iter()
            .map(|item| {
                let open = aurion_money::parse(&item.open).map_err(|error| format!("an open amount: {error}"))?;
                Ok((item.number, open.minor))
            })
            .collect()
    }
}

/// INV-S02 ar_control_equals_open_items: SD posted; 1100 and the open items
/// are 172500 on both sides (C1 120000, C2 52500); after SI-2 is reversed
/// through `l2.documents.reverse`, 120000 on both sides.
pub fn inv_s02(_slice: Slice) -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (first, second) = sales.sd()?;
    let one = sales.view(&first)?;
    let postings = sales.bench.postings_of(&one);
    ensure!(
        postings == [("1100".to_owned(), 120_000), ("4000".to_owned(), -100_000), ("2200".to_owned(), -20_000)],
        "SI-1 posts {postings:?}, not Dr 1100 120000, Cr 4000 100000, Cr 2200 20000"
    );
    let two = sales.view(&second)?;
    let postings = sales.bench.postings_of(&two);
    ensure!(
        postings == [("1100".to_owned(), 52_500), ("4000".to_owned(), -50_000), ("2200".to_owned(), -2_500)],
        "SI-2 posts {postings:?}, not Dr 1100 52500, Cr 4000 50000, Cr 2200 2500"
    );
    let control = sales.ar()?;
    ensure!(
        (control.control_minor, control.open_items_minor) == (172_500, 172_500),
        "the AR control account is {} and the open items {}, not 172500 on both sides",
        control.control_minor,
        control.open_items_minor
    );
    let (c1, c2) = (sales.c1, sales.c2);
    ensure!(sales.open_items(Some(c1))? == [(1, 120_000)], "C1's open items are not SJ 1 for 120000");
    ensure!(sales.open_items(Some(c2))? == [(2, 52_500)], "C2's open items are not SJ 2 for 52500");

    sales
        .try_reverse(second.document_id)?
        .map_err(|error| format!("reversing SI-2: {error}"))?;
    let control = sales.ar()?;
    ensure!(
        (control.control_minor, control.open_items_minor) == (120_000, 120_000),
        "after the reversal the AR control account is {} and the open items {}, not 120000 on both sides",
        control.control_minor,
        control.open_items_minor
    );
    ensure!(sales.open_items(None)? == [(1, 120_000)], "only SI-1 is open after the reversal");
    Ok(())
}

/// INV-S10 control_accounts_reject_manual_journals: a manual journal on 1100 is
/// refused with `ControlAccountRule` and writes nothing; SI-1 posts to 1100; a
/// manual journal on the Tax control account 2200 commits.
pub fn inv_s10(_slice: Slice) -> Result<(), String> {
    let mut sales = Sales::new()?;
    let ar_journal = sales.bench.input("2030-02-01", &[("1100", "100.00"), ("4000", "-100.00")], "AR journal")?;
    let draft = sales.bench.save_draft(&ar_journal)?;
    let before = sales.bench.row_counts()?;
    let refused = sales.bench.try_post(draft, "s10-ar")?;
    ensure!(
        refused.as_ref().err().map(LedgerError::code) == Some("ControlAccountRule"),
        "a manual journal on 1100 returns {}, not ControlAccountRule",
        refused.map_or_else(|error| error.code().to_owned(), |_| "success".to_owned())
    );
    ensure!(sales.bench.row_counts()? == before, "the refused manual journal wrote rows");

    let (c1, t20) = (sales.c1, sales.t20);
    let invoice = sales.draft("2030-02-01", Some(c1), PriceMode::Exclusive, t20, &["1000.00"])?;
    let receipt = sales.post(invoice)?;
    let view = sales.view(&receipt)?;
    let postings = sales.bench.postings_of(&view);
    ensure!(postings.iter().any(|(code, amount)| code == "1100" && *amount == 120_000), "SI-1 does not post to 1100: {postings:?}");

    let tax_journal = sales.bench.input("2030-02-02", &[("2200", "10.00"), ("6000", "-10.00")], "Tax journal")?;
    let draft = sales.bench.save_draft(&tax_journal)?;
    let committed = sales.bench.try_post(draft, "s10-tax")?;
    ensure!(committed.is_ok(), "a manual journal on 2200 is refused: {committed:?}");
    sales.after_commit()
}

/// INV-L09 document_numbers_are_gapless: SD posted as SJ 1 and 2; an invoice with
/// no contact is refused and takes no number; a draft left unposted takes none;
/// the valid invoice is 3; a ManualJournal is numbered in GJ; every journal
/// runs 1 to n.
pub fn inv_l09(_slice: Slice) -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (first, second) = sales.sd()?;
    ensure!(
        (first.journal_code.as_str(), first.number, second.journal_code.as_str(), second.number) == ("SJ", 1, "SJ", 2),
        "SD is numbered {} {} and {} {}, not SJ 1 and SJ 2",
        first.journal_code,
        first.number,
        second.journal_code,
        second.number
    );
    let (c1, t20) = (sales.c1, sales.t20);
    let before = sales.bench.row_counts()?;
    let orphan = sales.draft("2030-02-11", None, PriceMode::Exclusive, t20, &["10.00"])?;
    let refused = sales.try_post(orphan)?;
    ensure!(
        refused.as_ref().err().map(DocumentError::code) == Some("ShapeInvalid"),
        "an invoice with no contact returns {}, not ShapeInvalid",
        refused.map_or_else(|error| code_of(&error), |_| "success".to_owned())
    );
    ensure!(sales.bench.row_counts()? == before, "the refused invoice wrote rows");
    let _left_unposted = sales.draft("2030-02-12", Some(c1), PriceMode::Exclusive, t20, &["20.00"])?;
    let valid = sales.draft("2030-02-13", Some(c1), PriceMode::Exclusive, t20, &["30.00"])?;
    let third = sales.post(valid)?;
    ensure!((third.journal_code.as_str(), third.number) == ("SJ", 3), "the valid invoice is {} {}, not SJ 3", third.journal_code, third.number);
    let (_, journal) = sales.bench.post(&test_data::J2, "l09-j2")?;
    ensure!(
        (journal.journal_code.as_str(), journal.number) == ("GJ", 1),
        "the ManualJournal is {} {}, not GJ 1",
        journal.journal_code,
        journal.number
    );
    let mut per_journal: std::collections::BTreeMap<String, Vec<i64>> = std::collections::BTreeMap::new();
    for document in sales.bench.documents()? {
        per_journal.entry(document.journal_code.clone()).or_default().push(document.number);
    }
    for (code, mut numbers) in per_journal {
        numbers.sort_unstable();
        let expected: Vec<i64> = (1..=i64::try_from(numbers.len()).map_err(|_| "too many documents".to_owned())?).collect();
        ensure!(numbers == expected, "journal {code} runs {numbers:?}, not 1 to n without a gap");
    }
    Ok(())
}

/// INV-A05 layer_writes_only_its_own_tables: inside an L2 unit a write to an `l1_`
/// table is refused (`UnitRefused`, `ForeignTablePrefix`, nothing written); a
/// write to an `l2_` table and the reversal of SI-2 through
/// `l2.documents.reverse` commit together; inside an L1 unit a write to an
/// `l2_` table is refused.
pub fn inv_a05(_slice: Slice) -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (_, second) = sales.sd()?;
    let digest = sales.bench.digest()?;
    let counts = sales.bench.row_counts()?;
    let utc = sales.bench.tick()?;

    let (ledger, actor) = sales.bench.session()?.parts();
    let refused = with_unit(ledger, actor, LayerTag::L2, |unit| {
        unit.sql().execute("DELETE FROM l1_document WHERE document_id = 0", [])?;
        Ok::<_, DocumentError>(())
    });
    refusal(&refused, "an L2 unit writing an l1_ table")?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let refused = with_unit(ledger, actor, LayerTag::L1, |unit| {
        unit.sql().execute("DELETE FROM l2_contact WHERE contact_id = 0", [])?;
        Ok::<_, DocumentError>(())
    });
    refusal(&refused, "an L1 unit writing an l2_ table")?;
    ensure!(sales.bench.digest()? == digest, "D changed after the refused units");
    ensure!(sales.bench.row_counts()? == counts, "the refused units wrote rows");

    // The own-prefix write and the reversal through the L1 function commit together.
    let contacts_before = sales.bench.count("SELECT COUNT(*) FROM l2_contact")?;
    let reverse_key = key("a05-reverse")?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let reversed = with_unit(ledger, actor, LayerTag::L2, |unit| {
        unit.sql().execute("INSERT INTO l2_contact (book_id) VALUES (1)", [])?;
        documents::reverse_in(unit, second.document_id, None, &reverse_key, utc, &MANUAL)
    })
    .map_err(|error| format!("the own-prefix write with the reversal: {error}"))?;
    ensure!(reversed.journal_code == "SJ" && reversed.number == 3, "the reversal is {} {}, not SJ 3", reversed.journal_code, reversed.number);
    ensure!(
        sales.bench.count("SELECT COUNT(*) FROM l2_contact")? == contacts_before + 1,
        "the own-prefix write did not commit with the reversal"
    );
    sales.after_commit()
}

fn refusal<T: std::fmt::Debug>(result: &Result<T, DocumentError>, what: &str) -> Result<(), String> {
    match result {
        Err(DocumentError::Ledger(LedgerError::UnitRefused(blockers)))
            if !blockers.is_empty() && blockers.iter().all(|blocker| blocker.code == "ForeignTablePrefix") =>
        {
            Ok(())
        }
        other => Err(format!("{what} returns {other:?}, not UnitRefused with ForeignTablePrefix")),
    }
}

/// A manual journal Dr 6000 5000, Cr 1010 5000 as an intent, for a unit body.
fn manual_journal_intent(sales: &mut Sales) -> Result<DocumentIntent, String> {
    let (rent, cash) = (sales.bench.account("6000")?, sales.bench.account("1010")?);
    let book_id = sales.bench.fresh.session.book_id;
    Ok(DocumentIntent {
        header: IntentHeader {
            document_type: DocumentType::ManualJournal,
            book_id,
            dates: DocumentDates::on(date("2030-02-15")?),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "Rent".to_owned(),
        },
        lines: vec![
            IntentLine { account_id: rent, amount_minor: 5000, narrative: None },
            IntentLine { account_id: cash, amount_minor: -5000, narrative: None },
        ],
        postings: vec![
            PostingLine { account_id: rent, amount_minor: 5000 },
            PostingLine { account_id: cash, amount_minor: -5000 },
        ],
        tax_components: Vec::new(),
    })
}

/// INV-L17 unit_of_work_is_all_or_nothing: one unit tagged L2 posts SI-2 through
/// `l2.documents.post_in`, commits a manual journal and ends in a fixture step.
/// With a failure injected after step 1, after step 2 and at step 3 the unit
/// returns `UnitRefused` naming the fault, and no document, number or audit
/// row from any step remains; the clean run commits both.
pub fn inv_l17(_slice: Slice) -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (c1, t20) = (sales.c1, sales.t20);
    let first = sales.draft("2030-02-01", Some(c1), PriceMode::Exclusive, t20, &["1000.00"])?;
    sales.post(first)?;
    let second = sales.draft("2030-02-10", Some(sales.c2), PriceMode::Exclusive, sales.t5, &["500.00"])?;
    let intent = manual_journal_intent(&mut sales)?;
    let today = current()?;

    let digest = sales.bench.digest()?;
    let counts = sales.bench.row_counts()?;
    let open = sales.open_items(None)?;
    let tail = sales.bench.events()?.last().map(|event| event.seq);

    for point in [FaultPoint::UnitAfterStep(1), FaultPoint::UnitAfterStep(2), FaultPoint::UnitAfterStep(3)] {
        let outcome = unit_run(&mut sales, second, intent.clone(), today, Some(point))?;
        match &outcome {
            Err(DocumentError::Ledger(LedgerError::UnitRefused(blockers))) if !blockers.is_empty() => {}
            other => return Err(format!("{point:?}: the unit returns {other:?}, not UnitRefused naming the fault")),
        }
        ensure!(sales.bench.digest()? == digest, "{point:?}: D changed");
        ensure!(sales.bench.row_counts()? == counts, "{point:?}: rows remain from a step");
        ensure!(sales.open_items(None)? == open, "{point:?}: the open items changed");
        ensure!(sales.bench.events()?.last().map(|event| event.seq) == tail, "{point:?}: the audit tail changed");
    }

    let committed = unit_run(&mut sales, second, intent, today, None)?.map_err(|error| format!("the clean run: {error}"))?;
    let (invoice, journal) = committed;
    ensure!((invoice.journal_code.as_str(), invoice.number) == ("SJ", 2), "SI-2 is {} {}, not SJ 2", invoice.journal_code, invoice.number);
    ensure!((journal.journal_code.as_str(), journal.number) == ("GJ", 1), "the journal is {} {}, not GJ 1", journal.journal_code, journal.number);
    ensure!(journal.audit_seq == invoice.audit_seq + 1, "the two DOCUMENT_POSTED rows are not contiguous");
    let posted: Vec<i64> = sales
        .bench
        .events()?
        .iter()
        .filter(|event| event.action.as_str() == AuditAction::DOCUMENT_POSTED)
        .map(|event| event.seq)
        .collect();
    ensure!(posted.ends_with(&[invoice.audit_seq, journal.audit_seq]), "the DOCUMENT_POSTED rows are {posted:?}");
    sales.after_commit()
}

/// One run of the L17 unit, with a fault armed or not.
fn unit_run(
    sales: &mut Sales,
    draft: DraftId,
    intent: DocumentIntent,
    today: aurion_l1_ledger::posting::CurrentDate,
    fault: Option<FaultPoint>,
) -> Result<Result<(CommitReceipt, CommitReceipt), DocumentError>, String> {
    let (invoice_key, journal_key) = (key("l17-invoice")?, key("l17-journal")?);
    let utc: UtcTimestamp = sales.bench.tick()?;
    let (ledger, actor) = sales.bench.session()?.parts();
    if let Some(point) = fault {
        ledger.arm(point);
    }
    let provenance = ProvenanceFacts::authored(actor, utc);
    Ok(with_unit(ledger, actor, LayerTag::L2, |unit| {
        let invoice = documents::post_in(unit, draft, &provenance, &invoice_key, utc, today, &MANUAL)?;
        unit.step_done()?;
        let validated = validate(unit, intent, today)?;
        let journal = unit.commit(&CommitRequest { intent: validated, provenance: provenance.clone() }, &journal_key, utc)?;
        unit.step_done()?;
        // Step 3: the fixture step that the failure is injected at.
        unit.step_done()?;
        Ok::<_, DocumentError>((invoice, journal))
    }))
}

// ---- INV-S01 --------------------------------------------------------------------

const MODES: [RoundingModeName; 6] = [
    RoundingModeName::HalfUp,
    RoundingModeName::HalfEven,
    RoundingModeName::Down,
    RoundingModeName::Up,
    RoundingModeName::Floor,
    RoundingModeName::Ceiling,
];

fn money(minor: i64) -> Result<Money, String> {
    let currency = aurion_money::currency(test_data::CURRENCY).map_err(|error| format!("the currency: {error}"))?;
    Ok(Money { minor, currency })
}

/// INV-S01 tax_inclusive_and_exclusive_match_in_minor_units, for the manual
/// codes: the sweep over every net from 1 to 20000, for every rounding mode, at
/// line level and at document level (two lines of N, the inclusive twin's line
/// grosses being the exclusive line grosses), then the named cases posted as
/// invoices.
pub fn inv_s01(_slice: Slice) -> Result<(), String> {
    for rate_text in ["0.20", "0.05"] {
        let rate: Decimal = rate_text.parse().map_err(|_| format!("{rate_text} is not a rate"))?;
        for mode in MODES {
            for level in [RoundingLevel::Line, RoundingLevel::Document] {
                let codes = [FlatRate { rate, mode: mode.to_money(), level }];
                for net in 1..=20_000_i64 {
                    sweep_one(&codes, net, rate_text, mode, level)?;
                }
            }
        }
    }
    named_cases()
}

fn sweep_one(codes: &[FlatRate], net: i64, rate: &str, mode: RoundingModeName, level: RoundingLevel) -> Result<(), String> {
    let at = || format!("rate {rate}, {mode:?}, {level:?}, N {net}");
    let slip = |error: aurion_l2_subledger::documents::TaxError| format!("{}: {error:?}", at());
    let line = |amount: Money| LineAmount { amount, code: 0 };
    let n = money(net)?;
    let exclusive = tax_for_lines(codes, &[line(n)], PriceMode::Exclusive).map_err(slip)?;
    let inclusive = tax_for_lines(codes, &[line(exclusive[0].gross)], PriceMode::Inclusive).map_err(slip)?;
    ensure!(
        (exclusive[0].net, exclusive[0].tax, exclusive[0].gross) == (inclusive[0].net, inclusive[0].tax, inclusive[0].gross),
        "{}: exclusive {:?} and inclusive {:?} differ",
        at(),
        exclusive[0],
        inclusive[0]
    );
    // Two lines of N: the document tax, nets and grosses agree.
    let exclusive = tax_for_lines(codes, &[line(n), line(n)], PriceMode::Exclusive).map_err(slip)?;
    let grosses = [line(exclusive[0].gross), line(exclusive[1].gross)];
    let inclusive = tax_for_lines(codes, &grosses, PriceMode::Inclusive).map_err(slip)?;
    for index in 0..2 {
        ensure!(
            (exclusive[index].net, exclusive[index].tax, exclusive[index].gross)
                == (inclusive[index].net, inclusive[index].tax, inclusive[index].gross),
            "{}: line {index} exclusive {:?} and inclusive {:?} differ",
            at(),
            exclusive[index],
            inclusive[index]
        );
    }
    Ok(())
}

/// What a posted invoice came to: its postings and its component amounts.
struct Posted {
    postings: Vec<(String, i64)>,
    components: Vec<(i64, i64)>,
}

/// One named case: the exclusive invoice and its inclusive twin are posted and
/// must have equal postings and components, with the expected tax per line.
fn named_pair(
    sales: &mut Sales,
    name: &str,
    code: TaxCodeId,
    exclusive: &[&str],
    inclusive: &[&str],
    tax: &[i64],
    gross: i64,
) -> Result<(), String> {
    let c1 = sales.c1;
    let mut posted = Vec::new();
    for (mode, amounts) in [(PriceMode::Exclusive, exclusive), (PriceMode::Inclusive, inclusive)] {
        let draft = sales.draft("2030-02-01", Some(c1), mode, code, amounts)?;
        let receipt = sales.post(draft)?;
        let view = sales.view(&receipt)?;
        posted.push(Posted {
            postings: sales.bench.postings_of(&view),
            components: view
                .intent
                .tax_components
                .iter()
                .map(|entry| (entry.component.base_minor, entry.component.tax_minor))
                .collect(),
        });
    }
    ensure!(posted[0].postings == posted[1].postings, "{name}: the postings differ: {:?} and {:?}", posted[0].postings, posted[1].postings);
    ensure!(posted[0].components == posted[1].components, "{name}: the components differ: {:?} and {:?}", posted[0].components, posted[1].components);
    let taxes: Vec<i64> = posted[0].components.iter().map(|(_, tax)| *tax).collect();
    ensure!(taxes == tax, "{name}: the tax per line is {taxes:?}, not {tax:?}");
    let ar: i64 = posted[0].postings.iter().filter(|(code, _)| code == "1100").map(|(_, amount)| *amount).sum();
    ensure!(ar == gross, "{name}: the gross is {ar}, not {gross}");
    Ok(())
}

fn named_cases() -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (t20, t5) = (sales.t20, sales.t5);
    // HalfUp: T20 N 1003: tax 201, G 1204; T5 N 1010: tax 51, G 1061.
    named_pair(&mut sales, "T20 1003", t20, &["10.03"], &["12.04"], &[201], 1204)?;
    named_pair(&mut sales, "T5 1010", t5, &["10.10"], &["10.61"], &[51], 1061)?;
    // HalfEven: T5 N 1010: tax 50, G 1060.
    let even = Sales::tax_code(&mut sales.bench, "T5E", "0.05", RoundingModeName::HalfEven, RoundingLevel::Line)?;
    named_pair(&mut sales, "T5 half-even 1010", even, &["10.10"], &["10.60"], &[50], 1060)?;
    // Document level, HalfUp: T20 lines 1003 and 1003: tax 401 (line level 402),
    // components [201, 200], G 2407; the twin's line grosses are 1204 and 1203.
    let t20d = Sales::tax_code(&mut sales.bench, "T20D", "0.20", RoundingModeName::HalfUp, RoundingLevel::Document)?;
    named_pair(&mut sales, "T20 document 1003+1003", t20d, &["10.03", "10.03"], &["12.04", "12.03"], &[201, 200], 2407)?;
    // T5 lines 1010 and 1010: tax 101 (line level 102), components [51, 50], G 2121;
    // the twin's line grosses are 1061 and 1060.
    let t5d = Sales::tax_code(&mut sales.bench, "T5D", "0.05", RoundingModeName::HalfUp, RoundingLevel::Document)?;
    named_pair(&mut sales, "T5 document 1010+1010", t5d, &["10.10", "10.10"], &["10.61", "10.60"], &[51, 50], 2121)
}

// ---- INV-L16, the cases of S04 ----------------------------------------------------

/// INV-L16 from S04: after SI-1 is posted, C1 is archived and T5 retired by new
/// version rows, each with one `MASTER_DATA_CHANGED` row and no prior version
/// row changed; raw UPDATE and DELETE on the version rows and raw DELETE of C1
/// abort.
pub fn master_data_cases() -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (c1, t20, t5) = (sales.c1, sales.t20, sales.t5);
    let invoice = sales.draft("2030-02-01", Some(c1), PriceMode::Exclusive, t20, &["1000.00"])?;
    sales.post(invoice)?;
    let events = sales.bench.events()?;
    let changed = |events: &[aurion_l1_ledger::audit::AuditEvent]| {
        events.iter().filter(|event| event.action.as_str() == AuditAction::MASTER_DATA_CHANGED).count()
    };
    let before_rows = changed(&events);
    let contact_v1 = dump(&sales.bench.raw()?, "SELECT * FROM l2_contact_version WHERE version = 1 ORDER BY contact_id")?;
    let code_v1 = dump(&sales.bench.raw()?, "SELECT * FROM l2_tax_code_version WHERE version = 1 ORDER BY tax_code_id")?;
    let digest = sales.bench.digest()?;

    let utc = sales.bench.tick()?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let archived = ContactInput { contact_id: Some(c1), name: "C1".to_owned(), state: ContactState::Archived };
    let receipt = documents::save_contact(ledger, &archived, actor, utc).map_err(|error| format!("archiving C1: {error}"))?;
    ensure!(receipt.version == 2 && receipt.before_digest.is_some(), "archiving C1 gives version {} with before {:?}", receipt.version, receipt.before_digest);

    let utc = sales.bench.tick()?;
    let tax = sales.bench.account("2200")?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let retired = TaxCodeInput {
        tax_code_id: Some(t5),
        name: "T5".to_owned(),
        rate: "0.05".to_owned(),
        output_account: tax,
        input_account: tax,
        recoverable_percent: "100".to_owned(),
        rounding_mode: RoundingModeName::HalfUp,
        rounding_level: RoundingLevel::Line,
        state: TaxCodeState::Retired,
    };
    let receipt = documents::save_tax_code(ledger, &retired, actor, utc).map_err(|error| format!("retiring T5: {error}"))?;
    ensure!(receipt.version == 2 && receipt.before_digest.is_some(), "retiring T5 gives version {} with before {:?}", receipt.version, receipt.before_digest);

    let events = sales.bench.events()?;
    ensure!(changed(&events) == before_rows + 2, "two saves wrote {} MASTER_DATA_CHANGED rows", changed(&events) - before_rows);
    ensure!(
        dump(&sales.bench.raw()?, "SELECT * FROM l2_contact_version WHERE version = 1 ORDER BY contact_id")? == contact_v1,
        "a contact version row changed"
    );
    ensure!(
        dump(&sales.bench.raw()?, "SELECT * FROM l2_tax_code_version WHERE version = 1 ORDER BY tax_code_id")? == code_v1,
        "a tax code version row changed"
    );
    let raw = sales.bench.raw()?;
    let contact = raw_id(c1)?;
    let code = raw_id(t5)?;
    for sql in [
        format!("UPDATE l2_contact_version SET name = 'x' WHERE contact_id = {contact}"),
        format!("DELETE FROM l2_contact_version WHERE contact_id = {contact}"),
        format!("DELETE FROM l2_contact WHERE contact_id = {contact}"),
        format!("UPDATE l2_tax_code_version SET rate = '0.99' WHERE tax_code_id = {code}"),
        format!("DELETE FROM l2_tax_code_version WHERE tax_code_id = {code}"),
        format!("DELETE FROM l2_tax_code WHERE tax_code_id = {code}"),
    ] {
        must_abort(&raw, &sql, INSERT_ONLY)?;
    }
    // D is not changed by the saves: the digest covers the ledger tables.
    ensure!(sales.bench.digest()? == digest, "D changed after the master data saves");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s04() -> Slice {
        Slice::parse("S04").expect("a slice")
    }

    #[test]
    fn inv_s02_ar_control_equals_open_items() {
        inv_s02(s04()).expect("INV-S02");
    }

    #[test]
    fn inv_s10_control_accounts_reject_manual_journals() {
        inv_s10(s04()).expect("INV-S10");
    }

    #[test]
    fn inv_l09_document_numbers_are_gapless() {
        inv_l09(s04()).expect("INV-L09");
    }

    #[test]
    fn inv_a05_layer_writes_only_its_own_tables() {
        inv_a05(s04()).expect("INV-A05");
    }

    #[test]
    fn inv_l17_unit_of_work_is_all_or_nothing() {
        inv_l17(s04()).expect("INV-L17");
    }

    #[test]
    fn inv_s01_tax_inclusive_and_exclusive_match_in_minor_units() {
        inv_s01(s04()).expect("INV-S01");
    }

    #[test]
    fn inv_l16_master_data_cases_of_s04() {
        master_data_cases().expect("INV-L16 from S04");
    }
}
