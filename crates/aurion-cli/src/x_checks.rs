//! The rows of the later-horizon gates the owner approved (section 10).
//!
//! INV-X01: multi-currency, INV-X02: group workspaces (the unified gate) and INV-X03:
//! second books, all approved by the owner on 25 December 2026.

use aurion_l1_ledger::chart::{self, AccountInput, AccountType};
use aurion_l1_ledger::fx::{self, FxRateInput, RatePurpose};
use aurion_l1_ledger::posting::{
    self, CommitReceipt, CommitRequest, DocumentDates, DocumentIntent, DocumentType, PostingLine,
    ProvenanceFacts,
};
use aurion_l2_subledger::documents::{
    self, ContactInput, ContactState, DocumentDraftInput, DraftLine, ManualTaxDeterminer,
    PriceMode, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState,
};
use aurion_l2_subledger::ids::{ContactId, TaxCodeId};
use aurion_l2_subledger::open_items::{
    self, AllocationInput, OpenItemQuery, OpenItemSide, ar_control, list_open_items,
};
use aurion_l1_ledger::books;
use aurion_l3_jurisdiction::unified_overlay::{self, OverlaySwitches, PolicySet};
use aurion_money::MoneyText;
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{PostEliminationArgs, PostFxRealisationArgs};
use aurion_l1_ledger::journal::LineInput;
use serde_json::json;

use crate::harness::{Binding, Slice};
use crate::ledger_checks::{Bench, current, date, key};

/// The Owner turns an overlay later feature on, as the screens do.
fn turn_on(bench: &mut Bench, feature: &str) -> Result<(), String> {
    bench.tick()?;
    let change = json!({"change": {"kind": "later_feature", "feature": feature, "enabled": true}});
    bench
        .fresh
        .dispatch::<_, serde_json::Value>(CommandName::SaveVaultSetting, &change)
        .map(|_| ())
        .map_err(|error| format!("turning {feature} on: {}", error.code()))
}

/// The rows this module binds.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-X01",
        check: inv_x01,
    },
    Binding {
        id: "INV-X02",
        check: inv_x02,
    },
    Binding {
        id: "INV-X03",
        check: inv_x03,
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
    run(Fx::new()?, "0.85", 85_000, -5_000)?;
    revalue(Fx::new()?)
}

/// The period-end revaluation (provisional policy, its own switch): an open USD 1000.00
/// invoice at 0.80 and an unallocated USD 200.00 receipt (an advance) at 0.80, revalued on
/// 2030-03-31 at 0.90. Refused until both switches are on; then GJ posts Dr 1100 10000, Cr
/// the difference account 10000, the advance untouched, reversed on 2030-04-01; AR equals its
/// open items on both days and the books balance.
fn revalue(mut fx: Fx) -> Result<(), String> {
    fx.rate("2030-03-01", "0.80")?;
    fx.rate("2030-03-31", "0.90")?;
    let (ar, sales, bank) = (fx.bench.account("1100")?, fx.bench.account("4000")?, fx.bench.account("1000")?);
    fx.post(DocumentType::SalesInvoice, "2030-03-01", sales, None, Some(fx.zero), usd("1000.00"))?;
    fx.post(DocumentType::CustomerReceipt, "2030-03-10", ar, Some(bank), None, usd("200.00"))?;
    let args = aurion_l4_practice::commands::args::PostRevaluationArgs {
        date: date("2030-03-31")?,
        difference_account: fx.difference,
        idempotency_key: key("revalue")?,
    };
    turn_on(&mut fx.bench, "multi_currency")?;
    fx.bench.tick()?;
    let off = fx.bench.fresh.dispatch::<_, CommitReceipt>(CommandName::PostRevaluation, &args);
    ensure!(
        off.as_ref().map_err(|error| error.code()) == Err("OverlayOff"),
        "with revaluation off the command gives {off:?}"
    );
    turn_on(&mut fx.bench, "fx_revaluation")?;
    fx.bench.tick()?;
    let posted: CommitReceipt = fx
        .bench
        .fresh
        .dispatch(CommandName::PostRevaluation, &args)
        .map_err(|error| format!("posting the revaluation: {}", error.code()))?;
    let view = fx.bench.document(posted.document_id)?;
    let lines: Vec<_> = view.intent.postings.iter().map(|line| (line.account_id, line.amount_minor)).collect();
    ensure!(view.journal_code == "GJ", "the revaluation is numbered in {}", view.journal_code);
    ensure!(lines == vec![(ar, 10_000), (fx.difference, -10_000)], "the revaluation posts {lines:?}");
    let reversal = view.reversed_by.ok_or("the revaluation has no reversal")?;
    let reversal = fx.bench.document(reversal)?;
    ensure!(
        reversal.intent.header.dates.date == date("2030-04-01")?,
        "the reversal is dated {}",
        reversal.intent.header.dates.date
    );
    for day in ["2030-03-31", "2030-04-01"] {
        let control = open_items::control_as_of(fx.bench.ledger()?, OpenItemSide::Receivable, date(day)?)
            .map_err(|error| format!("AR control on {day}: {error}"))?;
        ensure!(control.matches(), "AR control on {day}: {control:?}");
    }
    fx.bench.total_is_zero()
}

