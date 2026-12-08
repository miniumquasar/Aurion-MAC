//! The checks of S40: INV-R10 (with its activity case), INV-R11 and the scenarios of `s40-activity`,
//! `s40-ratios-all-cartridges` and `s40-ratio-refusals`. Every command goes through
//! `l4.commands.dispatch`; the expected figures are read from the L1 statement queries directly
//! and worked by hand in the golden files (never from the program's output).

use std::collections::BTreeMap;

use aurion_l1_ledger::Date;
use aurion_l1_ledger::chart::{AccountType, AnalysisClass};
use aurion_l1_ledger::posting::{
    DateRange, PeriodSelector, PresentationSign, Statement, balance_sheet, profit_and_loss,
};
use aurion_l4_practice::commands::CommandName;
use aurion_l5_review::proposal::{Colour, ProposalPayload, Proposer, RejectArgs, colour_of};
use aurion_l6_readmodels::activity::ActivityStats;
use aurion_l6_readmodels::cache::CacheStats;
use aurion_l6_readmodels::commands::{PeriodArgs, RebuildArgs};
use aurion_l6_readmodels::ratios::{RatioLine, RatioReport};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use crate::harness::{Binding, Slice};
use crate::period_checks::Lab;
use crate::s36_checks::{approve, documents, propose, world};

/// The bindings of the rows first due at S40.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-R10",
        check: inv_r10,
    },
    Binding {
        id: "INV-R11",
        check: inv_r11,
    },
];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

fn date_of(text: &str) -> Result<Date, String> {
    text.parse().map_err(|error| format!("{text}: {error}"))
}

fn report(lab: &mut Lab, from: &str, to: &str) -> Result<RatioReport, String> {
    lab.send(
        CommandName::ComputeRatios,
        &PeriodArgs {
            from: from.to_owned(),
            to: to.to_owned(),
        },
    )
}

fn ratio<'a>(report: &'a RatioReport, id: &str) -> Result<&'a RatioLine, String> {
    report
        .ratios
        .iter()
        .find(|line| line.id == id)
        .ok_or_else(|| format!("no ratio {id}"))
}

/// The presented amount of a statement row, read from the kernel query.
fn cell(statement: &Statement, code: &str) -> Decimal {
    statement
        .lines
        .iter()
        .find(|line| line.cell.row_key == code)
        .map_or(Decimal::ZERO, |line| {
            let minor = i128::from(line.amount.minor);
            let signed = if line.presentation_sign == PresentationSign::Negated {
                -minor
            } else {
                minor
            };
            Decimal::from_i128_with_scale(signed, u32::from(line.amount.currency.exponent()))
        })
}

fn two(value: Decimal) -> String {
    format!("{:.2}", value.round_dp(2))
}

/// The statements of a period straight from the kernel.
fn statements(lab: &mut Lab, from: &str, to: &str) -> Result<(Statement, Statement), String> {
    let session = lab.fresh.session()?;
    let book = session.book_id();
    let end = date_of(to)?;
    let sheet = balance_sheet(session.connection(), book, end)
        .map_err(|error| format!("the balance sheet: {error}"))?;
    let result = profit_and_loss(
        session.connection(),
        book,
        &PeriodSelector::Range(DateRange {
            start: date_of(from)?,
            end,
        }),
    )
    .map_err(|error| format!("the profit and loss: {error}"))?;
    Ok((sheet, result))
}

/// The accounts and classes of the main fixture.
fn classify_main(lab: &mut Lab) -> Result<(), String> {
    use AccountType as T;
    use AnalysisClass as C;
    for (code, account_type, class) in [
        ("1010", T::Asset, C::Cash),
        ("1150", T::Asset, C::TradeReceivables),
        ("2050", T::Liability, C::TradePayables),
        ("2300", T::Liability, C::OtherCurrentLiabilities),
        ("3000", T::Equity, C::Equity),
        ("4000", T::Income, C::Revenue),
        ("5000", T::Expense, C::CostOfSales),
        ("6000", T::Expense, C::OperatingExpenses),
    ] {
        lab.class_account(code, account_type, class)?;
    }
    Ok(())
}

