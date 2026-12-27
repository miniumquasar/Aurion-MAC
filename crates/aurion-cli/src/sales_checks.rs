//! The checks of S04 and S05: INV-A05, INV-L09, INV-L17, INV-S01, INV-S02, INV-S03
//! and INV-S10, and the S04 cases of INV-L16, written from the rows of
//! 07_INVARIANTS.md. The S05 cases are the supplier bills: the AP control account,
//! the roles InputRecoverable and InputIrrecoverable, and INV-S01 on bills.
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
    CommitReceipt, CommitRequest, DocumentDates, DocumentId, DocumentIntent, DocumentType,
    DocumentView, IntentHeader, IntentLine, LayerTag, PostingLine, ProvenanceFacts, validate,
    with_unit,
};
use aurion_l1_ledger::{LedgerError, UtcTimestamp};
use aurion_l2_subledger::DocumentError;
use aurion_l2_subledger::documents::{
    self, ContactInput, ContactState, DocumentDraftInput, DraftLine, FlatRate, LineAmount,
    ManualTaxDeterminer, PriceMode, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState,
    tax_for_lines,
};
use aurion_l2_subledger::ids::{AllocationId, ContactId, DraftId, TaxCodeId};
use aurion_l2_subledger::open_items::{
    AgedList, AllocationInput, AllocationReceipt, ArControl, OpenItemQuery, OpenItemSide,
    ap_control, ar_control, list_open_items,
};
use aurion_l4_practice::commands::{CommandError, CommandName};
use aurion_money::{Decimal, Money, MoneyText};

use crate::harness::{Binding, Slice};
use crate::ledger_checks::{Bench, INSERT_ONLY, current, date, dump, key, must_abort, raw_id};
use crate::test_data;

/// The bindings of the S04 rows.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-A05",
        check: inv_a05,
    },
    Binding {
        id: "INV-L09",
        check: inv_l09,
    },
    Binding {
        id: "INV-L17",
        check: inv_l17,
    },
    Binding {
        id: "INV-S01",
        check: inv_s01,
    },
    Binding {
        id: "INV-S02",
        check: inv_s02,
    },
    Binding {
        id: "INV-S03",
        check: inv_s03,
    },
    Binding {
        id: "INV-S04",
        check: inv_s04,
    },
    Binding {
        id: "INV-S05",
        check: inv_s05,
    },
    Binding {
        id: "INV-S06",
        check: inv_s06,
    },
    Binding {
        id: "INV-S07",
        check: crate::bank_checks::inv_s07,
    },
    Binding {
        id: "INV-S08",
        check: crate::bank_checks::inv_s08,
    },
    Binding {
        id: "INV-S09",
        check: crate::bank_checks::inv_s09,
    },
    Binding {
        id: "INV-S10",
        check: inv_s10,
    },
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
    MoneyText {
        text: text.to_owned(),
        currency: test_data::CURRENCY.to_owned(),
    }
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
        let t20 = Self::tax_code(
            &mut bench,
            "T20",
            "0.20",
            RoundingModeName::HalfUp,
            RoundingLevel::Line,
        )?;
        let t5 = Self::tax_code(
            &mut bench,
            "T5",
            "0.05",
            RoundingModeName::HalfUp,
            RoundingLevel::Line,
        )?;
        Ok(Sales {
            bench,
            c1,
            c2,
            t20,
            t5,
            keys: 0,
        })
    }

    fn contact(bench: &mut Bench, name: &str) -> Result<ContactId, String> {
        let utc = bench.tick()?;
        let (ledger, actor) = bench.session()?.parts();
        let input = ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: name.to_owned(),
            state: ContactState::Active,
        };
        documents::save_contact(ledger, &input, actor, utc)
            .map_err(|error| format!("saving contact {name}: {error}"))?;
        let all = documents::list_contacts(ledger)
            .map_err(|error| format!("listing contacts: {error}"))?;
        all.last()
            .map(|view| view.contact_id)
            .ok_or_else(|| "no contact was saved".to_owned())
    }

    fn tax_code(
        bench: &mut Bench,
        name: &str,
        rate: &str,
        mode: RoundingModeName,
        level: RoundingLevel,
    ) -> Result<TaxCodeId, String> {
        Self::tax_code_with(bench, name, rate, mode, level, "100")
    }

    fn tax_code_with(
        bench: &mut Bench,
        name: &str,
        rate: &str,
        mode: RoundingModeName,
        level: RoundingLevel,
        recoverable: &str,
    ) -> Result<TaxCodeId, String> {
        let utc = bench.tick()?;
        let tax = bench.account("2200")?;
        let (ledger, actor) = bench.session()?.parts();
        let input = TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: name.to_owned(),
            rate: rate.to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: recoverable.to_owned(),
            rounding_mode: mode,
            rounding_level: level,
            state: TaxCodeState::Active,
        };
        documents::save_tax_code(ledger, &input, actor, utc)
            .map_err(|error| format!("saving tax code {name}: {error}"))?;
        let all = documents::list_tax_codes(ledger)
            .map_err(|error| format!("listing tax codes: {error}"))?;
        all.last()
            .map(|view| view.tax_code_id)
            .ok_or_else(|| "no tax code was saved".to_owned())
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
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: sales,
                description: String::new(),
                amount: gbp(amount),
                tax_code_id: Some(code),
                // Every sales line here carries a quantity, so each post writes l2_line_quantity.
                quantity: Some("2.5".to_owned()),
            })
            .collect();
        let input = DocumentDraftInput {
            supplier_reference: None,
            bank_account: None,
            to_bank_account: None,
            draft_id: None,
            document_type: DocumentType::SalesInvoice,
            contact_id: who,
            dates: DocumentDates::on(date(on)?),
            price_mode: mode,
            narrative: "Invoice".to_owned(),
            lines,
        };
        let (ledger, actor) = self.bench.session()?.parts();
        documents::save_draft(ledger, &input, actor)
            .map_err(|error| format!("saving a draft: {error}"))
    }

    /// Posts a draft: the kernel's result; a commit is followed by the zero
    /// trial balance and by INV-S02.
    fn try_post(&mut self, draft: DraftId) -> Result<Result<CommitReceipt, DocumentError>, String> {
        let posting_key = key(&self.next_key("post"))?;
        let utc = self.bench.tick()?;
        let today = current()?;
        let (ledger, actor) = self.bench.session()?.parts();
        let provenance = ProvenanceFacts::authored(actor, utc);
        let result = documents::post(
            ledger,
            draft,
            &provenance,
            actor,
            &posting_key,
            utc,
            today,
            &MANUAL,
        );
        if result.is_ok() {
            self.after_commit()?;
        }
        Ok(result)
    }

    fn post(&mut self, draft: DraftId) -> Result<CommitReceipt, String> {
        self.try_post(draft)?
            .map_err(|error| format!("posting a draft: {error}"))
    }

    fn try_reverse(
        &mut self,
        document: DocumentId,
    ) -> Result<Result<CommitReceipt, DocumentError>, String> {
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
        let payables = self.ap()?;
        ensure!(
            payables.matches(),
            "INV-S03: the AP control account owes {} and the open items sum to {}",
            payables.control_minor,
            payables.open_items_minor
        );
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
        let one = self.draft(
            "2030-02-01",
            Some(c1),
            PriceMode::Exclusive,
            t20,
            &["1000.00"],
        )?;
        let first = self.post(one)?;
        let two = self.draft(
            "2030-02-10",
            Some(c2),
            PriceMode::Exclusive,
            t5,
            &["500.00"],
        )?;
        let second = self.post(two)?;
        Ok((first, second))
    }

    fn view(&mut self, receipt: &CommitReceipt) -> Result<DocumentView, String> {
        self.bench.document(receipt.document_id)
    }

    fn open_items(&mut self, who: Option<ContactId>) -> Result<Vec<(i64, i64)>, String> {
        let query = OpenItemQuery {
            as_of: None,
            side: OpenItemSide::Receivable,
            contact_id: who,
        };
        let items = list_open_items(self.bench.ledger()?, &query)
            .map_err(|error| format!("the open items: {error}"))?;
        items
            .iter()
            .map(|item| {
                let open = aurion_money::parse(&item.open)
                    .map_err(|error| format!("an open amount: {error}"))?;
                Ok((item.number, open.minor))
            })
            .collect()
    }
}