fn run(mut fx: Fx, rate_b: &str, received: i64, difference: i64) -> Result<(), String> {
    fx.rate("2030-03-01", "0.80")?;
    fx.rate("2030-03-20", rate_b)?;
    let (ar, sales, bank) = (fx.bench.account("1100")?, fx.bench.account("4000")?, fx.bench.account("1000")?);
    let invoice = fx.post(DocumentType::SalesInvoice, "2030-03-01", sales, None, Some(fx.zero), usd("1000.00"))?;
    let receipt = fx.post(DocumentType::CustomerReceipt, "2030-03-20", ar, Some(bank), None, usd("1000.00"))?;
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

    // The realised difference through the command a person runs: refused while the
    // vault's multi-currency later feature is off, posted once the Owner turns it on.
    let realise = PostFxRealisationArgs {
        settled: invoice.document_id,
        paying: receipt.document_id,
        difference_account: fx.difference,
        idempotency_key: key(&format!("realise-{rate_b}"))?,
    };
    fx.bench.tick()?;
    let off = fx.bench.fresh.dispatch::<_, CommitReceipt>(CommandName::PostFxRealisation, &realise);
    ensure!(
        off.as_ref().map_err(|error| error.code()) == Err("OverlayOff"),
        "with multi-currency off the command gives {off:?}"
    );
    turn_on(&mut fx.bench, "multi_currency")?;
    fx.bench.tick()?;
    let realised: CommitReceipt = fx
        .bench
        .fresh
        .dispatch(CommandName::PostFxRealisation, &realise)
        .map_err(|error| format!("posting the realisation: {}", error.code()))?;
    let view = fx.bench.document(realised.document_id)?;
    ensure!(view.journal_code == "GJ", "the realisation is numbered in {}", view.journal_code);
    ensure!(
        shown(&view) == vec![(fx.difference, difference), (ar, -difference)],
        "the realisation posts {:?}",
        shown(&view)
    );
    // A second realisation of the same pair, under a new key, is refused.
    fx.bench.tick()?;
    let again = PostFxRealisationArgs {
        idempotency_key: key(&format!("realise-again-{rate_b}"))?,
        ..realise
    };
    let twice = fx.bench.fresh.dispatch::<_, CommitReceipt>(CommandName::PostFxRealisation, &again);
    ensure!(
        twice.as_ref().map_err(|error| error.code()) == Err("AlreadyRealised"),
        "a second realisation gives {twice:?}"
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

/// INV-X02 unified_overlay_writes_no_elimination_in_statutory_book: entity vaults E1
/// and E2, E1 holding a receivable of 50000 from E2, with digests D1 and D2. A group
/// workspace reads their balances (authorised snapshots, read only) and posts the
/// elimination in its own group book's GJ. An Elimination aimed at E1's statutory book
/// is refused (`StatutoryBookTarget`) by the overlay and by L1; D1 and D2 do not change
/// and neither entity chart gains an account.
pub fn inv_x02(_slice: Slice) -> Result<(), String> {
    let gbp = |text: &str| MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    };
    let on = date("2030-03-31")?;
    let mut e1 = Fx::new()?;
    let sales = e1.bench.account("4000")?;
    e1.post(DocumentType::SalesInvoice, "2030-03-01", sales, None, Some(e1.zero), gbp("500.00"))?;
    let mut e2 = Fx::new()?;
    let purchases = e2.bench.account("5000")?;
    e2.post(DocumentType::PurchaseBill, "2030-03-01", purchases, None, Some(e2.zero), gbp("500.00"))?;
    let (d1, d2) = (e1.bench.digest()?, e2.bench.digest()?);
    let (c1, c2) = (chart_of(&mut e1.bench)?, chart_of(&mut e2.bench)?);
    let receivable = balance(&mut e1.bench, "1100")?;
    let payable = -balance(&mut e2.bench, "2000")?;
    ensure!(receivable == 50_000 && payable == 50_000, "the snapshots read {receivable} and {payable}");

    // The group workspace: a vault of its own with a group book.
    // Declared, and later eliminated in, through the commands a person runs.
    let mut group = Bench::with_ch()?;
    group.tick()?;
    group
        .fresh
        .dispatch::<_, serde_json::Value>(CommandName::DeclareGroupBook, &json!({}))
        .map_err(|error| format!("declaring the group book: {}", error.code()))?;
    let ic_receivable = save_account(&mut group, "1150", "Intercompany receivable", AccountType::Asset)?;
    let ic_payable = save_account(&mut group, "2150", "Intercompany payable", AccountType::Liability)?;
    let pair = |amount: i64| {
        vec![
            PostingLine {
                account_id: ic_payable,
                amount_minor: amount,
            },
            PostingLine {
                account_id: ic_receivable,
                amount_minor: -amount,
            },
        ]
    };
    let on_switch = OverlaySwitches {
        unified: true,
        ..OverlaySwitches::default()
    };
    let off = unified_overlay::build_elimination(OverlaySwitches::default(), group.ledger()?, on, "E1-E2", pair(receivable));
    ensure!(off.as_ref().map_err(|error| error.code()) == Err("OverlayOff"), "with the gate off: {off:?}");
    let intent = unified_overlay::build_elimination(on_switch, group.ledger()?, on, "E1-E2", pair(receivable))
        .map_err(|error| format!("the elimination: {}", error.code()))?;
    let eliminate = PostEliminationArgs {
        date: on,
        narrative: "E1-E2".to_owned(),
        lines: vec![
            LineInput { account_id: ic_payable, amount: gbp("500.00"), narrative: None },
            LineInput { account_id: ic_receivable, amount: gbp("-500.00"), narrative: None },
        ],
        idempotency_key: key("eliminate")?,
    };
    group.tick()?;
    let off = group.fresh.dispatch::<_, CommitReceipt>(CommandName::PostElimination, &eliminate);
    ensure!(
        off.as_ref().map_err(|error| error.code()) == Err("OverlayOff"),
        "with the unified feature off the command gives {off:?}"
    );
    turn_on(&mut group, "unified")?;
    let posted: CommitReceipt = group
        .fresh
        .dispatch(CommandName::PostElimination, &eliminate)
        .map_err(|error| format!("posting the elimination: {}", error.code()))?;
    let view = group.document(posted.document_id)?;
    ensure!(
        view.journal_code == "GJ" && view.intent.header.document_type == DocumentType::Elimination,
        "the elimination is a {:?} in {}",
        view.intent.header.document_type,
        view.journal_code
    );
    group.total_is_zero()?;

    // E1's statutory book is refused by the overlay and by L1 itself.
    let refused = unified_overlay::build_elimination(on_switch, e1.bench.ledger()?, on, "E1-E2", pair(receivable));
    ensure!(
        refused.as_ref().map_err(|error| error.code()) == Err("StatutoryBookTarget"),
        "the overlay aimed at E1 gives {refused:?}"
    );
    let mut aimed: DocumentIntent = intent;
    aimed.header.book_id = e1.bench.fresh.session.book_id;
    aimed.postings = vec![
        PostingLine {
            account_id: e1.bench.account("2000")?,
            amount_minor: receivable,
        },
        PostingLine {
            account_id: e1.bench.account("1100")?,
            amount_minor: -receivable,
        },
    ];
    for (line, posting) in aimed.lines.iter_mut().zip(&aimed.postings) {
        line.account_id = posting.account_id;
    }
    let l1 = posting::validate(e1.bench.ledger()?, aimed, current()?);
    ensure!(
        l1.as_ref().map_err(|error| error.code()) == Err("StatutoryBookTarget"),
        "L1 validates an Elimination in E1 as {l1:?}"
    );

    // Segregation: the entity vaults are exactly as they were.
    ensure!(e1.bench.digest()? == d1, "D1 changed");
    ensure!(e2.bench.digest()? == d2, "D2 changed");
    ensure!(chart_of(&mut e1.bench)? == c1 && chart_of(&mut e2.bench)? == c2, "an entity chart changed");
    for entity in [&mut e1.bench, &mut e2.bench] {
        let eliminations = entity
            .documents()?
            .iter()
            .filter(|document| document.intent.header.document_type == DocumentType::Elimination)
            .count();
        ensure!(eliminations == 0, "an entity holds {eliminations} eliminations");
    }
    Ok(())
}

/// INV-X03 second_book_is_second_pipeline_not_copy: a multi-country vault with its
/// statutory book B1 and a second book B2 whose policy set recognises rent (6000) as a
/// lease expense (6100). One manual journal intent is committed: one document, one
/// number; B1 keeps the intent's postings, B2 holds its own recognition, and each book
/// sums to zero. Its reversal negates both books in one unit. A single-country vault
/// refuses a second book (`SingleCountryMode`).
pub fn inv_x03(_slice: Slice) -> Result<(), String> {
    let switches = OverlaySwitches {
        multi_book: true,
        ..OverlaySwitches::default()
    };
    let mut bench = Bench::with_ch()?;
    let (rent, cash) = (bench.account("6000")?, bench.account("1010")?);
    let lease = save_account(&mut bench, "6100", "Lease expense", AccountType::Expense)?;
    let policy = serde_json::to_string(&PolicySet {
        remap: vec![(rent, lease)],
    })
    .map_err(|error| format!("the policy set: {error}"))?;
    let utc = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    books::enable_second_book(ledger, "B2", &policy, true, actor, utc)
        .map_err(|error| format!("enabling B2: {error}"))?;
    let b2 = books::second_books(bench.ledger()?)
        .map_err(|error| format!("the second books: {error}"))?
        .pop()
        .ok_or("B2 is not listed")?;

    let statutory = vec![
        PostingLine {
            account_id: rent,
            amount_minor: 45_000,
        },
        PostingLine {
            account_id: cash,
            amount_minor: -45_000,
        },
    ];
    let lines = statutory
        .iter()
        .map(|posting| aurion_l1_ledger::posting::IntentLine {
            account_id: posting.account_id,
            amount_minor: posting.amount_minor,
            narrative: None,
            tracking: Vec::new(),
        })
        .collect();
    let intent = DocumentIntent::new(
        aurion_l1_ledger::posting::IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::ManualJournal,
            book_id: bench.fresh.session.book_id,
            dates: DocumentDates::on(date("2030-04-05")?),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "Rent".to_owned(),
        },
        lines,
        statutory.clone(),
    );
    let off = unified_overlay::recognise(OverlaySwitches::default(), &intent, &b2.policy_set);
    ensure!(off.as_ref().map_err(|error| error.code()) == Err("OverlayOff"), "with the gate off: {off:?}");
    let second = unified_overlay::recognise(switches, &intent, &b2.policy_set)
        .map_err(|error| format!("recognising in B2: {}", error.code()))?;
    ensure!(second != statutory, "B2 recognised a copy of B1: {second:?}");
    let utc = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let validated = posting::validate(ledger, intent, current()?)
        .map_err(|error| format!("validating: {error}"))?;
    let committed = books::commit(
        ledger,
        CommitRequest {
            intent: validated,
            provenance: ProvenanceFacts::authored(actor, utc),
        },
        &[books::Recognised {
            second_book_id: b2.second_book_id,
            postings: second.clone(),
        }],
        actor,
        &key("two-books")?,
        utc,
    )
    .map_err(|error| format!("committing in two books: {error}"))?;
    let documents = bench.documents()?;
    ensure!(documents.len() == 1, "{} documents for one intent", documents.len());
    let view = bench.document(committed.document_id)?;
    ensure!(view.intent.postings == statutory, "B1 holds {:?}", view.intent.postings);
    let in_b2 = |bench: &mut Bench, document| -> Result<Vec<PostingLine>, String> {
        Ok(books::second_postings(bench.ledger()?, document)
            .map_err(|error| format!("B2 postings: {error}"))?
            .into_iter()
            .filter(|(book, _)| *book == b2.second_book_id)
            .map(|(_, posting)| posting)
            .collect())
    };
    ensure!(in_b2(&mut bench, committed.document_id)? == second, "B2 holds the wrong postings");
    let sum = |postings: &[PostingLine]| postings.iter().map(|posting| posting.amount_minor).sum::<i64>();
    ensure!(sum(&second) == 0 && sum(&statutory) == 0, "a book does not sum to zero");

    // The reversal negates both books.
    let utc = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let reversed = aurion_l1_ledger::journal::reverse_manual_journal(
        ledger,
        committed.document_id,
        None,
        actor,
        &key("reverse-two-books")?,
        utc,
    )
    .map_err(|error| format!("reversing: {error}"))?;
    let negate = |postings: &[PostingLine]| {
        postings
            .iter()
            .map(|posting| PostingLine {
                account_id: posting.account_id,
                amount_minor: -posting.amount_minor,
            })
            .collect::<Vec<_>>()
    };
    let reversal = bench.document(reversed.document_id)?;
    ensure!(reversal.intent.postings == negate(&statutory), "B1 reversal {:?}", reversal.intent.postings);
    ensure!(in_b2(&mut bench, reversed.document_id)? == negate(&second), "B2 is not reversed with B1");
    bench.total_is_zero()?;

    // A single-country vault has no second book.
    let mut single = Bench::with_ch()?;
    let utc = single.tick()?;
    let (ledger, actor) = single.session()?.parts();
    let refused = books::enable_second_book(ledger, "B2", &policy, false, actor, utc);
    ensure!(
        refused.as_ref().map_err(|error| error.code()) == Err("SingleCountryMode"),
        "a single-country vault enables a second book: {refused:?}"
    );
    ensure!(
        books::second_books(single.ledger()?).map_err(|error| error.to_string())?.is_empty(),
        "the single-country vault lists a second book"
    );
    through_commands()
}

