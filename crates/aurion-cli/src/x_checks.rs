//! The rows of the later-horizon gates the owner approved (section 10).
//!
//! INV-X01: multi-currency, approved by the owner on 25 December 2026.

use aurion_l1_ledger::chart::{self, AccountInput, AccountType};
use aurion_l1_ledger::fx::{self, FxRateInput, RatePurpose};
use aurion_l1_ledger::posting::{
    self, CommitReceipt, CommitRequest, DocumentDates, DocumentType, ProvenanceFacts,
};
use aurion_l2_subledger::documents::{
    self, ContactInput, ContactState, DocumentDraftInput, DraftLine, ManualTaxDeterminer,
    PriceMode, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState,
};
use aurion_l2_subledger::ids::{ContactId, TaxCodeId};
use aurion_l2_subledger::open_items::{
    self, AllocationInput, OpenItemQuery, OpenItemSide, ar_control, list_open_items,
};
use aurion_l3_jurisdiction::unified_overlay::{self, OverlaySwitches, SettlementFacts};
use aurion_money::MoneyText;

use crate::harness::{Binding, Slice};
use crate::ledger_checks::{Bench, current, date, key};

/// The rows this module binds.
pub const BINDINGS: &[Binding] = &[Binding {
    id: "INV-X01",
    check: inv_x01,
}];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

const MANUAL: ManualTaxDeterminer = ManualTaxDeterminer;

fn usd(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "USD".to_owned(),
    }
}

/// INV-X01 fx_invoice_at_rate_a_settled_at_rate_b_posts_realised_difference_and_books_balance:
/// base GBP; SalesInvoice 2030-03-01 USD 1000.00 at 0.80 posts Dr 1100 80000, Cr 4000
/// 80000; CustomerReceipt 2030-03-20 USD 1000.00 at 0.75 posts Dr 1000 75000, Cr 1100
/// 75000; allocated in full. The FxRealisation in GJ posts Dr the difference account
/// 5000, Cr 1100 5000; 1100 is 0, no USD item is open, every document sums to 0 in
/// GBP and the trial balance to 0. At 0.85 the difference is a 5000 credit.
pub fn inv_x01(_slice: Slice) -> Result<(), String> {
    run(Fx::new()?, "0.75", 75_000, 5_000)?;
    run(Fx::new()?, "0.85", 85_000, -5_000)
}

fn run(mut fx: Fx, rate_b: &str, received: i64, difference: i64) -> Result<(), String> {
    fx.rate("2030-03-01", "0.80")?;
    fx.rate("2030-03-20", rate_b)?;
    let (ar, sales, bank) = (fx.bench.account("1100")?, fx.bench.account("4000")?, fx.bench.account("1000")?);
    let invoice = fx.post(DocumentType::SalesInvoice, "2030-03-01", sales, None, Some(fx.zero))?;
    let receipt = fx.post(DocumentType::CustomerReceipt, "2030-03-20", ar, Some(bank), None)?;
    let invoice_view = fx.bench.document(invoice.document_id)?;
    let receipt_view = fx.bench.document(receipt.document_id)?;
    let shown = |view: &posting::DocumentView| {
        view.intent
            .postings
            .iter()
            .map(|posting| (posting.account_id, posting.amount_minor))
            .collect::<Vec<_>>()
    };
    ensure!(
        shown(&invoice_view) == vec![(ar, 80_000), (sales, -80_000)],
        "the invoice posts {:?}",
        shown(&invoice_view)
    );
    ensure!(
        shown(&receipt_view) == vec![(bank, received), (ar, -received)],
        "the receipt posts {:?}",
        shown(&receipt_view)
    );

    // Allocated in full, in USD.
    let utc = fx.bench.tick()?;
    let allocation = AllocationInput {
        from: receipt.document_id,
        to: invoice.document_id,
        amount: usd("1000.00"),
        date: date("2030-03-20")?,
        from_line: None,
        to_line: None,
    };
    let (ledger, actor) = fx.bench.session()?.parts();
    open_items::allocate(ledger, &allocation, actor, &key(&format!("alloc-{rate_b}"))?, utc)
        .map_err(|error| format!("allocating in USD: {error}"))?;
    let open = list_open_items(
        fx.bench.ledger()?,
        &OpenItemQuery {
            as_of: None,
            side: OpenItemSide::Receivable,
            contact_id: None,
        },
    )
    .map_err(|error| format!("the open items: {error}"))?;
    ensure!(open.is_empty(), "USD items stay open after a full allocation: {open:?}");

    // The realised difference, off and then on.
    let facts = SettlementFacts {
        settled: invoice_view,
        paying: receipt_view,
        control_account: ar,
        difference_account: fx.difference,
        allocated_minor: 100_000,
        date: date("2030-03-20")?,
    };
    let off = unified_overlay::fx_realisation(OverlaySwitches::default(), &facts);
    ensure!(
        off.as_ref().map_err(|error| error.code()) == Err("OverlayOff"),
        "with multi-currency off the overlay gives {off:?}"
    );
    let intent = unified_overlay::fx_realisation(OverlaySwitches { multi_currency: true }, &facts)
        .map_err(|error| format!("the realisation: {}", error.code()))?;
    let utc = fx.bench.tick()?;
    let (ledger, actor) = fx.bench.session()?.parts();
    let validated = posting::validate(ledger, intent, current()?)
        .map_err(|error| format!("validating the realisation: {error}"))?;
    let realised = posting::commit(
        ledger,
        CommitRequest {
            intent: validated,
            provenance: ProvenanceFacts::authored(actor, utc),
        },
        actor,
        &key(&format!("realise-{rate_b}"))?,
        utc,
    )
    .map_err(|error| format!("committing the realisation: {error}"))?;
    let view = fx.bench.document(realised.document_id)?;
    ensure!(view.journal_code == "GJ", "the realisation is numbered in {}", view.journal_code);
    ensure!(
        shown(&view) == vec![(fx.difference, difference), (ar, -difference)],
        "the realisation posts {:?}",
        shown(&view)
    );

    // Every document sums to zero in GBP (and in USD), 1100 is zero, and the books
    // balance with AR equal to its open items.
    let documents = fx.bench.documents()?;
    let mut on_ar = 0_i64;
    for document in &documents {
        let sum: i64 = document.intent.postings.iter().map(|posting| posting.amount_minor).sum();
        ensure!(sum == 0, "document {} sums to {sum} in GBP", document.number);
        if let Some(txn) = &document.intent.fx {
            let sum: i64 = txn.txn.iter().map(|amount| amount.amount_minor).sum();
            ensure!(sum == 0, "document {} sums to {sum} in {}", document.number, txn.currency);
        }
        on_ar += document
            .intent
            .postings
            .iter()
            .filter(|posting| posting.account_id == ar)
            .map(|posting| posting.amount_minor)
            .sum::<i64>();
    }
    ensure!(on_ar == 0, "1100 holds {on_ar}");
    fx.bench.total_is_zero()?;
    let control = ar_control(fx.bench.ledger()?).map_err(|error| format!("AR control: {error}"))?;
    ensure!(control.matches(), "AR control {control:?}");
    Ok(())
}