/// INV-S02 ar_control_equals_open_items: SD posted; 1100 and the open items
/// are 172500 on both sides (C1 120000, C2 52500); after SI-2 is reversed
/// through `l2.documents.reverse`, 120000 on both sides.
pub fn inv_s02(slice: Slice) -> Result<(), String> {
    crate::uk_checks::credit_note_gate_from_s10(slice)?;
    let mut sales = Sales::new()?;
    let (first, second) = sales.sd()?;
    let one = sales.view(&first)?;
    let postings = sales.bench.postings_of(&one);
    ensure!(
        postings
            == [
                ("1100".to_owned(), 120_000),
                ("4000".to_owned(), -100_000),
                ("2200".to_owned(), -20_000)
            ],
        "SI-1 posts {postings:?}, not Dr 1100 120000, Cr 4000 100000, Cr 2200 20000"
    );
    let two = sales.view(&second)?;
    let postings = sales.bench.postings_of(&two);
    ensure!(
        postings
            == [
                ("1100".to_owned(), 52_500),
                ("4000".to_owned(), -50_000),
                ("2200".to_owned(), -2_500)
            ],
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
    ensure!(
        sales.open_items(Some(c1))? == [(1, 120_000)],
        "C1's open items are not SJ 1 for 120000"
    );
    ensure!(
        sales.open_items(Some(c2))? == [(2, 52_500)],
        "C2's open items are not SJ 2 for 52500"
    );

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
    ensure!(
        sales.open_items(None)? == [(1, 120_000)],
        "only SI-1 is open after the reversal"
    );
    if Slice::parse("S12").is_some_and(|s12| slice >= s12) {
        opening_open_items(&mut sales)?;
    }
    Ok(())
}

/// INV-S02 from S12: O posts an OpeningBalance dated 2030-01-01, Dr 1100 7000 naming C1 and
/// Cr 3000 7000; the line is one open item for C1, so the AR control account and the open
/// items are 127000 on both sides (SI-1 for C1 120000 and the opening line 7000).
fn opening_open_items(sales: &mut Sales) -> Result<(), String> {
    use aurion_l2_subledger::documents::{BalanceSide, OpeningBalanceInput, OpeningLineInput};
    let c1 = sales.c1;
    let line = |code: &str, side, contact| -> Result<OpeningLineInput, String> {
        Ok(OpeningLineInput {
            account_id: sales.bench.account(code)?,
            side,
            amount: gbp("70.00"),
            description: String::new(),
            contact_id: contact,
            reference: None,
            due_date: None,
        })
    };
    let input = OpeningBalanceInput {
        date: date("2030-01-01")?,
        narrative: "Opening balances".to_owned(),
        lines: vec![
            line("1100", BalanceSide::Debit, Some(c1))?,
            line("3000", BalanceSide::Credit, None)?,
        ],
    };
    let opening_key = key(&sales.next_key("opening"))?;
    let utc = sales.bench.tick()?;
    let today = current()?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let provenance = ProvenanceFacts::authored(actor, utc);
    let receipt = aurion_l2_subledger::documents::post_opening(
        ledger,
        &input,
        &provenance,
        actor,
        &opening_key,
        utc,
        today,
    )
    .map_err(|error| format!("posting the OpeningBalance: {error}"))?;
    ensure!(
        receipt.journal_code == "OB",
        "the OpeningBalance is numbered in {}, not OB",
        receipt.journal_code
    );
    sales.after_commit()?;
    let control = sales.ar()?;
    ensure!(
        (control.control_minor, control.open_items_minor) == (127_000, 127_000),
        "after the OpeningBalance the AR control account is {} and the open items {}, not 127000 on both sides",
        control.control_minor,
        control.open_items_minor
    );
    let mut items = sales.open_items(Some(c1))?;
    items.sort_unstable();
    ensure!(
        items == [(1, 7_000), (1, 120_000)],
        "C1's open items are {items:?}, not the opening line 7000 and SJ 1 for 120000"
    );
    Ok(())
}

/// INV-S10 control_accounts_reject_manual_journals: a manual journal on 1100 is
/// refused with `ControlAccountRule` and writes nothing; SI-1 posts to 1100; a
/// manual journal on the Tax control account 2200 commits.
pub fn inv_s10(slice: Slice) -> Result<(), String> {
    crate::uk_checks::credit_note_gate_from_s10(slice)?;
    let mut sales = Sales::new()?;
    let ar_journal = sales.bench.input(
        "2030-02-01",
        &[("1100", "100.00"), ("4000", "-100.00")],
        "AR journal",
    )?;
    let draft = sales.bench.save_draft(&ar_journal)?;
    let before = sales.bench.row_counts()?;
    let refused = sales.bench.try_post(draft, "s10-ar")?;
    ensure!(
        refused.as_ref().err().map(LedgerError::code) == Some("ControlAccountRule"),
        "a manual journal on 1100 returns {}, not ControlAccountRule",
        refused.map_or_else(|error| error.code().to_owned(), |_| "success".to_owned())
    );
    ensure!(
        sales.bench.row_counts()? == before,
        "the refused manual journal wrote rows"
    );

    let (c1, t20) = (sales.c1, sales.t20);
    let invoice = sales.draft(
        "2030-02-01",
        Some(c1),
        PriceMode::Exclusive,
        t20,
        &["1000.00"],
    )?;
    let receipt = sales.post(invoice)?;
    let view = sales.view(&receipt)?;
    let postings = sales.bench.postings_of(&view);
    ensure!(
        postings
            .iter()
            .any(|(code, amount)| code == "1100" && *amount == 120_000),
        "SI-1 does not post to 1100: {postings:?}"
    );
    let quantities = documents::line_quantities(sales.bench.session()?.parts().0)
        .map_err(|error| format!("reading quantities: {error}"))?;
    ensure!(
        quantities.get(&(receipt.document_id, 0)) == Some(&25_000),
        "SI-1 line 0 does not keep its quantity 2.5: {quantities:?}"
    );

    let tax_journal = sales.bench.input(
        "2030-02-02",
        &[("2200", "10.00"), ("6000", "-10.00")],
        "Tax journal",
    )?;
    let draft = sales.bench.save_draft(&tax_journal)?;
    let committed = sales.bench.try_post(draft, "s10-tax")?;
    ensure!(
        committed.is_ok(),
        "a manual journal on 2200 is refused: {committed:?}"
    );
    sales.after_commit()?;

    // From S14: the month-end checklist lists that journal for review. It is listed, not
    // failed: a manual journal to a Tax control account is allowed (above) and stays visible.
    if Slice::parse("S14").is_some_and(|s14| slice >= s14) {
        use aurion_l5_review::close::{
            CloseInputs, CloseMonth, ItemStatus, SnapshotStatus, build_checklist, item_ids,
        };
        let inputs = CloseInputs {
            now: "2030-03-05T09:00:00Z"
                .parse()
                .map_err(|error| format!("a time: {error}"))?,
            backup_max_age_days: 31,
            snapshot: SnapshotStatus::NoRecord,
            rules: Vec::new(),
            configuration: Default::default(),
        };
        let month: CloseMonth = "2030-02".parse().map_err(|()| "a month".to_owned())?;
        let list = build_checklist(sales.bench.ledger()?, month, &inputs)
            .map_err(|error| format!("the checklist: {}", error.code()))?;
        let tax = list
            .items
            .iter()
            .find(|item| item.id == item_ids::TAX_MANUAL_JOURNALS)
            .ok_or("the checklist has no item for manual journals to Tax accounts")?;
        ensure!(
            tax.status == ItemStatus::Review && tax.evidence.len() == 1,
            "the Tax journal is not listed once for review: {:?} {:?}",
            tax.status,
            tax.evidence
        );
        ensure!(
            tax.evidence[0].amount_minor == Some(1_000),
            "the listed Tax journal carries {:?}, not 1000 on 2200",
            tax.evidence[0].amount_minor
        );
    }

    // From S05: a manual journal on the AP control account is refused; PB-1 posts to 2000.
    if Slice::parse("S05").is_some_and(|s05| slice >= s05) {
        let ap_journal = sales.bench.input(
            "2030-02-03",
            &[("5000", "100.00"), ("2000", "-100.00")],
            "AP journal",
        )?;
        let draft = sales.bench.save_draft(&ap_journal)?;
        let before = sales.bench.row_counts()?;
        let refused = sales.bench.try_post(draft, "s10-ap")?;
        ensure!(
            refused.as_ref().err().map(LedgerError::code) == Some("ControlAccountRule"),
            "a manual journal on 2000 returns {}, not ControlAccountRule",
            refused.map_or_else(|error| error.code().to_owned(), |_| "success".to_owned())
        );
        ensure!(
            sales.bench.row_counts()? == before,
            "the refused AP journal wrote rows"
        );
        let (v1, t20) = sales.supplier_and_code("V1", "T20B", "100")?;
        let bill = sales.bill(
            "2030-02-03",
            Some(v1),
            PriceMode::Exclusive,
            t20,
            &["400.00"],
        )?;
        let receipt = sales.post(bill)?;
        let view = sales.view(&receipt)?;
        let postings = sales.bench.postings_of(&view);
        ensure!(
            postings
                .iter()
                .any(|(code, amount)| code == "2000" && *amount == -48_000),
            "PB-1 does not post to 2000: {postings:?}"
        );
    }
    // From S07: a manual journal on the Bank control account is refused too.
    if Slice::parse("S07").is_some_and(|s07| slice >= s07) {
        crate::bank_checks::s10_bank_case()?;
    }
    Ok(())
}

/// INV-L09 document_numbers_are_gapless: SD posted as SJ 1 and 2; an invoice with
/// no contact is refused and takes no number; a draft left unposted takes none;
/// the valid invoice is 3; a ManualJournal is numbered in GJ; every journal
/// runs 1 to n.
pub fn inv_l09(slice: Slice) -> Result<(), String> {
    crate::uk_checks::credit_note_gate_from_s10(slice)?;
    crate::s12_checks::l09_per_fiscal_year(slice)?;
    let mut sales = Sales::new()?;
    let (first, second) = sales.sd()?;
    ensure!(
        (
            first.journal_code.as_str(),
            first.number,
            second.journal_code.as_str(),
            second.number
        ) == ("SJ", 1, "SJ", 2),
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
    ensure!(
        sales.bench.row_counts()? == before,
        "the refused invoice wrote rows"
    );
    let _left_unposted = sales.draft(
        "2030-02-12",
        Some(c1),
        PriceMode::Exclusive,
        t20,
        &["20.00"],
    )?;
    let valid = sales.draft(
        "2030-02-13",
        Some(c1),
        PriceMode::Exclusive,
        t20,
        &["30.00"],
    )?;
    let third = sales.post(valid)?;
    ensure!(
        (third.journal_code.as_str(), third.number) == ("SJ", 3),
        "the valid invoice is {} {}, not SJ 3",
        third.journal_code,
        third.number
    );
    let (_, journal) = sales.bench.post(&test_data::J2, "l09-j2")?;
    ensure!(
        (journal.journal_code.as_str(), journal.number) == ("GJ", 1),
        "the ManualJournal is {} {}, not GJ 1",
        journal.journal_code,
        journal.number
    );
    let mut per_journal: std::collections::BTreeMap<String, Vec<i64>> =
        std::collections::BTreeMap::new();
    for document in sales.bench.documents()? {
        per_journal
            .entry(document.journal_code.clone())
            .or_default()
            .push(document.number);
    }
    for (code, mut numbers) in per_journal {
        numbers.sort_unstable();
        let expected: Vec<i64> = (1..=i64::try_from(numbers.len())
            .map_err(|_| "too many documents".to_owned())?)
            .collect();
        ensure!(
            numbers == expected,
            "journal {code} runs {numbers:?}, not 1 to n without a gap"
        );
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
        unit.sql()
            .execute("DELETE FROM l1_document WHERE document_id = 0", [])?;
        Ok::<_, DocumentError>(())
    });
    refusal(&refused, "an L2 unit writing an l1_ table")?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let refused = with_unit(ledger, actor, LayerTag::L1, |unit| {
        unit.sql()
            .execute("DELETE FROM l2_contact WHERE contact_id = 0", [])?;
        Ok::<_, DocumentError>(())
    });
    refusal(&refused, "an L1 unit writing an l2_ table")?;
    ensure!(
        sales.bench.digest()? == digest,
        "D changed after the refused units"
    );
    ensure!(
        sales.bench.row_counts()? == counts,
        "the refused units wrote rows"
    );

    // The own-prefix write and the reversal through the L1 function commit together.
    let contacts_before = sales.bench.count("SELECT COUNT(*) FROM l2_contact")?;
    let reverse_key = key("a05-reverse")?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let reversed = with_unit(ledger, actor, LayerTag::L2, |unit| {
        unit.sql()
            .execute("INSERT INTO l2_contact (book_id) VALUES (1)", [])?;
        documents::reverse_in(unit, second.document_id, None, &reverse_key, utc, &MANUAL)
    })
    .map_err(|error| format!("the own-prefix write with the reversal: {error}"))?;
    ensure!(
        reversed.journal_code == "SJ" && reversed.number == 3,
        "the reversal is {} {}, not SJ 3",
        reversed.journal_code,
        reversed.number
    );
    ensure!(
        sales.bench.count("SELECT COUNT(*) FROM l2_contact")? == contacts_before + 1,
        "the own-prefix write did not commit with the reversal"
    );
    sales.after_commit()?;
    // From S36: inside a unit tagged L5, a write to an l1_ table is refused.
    crate::s36_checks::a05_extension()
}

fn refusal<T: std::fmt::Debug>(
    result: &Result<T, DocumentError>,
    what: &str,
) -> Result<(), String> {
    match result {
        Err(DocumentError::Ledger(LedgerError::UnitRefused(blockers)))
            if !blockers.is_empty()
                && blockers
                    .iter()
                    .all(|blocker| blocker.code == "ForeignTablePrefix") =>
        {
            Ok(())
        }
        other => Err(format!(
            "{what} returns {other:?}, not UnitRefused with ForeignTablePrefix"
        )),
    }
}

/// A manual journal Dr 6000 5000, Cr 1010 5000 as an intent, for a unit body.
fn manual_journal_intent(sales: &mut Sales) -> Result<DocumentIntent, String> {
    let (rent, cash) = (sales.bench.account("6000")?, sales.bench.account("1010")?);
    let book_id = sales.bench.fresh.session.book_id;
    Ok(DocumentIntent::new(
        IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::ManualJournal,
            book_id,
            dates: DocumentDates::on(date("2030-02-15")?),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "Rent".to_owned(),
        },
        vec![
            IntentLine {
                account_id: rent,
                amount_minor: 5000,
                narrative: None,
                tracking: Vec::new(),
            },
            IntentLine {
                account_id: cash,
                amount_minor: -5000,
                narrative: None,
                tracking: Vec::new(),
            },
        ],
        vec![
            PostingLine {
                account_id: rent,
                amount_minor: 5000,
            },
            PostingLine {
                account_id: cash,
                amount_minor: -5000,
            },
        ],
    ))
}