/// INV-X03 through the commands a person runs: refused while the multi-book later feature is
/// off and in a single-country vault; once the vault is multi-country the Owner adds B2, and an
/// ordinary posting is recognised in B2 by the vault's own recogniser, with no caller help.
fn through_commands() -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let (rent, cash) = (bench.account("6000")?, bench.account("1010")?);
    let lease = save_account(&mut bench, "6100", "Lease expense", AccountType::Expense)?;
    let enable = json!({"name": "B2", "remap": [[rent, lease]]});
    let attempt = |bench: &mut Bench| -> Result<Result<serde_json::Value, String>, String> {
        bench.tick()?;
        Ok(bench
            .fresh
            .dispatch::<_, serde_json::Value>(CommandName::EnableSecondBook, &enable)
            .map_err(|error| error.code().to_owned()))
    };
    let off = attempt(&mut bench)?;
    ensure!(off == Err("OverlayOff".to_owned()), "with multi-book off: {off:?}");
    turn_on(&mut bench, "multi_book")?;
    let single = attempt(&mut bench)?;
    ensure!(single == Err("SingleCountryMode".to_owned()), "in a single-country vault: {single:?}");
    bench.tick()?;
    let answers = json!({"change": {"kind": "setup_answers", "answers": {"multi_country": true, "multi_currency": false}}});
    bench
        .fresh
        .dispatch::<_, serde_json::Value>(CommandName::SaveVaultSetting, &answers)
        .map_err(|error| format!("answering multi-country: {}", error.code()))?;
    attempt(&mut bench)?.map_err(|code| format!("enabling B2: {code}"))?;

    let statutory = vec![
        PostingLine { account_id: rent, amount_minor: 12_000 },
        PostingLine { account_id: cash, amount_minor: -12_000 },
    ];
    let intent = DocumentIntent::new(
        aurion_l1_ledger::posting::IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::ManualJournal,
            book_id: bench.fresh.session.book_id,
            dates: DocumentDates::on(date("2030-04-06")?),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "Rent".to_owned(),
        },
        statutory
            .iter()
            .map(|posting| aurion_l1_ledger::posting::IntentLine {
                account_id: posting.account_id,
                amount_minor: posting.amount_minor,
                narrative: None,
                tracking: Vec::new(),
            })
            .collect(),
        statutory.clone(),
    );
    let utc = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let validated = posting::validate(ledger, intent, current()?).map_err(|error| format!("validating: {error}"))?;
    let request = CommitRequest {
        intent: validated,
        provenance: ProvenanceFacts::authored(actor, utc),
    };
    let committed = posting::commit(ledger, request, actor, &key("ordinary")?, utc)
        .map_err(|error| format!("an ordinary commit in a two-book vault: {error}"))?;
    let in_b2: Vec<_> = books::second_postings(bench.ledger()?, committed.document_id)
        .map_err(|error| format!("B2 postings: {error}"))?
        .into_iter()
        .map(|(_, posting)| (posting.account_id, posting.amount_minor))
        .collect();
    ensure!(in_b2 == vec![(lease, 12_000), (cash, -12_000)], "B2 recognised {in_b2:?}");
    bench.tick()?;
    let listed: serde_json::Value = bench
        .fresh
        .dispatch(CommandName::SecondBooks, &json!({}))
        .map_err(|error| format!("listing second books: {}", error.code()))?;
    ensure!(listed[0]["balances"].as_array().map(Vec::len) == Some(2), "B2 lists {listed}");
    Ok(())
}