fn post(lab: &mut Lab, on: &str, debit: &str, credit: &str, amount: &str) -> Result<(), String> {
    lab.at(&format!("{on}T09:30:00Z"))?;
    lab.journal(on, debit, credit, amount, false)?
        .map(|_| ())
        .map_err(|code| format!("journal {on}: {code}"))
}

/// The books of the main fixture: the three journals of JS and three more.
fn main_books(lab: &mut Lab) -> Result<(), String> {
    classify_main(lab)?;
    lab.js()?;
    post(lab, "2030-01-25", "1150", "4000", "1000.00")?;
    post(lab, "2030-01-26", "5000", "2050", "400.00")?;
    post(lab, "2030-01-27", "5000", "1010", "200.00")
}

fn cache_file(lab: &Lab) -> std::path::PathBuf {
    lab.fresh.vault_path().join("cache").join("cache.db")
}

/// `s40-ratios-all-cartridges`: every numerator and denominator equals the L1 statement query, on
/// the neutral chart and on the United Kingdom vault; the cache deleted and rebuilt gives the same
/// values and an unchanged posting digest.
pub fn ratios_all_cartridges() -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s40-ratios-all-cartridges"));
    out.insert("note".to_owned(), json!("January 2030 on the neutral chart: cash 6600.00, receivables 1000.00, payables 400.00, revenue 4000.00, cost of sales 600.00, operating expenses 1200.00, equity 5000.00, net result 2200.00, 31 days; there is no inventory account, which counts as zero. On the United Kingdom vault (February 2030): cash 2500.00 after revenue of 3000.00 and rent of 500.00, so only the ratios whose groups have accounts are computed."));

    // The neutral chart.
    let mut lab = Lab::new(None)?;
    main_books(&mut lab)?;
    lab.at("2030-02-01T09:00:00Z")?;
    let first = report(&mut lab, "2030-01-01", "2030-01-31")?;
    let (sheet, result) = statements(&mut lab, "2030-01-01", "2030-01-31")?;
    let figure = |code: &str| {
        let sheet_value = cell(&sheet, code);
        if sheet_value.is_zero() {
            cell(&result, code)
        } else {
            sheet_value
        }
    };
    let cash = figure("1010");
    let receivables = figure("1150");
    let payables = figure("2050") + figure("2300");
    let revenue = cell(&result, "4000");
    let cost = cell(&result, "5000");
    let equity = figure("3000");
    let expected: BTreeMap<&str, (Decimal, Decimal)> = BTreeMap::from([
        ("current_ratio", (cash + receivables, payables)),
        ("quick_ratio", (cash + receivables, payables)),
        ("cash_ratio", (cash, payables)),
        ("receivable_days", (receivables, revenue)),
        ("payable_days", (cell(&sheet, "2050"), cost)),
        ("gross_margin", (revenue - cost, revenue)),
        ("net_margin", (cell(&result, "result"), revenue)),
        ("debt_to_equity", (payables, equity)),
    ]);
    let mut equal = serde_json::Map::new();
    for (id, (numerator, denominator)) in &expected {
        let line = ratio(&first, id)?;
        equal.insert(
            (*id).to_owned(),
            json!(
                line.numerator.as_deref() == Some(two(*numerator).as_str())
                    && line.denominator.as_deref() == Some(two(*denominator).as_str())
            ),
        );
    }
    out.insert(
        "neutral_numerators_and_denominators_equal_the_statement_query".to_owned(),
        Value::Object(equal),
    );
    let shown: Vec<Value> = first
        .ratios
        .iter()
        .map(|line| {
            json!({"id": line.id, "display": line.display, "numerator": line.numerator,
                   "denominator": line.denominator})
        })
        .collect();
    out.insert(
        "neutral".to_owned(),
        json!({"days": first.days, "ratios": shown}),
    );
    out.insert(
        "sentences".to_owned(),
        json!({
            "current_ratio": ratio(&first, "current_ratio")?.sentence,
            "receivable_days": ratio(&first, "receivable_days")?.sentence,
        }),
    );
    out.insert(
        "unrounded_value_is_kept".to_owned(),
        json!({"payable_days_value_has_more_than_two_decimals":
            ratio(&first, "payable_days")?.value.as_deref().is_some_and(|text| {
                text.split('.').nth(1).is_some_and(|fraction| fraction.len() > 2)
            }),
            "payable_days_display": ratio(&first, "payable_days")?.display}),
    );

    // The cache: rebuild, delete, rebuild; the values and the digest do not move.
    let digest = lab.digest()?;
    let kept: CacheStats = lab.send(CommandName::RebuildReadModels, &RebuildArgs {})?;
    let file_made = cache_file(&lab).is_file();
    std::fs::remove_file(cache_file(&lab))
        .map_err(|error| format!("deletes the cache: {error}"))?;
    let emptied: CacheStats = lab.send(CommandName::RebuildReadModels, &RebuildArgs {})?;
    let again = report(&mut lab, "2030-01-01", "2030-01-31")?;
    let rebuilt: CacheStats = lab.send(CommandName::RebuildReadModels, &RebuildArgs {})?;
    out.insert(
        "cache".to_owned(),
        json!({
            "entries_kept_by_the_first_rebuild": kept.ratio_entries,
            "file_exists_after_rebuild": file_made,
            "entries_after_deleting_the_file": emptied.ratio_entries,
            "values_equal_after_deleting_and_rebuilding": again == first,
            "entries_after_the_last_rebuild": rebuilt.ratio_entries,
            "posting_digest_unchanged": lab.digest()? == digest,
        }),
    );

    // The United Kingdom vault, from the same code path.
    let mut uk = crate::uk_checks::UkLab::new()?;
    {
        use AccountType as T;
        use AnalysisClass as C;
        for (code, account_type, class) in [
            ("1015", T::Asset, C::Cash),
            ("4000", T::Income, C::Revenue),
            ("6000", T::Expense, C::OperatingExpenses),
        ] {
            uk.lab.class_account(code, account_type, class)?;
        }
    }
    post(&mut uk.lab, "2030-02-12", "1015", "4000", "3000.00")?;
    post(&mut uk.lab, "2030-02-20", "6000", "1015", "500.00")?;
    uk.lab.at("2030-03-01T09:00:00Z")?;
    let uk_report = report(&mut uk.lab, "2030-02-01", "2030-02-28")?;
    let (_, uk_result) = statements(&mut uk.lab, "2030-02-01", "2030-02-28")?;
    let uk_revenue = cell(&uk_result, "4000");
    let uk_net = cell(&uk_result, "result");
    let gross = ratio(&uk_report, "gross_margin")?;
    let net = ratio(&uk_report, "net_margin")?;
    out.insert(
        "united_kingdom".to_owned(),
        json!({
            "gross_margin_equals_the_statement_query": gross.numerator.as_deref() == Some(two(uk_revenue).as_str())
                && gross.denominator.as_deref() == Some(two(uk_revenue).as_str()),
            "net_margin_equals_the_statement_query": net.numerator.as_deref() == Some(two(uk_net).as_str())
                && net.denominator.as_deref() == Some(two(uk_revenue).as_str()),
            "gross_margin": gross.display,
            "net_margin": net.display,
            "current_ratio": ratio(&uk_report, "current_ratio")?.error,
        }),
    );
    Ok(Value::Object(out))
}