/// INV-L17 unit_of_work_is_all_or_nothing: one unit tagged L2 posts SI-2 through
/// `l2.documents.post_in`, commits a manual journal and ends in a fixture step.
/// With a failure injected after step 1, after step 2 and at step 3 the unit
/// returns `UnitRefused` naming the fault, and no document, number or audit
/// row from any step remains; the clean run commits both.
pub fn inv_l17(slice: Slice) -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (c1, t20) = (sales.c1, sales.t20);
    let first = sales.draft(
        "2030-02-01",
        Some(c1),
        PriceMode::Exclusive,
        t20,
        &["1000.00"],
    )?;
    sales.post(first)?;
    let second = sales.draft(
        "2030-02-10",
        Some(sales.c2),
        PriceMode::Exclusive,
        sales.t5,
        &["500.00"],
    )?;
    let intent = manual_journal_intent(&mut sales)?;
    let today = current()?;

    let digest = sales.bench.digest()?;
    let counts = sales.bench.row_counts()?;
    let open = sales.open_items(None)?;
    let tail = sales.bench.events()?.last().map(|event| event.seq);

    for point in [
        FaultPoint::UnitAfterStep(1),
        FaultPoint::UnitAfterStep(2),
        FaultPoint::UnitAfterStep(3),
    ] {
        let outcome = unit_run(&mut sales, second, intent.clone(), today, Some(point))?;
        match &outcome {
            Err(DocumentError::Ledger(LedgerError::UnitRefused(blockers)))
                if !blockers.is_empty() => {}
            other => {
                return Err(format!(
                    "{point:?}: the unit returns {other:?}, not UnitRefused naming the fault"
                ));
            }
        }
        ensure!(sales.bench.digest()? == digest, "{point:?}: D changed");
        ensure!(
            sales.bench.row_counts()? == counts,
            "{point:?}: rows remain from a step"
        );
        ensure!(
            sales.open_items(None)? == open,
            "{point:?}: the open items changed"
        );
        ensure!(
            sales.bench.events()?.last().map(|event| event.seq) == tail,
            "{point:?}: the audit tail changed"
        );
    }

    let committed = unit_run(&mut sales, second, intent, today, None)?
        .map_err(|error| format!("the clean run: {error}"))?;
    let (invoice, journal) = committed;
    ensure!(
        (invoice.journal_code.as_str(), invoice.number) == ("SJ", 2),
        "SI-2 is {} {}, not SJ 2",
        invoice.journal_code,
        invoice.number
    );
    ensure!(
        (journal.journal_code.as_str(), journal.number) == ("GJ", 1),
        "the journal is {} {}, not GJ 1",
        journal.journal_code,
        journal.number
    );
    ensure!(
        journal.audit_seq == invoice.audit_seq + 1,
        "the two DOCUMENT_POSTED rows are not contiguous"
    );
    let posted: Vec<i64> = sales
        .bench
        .events()?
        .iter()
        .filter(|event| event.action.as_str() == AuditAction::DOCUMENT_POSTED)
        .map(|event| event.seq)
        .collect();
    ensure!(
        posted.ends_with(&[invoice.audit_seq, journal.audit_seq]),
        "the DOCUMENT_POSTED rows are {posted:?}"
    );
    sales.after_commit()?;
    // From S06: the same unit with the allocation as its first step.
    if Slice::parse("S06").is_some_and(|s06| slice >= s06) {
        allocation_unit_cases()?;
    }
    // From S07: the unit of `code_statement_line`, failed at the match-row insert.
    if Slice::parse("S07").is_some_and(|s07| slice >= s07) {
        crate::bank_checks::coding_unit_cases()?;
    }
    Ok(())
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
        let invoice =
            documents::post_in(unit, draft, &provenance, &invoice_key, utc, today, &MANUAL)?;
        unit.step_done()?;
        let validated = validate(unit, intent, today)?;
        let journal = unit.commit(
            &CommitRequest {
                intent: validated,
                provenance: provenance.clone(),
            },
            &journal_key,
            utc,
        )?;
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
    let currency = aurion_money::currency(test_data::CURRENCY)
        .map_err(|error| format!("the currency: {error}"))?;
    Ok(Money { minor, currency })
}

/// INV-S01 tax_inclusive_and_exclusive_match_in_minor_units, for the manual
/// codes: the sweep over every net from 1 to 20000, for every rounding mode, at
/// line level and at document level (two lines of N, the inclusive twin's line
/// grosses being the exclusive line grosses), then the named cases posted as
/// invoices.
pub fn inv_s01(slice: Slice) -> Result<(), String> {
    crate::uk_checks::uk_sweep_from_s10(slice)?;
    for rate_text in ["0.20", "0.05"] {
        let rate: Decimal = rate_text
            .parse()
            .map_err(|_| format!("{rate_text} is not a rate"))?;
        for mode in MODES {
            for level in [RoundingLevel::Line, RoundingLevel::Document] {
                let codes = [FlatRate {
                    rate,
                    mode: mode.to_money(),
                    level,
                }];
                for net in 1..=20_000_i64 {
                    sweep_one(&codes, net, rate_text, mode, level)?;
                }
            }
        }
    }
    named_cases()?;
    // From S05: the same sweep and named cases on PurchaseBill.
    if Slice::parse("S05").is_some_and(|s05| slice >= s05) {
        bill_sweep()?;
        bill_named_cases()?;
    }
    Ok(())
}

