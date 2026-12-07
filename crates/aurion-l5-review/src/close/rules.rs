//! The pack-declared checklist items of the three kinds that make an item of their own
//! (`RequiredTrackingCategory`, `UntaggedLine`, `UnpaidBillWindow`). The two kinds that are
//! flags (`UnallocatedPayment`, `ManualJournalOnTaxAccount`) only attach a note to a built-in
//! item and are read in `build`.
//!
//! The blueprint names the kinds and says a rule carries parameters; it does not fix their
//! shape. This crate reads: `RequiredTrackingCategory` `{"category": "<name>"}`,
//! `UnpaidBillWindow` `{"days": <whole number>}`, `UntaggedLine` none. A rule whose parameters
//! cannot be read fails its item rather than passing it by silence (D-106).

use aurion_l1_ledger::LedgerError;
use aurion_l1_ledger::chart::{self, AccountId, AccountType, ChartFilter};
use aurion_l1_ledger::posting::{DateRange, DocumentFilter, DocumentType, list_documents};
use aurion_l1_ledger::{Date, LedgerConnection};
use aurion_l2_subledger::open_items::{OpenItemQuery, OpenItemSide, list_open_items};
use aurion_money::parse;

use super::build::{CloseError, CloseInputs, PackRule};
use super::{ChecklistItem, EvidenceRow, ItemStatus};

/// The kind that requires every income or expense line of the month to carry a value of one
/// tracking category.
pub const KIND_REQUIRED_CATEGORY: &str = "RequiredTrackingCategory";
/// The kind that lists income and expense lines of the month with no tracking value at all.
pub const KIND_UNTAGGED_LINE: &str = "UntaggedLine";
/// The kind that lists payables still open at the month end and older than a number of days.
pub const KIND_UNPAID_BILL_WINDOW: &str = "UnpaidBillWindow";

fn evidence(object_ref: String, note: String, amount_minor: Option<i64>) -> EvidenceRow {
    EvidenceRow {
        object_ref,
        note,
        amount_minor,
    }
}

fn result(rule: &PackRule, status: ItemStatus, rows: Vec<EvidenceRow>) -> ChecklistItem {
    let status = if rows.is_empty() {
        ItemStatus::Pass
    } else {
        status
    };
    ChecklistItem {
        id: rule.item_id.clone(),
        status,
        evidence: rows,
    }
}

fn unreadable(rule: &PackRule, why: &str) -> ChecklistItem {
    ChecklistItem {
        id: rule.item_id.clone(),
        status: ItemStatus::Fail,
        evidence: vec![evidence(
            format!("rule:{}", rule.item_id),
            format!("{} rule {why}", rule.kind),
            None,
        )],
    }
}

/// One income or expense line of a posted document in the month.
struct ProfitLine {
    document: String,
    label: String,
    amount_minor: i64,
    tracking: Vec<chart::TrackingValueId>,
}

fn profit_lines(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
) -> Result<Vec<ProfitLine>, CloseError> {
    let profit: Vec<AccountId> = chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .filter(|account| {
            matches!(
                account.account_type,
                AccountType::Income | AccountType::Expense
            )
        })
        .map(|account| account.account_id)
        .collect();
    let documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book,
            document_type: None,
            journal_code: None,
            range: Some(DateRange {
                start: first,
                end: last,
            }),
        },
    )?;
    let mut lines = Vec::new();
    for document in documents {
        if matches!(
            document.intent.header.document_type,
            DocumentType::YearEndClose | DocumentType::OpeningBalance
        ) {
            continue;
        }
        for line in &document.intent.lines {
            if profit.contains(&line.account_id) {
                lines.push(ProfitLine {
                    document: format!("document:{}", document.document_id),
                    label: format!("{}-{}", document.journal_code, document.number),
                    amount_minor: line.amount_minor,
                    tracking: line.tracking.clone(),
                });
            }
        }
    }
    Ok(lines)
}

/// The items of the pack's rules of the three own-item kinds, in rule order.
pub(super) fn pack_items(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
    inputs: &CloseInputs,
) -> Result<Vec<ChecklistItem>, CloseError> {
    let mut items = Vec::new();
    for rule in &inputs.rules {
        let item = match rule.kind.as_str() {
            KIND_REQUIRED_CATEGORY => required_category(ledger, book, first, last, rule)?,
            KIND_UNTAGGED_LINE => untagged(ledger, book, first, last, rule)?,
            KIND_UNPAID_BILL_WINDOW => unpaid_bills(ledger, last, rule)?,
            _ => continue,
        };
        items.push(item);
    }
    Ok(items)
}

fn required_category(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
    rule: &PackRule,
) -> Result<ChecklistItem, CloseError> {
    let Some(name) = rule
        .params
        .as_ref()
        .and_then(|params| params.get("category"))
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(unreadable(rule, "has no category parameter"));
    };
    let categories = chart::list_tracking(ledger)?;
    let Some(category) = categories.iter().find(|category| category.name == name) else {
        return Ok(unreadable(
            rule,
            &format!("names the category {name}, which the book does not have"),
        ));
    };
    let mut rows = Vec::new();
    for line in profit_lines(ledger, book, first, last)? {
        let tagged = line.tracking.iter().any(|value| {
            category
                .values
                .iter()
                .any(|candidate| candidate.value_id == *value)
        });
        if !tagged {
            rows.push(evidence(
                line.document,
                format!("{} has no {name} value", line.label),
                Some(line.amount_minor),
            ));
        }
    }
    Ok(result(rule, ItemStatus::Fail, rows))
}

fn untagged(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
    rule: &PackRule,
) -> Result<ChecklistItem, CloseError> {
    let rows = profit_lines(ledger, book, first, last)?
        .into_iter()
        .filter(|line| line.tracking.is_empty())
        .map(|line| {
            evidence(
                line.document,
                format!("{} has a line with no tracking value", line.label),
                Some(line.amount_minor),
            )
        })
        .collect();
    Ok(result(rule, ItemStatus::Review, rows))
}

fn unpaid_bills(
    ledger: &LedgerConnection,
    last: Date,
    rule: &PackRule,
) -> Result<ChecklistItem, CloseError> {
    let Some(days) = rule
        .params
        .as_ref()
        .and_then(|params| params.get("days"))
        .and_then(serde_json::Value::as_i64)
        .filter(|days| *days >= 0)
    else {
        return Ok(unreadable(rule, "has no days parameter"));
    };
    let query = OpenItemQuery {
        side: OpenItemSide::Payable,
        contact_id: None,
        as_of: Some(last),
    };
    let mut rows = Vec::new();
    for open in list_open_items(ledger, &query)? {
        if !matches!(
            open.document_type,
            DocumentType::PurchaseBill | DocumentType::PurchaseCreditNote
        ) {
            continue;
        }
        let since = open.due_date.unwrap_or(open.date);
        if last.days_since(since) > days {
            let amount = parse(&open.open).map_err(|_| LedgerError::ShapeInvalid)?;
            rows.push(evidence(
                format!("document:{}", open.document_id),
                format!(
                    "{}-{} has been open since {since}",
                    open.journal_code, open.number
                ),
                Some(amount.minor),
            ));
        }
    }
    Ok(result(rule, ItemStatus::Review, rows))
}