fn error_of(line: &RatioLine) -> Value {
    json!({"error": line.error, "classes": line.classes, "value": line.value})
}

/// `s40-ratio-refusals`.
pub fn ratio_refusals() -> Result<Value, String> {
    use AccountType as T;
    use AnalysisClass as C;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s40-ratio-refusals"));
    out.insert("note".to_owned(), json!("A vault with no payables class refuses only the ratios that use that group, naming its classes; a vault with no inventory account computes the current and quick ratios with inventory as zero; net margin takes the result of the profit-and-loss query; a vault with no revenue refuses the revenue-denominated ratios with ZeroDenominator; 0.085 shows as 0.09 while 0.085 is kept."));

    // No payables or other current liabilities class anywhere.
    let mut a = Lab::new(None)?;
    for (code, account_type, class) in [
        ("1010", T::Asset, C::Cash),
        ("1150", T::Asset, C::TradeReceivables),
        ("3000", T::Equity, C::Equity),
        ("4000", T::Income, C::Revenue),
        ("5000", T::Expense, C::CostOfSales),
    ] {
        a.class_account(code, account_type, class)?;
    }
    post(&mut a, "2030-01-05", "1010", "3000", "5000.00")?;
    post(&mut a, "2030-01-10", "1150", "4000", "1000.00")?;
    post(&mut a, "2030-01-15", "5000", "1010", "300.00")?;
    a.at("2030-02-01T09:00:00Z")?;
    let ra = report(&mut a, "2030-01-01", "2030-01-31")?;
    let (_, a_result) = statements(&mut a, "2030-01-01", "2030-01-31")?;
    let mut refused = serde_json::Map::new();
    let mut computed = serde_json::Map::new();
    for line in &ra.ratios {
        if line.outcome == "refused" {
            refused.insert(line.id.clone(), error_of(line));
        } else {
            computed.insert(line.id.clone(), json!(line.display));
        }
    }
    out.insert(
        "no_payables_group".to_owned(),
        json!({"refused": refused, "computed": computed}),
    );
    out.insert(
        "net_margin_takes_the_statement_result".to_owned(),
        json!(
            ratio(&ra, "net_margin")?.numerator.as_deref()
                == Some(two(cell(&a_result, "result")).as_str())
        ),
    );

    // No inventory account while every other group has one: current and quick ratios compute.
    let mut b = Lab::new(None)?;
    main_books(&mut b)?;
    b.at("2030-02-01T09:00:00Z")?;
    let rb = report(&mut b, "2030-01-01", "2030-01-31")?;
    out.insert(
        "no_inventory_account".to_owned(),
        json!({"current_ratio": ratio(&rb, "current_ratio")?.display,
               "quick_ratio": ratio(&rb, "quick_ratio")?.display}),
    );

    // A revenue account that has no postings.
    let mut z = Lab::new(None)?;
    for (code, account_type, class) in [
        ("1010", T::Asset, C::Cash),
        ("1150", T::Asset, C::TradeReceivables),
        ("2050", T::Liability, C::TradePayables),
        ("3000", T::Equity, C::Equity),
        ("4000", T::Income, C::Revenue),
        ("5000", T::Expense, C::CostOfSales),
    ] {
        z.class_account(code, account_type, class)?;
    }
    post(&mut z, "2030-01-05", "1010", "3000", "5000.00")?;
    post(&mut z, "2030-01-10", "5000", "2050", "400.00")?;
    z.at("2030-02-01T09:00:00Z")?;
    let rz = report(&mut z, "2030-01-01", "2030-01-31")?;
    out.insert(
        "zero_revenue".to_owned(),
        json!({
            "receivable_days": error_of(ratio(&rz, "receivable_days")?),
            "gross_margin": error_of(ratio(&rz, "gross_margin")?),
            "net_margin": error_of(ratio(&rz, "net_margin")?),
            "current_ratio": ratio(&rz, "current_ratio")?.display,
            "payable_days": ratio(&rz, "payable_days")?.display,
        }),
    );

    // Rounding: 170.00 / 2000.00 is 0.085, shown 0.09 and kept 0.085.
    let mut r = Lab::new(None)?;
    for (code, account_type, class) in [
        ("1010", T::Asset, C::Cash),
        ("4000", T::Income, C::Revenue),
        ("5000", T::Expense, C::CostOfSales),
    ] {
        r.class_account(code, account_type, class)?;
    }
    post(&mut r, "2030-01-05", "1010", "4000", "2000.00")?;
    post(&mut r, "2030-01-10", "5000", "1010", "1830.00")?;
    r.at("2030-02-01T09:00:00Z")?;
    let rr = report(&mut r, "2030-01-01", "2030-01-31")?;
    let margin = ratio(&rr, "gross_margin")?;
    out.insert(
        "rounding".to_owned(),
        json!({"display": margin.display, "stored": margin.value}),
    );
    Ok(Value::Object(out))
}