/// The codes and names of a vault's accounts.
fn chart_of(bench: &mut Bench) -> Result<Vec<(String, String)>, String> {
    Ok(chart::list_accounts(bench.ledger()?, &Default::default())
        .map_err(|error| format!("the chart: {error}"))?
        .into_iter()
        .map(|account| (account.code, account.name))
        .collect())
}

/// The balance of an account over every posted document (read only).
fn balance(bench: &mut Bench, code: &str) -> Result<i64, String> {
    let account = bench.account(code)?;
    Ok(bench
        .documents()?
        .iter()
        .flat_map(|document| document.intent.postings.iter())
        .filter(|posting| posting.account_id == account)
        .map(|posting| posting.amount_minor)
        .sum())
}

/// Saves a plain account on `bench`.
fn save_account(
    bench: &mut Bench,
    code: &str,
    name: &str,
    account_type: AccountType,
) -> Result<chart::AccountId, String> {
    let utc = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let input = AccountInput {
        account_id: None,
        code: code.to_owned(),
        name: name.to_owned(),
        alt_name: None,
        account_type,
        flags: Default::default(),
        analysis_class: None,
        active: true,
    };
    let saved = chart::save_account(ledger, &input, actor, utc)
        .map_err(|error| format!("saving {code}: {error}"))?;
    saved
        .object_ref
        .strip_prefix("account:")
        .and_then(|id| id.parse::<chart::AccountId>().ok())
        .ok_or_else(|| format!("{code} is saved as {}", saved.object_ref))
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
        let difference = save_account(&mut bench, "7900", "Exchange differences", AccountType::Expense)?;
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
        amount: MoneyText,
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
                amount,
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
