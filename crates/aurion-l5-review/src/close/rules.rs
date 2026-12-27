//! The pack-declared checklist items of the three kinds that make an item of their own
//! (`RequiredTrackingCategory`, `UntaggedLine`, `UnpaidBillWindow`). The two kinds that are
//! flags (`UnallocatedPayment`, `ManualJournalOnTaxAccount`) only attach a note to a built-in
//! item and are read in `build`.
//!
//! The blueprint names the kinds and says a rule carries parameters; it does not fix their
//! shape. This crate reads: `RequiredTrackingCategory` `{"category": "<name>"}` with an
//! optional `"account_types": ["income" | "expense", ...]`, `UnpaidBillWindow`
//! `{"months": <whole number>}` or `{"days": <whole number>}`, `UntaggedLine` the optional
//! `account_types`. A rule whose
//! parameters cannot be read fails its item rather than passing it by silence (D-106). A
//! `"when"` parameter is L4's: it decides whether the rule reaches this crate at all.

use aurion_l1_ledger::LedgerError;
use aurion_l1_ledger::chart::{self, AccountId, AccountType, ChartFilter};
use aurion_l1_ledger::posting::{DateRange, DocumentFilter, DocumentType, TaxRole, list_documents};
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
    /// Whether the line's account is an income account (else an expense account).
    income: bool,
}

fn profit_lines(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
) -> Result<Vec<ProfitLine>, CloseError> {
    let profit: Vec<(AccountId, bool)> = chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .filter(|account| {
            matches!(
                account.account_type,
                AccountType::Income | AccountType::Expense
            )
        })
        .map(|account| (account.account_id, account.account_type == AccountType::Income))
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
            if let Some((_, income)) = profit.iter().find(|(id, _)| *id == line.account_id) {
                lines.push(ProfitLine {
                    document: format!("document:{}", document.document_id),
                    label: format!("{}-{}", document.journal_code, document.number),
                    amount_minor: line.amount_minor,
                    tracking: line.tracking.clone(),
                    income: *income,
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
    let Some((income, expense)) = covered(rule) else {
        return Ok(unreadable(
            rule,
            "names an account type that is not income or expense",
        ));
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
        if !(if line.income { income } else { expense }) {
            continue;
        }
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

/// Which profit lines a rule covers, as `(income, expense)`: both unless `account_types`
/// names them. `None` when the list cannot be read.
fn covered(rule: &PackRule) -> Option<(bool, bool)> {
    let Some(listed) = rule
        .params
        .as_ref()
        .and_then(|params| params.get("account_types"))
    else {
        return Some((true, true));
    };
    let names: Vec<&str> = listed
        .as_array()?
        .iter()
        .map(serde_json::Value::as_str)
        .collect::<Option<_>>()?;
    if names.is_empty() || names.iter().any(|name| !["income", "expense"].contains(name)) {
        return None;
    }
    Some((names.contains(&"income"), names.contains(&"expense")))
}

/// `date` moved `months` calendar months on: the same day, or the last day of a shorter month.
fn months_later(date: Date, months: i64) -> Option<Date> {
    let index = i64::from(date.year())
        .checked_mul(12)?
        .checked_add(i64::from(date.month()) - 1)?
        .checked_add(months)?;
    let year = i32::try_from(index.div_euclid(12)).ok()?;
    let month = u8::try_from(index.rem_euclid(12) + 1).ok()?;
    let last_day = Date::from_ymd(year, month, 1)?.month_end().day();
    Date::from_ymd(year, month, date.day().min(last_day))
}

fn untagged(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
    rule: &PackRule,
) -> Result<ChecklistItem, CloseError> {
    let Some((income, expense)) = covered(rule) else {
        return Ok(unreadable(rule, "names an account type that is not income or expense"));
    };
    let rows = profit_lines(ledger, book, first, last)?
        .into_iter()
        .filter(|line| if line.income { income } else { expense })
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
    let whole = |name: &str| {
        rule.params
            .as_ref()
            .and_then(|params| params.get(name))
            .and_then(serde_json::Value::as_i64)
            .filter(|number| *number >= 0)
    };
    let (months, days) = (whole("months"), whole("days"));
    if months.is_none() && days.is_none() {
        return Ok(unreadable(rule, "has no months or days parameter"));
    }
    let query = OpenItemQuery {
        side: OpenItemSide::Payable,
        contact_id: None,
        as_of: Some(last),
    };
    let mut rows = Vec::new();
    let mut flagged = Vec::new();
    for open in list_open_items(ledger, &query)? {
        if !matches!(
            open.document_type,
            DocumentType::PurchaseBill | DocumentType::PurchaseCreditNote
        ) {
            continue;
        }
        let since = open.due_date.unwrap_or(open.date);
        // The window has run once the month end is past its last day; a window that
        // cannot be dated counts as run.
        let run = match (months, days) {
            (Some(months), _) => months_later(since, months).is_none_or(|end| last > end),
            (None, Some(days)) => last.days_since(since) > days,
            (None, None) => false,
        };
        if run {
            let amount = parse(&open.open).map_err(|_| LedgerError::ShapeInvalid)?;
            let label = format!("{}-{}", open.journal_code, open.number);
            rows.push(evidence(
                format!("document:{}", open.document_id),
                format!("{label} has been open since {since}"),
                Some(amount.minor),
            ));
            flagged.push((open.document_id, label));
        }
    }
    // Each flagged bill is shown with the input tax recovered on it, for the human to correct.
    if !flagged.is_empty() {
        let book = chart::book(ledger)?.book_id;
        let filter = DocumentFilter {
            book_id: book,
            document_type: None,
            journal_code: None,
            range: None,
        };
        for document in list_documents(ledger, &filter)? {
            let Some((_, label)) = flagged.iter().find(|(id, _)| *id == document.document_id)
            else {
                continue;
            };
            let recovered: i64 = document
                .intent
                .tax_components
                .iter()
                .filter(|entry| entry.component.role == TaxRole::InputRecoverable)
                .map(|entry| entry.component.tax_minor)
                .sum();
            if recovered != 0 {
                rows.push(evidence(
                    format!("document:{}", document.document_id),
                    format!("input tax recovered on {label}"),
                    Some(recovered),
                ));
            }
        }
    }
    Ok(result(rule, ItemStatus::Review, rows))
}