fn counts(rows: &[aurion_l6_readmodels::activity::CountRow]) -> BTreeMap<String, u32> {
    rows.iter()
        .map(|row| (row.key.clone(), row.count))
        .collect()
}

/// `s40-activity`.
pub fn activity() -> Result<Value, String> {
    let mut w = world()?;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s40-activity"));
    out.insert("note".to_owned(), json!("March 2030: two rent proposals, one approved unchanged (a Green BankSpend) and one rejected, and a bank line coded by hand (a Purple BankSpend). The counts by type equal the documents of l1.posting.list_documents, the counts by colour equal l5.proposal.colour_of over them, the counts by decision equal the proposal states; they are the same after the cache is deleted and rebuilt, and no posting moves."));
    let one = w.line("2030-03-04", "-450.00", "RENT 1")?;
    let two_line = w.line("2030-03-11", "-450.00", "RENT 2")?;
    let hand = w.line("2030-03-18", "-60.00", "PARKING")?;
    let payload: ProposalPayload = w.payload("5000", "RENT")?;
    let first = propose(&mut w, Proposer::Rule, one, payload.clone())?;
    let second = propose(&mut w, Proposer::Rule, two_line, payload)?;
    w.lab.at("2030-03-20T10:00:00Z")?;
    approve(&mut w, first, None)?;
    let _: Value = w.lab.send(
        CommandName::Reject,
        &RejectArgs {
            proposal_id: second.to_string(),
            reason: "not this one".to_owned(),
        },
    )?;
    let account = w.lab.account("5000")?;
    let tax = w.t0;
    let _: Value = w.lab.send(
        CommandName::CodeStatementLine,
        &aurion_l4_practice::commands::args::CodeStatementLineArgs {
            coding: aurion_l2_subledger::documents::LineCoding {
                line: hand,
                account_id: account,
                tax_code_id: Some(tax),
                contact_id: None,
                narrative: "PARKING".to_owned(),
                tracking: Vec::new(),
            },
            idempotency_key: aurion_l1_ledger::posting::IdempotencyKey::new("s40-hand")
                .map_err(|error| format!("a key: {error}"))?,
        },
    )?;
    let stats: ActivityStats = w.lab.send(
        CommandName::ActivityStatistics,
        &PeriodArgs {
            from: "2030-03-01".to_owned(),
            to: "2030-03-31".to_owned(),
        },
    )?;
    // The same counts from the kernel directly.
    let docs = documents(&mut w)?;
    let mut by_type: BTreeMap<String, u32> = BTreeMap::new();
    let mut by_colour: BTreeMap<String, u32> = ["purple", "amber", "green", "blue"]
        .iter()
        .map(|key| ((*key).to_owned(), 0))
        .collect();
    for document in &docs {
        *by_type
            .entry(document.intent.header.document_type.as_str().to_owned())
            .or_default() += 1;
        let key = match colour_of(&document.provenance) {
            Colour::Purple => "purple",
            Colour::Amber => "amber",
            Colour::Green => "green",
            Colour::Blue => "blue",
        };
        *by_colour.entry(key.to_owned()).or_default() += 1;
    }
    let states: BTreeMap<String, u32> = {
        let raw = w.lab.fresh.raw()?;
        let mut statement = raw
            .prepare("SELECT state, COUNT(*) FROM l5_proposal GROUP BY state")
            .map_err(|error| format!("{error}"))?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
            })
            .map_err(|error| format!("{error}"))?;
        rows.collect::<Result<_, _>>()
            .map_err(|error| format!("{error}"))?
    };
    let decisions = counts(&stats.by_decision);
    out.insert("by_type".to_owned(), json!(counts(&stats.by_type)));
    out.insert("by_colour".to_owned(), json!(counts(&stats.by_colour)));
    out.insert("by_decision".to_owned(), json!(decisions));
    out.insert(
        "counts_equal_the_kernel".to_owned(),
        json!({
            "by_type": counts(&stats.by_type) == by_type,
            "by_colour": counts(&stats.by_colour) == by_colour,
            "by_decision": decisions.iter().all(|(state, count)| states.get(state).copied().unwrap_or(0) == *count),
        }),
    );
    // The cache: delete it, rebuild, ask again.
    let digest = w.lab.digest()?;
    let cache = cache_file(&w.lab);
    let made = cache.is_file();
    std::fs::remove_file(&cache).map_err(|error| format!("deletes the cache: {error}"))?;
    let _: CacheStats = w
        .lab
        .send(CommandName::RebuildReadModels, &RebuildArgs {})?;
    let again: ActivityStats = w.lab.send(
        CommandName::ActivityStatistics,
        &PeriodArgs {
            from: "2030-03-01".to_owned(),
            to: "2030-03-31".to_owned(),
        },
    )?;
    out.insert(
        "after_deleting_the_cache".to_owned(),
        json!({"file_existed": made, "counts_equal": again == stats,
               "posting_digest_unchanged": w.lab.digest()? == digest}),
    );
    Ok(Value::Object(out))
}