/// A fresh ledger with CH, one customer, a zero-rate code and an exchange
/// difference account.
struct Fx {
    bench: Bench,
    customer: ContactId,
    zero: TaxCodeId,
    difference: chart::AccountId,
}

impl Fx {
    fn new() -> Result<Fx, String> {
        let mut bench = Bench::with_ch()?;
        let utc = bench.tick()?;
        let (ledger, actor) = bench.session()?.parts();
        let saved = chart::save_account(
            ledger,
            &AccountInput {
                account_id: None,
                code: "7900".to_owned(),
                name: "Exchange differences".to_owned(),
                alt_name: None,
                account_type: AccountType::Expense,
                flags: Default::default(),
                analysis_class: None,
                active: true,
            },
            actor,
            utc,
        )
        .map_err(|error| format!("saving 7900: {error}"))?;
        let difference = saved
            .object_ref
            .strip_prefix("account:")
            .and_then(|id| id.parse::<chart::AccountId>().ok())
            .ok_or_else(|| format!("7900 is saved as {}", saved.object_ref))?;
        let utc = bench.tick()?;
        let (ledger, actor) = bench.session()?.parts();
        documents::save_contact(
            ledger,
            &ContactInput {
                country: None,
                tax_identifier: None,
                tax_identifier_state: Default::default(),
                party_kind: Default::default(),
                contact_id: None,
                name: "US customer".to_owned(),
                state: ContactState::Active,
            },
            actor,
            utc,
        )
        .map_err(|error| format!("saving the customer: {error}"))?;
        let customer = documents::list_contacts(ledger)
            .map_err(|error| format!("listing contacts: {error}"))?
            .last()
            .map(|view| view.contact_id)
            .ok_or("no contact was saved")?;
        let tax = bench.account("2200")?;
        let utc = bench.tick()?;
        let (ledger, actor) = bench.session()?.parts();
        documents::save_tax_code(
            ledger,
            &TaxCodeInput {
                cartridge_code: None,
                tax_code_id: None,
                name: "Z0".to_owned(),
                rate: "0".to_owned(),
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
        .map_err(|error| format!("saving Z0: {error}"))?;
        let zero = documents::list_tax_codes(ledger)
            .map_err(|error| format!("listing tax codes: {error}"))?
            .last()
            .map(|view| view.tax_code_id)
            .ok_or("no tax code was saved")?;
        Ok(Fx {
            bench,
            customer,
            zero,
            difference,
        })
    }

    fn rate(&mut self, on: &str, rate: &str) -> Result<(), String> {
        let utc = self.bench.tick()?;
        let (ledger, actor) = self.bench.session()?.parts();
        let input = FxRateInput {
            currency: "USD".to_owned(),
            date: date(on)?,
            purpose: RatePurpose::Book,
            rate: rate.to_owned(),
            publisher: "Test fixture".to_owned(),
        };
        fx::record_rate(ledger, &input, actor, utc)
            .map(|_| ())
            .map_err(|error| format!("recording {rate} on {on}: {error}"))
    }

    /// Posts a one-line USD 1000.00 document on `account`.
    fn post(
        &mut self,
        kind: DocumentType,
        on: &str,
        account: chart::AccountId,
        bank: Option<chart::AccountId>,
        code: Option<TaxCodeId>,
    ) -> Result<CommitReceipt, String> {
        let input = DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: Some(self.customer),
            bank_account: bank,
            to_bank_account: None,
            dates: DocumentDates::on(date(on)?),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: account,
                description: String::new(),
                amount: usd("1000.00"),
                tax_code_id: code,
                quantity: None,
            }],
        };
        let posting_key = key(&format!("{}-{on}", kind.as_str()))?;
        let utc = self.bench.tick()?;
        let today = current()?;
        let (ledger, actor) = self.bench.session()?.parts();
        let draft = documents::save_draft(ledger, &input, actor)
            .map_err(|error| format!("saving a draft: {error}"))?;
        let provenance = ProvenanceFacts::authored(actor, utc);
        documents::post(ledger, draft, &provenance, actor, &posting_key, utc, today, &MANUAL)
            .map_err(|error| format!("posting a USD {}: {error}", kind.as_str()))
    }
}