fn sweep_one(
    codes: &[FlatRate],
    net: i64,
    rate: &str,
    mode: RoundingModeName,
    level: RoundingLevel,
) -> Result<(), String> {
    let at = || format!("rate {rate}, {mode:?}, {level:?}, N {net}");
    let slip = |error: aurion_l2_subledger::documents::TaxError| format!("{}: {error:?}", at());
    let line = |amount: Money| LineAmount { amount, code: 0 };
    let n = money(net)?;
    let exclusive = tax_for_lines(codes, &[line(n)], PriceMode::Exclusive).map_err(slip)?;
    let inclusive =
        tax_for_lines(codes, &[line(exclusive[0].gross)], PriceMode::Inclusive).map_err(slip)?;
    ensure!(
        (exclusive[0].net, exclusive[0].tax, exclusive[0].gross)
            == (inclusive[0].net, inclusive[0].tax, inclusive[0].gross),
        "{}: exclusive {:?} and inclusive {:?} differ",
        at(),
        exclusive[0],
        inclusive[0]
    );
    // Two lines of N: the document tax, nets and grosses agree.
    let exclusive =
        tax_for_lines(codes, &[line(n), line(n)], PriceMode::Exclusive).map_err(slip)?;
    let grosses = [line(exclusive[0].gross), line(exclusive[1].gross)];
    let inclusive = tax_for_lines(codes, &grosses, PriceMode::Inclusive).map_err(slip)?;
    for index in 0..2 {
        ensure!(
            (
                exclusive[index].net,
                exclusive[index].tax,
                exclusive[index].gross
            ) == (
                inclusive[index].net,
                inclusive[index].tax,
                inclusive[index].gross
            ),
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
    for (mode, amounts) in [
        (PriceMode::Exclusive, exclusive),
        (PriceMode::Inclusive, inclusive),
    ] {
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
    ensure!(
        posted[0].postings == posted[1].postings,
        "{name}: the postings differ: {:?} and {:?}",
        posted[0].postings,
        posted[1].postings
    );
    ensure!(
        posted[0].components == posted[1].components,
        "{name}: the components differ: {:?} and {:?}",
        posted[0].components,
        posted[1].components
    );
    let taxes: Vec<i64> = posted[0].components.iter().map(|(_, tax)| *tax).collect();
    ensure!(
        taxes == tax,
        "{name}: the tax per line is {taxes:?}, not {tax:?}"
    );
    let ar: i64 = posted[0]
        .postings
        .iter()
        .filter(|(code, _)| code == "1100")
        .map(|(_, amount)| *amount)
        .sum();
    ensure!(ar == gross, "{name}: the gross is {ar}, not {gross}");
    Ok(())
}

fn named_cases() -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (t20, t5) = (sales.t20, sales.t5);
    // HalfUp: T20 N 1003: tax 201, G 1204; T5 N 1010: tax 51, G 1061.
    named_pair(
        &mut sales,
        "T20 1003",
        t20,
        &["10.03"],
        &["12.04"],
        &[201],
        1204,
    )?;
    named_pair(
        &mut sales,
        "T5 1010",
        t5,
        &["10.10"],
        &["10.61"],
        &[51],
        1061,
    )?;
    // HalfEven: T5 N 1010: tax 50, G 1060.
    let even = Sales::tax_code(
        &mut sales.bench,
        "T5E",
        "0.05",
        RoundingModeName::HalfEven,
        RoundingLevel::Line,
    )?;
    named_pair(
        &mut sales,
        "T5 half-even 1010",
        even,
        &["10.10"],
        &["10.60"],
        &[50],
        1060,
    )?;
    // Document level, HalfUp: T20 lines 1003 and 1003: tax 401 (line level 402),
    // components [201, 200], G 2407; the twin's line grosses are 1204 and 1203.
    let t20d = Sales::tax_code(
        &mut sales.bench,
        "T20D",
        "0.20",
        RoundingModeName::HalfUp,
        RoundingLevel::Document,
    )?;
    named_pair(
        &mut sales,
        "T20 document 1003+1003",
        t20d,
        &["10.03", "10.03"],
        &["12.04", "12.03"],
        &[201, 200],
        2407,
    )?;
    // T5 lines 1010 and 1010: tax 101 (line level 102), components [51, 50], G 2121;
    // the twin's line grosses are 1061 and 1060.
    let t5d = Sales::tax_code(
        &mut sales.bench,
        "T5D",
        "0.05",
        RoundingModeName::HalfUp,
        RoundingLevel::Document,
    )?;
    named_pair(
        &mut sales,
        "T5 document 1010+1010",
        t5d,
        &["10.10", "10.10"],
        &["10.61", "10.60"],
        &[51, 50],
        2121,
    )
}

// ---- INV-L16, the cases of S04 ----------------------------------------------------

/// INV-L16 from S04: after SI-1 is posted, C1 is archived and T5 retired by new
/// version rows, each with one `MASTER_DATA_CHANGED` row and no prior version
/// row changed; raw UPDATE and DELETE on the version rows and raw DELETE of C1
/// abort.
pub fn master_data_cases() -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (c1, t20, t5) = (sales.c1, sales.t20, sales.t5);
    let invoice = sales.draft(
        "2030-02-01",
        Some(c1),
        PriceMode::Exclusive,
        t20,
        &["1000.00"],
    )?;
    sales.post(invoice)?;
    let events = sales.bench.events()?;
    let changed = |events: &[aurion_l1_ledger::audit::AuditEvent]| {
        events
            .iter()
            .filter(|event| event.action.as_str() == AuditAction::MASTER_DATA_CHANGED)
            .count()
    };
    let before_rows = changed(&events);
    let contact_v1 = dump(
        &sales.bench.raw()?,
        "SELECT * FROM l2_contact_version WHERE version = 1 ORDER BY contact_id",
    )?;
    let code_v1 = dump(
        &sales.bench.raw()?,
        "SELECT * FROM l2_tax_code_version WHERE version = 1 ORDER BY tax_code_id",
    )?;
    let digest = sales.bench.digest()?;

    let utc = sales.bench.tick()?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let archived = ContactInput {
        country: None,
        tax_identifier: None,
        tax_identifier_state: Default::default(),
        party_kind: Default::default(),
        contact_id: Some(c1),
        name: "C1".to_owned(),
        state: ContactState::Archived,
    };
    let receipt = documents::save_contact(ledger, &archived, actor, utc)
        .map_err(|error| format!("archiving C1: {error}"))?;
    ensure!(
        receipt.version == 2 && receipt.before_digest.is_some(),
        "archiving C1 gives version {} with before {:?}",
        receipt.version,
        receipt.before_digest
    );

    let utc = sales.bench.tick()?;
    let tax = sales.bench.account("2200")?;
    let (ledger, actor) = sales.bench.session()?.parts();
    let retired = TaxCodeInput {
        cartridge_code: None,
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
    let receipt = documents::save_tax_code(ledger, &retired, actor, utc)
        .map_err(|error| format!("retiring T5: {error}"))?;
    ensure!(
        receipt.version == 2 && receipt.before_digest.is_some(),
        "retiring T5 gives version {} with before {:?}",
        receipt.version,
        receipt.before_digest
    );

    let events = sales.bench.events()?;
    ensure!(
        changed(&events) == before_rows + 2,
        "two saves wrote {} MASTER_DATA_CHANGED rows",
        changed(&events) - before_rows
    );
    ensure!(
        dump(
            &sales.bench.raw()?,
            "SELECT * FROM l2_contact_version WHERE version = 1 ORDER BY contact_id"
        )? == contact_v1,
        "a contact version row changed"
    );
    ensure!(
        dump(
            &sales.bench.raw()?,
            "SELECT * FROM l2_tax_code_version WHERE version = 1 ORDER BY tax_code_id"
        )? == code_v1,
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
    ensure!(
        sales.bench.digest()? == digest,
        "D changed after the master data saves"
    );
    Ok(())
}

// ---- S05: supplier bills --------------------------------------------------------

impl Sales {
    /// A supplier V1 and a code with the given recoverable percent, on 2200.
    fn supplier_and_code(
        &mut self,
        supplier: &str,
        code: &str,
        recoverable: &str,
    ) -> Result<(ContactId, TaxCodeId), String> {
        let who = Self::contact(&mut self.bench, supplier)?;
        let code = Self::tax_code_with(
            &mut self.bench,
            code,
            "0.20",
            RoundingModeName::HalfUp,
            RoundingLevel::Line,
            recoverable,
        )?;
        Ok((who, code))
    }

    /// A supplier-bill draft with one line per amount, all on 5000.
    fn bill(
        &mut self,
        on: &str,
        who: Option<ContactId>,
        mode: PriceMode,
        code: TaxCodeId,
        amounts: &[&str],
    ) -> Result<DraftId, String> {
        let expense = self.bench.account("5000")?;
        let lines = amounts
            .iter()
            .map(|amount| DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: expense,
                description: String::new(),
                amount: gbp(amount),
                tax_code_id: Some(code),
                quantity: None,
            })
            .collect();
        let mut dates = DocumentDates::on(date(on)?);
        dates.received_date = Some(date(on)?);
        let input = DocumentDraftInput {
            supplier_reference: None,
            bank_account: None,
            to_bank_account: None,
            draft_id: None,
            document_type: DocumentType::PurchaseBill,
            contact_id: who,
            dates,
            price_mode: mode,
            narrative: "Bill".to_owned(),
            lines,
        };
        let (ledger, actor) = self.bench.session()?.parts();
        documents::save_draft(ledger, &input, actor)
            .map_err(|error| format!("saving a bill draft: {error}"))
    }

    fn ap(&mut self) -> Result<ArControl, String> {
        ap_control(self.bench.ledger()?).map_err(|error| format!("the AP control figures: {error}"))
    }

    fn payables(&mut self, who: Option<ContactId>) -> Result<Vec<(i64, i64)>, String> {
        let query = OpenItemQuery {
            as_of: None,
            side: OpenItemSide::Payable,
            contact_id: who,
        };
        let items = list_open_items(self.bench.ledger()?, &query)
            .map_err(|error| format!("the payable items: {error}"))?;
        items
            .iter()
            .map(|item| {
                let open = aurion_money::parse(&item.open)
                    .map_err(|error| format!("an open amount: {error}"))?;
                Ok((item.number, open.minor))
            })
            .collect()
    }
}

/// INV-S03 ap_control_equals_open_items: PD posted (PB-1 net 40000 with T20, PB-2
/// net 10000 with T20N, supplier V1); 2000 is -60000 and the open items are 48000
/// and 12000; 2200 is +8000 (InputRecoverable); 5000 is +52000, PB-2's tax of 2000
/// being InputIrrecoverable and in cost; a bill with no contact is refused with
/// `ShapeInvalid` and takes no number.
pub fn inv_s03(slice: Slice) -> Result<(), String> {
    crate::uk_checks::credit_note_gate_from_s10(slice)?;
    let mut sales = Sales::new()?;
    let v1 = Sales::contact(&mut sales.bench, "V1")?;
    let t20 = Sales::tax_code_with(
        &mut sales.bench,
        "T20B",
        "0.20",
        RoundingModeName::HalfUp,
        RoundingLevel::Line,
        "100",
    )?;
    let t20n = Sales::tax_code_with(
        &mut sales.bench,
        "T20N",
        "0.20",
        RoundingModeName::HalfUp,
        RoundingLevel::Line,
        "0",
    )?;
    let one = sales.bill(
        "2030-02-03",
        Some(v1),
        PriceMode::Exclusive,
        t20,
        &["400.00"],
    )?;
    let pb1 = sales.post(one)?;
    let two = sales.bill(
        "2030-02-05",
        Some(v1),
        PriceMode::Exclusive,
        t20n,
        &["100.00"],
    )?;
    let pb2 = sales.post(two)?;
    ensure!(
        (
            pb1.journal_code.as_str(),
            pb1.number,
            pb2.journal_code.as_str(),
            pb2.number
        ) == ("PJ", 1, "PJ", 2),
        "the bills are numbered {} {} and {} {}, not PJ 1 and PJ 2",
        pb1.journal_code,
        pb1.number,
        pb2.journal_code,
        pb2.number
    );
    let view = sales.view(&pb1)?;
    let postings = sales.bench.postings_of(&view);
    ensure!(
        postings
            == [
                ("5000".to_owned(), 40_000),
                ("2200".to_owned(), 8_000),
                ("2000".to_owned(), -48_000)
            ],
        "PB-1 posts {postings:?}, not Dr 5000 40000, Dr 2200 8000, Cr 2000 48000"
    );
    let view = sales.view(&pb2)?;
    let postings = sales.bench.postings_of(&view);
    ensure!(
        postings == [("5000".to_owned(), 12_000), ("2000".to_owned(), -12_000)],
        "PB-2 posts {postings:?}, not Dr 5000 12000, Cr 2000 12000"
    );
    let (rows, total) = sales.bench.trial_balance("0001-01-01", "9999-12-31")?;
    let balance = |code: &str| {
        rows.iter()
            .find(|(c, _)| c == code)
            .map_or(0, |(_, minor)| *minor)
    };
    ensure!(
        (balance("2000"), balance("2200"), balance("5000"), total) == (-60_000, 8_000, 52_000, 0),
        "2000, 2200 and 5000 are {}, {} and {}, not -60000, +8000 and +52000",
        balance("2000"),
        balance("2200"),
        balance("5000")
    );
    ensure!(
        sales.payables(None)? == [(1, 48_000), (2, 12_000)],
        "the open payables are not 48000 and 12000"
    );
    let figures = sales.ap()?;
    ensure!(
        (figures.control_minor, figures.open_items_minor) == (60_000, 60_000),
        "the AP control account owes {} and the open items {}, not 60000 on both sides",
        figures.control_minor,
        figures.open_items_minor
    );

    // A bill with no contact is refused and takes no number.
    let before = sales.bench.row_counts()?;
    let orphan = sales.bill("2030-02-06", None, PriceMode::Exclusive, t20, &["10.00"])?;
    let refused = sales.try_post(orphan)?;
    ensure!(
        refused.as_ref().err().map(DocumentError::code) == Some("ShapeInvalid"),
        "a bill with no contact returns {}, not ShapeInvalid",
        refused.map_or_else(|error| code_of(&error), |_| "success".to_owned())
    );
    ensure!(
        sales.bench.row_counts()? == before,
        "the refused bill wrote rows"
    );
    let next = sales.bill(
        "2030-02-07",
        Some(v1),
        PriceMode::Exclusive,
        t20,
        &["10.00"],
    )?;
    let third = sales.post(next)?;
    ensure!(
        third.number == 3,
        "the next bill is PJ {}, not PJ 3",
        third.number
    );

    // The reversal of PB-2 closes its payable and keeps the control account equal.
    sales
        .try_reverse(pb2.document_id)?
        .map_err(|error| format!("reversing PB-2: {error}"))?;
    ensure!(
        sales.payables(None)? == [(1, 48_000), (3, 1_200)],
        "after the reversal the open payables are not PJ 1 and PJ 3"
    );
    sales.after_commit()
}

/// What a bill line came to: net, tax, gross and the tax of each component by id.
type BillLine = (Money, Money, Money, Vec<(i64, i64)>);

/// The sweep of INV-S01 on bills: for every net from 1 to 20000 the exclusive bill
/// and its inclusive twin agree in net, tax, gross and in the amount of each
/// component, for T20 (all recoverable), T20N (none recoverable) and T20H
/// (half), at both levels; the twin of a two-line bill has the exclusive line
/// grosses.
fn bill_sweep() -> Result<(), String> {
    use aurion_l2_subledger::documents::{
        TaxCodeRef, TaxRequest, TaxRequestLine, manual_tax_for_document,
    };
    let account: aurion_l1_ledger::chart::AccountId =
        "1".parse().map_err(|_| "an account id".to_owned())?;
    let rate: Decimal = "0.20".parse().map_err(|_| "a rate".to_owned())?;
    let cases: [(&str, &str, &[RoundingModeName]); 3] = [
        ("100", "T20", &MODES),
        ("0", "T20N", &MODES),
        ("50", "T20H", &[RoundingModeName::HalfUp]),
    ];
    for (percent, name, modes) in cases {
        let recoverable: Decimal = percent.parse().map_err(|_| "a percent".to_owned())?;
        for mode in modes {
            for level in [RoundingLevel::Line, RoundingLevel::Document] {
                let code = TaxCodeRef {
                    tax_code_id: TaxCodeId::from_row(1),
                    rate,
                    mode: mode.to_money(),
                    level,
                    output_account: account,
                    input_account: account,
                    recoverable_percent: recoverable,
                    retired: false,
                };
                let ask = |price_mode: PriceMode, amounts: &[Money]|
                 -> Result<Vec<BillLine>, String> {
                    let request = TaxRequest {
                        document_type: DocumentType::PurchaseBill,
                        price_mode,
                        lines: amounts
                            .iter()
                            .map(|amount| TaxRequestLine {
                                amount: *amount,
                                code,
                                cartridge_code: None,
                                original_reference_date: None,
                                reference_date_override: None,
                                tracking: Vec::new(),
                            })
                            .collect(),
                        dates: DocumentDates::on(date("2030-02-03").map_err(|e| e.to_string())?),
                        party: None,
                    };
                    let result = manual_tax_for_document(&request)
                        .map_err(|error| format!("{name} {mode:?} {level:?}: {error:?}"))?;
                    Ok(result
                        .lines
                        .iter()
                        .map(|line| {
                            let parts = line
                                .components
                                .iter()
                                .map(|c| (c.component.component_id, c.component.tax_minor))
                                .collect();
                            (line.net, line.tax, line.gross, parts)
                        })
                        .collect())
                };
                for net in 1..=20_000_i64 {
                    let n = money(net)?;
                    let exclusive = ask(PriceMode::Exclusive, &[n])?;
                    let inclusive = ask(PriceMode::Inclusive, &[exclusive[0].2])?;
                    ensure!(
                        exclusive == inclusive,
                        "bill {name} {mode:?} {level:?} N {net}: {exclusive:?} and {inclusive:?} differ"
                    );
                    let parts: i64 = exclusive[0].3.iter().map(|(_, tax)| tax).sum();
                    ensure!(
                        parts == exclusive[0].1.minor,
                        "bill {name} N {net}: the components sum to {parts}, not the tax"
                    );
                    let exclusive = ask(PriceMode::Exclusive, &[n, n])?;
                    let inclusive = ask(PriceMode::Inclusive, &[exclusive[0].2, exclusive[1].2])?;
                    ensure!(
                        exclusive == inclusive,
                        "two-line bill {name} {mode:?} {level:?} N {net}: {exclusive:?} and {inclusive:?} differ"
                    );
                }
            }
        }
    }
    Ok(())
}

/// One named bill case (it takes the data of the case as separate arguments): the exclusive bill and its inclusive twin are posted and
/// must have equal postings and components, with the expected tax per component.
#[allow(clippy::too_many_arguments)]
fn named_bill_pair(
    sales: &mut Sales,
    name: &str,
    who: ContactId,
    code: TaxCodeId,
    exclusive: &[&str],
    inclusive: &[&str],
    tax: &[i64],
    gross: i64,
) -> Result<(), String> {
    let mut posted = Vec::new();
    for (mode, amounts) in [
        (PriceMode::Exclusive, exclusive),
        (PriceMode::Inclusive, inclusive),
    ] {
        let draft = sales.bill("2030-02-03", Some(who), mode, code, amounts)?;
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
    ensure!(
        posted[0].postings == posted[1].postings,
        "{name}: the postings differ: {:?} and {:?}",
        posted[0].postings,
        posted[1].postings
    );
    ensure!(
        posted[0].components == posted[1].components,
        "{name}: the components differ: {:?} and {:?}",
        posted[0].components,
        posted[1].components
    );
    let taxes: Vec<i64> = posted[0].components.iter().map(|(_, tax)| *tax).collect();
    ensure!(
        taxes == tax,
        "{name}: the tax per component is {taxes:?}, not {tax:?}"
    );
    let owed: i64 = posted[0]
        .postings
        .iter()
        .filter(|(code, _)| code == "2000")
        .map(|(_, amount)| -*amount)
        .sum();
    ensure!(
        owed == gross,
        "{name}: the amount owed is {owed}, not {gross}"
    );
    Ok(())
}

/// The named cases of INV-S01 on bills: T20 (InputRecoverable) and T20N
/// (InputIrrecoverable) for supplier V1, at line level and at document level.
fn bill_named_cases() -> Result<(), String> {
    let mut sales = Sales::new()?;
    let v1 = Sales::contact(&mut sales.bench, "V1")?;
    let new = |sales: &mut Sales, name: &str, level: RoundingLevel, percent: &str| {
        Sales::tax_code_with(
            &mut sales.bench,
            name,
            "0.20",
            RoundingModeName::HalfUp,
            level,
            percent,
        )
    };
    // Line level, HalfUp: N 1003, tax 201, G 1204; the tax is recoverable under T20 and in cost under T20N.
    let t20 = new(&mut sales, "BT20", RoundingLevel::Line, "100")?;
    named_bill_pair(
        &mut sales,
        "T20 1003",
        v1,
        t20,
        &["10.03"],
        &["12.04"],
        &[201],
        1204,
    )?;
    let t20n = new(&mut sales, "BT20N", RoundingLevel::Line, "0")?;
    named_bill_pair(
        &mut sales,
        "T20N 1003",
        v1,
        t20n,
        &["10.03"],
        &["12.04"],
        &[201],
        1204,
    )?;
    // Document level: lines 1003 and 1003 give tax 401 (line level 402), components [201, 200], G 2407.
    let t20d = new(&mut sales, "BT20D", RoundingLevel::Document, "100")?;
    named_bill_pair(
        &mut sales,
        "T20 document",
        v1,
        t20d,
        &["10.03", "10.03"],
        &["12.04", "12.03"],
        &[201, 200],
        2407,
    )?;
    let t20nd = new(&mut sales, "BT20ND", RoundingLevel::Document, "0")?;
    named_bill_pair(
        &mut sales,
        "T20N document",
        v1,
        t20nd,
        &["10.03", "10.03"],
        &["12.04", "12.03"],
        &[201, 200],
        2407,
    )?;
    // T20H, line level: tax 201 splits [101, 100] by allocate with weights [50, 50].
    let t20h = new(&mut sales, "BT20H", RoundingLevel::Line, "50")?;
    named_bill_pair(
        &mut sales,
        "T20H 1003",
        v1,
        t20h,
        &["10.03"],
        &["12.04"],
        &[101, 100],
        1204,
    )
}

// ---- S06: receipts, payments, allocation, aged lists ---------------------------

impl Sales {
    /// A receipt or a payment of `amount` on the bank account 1000.
    fn settlement(
        &mut self,
        kind: DocumentType,
        on: &str,
        who: Option<ContactId>,
        amount: &str,
    ) -> Result<Result<CommitReceipt, DocumentError>, String> {
        let counter = self
            .bench
            .account(if kind == DocumentType::CustomerReceipt {
                "1100"
            } else {
                "2000"
            })?;
        let bank = self.bench.account("1000")?;
        let input = DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: who,
            bank_account: Some(bank),
            to_bank_account: None,
            dates: DocumentDates::on(date(on)?),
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
        let (ledger, actor) = self.bench.session()?.parts();
        let draft = documents::save_draft(ledger, &input, actor)
            .map_err(|error| format!("saving a draft: {error}"))?;
        self.try_post(draft)
    }

    fn receipt(&mut self, on: &str, amount: &str) -> Result<CommitReceipt, String> {
        let who = Some(self.c1);
        self.settlement(DocumentType::CustomerReceipt, on, who, amount)?
            .map_err(|error| format!("posting a receipt: {error}"))
    }

    fn try_allocate(
        &mut self,
        from: &CommitReceipt,
        to: &CommitReceipt,
        amount: &str,
        on: &str,
    ) -> Result<Result<AllocationReceipt, DocumentError>, String> {
        let allocation_key = key(&self.next_key("alloc"))?;
        let utc = self.bench.tick()?;
        let input = AllocationInput {
            from_line: None,
            to_line: None,
            from: from.document_id,
            to: to.document_id,
            amount: gbp(amount),
            date: date(on)?,
        };
        let (ledger, actor) = self.bench.session()?.parts();
        let result =
            aurion_l2_subledger::open_items::allocate(ledger, &input, actor, &allocation_key, utc);
        if result.is_ok() {
            self.after_commit()?;
        }
        Ok(result)
    }

    fn try_unallocate(
        &mut self,
        id: AllocationId,
    ) -> Result<Result<AllocationReceipt, DocumentError>, String> {
        let unallocate_key = key(&self.next_key("unalloc"))?;
        let utc = self.bench.tick()?;
        let (ledger, actor) = self.bench.session()?.parts();
        let result =
            aurion_l2_subledger::open_items::unallocate(ledger, id, actor, &unallocate_key, utc);
        if result.is_ok() {
            self.after_commit()?;
        }
        Ok(result)
    }

    /// What is open on one document of a side: signed, 0 when it is not an open item.
    fn open_amount(&mut self, side: OpenItemSide, receipt: &CommitReceipt) -> Result<i64, String> {
        let query = OpenItemQuery {
            side,
            contact_id: None,
            as_of: None,
        };
        let items = list_open_items(self.bench.ledger()?, &query)
            .map_err(|error| format!("the open items: {error}"))?;
        items
            .iter()
            .find(|item| item.document_id == receipt.document_id)
            .map_or(Ok(0), |item| {
                aurion_money::parse(&item.open)
                    .map(|money| money.minor)
                    .map_err(|error| format!("an open amount: {error}"))
            })
    }

    /// The stored aged buckets are changed through the channel, as the Owner does.
    fn set_buckets(&mut self, value: &str) -> Result<(), String> {
        self.bench.tick()?;
        let saved: aurion_l1_ledger::audit::MasterDataReceipt = self
            .bench
            .fresh
            .dispatch(
                CommandName::SaveVaultSetting,
                &serde_json::json!({"change": {"kind": "setting", "key": "aged_buckets", "value": value}}),
            )
            .map_err(|error| format!("saving aged_buckets {value}: {error}"))?;
        ensure!(
            saved.object_ref == "setting:aged_buckets",
            "the setting is saved as {}",
            saved.object_ref
        );
        Ok(())
    }

    /// An aged list through the channel: the handler reads the vault setting.
    fn aged(&mut self, side: OpenItemSide, as_of: &str) -> Result<AgedList, String> {
        self.bench.tick()?;
        self.bench
            .fresh
            .dispatch(
                CommandName::AgedList,
                &aurion_l4_practice::commands::args::AgedListArgs {
                    side,
                    as_of: date(as_of)?,
                    contact_id: None,
                },
            )
            .map_err(|error| format!("the aged list: {error}"))
    }
}

fn amounts(texts: &[MoneyText]) -> Result<Vec<i64>, String> {
    texts
        .iter()
        .map(|text| {
            aurion_money::parse(text)
                .map(|money| money.minor)
                .map_err(|error| format!("an amount: {error}"))
        })
        .collect()
}

/// INV-S04 allocation_never_exceeds_open_amount: SD posted; CR-1 2030-02-15, C1,
/// 100000 and CR-2 2030-02-18, C1, 30000. A receipt and a payment with no contact
/// are refused with `ShapeInvalid`. Allocating CR-1 to SI-1: 100001 is
/// `ExceedsOpenAmount`, 100000 is accepted (SI-1 open 20000, CR-1 open 0, one
/// `ALLOCATION_MADE`); allocating CR-2 to SI-1: 20001 is `ExceedsOpenAmount`, 20000
/// is accepted (SI-1 open 0, CR-2 open 10000). No allocation writes a posting.
pub fn inv_s04(slice: Slice) -> Result<(), String> {
    crate::uk_checks::credit_note_gate_from_s10(slice)?;
    let mut sales = Sales::new()?;
    let (si1, _si2) = sales.sd()?;
    let cr1 = sales.receipt("2030-02-15", "1000.00")?;
    let cr2 = sales.receipt("2030-02-18", "300.00")?;
    ensure!(
        (cr1.journal_code.as_str(), cr1.number, cr2.number) == ("BK-1000", 1, 2),
        "the receipts are numbered {} {} and {}, not BK-1000 1 and 2",
        cr1.journal_code,
        cr1.number,
        cr2.number
    );
    for kind in [DocumentType::CustomerReceipt, DocumentType::SupplierPayment] {
        let before = sales.bench.row_counts()?;
        let refused = sales.settlement(kind, "2030-02-20", None, "10.00")?;
        ensure!(
            refused.as_ref().err().map(DocumentError::code) == Some("ShapeInvalid"),
            "{kind:?} with no contact returns {}, not ShapeInvalid",
            refused.map_or_else(|error| code_of(&error), |_| "success".to_owned())
        );
        ensure!(
            sales.bench.row_counts()? == before,
            "the refused {kind:?} wrote rows"
        );
    }
    let postings = sales.bench.count("SELECT COUNT(*) FROM l1_posting")?;

    let refused = sales.try_allocate(&cr1, &si1, "1000.01", "2030-02-15")?;
    ensure!(
        refused.as_ref().err().map(DocumentError::code) == Some("ExceedsOpenAmount"),
        "allocating 100001 returns {}, not ExceedsOpenAmount",
        refused.map_or_else(|error| code_of(&error), |_| "success".to_owned())
    );
    ensure!(
        sales.bench.count("SELECT COUNT(*) FROM l2_allocation")? == 0,
        "the refused allocation wrote a row"
    );
    sales
        .try_allocate(&cr1, &si1, "1000.00", "2030-02-15")?
        .map_err(|error| format!("allocating 100000: {error}"))?;
    let (si1_open, cr1_open) = (
        sales.open_amount(OpenItemSide::Receivable, &si1)?,
        sales.open_amount(OpenItemSide::Receivable, &cr1)?,
    );
    ensure!(
        (si1_open, cr1_open) == (20_000, 0),
        "SI-1 is open for {si1_open} and CR-1 for {cr1_open}, not 20000 and 0"
    );

    let refused = sales.try_allocate(&cr2, &si1, "200.01", "2030-02-18")?;
    ensure!(
        refused.as_ref().err().map(DocumentError::code) == Some("ExceedsOpenAmount"),
        "allocating 20001 returns {}, not ExceedsOpenAmount",
        refused.map_or_else(|error| code_of(&error), |_| "success".to_owned())
    );
    sales
        .try_allocate(&cr2, &si1, "200.00", "2030-02-18")?
        .map_err(|error| format!("allocating 20000: {error}"))?;
    let (si1_open, cr2_open) = (
        sales.open_amount(OpenItemSide::Receivable, &si1)?,
        sales.open_amount(OpenItemSide::Receivable, &cr2)?,
    );
    ensure!(
        (si1_open, cr2_open) == (0, -10_000),
        "SI-1 is open for {si1_open} and CR-2 for {cr2_open}, not 0 and -10000 (10000 unallocated)"
    );

    ensure!(
        sales.bench.count("SELECT COUNT(*) FROM l1_posting")? == postings,
        "an allocation wrote a posting"
    );
    let made = sales
        .bench
        .events()?
        .iter()
        .filter(|event| event.action.as_str() == "ALLOCATION_MADE")
        .count();
    ensure!(made == 2, "{made} ALLOCATION_MADE rows, not 2");
    Ok(())
}

/// INV-S05 unallocation_restores_open_items: SD and CR-1 posted; CR-1 allocated
/// 100000 to SI-1. Reversing SI-1 is `LiveAllocations` and writes nothing. The
/// un-allocation is a new row (`ALLOCATION_REMOVED`); the first row is unchanged;
/// SI-1 is open for 120000 and CR-1 for 100000; no posting; raw UPDATE and DELETE on
/// the first row abort; the second reversal of SI-1 commits.
pub fn inv_s05(slice: Slice) -> Result<(), String> {
    crate::uk_checks::credit_note_gate_from_s10(slice)?;
    let mut sales = Sales::new()?;
    let (si1, _) = sales.sd()?;
    let cr1 = sales.receipt("2030-02-15", "1000.00")?;
    let made = sales
        .try_allocate(&cr1, &si1, "1000.00", "2030-02-15")?
        .map_err(|error| format!("allocating: {error}"))?;
    let postings = sales.bench.count("SELECT COUNT(*) FROM l1_posting")?;

    let before = sales.bench.row_counts()?;
    let refused = sales.try_reverse(si1.document_id)?;
    ensure!(
        refused.as_ref().err().map(DocumentError::code) == Some("LiveAllocations"),
        "reversing SI-1 returns {}, not LiveAllocations",
        refused.map_or_else(|error| code_of(&error), |_| "success".to_owned())
    );
    ensure!(
        sales.bench.row_counts()? == before,
        "the refused reversal wrote rows"
    );

    let first_row = dump(
        &sales.bench.raw()?,
        "SELECT * FROM l2_allocation WHERE allocation_id = 1",
    )?;
    sales
        .try_unallocate(made.allocation_id)?
        .map_err(|error| format!("un-allocating: {error}"))?;
    ensure!(
        dump(
            &sales.bench.raw()?,
            "SELECT * FROM l2_allocation WHERE allocation_id = 1"
        )? == first_row,
        "the first allocation row changed"
    );
    ensure!(
        sales.bench.count("SELECT COUNT(*) FROM l2_allocation")? == 2,
        "the un-allocation is not a new row"
    );
    let removed = sales
        .bench
        .events()?
        .iter()
        .filter(|event| event.action.as_str() == "ALLOCATION_REMOVED")
        .count();
    ensure!(removed == 1, "{removed} ALLOCATION_REMOVED rows, not 1");
    let (si1_open, cr1_open) = (
        sales.open_amount(OpenItemSide::Receivable, &si1)?,
        sales.open_amount(OpenItemSide::Receivable, &cr1)?,
    );
    ensure!(
        (si1_open, cr1_open) == (120_000, -100_000),
        "SI-1 is open for {si1_open} and CR-1 for {cr1_open}, not 120000 and 100000"
    );
    ensure!(
        sales.bench.count("SELECT COUNT(*) FROM l1_posting")? == postings,
        "an allocation or un-allocation wrote a posting"
    );
    let again = sales.try_unallocate(made.allocation_id)?;
    ensure!(
        again.as_ref().err().map(DocumentError::code) == Some("AlreadyUnallocated"),
        "un-allocating twice returns {}",
        again.map_or_else(|error| code_of(&error), |_| "success".to_owned())
    );
    let raw = sales.bench.raw()?;
    for sql in [
        "UPDATE l2_allocation SET amount_minor = 1 WHERE allocation_id = 1",
        "DELETE FROM l2_allocation WHERE allocation_id = 1",
    ] {
        must_abort(&raw, sql, INSERT_ONLY)?;
    }
    sales
        .try_reverse(si1.document_id)?
        .map_err(|error| format!("the second reversal of SI-1: {error}"))?;
    Ok(())
}

/// INV-S06 aged_lists_sum_to_control: SD, PD, CR-1 (allocated 100000 to SI-1) and
/// CR-2 (unallocated) posted; SP-1 2030-02-20, V1, 12000, allocated to PB-2. At
/// 2030-03-31 the receivables total 42500 (CR-2 shows as -30000) and equal 1100;
/// the payables total 48000 and equal -2000's balance; each list's buckets add up.
/// Under the default buckets everything falls in 31-60; under the changed setting
/// 0,15,45 the receivables are -30000 in 16-45 and 72500 over 45. Totals equal the
/// control balances at three dates.
pub fn inv_s06(_slice: Slice) -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (si1, _si2) = sales.sd()?;
    let (v1, t20) = sales.supplier_and_code("V1", "T20B", "100")?;
    let t20n = Sales::tax_code_with(
        &mut sales.bench,
        "T20N",
        "0.20",
        RoundingModeName::HalfUp,
        RoundingLevel::Line,
        "0",
    )?;
    let draft = sales.bill(
        "2030-02-03",
        Some(v1),
        PriceMode::Exclusive,
        t20,
        &["400.00"],
    )?;
    sales.post(draft)?;
    let draft = sales.bill(
        "2030-02-05",
        Some(v1),
        PriceMode::Exclusive,
        t20n,
        &["100.00"],
    )?;
    let pb2 = sales.post(draft)?;
    let cr1 = sales.receipt("2030-02-15", "1000.00")?;
    sales.receipt("2030-02-18", "300.00")?;
    sales
        .try_allocate(&cr1, &si1, "1000.00", "2030-02-15")?
        .map_err(|error| format!("allocating CR-1: {error}"))?;
    let sp1 = sales
        .settlement(
            DocumentType::SupplierPayment,
            "2030-02-20",
            Some(v1),
            "120.00",
        )?
        .map_err(|error| format!("posting SP-1: {error}"))?;
    let allocation = AllocationInput {
        from_line: None,
        to_line: None,
        from: sp1.document_id,
        to: pb2.document_id,
        amount: gbp("120.00"),
        date: date("2030-02-20")?,
    };
    let allocation_key = key("s06-sp1")?;
    let utc = sales.bench.tick()?;
    let (ledger, actor) = sales.bench.session()?.parts();
    aurion_l2_subledger::open_items::allocate(ledger, &allocation, actor, &allocation_key, utc)
        .map_err(|error| format!("allocating SP-1: {error}"))?;
    sales.after_commit()?;

    let (rows, _) = sales.bench.trial_balance("0001-01-01", "2030-03-31")?;
    let balance = |code: &str| {
        rows.iter()
            .find(|(c, _)| c == code)
            .map_or(0, |(_, minor)| *minor)
    };
    ensure!(
        (balance("1100"), balance("2000")) == (42_500, -48_000),
        "1100 and 2000 are {} and {}",
        balance("1100"),
        balance("2000")
    );

    // Under the default buckets (nothing is stored yet).
    let receivables = sales.aged(OpenItemSide::Receivable, "2030-03-31")?;
    ensure!(
        receivables.bucket_labels == ["Not due", "1-30", "31-60", "61-90", "Over 90"],
        "the labels are {:?}",
        receivables.bucket_labels
    );
    ensure!(
        amounts(&receivables.bucket_totals)? == [0, 0, 42_500, 0, 0],
        "the receivable buckets are {:?}",
        amounts(&receivables.bucket_totals)?
    );
    let payables = sales.aged(OpenItemSide::Payable, "2030-03-31")?;
    ensure!(
        amounts(&payables.bucket_totals)? == [0, 0, 48_000, 0, 0],
        "the payable buckets are {:?}",
        amounts(&payables.bucket_totals)?
    );
    for (list, control) in [(&receivables, 42_500), (&payables, 48_000)] {
        let total = amounts(&[list.total.clone(), list.control_total.clone()])?;
        ensure!(
            total == [control, control],
            "an aged total and its control total are {total:?}, not {control}"
        );
        ensure!(
            amounts(&list.bucket_totals)?.iter().sum::<i64>() == control,
            "the buckets do not add up to the total"
        );
    }
    let shown: Vec<i64> = receivables
        .items
        .iter()
        .map(|item| {
            aurion_money::parse(&item.open)
                .map(|m| m.minor)
                .unwrap_or(0)
        })
        .collect();
    ensure!(
        shown.contains(&-30_000),
        "CR-2 is not shown as -30000: {shown:?}"
    );

    // Under the changed setting, 0,15,45: not due, 1-15, 16-45, over 45.
    sales.set_buckets("0,15,45")?;
    let receivables = sales.aged(OpenItemSide::Receivable, "2030-03-31")?;
    ensure!(
        receivables.bucket_labels == ["Not due", "1-15", "16-45", "Over 45"],
        "the changed labels are {:?}",
        receivables.bucket_labels
    );
    ensure!(
        amounts(&receivables.bucket_totals)? == [0, 0, -30_000, 72_500],
        "the changed receivable buckets are {:?}",
        amounts(&receivables.bucket_totals)?
    );
    let payables = sales.aged(OpenItemSide::Payable, "2030-03-31")?;
    ensure!(
        amounts(&payables.bucket_totals)? == [0, 0, 0, 48_000],
        "the changed payable buckets are {:?}",
        amounts(&payables.bucket_totals)?
    );

    // Three dates: the totals are the control balances and the rows add up.
    for as_of in ["2030-02-14", "2030-02-19", "2030-03-31"] {
        let receivables = sales.aged(OpenItemSide::Receivable, as_of)?;
        let payables = sales.aged(OpenItemSide::Payable, as_of)?;
        let (rows, _) = sales.bench.trial_balance("0001-01-01", as_of)?;
        let control = |code: &str| {
            rows.iter()
                .find(|(c, _)| c == code)
                .map_or(0, |(_, minor)| *minor)
        };
        let (ar_total, ap_total) = (
            amounts(std::slice::from_ref(&receivables.total))?[0],
            amounts(std::slice::from_ref(&payables.total))?[0],
        );
        ensure!(
            ar_total == control("1100"),
            "receivables at {as_of} total {ar_total}, 1100 is {}",
            control("1100")
        );
        ensure!(
            ap_total == -control("2000"),
            "payables at {as_of} total {ap_total}, 2000 is {}",
            control("2000")
        );
        for row in &receivables.rows {
            ensure!(
                amounts(&row.buckets)?.iter().sum::<i64>()
                    == amounts(std::slice::from_ref(&row.total))?[0],
                "a row of the receivables at {as_of} does not add up"
            );
        }
    }
    Ok(())
}

/// The S06 case of INV-L16: the vault setting `aged_buckets` is saved through
/// `save_vault_setting` as a new version row with one `POLICY_CHANGED` row and its
/// digests; raw UPDATE and DELETE on its rows abort; text outside the stored form
/// is `SettingInvalid` and writes nothing; the aged list reads the setting.
pub fn aged_buckets_cases() -> Result<(), String> {
    let mut sales = Sales::new()?;
    let policy = |sales: &mut Sales| -> Result<usize, String> {
        Ok(sales
            .bench
            .events()?
            .iter()
            .filter(|event| event.action.as_str() == "POLICY_CHANGED")
            .count())
    };
    let rows_before = policy(&mut sales)?;
    sales.bench.tick()?;
    let first: aurion_l1_ledger::audit::MasterDataReceipt = sales
        .bench
        .fresh
        .dispatch(CommandName::SaveVaultSetting, &serde_json::json!({"change": {"kind": "setting", "key": "aged_buckets", "value": "0,15,45"}}))
        .map_err(|error| format!("saving aged_buckets: {error}"))?;
    ensure!(
        first.version == 1 && first.before_digest.is_none(),
        "the first aged_buckets save is version {} with before {:?}",
        first.version,
        first.before_digest
    );
    ensure!(
        policy(&mut sales)? == rows_before + 1,
        "the save did not write exactly one POLICY_CHANGED row"
    );
    sales.bench.tick()?;
    let second: aurion_l1_ledger::audit::MasterDataReceipt = sales
        .bench
        .fresh
        .dispatch(CommandName::SaveVaultSetting, &serde_json::json!({"change": {"kind": "setting", "key": "aged_buckets", "value": "0,30,60,90"}}))
        .map_err(|error| format!("saving aged_buckets again: {error}"))?;
    ensure!(
        second.version == 2 && second.before_digest.as_deref() == Some(first.after_digest.as_str()),
        "the second save does not chain to the first"
    );
    let raw = sales.bench.raw()?;
    for sql in [
        "UPDATE l4_vault_setting_version SET value = 'x' WHERE setting_key = 'aged_buckets' AND version = 1",
        "DELETE FROM l4_vault_setting_version WHERE setting_key = 'aged_buckets' AND version = 2",
    ] {
        must_abort(&raw, sql, INSERT_ONLY)?;
    }
    for bad in ["30,60", "0,30,30", "0, 30", "0,x", ""] {
        let events = sales.bench.events()?.len();
        sales.bench.tick()?;
        let refused = sales.bench.fresh.dispatch::<_, aurion_l1_ledger::audit::MasterDataReceipt>(
            CommandName::SaveVaultSetting,
            &serde_json::json!({"change": {"kind": "setting", "key": "aged_buckets", "value": bad}}),
        );
        ensure!(
            refused.as_ref().err().map(CommandError::code) == Some("SettingInvalid"),
            "aged_buckets {bad:?} gives {refused:?}, not SettingInvalid"
        );
        ensure!(
            sales.bench.events()?.len() == events,
            "the refused value {bad:?} wrote an audit row"
        );
    }
    ensure!(
        sales.bench.count(
            "SELECT COUNT(*) FROM l4_vault_setting_version WHERE setting_key = 'aged_buckets'"
        )? == 2,
        "a refused value wrote a version row"
    );
    // The list reads the stored setting: the newest version is 0,30,60,90.
    let list = sales.aged(OpenItemSide::Receivable, "2030-03-31")?;
    ensure!(
        list.bucket_labels == ["Not due", "1-30", "31-60", "61-90", "Over 90"],
        "the aged list ignores the setting: {:?}",
        list.bucket_labels
    );
    Ok(())
}

/// The S06 case of INV-L17: one unit tagged L2 allocates CR-1 to SI-1 through
/// `l2.open_items.allocate_in`, commits a manual journal and ends in a fixture step.
/// With a failure injected after step 1, after step 2 and at step 3 the unit
/// returns `UnitRefused` and no allocation row, document, number or audit row
/// remains; the clean run commits both with contiguous audit rows.
pub fn allocation_unit_cases() -> Result<(), String> {
    let mut sales = Sales::new()?;
    let (si1, _) = sales.sd()?;
    let cr1 = sales.receipt("2030-02-15", "1000.00")?;
    let intent = manual_journal_intent(&mut sales)?;
    let today = current()?;
    let digest = sales.bench.digest()?;
    let counts = sales.bench.row_counts()?;
    let allocations = sales.bench.count("SELECT COUNT(*) FROM l2_allocation")?;
    let tail = sales.bench.events()?.last().map(|event| event.seq);

    for point in [
        FaultPoint::UnitAfterStep(1),
        FaultPoint::UnitAfterStep(2),
        FaultPoint::UnitAfterStep(3),
    ] {
        let outcome =
            allocation_unit_run(&mut sales, &cr1, &si1, intent.clone(), today, Some(point))?;
        match &outcome {
            Err(DocumentError::Ledger(LedgerError::UnitRefused(blockers)))
                if !blockers.is_empty() => {}
            other => {
                return Err(format!(
                    "{point:?}: the allocation unit returns {other:?}, not UnitRefused"
                ));
            }
        }
        ensure!(sales.bench.digest()? == digest, "{point:?}: D changed");
        ensure!(
            sales.bench.row_counts()? == counts,
            "{point:?}: rows remain from a step"
        );
        ensure!(
            sales.bench.count("SELECT COUNT(*) FROM l2_allocation")? == allocations,
            "{point:?}: an allocation row remains"
        );
        ensure!(
            sales.bench.events()?.last().map(|event| event.seq) == tail,
            "{point:?}: the audit tail changed"
        );
        let open = sales.open_amount(OpenItemSide::Receivable, &si1)?;
        ensure!(
            open == 120_000,
            "{point:?}: SI-1 is open for {open}, not 120000"
        );
    }
    let (made, journal) = allocation_unit_run(&mut sales, &cr1, &si1, intent, today, None)?
        .map_err(|error| format!("the clean run: {error}"))?;
    ensure!(
        (journal.journal_code.as_str(), journal.number) == ("GJ", 1),
        "the journal is {} {}, not GJ 1",
        journal.journal_code,
        journal.number
    );
    ensure!(
        journal.audit_seq == made.audit_seq + 1,
        "ALLOCATION_MADE and DOCUMENT_POSTED are not contiguous"
    );
    let open = sales.open_amount(OpenItemSide::Receivable, &si1)?;
    ensure!(
        open == 20_000,
        "after the clean run SI-1 is open for {open}, not 20000"
    );
    sales.after_commit()
}

/// One run of the allocation unit, with a fault armed or not.
fn allocation_unit_run(
    sales: &mut Sales,
    receipt: &CommitReceipt,
    invoice: &CommitReceipt,
    intent: DocumentIntent,
    today: aurion_l1_ledger::posting::CurrentDate,
    fault: Option<FaultPoint>,
) -> Result<Result<(AllocationReceipt, CommitReceipt), DocumentError>, String> {
    let (allocation_key, journal_key) = (key("l17-allocation")?, key("l17-journal-2")?);
    let utc: UtcTimestamp = sales.bench.tick()?;
    let input = AllocationInput {
        from_line: None,
        to_line: None,
        from: receipt.document_id,
        to: invoice.document_id,
        amount: gbp("1000.00"),
        date: date("2030-02-15")?,
    };
    let (ledger, actor) = sales.bench.session()?.parts();
    if let Some(point) = fault {
        ledger.arm(point);
    }
    let provenance = ProvenanceFacts::authored(actor, utc);
    Ok(with_unit(ledger, actor, LayerTag::L2, |unit| {
        let made =
            aurion_l2_subledger::open_items::allocate_in(unit, &input, &allocation_key, utc, &aurion_l2_subledger::documents::ManualTaxDeterminer)?;
        unit.step_done()?;
        let validated = validate(unit, intent, today)?;
        let journal = unit.commit(
            &CommitRequest {
                intent: validated,
                provenance: provenance.clone(),
            },
            &journal_key,
            utc,
        )?;
        unit.step_done()?;
        // Step 3: the fixture step that the failure is injected at.
        unit.step_done()?;
        Ok::<_, DocumentError>((made, journal))
    }))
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
        inv_s10(Slice::parse("S05").expect("a slice")).expect("INV-S10 with AP");
    }

    #[test]
    fn inv_s04_allocation_never_exceeds_the_open_amount() {
        inv_s04(Slice::parse("S06").expect("a slice")).expect("INV-S04");
    }

    #[test]
    fn inv_s05_unallocation_restores_open_items() {
        inv_s05(Slice::parse("S06").expect("a slice")).expect("INV-S05");
    }

    #[test]
    fn inv_s06_aged_lists_sum_to_control() {
        inv_s06(Slice::parse("S06").expect("a slice")).expect("INV-S06");
    }

    #[test]
    fn inv_l16_aged_buckets_setting() {
        aged_buckets_cases().expect("INV-L16 from S06");
    }

    #[test]
    fn inv_l17_allocation_unit() {
        allocation_unit_cases().expect("INV-L17 from S06");
    }

    #[test]
    fn inv_s03_ap_control_equals_open_items() {
        inv_s03(Slice::parse("S05").expect("a slice")).expect("INV-S03");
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
        inv_s01(Slice::parse("S05").expect("a slice")).expect("INV-S01 with bills");
    }

    #[test]
    fn inv_l16_master_data_cases_of_s04() {
        master_data_cases().expect("INV-L16 from S04");
    }
}