/// INV-R10 rebuilding_read_models_changes_no_posting.
fn inv_r10(_slice: Slice) -> Result<(), String> {
    let v = ratios_all_cartridges()?;
    let cache = &v["cache"];
    ensure!(
        cache["values_equal_after_deleting_and_rebuilding"] == json!(true)
            && cache["posting_digest_unchanged"] == json!(true)
            && cache["file_exists_after_rebuild"] == json!(true),
        "the ratio cache: {cache}"
    );
    let a = activity()?;
    ensure!(
        a["counts_equal_the_kernel"]
            == json!({"by_type": true, "by_colour": true, "by_decision": true})
            && a["after_deleting_the_cache"]["counts_equal"] == json!(true)
            && a["after_deleting_the_cache"]["posting_digest_unchanged"] == json!(true),
        "the activity counts: {a}"
    );
    Ok(())
}

/// INV-R11 ratio_refuses_without_required_classes.
fn inv_r11(_slice: Slice) -> Result<(), String> {
    let v = ratio_refusals()?;
    let refused = &v["no_payables_group"]["refused"];
    ensure!(
        refused["current_ratio"]["error"] == "MissingClass"
            && refused["current_ratio"]["value"].is_null()
            && v["no_payables_group"]["computed"]["gross_margin"].is_string(),
        "the refusal of a missing group: {}",
        v["no_payables_group"]
    );
    ensure!(
        v["zero_revenue"]["gross_margin"]["error"] == "ZeroDenominator"
            && v["zero_revenue"]["current_ratio"].is_string(),
        "the zero denominator: {}",
        v["zero_revenue"]
    );
    ensure!(
        v["no_inventory_account"]["current_ratio"].is_string(),
        "inventory is not counted as zero"
    );
    Ok(())
}
