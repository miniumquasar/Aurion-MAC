//! `l1.posting.profit_and_loss`, `l1.posting.balance_sheet` and
//! `l1.posting.drill_down` (S02, D-148, D-176, D-177).
//!
//! Every cell of a statement is the signed sum of postings (D-39: debit
//! positive, credit negative) and a drill returns the postings that sum
//! exactly to it, with no negation. The kernel also writes each cell's
//! `display`: the cell as text with the currency's number of decimals,
//! negated when the cell's `presentation_sign` is `Negated`. Nothing here
//! writes a row, and no total is stored: every figure is read from the
//! postings again on every call.

use std::collections::BTreeMap;

use aurion_money::{Money, MoneyError, MoneyText};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use super::{
    BookId, DateRange, DocumentId, DocumentView, PeriodSelector, PostingLine, corrupt,
    load_document, money_form,
};
use crate::chart::{self, Account, AccountId, AccountType, ChartFilter};
use crate::{Date, LedgerConnection, LedgerError};

/// Which statement a cell belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementKind {
    /// Profit and loss: Income and Expense over a range of dates.
    ProfitAndLoss,
    /// The balance sheet: Asset, Liability and Equity as at a date.
    BalanceSheet,
}

/// How the UI shows a signed cell: as it is, or with its sign turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresentationSign {
    /// Asset and Expense lines and their totals.
    AsIs,
    /// Liability, Equity and Income lines and their totals, the current
    /// earnings line, `total.liabilities_and_equity` and `result`.
    Negated,
}

/// The address of one statement cell: enough for `drill_down`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatementCellRef {
    /// The statement.
    pub kind: StatementKind,
    /// An account code, or one of the fixed keys such as `total.asset`.
    pub row_key: String,
    /// The dates the cell sums over; a balance-sheet cell carries the range
    /// from 0001-01-01 to the as-at date (D-177).
    pub selector: PeriodSelector,
}

/// One line of a statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatementLine {
    /// The cell's address.
    pub cell: StatementCellRef,
    /// The account's current name, or a fixed English label.
    pub label: String,
    /// The signed posting sum (D-39).
    #[serde(with = "money_form")]
    pub amount: Money,
    /// Whether `display` is the amount as it is or negated.
    pub presentation_sign: PresentationSign,
    /// The text the UI shows, written by the kernel.
    pub display: MoneyText,
}

/// A profit and loss or a balance sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    /// The book.
    pub book_id: BookId,
    /// Which statement.
    pub kind: StatementKind,
    /// The dates covered.
    pub selector: PeriodSelector,
    /// The lines in order: each section's accounts, then its total.
    pub lines: Vec<StatementLine>,
    /// The balance sheet's current earnings, the same amount as its
    /// `current_earnings` line; absent when zero (D-176) and on a profit
    /// and loss.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "optional_money"
    )]
    pub current_earnings: Option<Money>,
}

/// What `drill_down` opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrillTarget {
    /// A cell of profit and loss or of the balance sheet.
    Cell(StatementCellRef),
    /// A trial-balance cell: an account over the trial balance's selector.
    Account(AccountId, PeriodSelector),
    /// All the postings of one document.
    Document(DocumentId),
}

/// Where a posting is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostingRef {
    /// The document.
    pub document_id: DocumentId,
    /// The posting's place in the document, from 0.
    pub posting_index: u32,
}

/// One posting with its reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrilledPosting {
    /// Where the posting is stored.
    pub reference: PostingRef,
    /// The posting.
    pub line: PostingLine,
}

/// The postings behind a cell and the documents they belong to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrillResult {
    /// The postings, by document date, document id and posting index.
    pub postings: Vec<DrilledPosting>,
    /// The documents of those postings, each once, in the order of their
    /// first posting.
    pub documents: Vec<DocumentView>,
}

mod optional_money {
    use aurion_money::Money;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize)]
    struct Form(#[serde(with = "super::money_form")] Money);

    pub(super) fn serialize<S: Serializer>(
        value: &Option<Money>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Money>, D::Error> {
        Ok(Option::<Form>::deserialize(deserializer)?.map(|form| form.0))
    }
}

/// The first date a balance-sheet cell sums from (D-177).
fn first_date() -> Result<Date, LedgerError> {
    "0001-01-01".parse().map_err(|_| corrupt("the first date"))
}

fn narrow(sum: i128) -> Result<i64, LedgerError> {
    i64::try_from(sum).map_err(|_| LedgerError::Money(MoneyError::Overflow))
}

/// The amount as display text: `minor` at `exponent` decimals, negated when
/// asked. Whole digits only, so no figure leaves the range of the type.
pub(crate) fn display_text(minor: i64, exponent: u8, negate: bool, currency: &str) -> MoneyText {
    let value = if negate {
        -i128::from(minor)
    } else {
        i128::from(minor)
    };
    let digits = value.unsigned_abs().to_string();
    let places = usize::from(exponent);
    let body = if places == 0 {
        digits
    } else {
        let padded = if digits.len() <= places {
            format!("{}{digits}", "0".repeat(places + 1 - digits.len()))
        } else {
            digits
        };
        let (whole, fraction) = padded.split_at(padded.len() - places);
        format!("{whole}.{fraction}")
    };
    MoneyText {
        text: if value < 0 { format!("-{body}") } else { body },
        currency: currency.to_owned(),
    }
}

/// The accounts of the book by id, each as its newest version.
fn accounts_by_id(ledger: &LedgerConnection) -> Result<BTreeMap<i64, Account>, LedgerError> {
    Ok(chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .map(|account| (account.account_id.0, account))
        .collect())
}

/// The signed sum of every account's postings dated within `range`, in 128
/// bits so that no order of the rows can overflow on the way.
fn sums_by_account(
    connection: &Connection,
    book_id: BookId,
    range: DateRange,
    exclude_closing: bool,
) -> Result<BTreeMap<i64, i128>, LedgerError> {
    let mut sums: BTreeMap<i64, i128> = BTreeMap::new();
    let mut statement = connection.prepare(
        "SELECT posting.account_id, posting.amount_minor \
         FROM l1_posting AS posting JOIN l1_document AS document USING (document_id) \
         WHERE document.book_id = ?1 AND document.date >= ?2 AND document.date <= ?3 \
           AND (?4 = 0 OR document.document_type <> 'year_end_close')",
    )?;
    let mut rows = statement.query(params![
        book_id.0,
        range.start.to_string(),
        range.end.to_string(),
        i64::from(exclude_closing)
    ])?;
    while let Some(row) = rows.next()? {
        let account_id: i64 = row.get(0)?;
        let amount: i64 = row.get(1)?;
        *sums.entry(account_id).or_insert(0) += i128::from(amount);
    }
    Ok(sums)
}

fn check_book(ledger: &LedgerConnection, book_id: BookId) -> Result<chart::Book, LedgerError> {
    chart::book_in(&ledger.connection)?
        .filter(|book| book.book_id == book_id)
        .ok_or(LedgerError::NotFound)
}

/// A statement being built: the lines so far and what its cells carry.
struct Builder {
    kind: StatementKind,
    selector: PeriodSelector,
    currency: aurion_money::CurrencyCode,
    lines: Vec<StatementLine>,
}

/// One section of a statement: its accounts, its total and, for the
/// balance sheet's equity, a computed line that sits before the total and
/// counts in it.
#[derive(Clone, Copy)]
struct Section<'a> {
    account_type: AccountType,
    key: &'a str,
    label: &'a str,
    sign: PresentationSign,
    computed: Option<(&'a str, &'a str, i128)>,
}

/// What a statement is read from: the accounts and their sums.
struct Books<'a> {
    accounts: &'a BTreeMap<i64, Account>,
    sums: &'a BTreeMap<i64, i128>,
}

impl Builder {
    fn push(
        &mut self,
        row_key: &str,
        label: &str,
        sum: i128,
        sign: PresentationSign,
    ) -> Result<(), LedgerError> {
        let minor = narrow(sum)?;
        self.lines.push(StatementLine {
            cell: StatementCellRef {
                kind: self.kind,
                row_key: row_key.to_owned(),
                selector: self.selector,
            },
            label: label.to_owned(),
            amount: Money {
                minor,
                currency: self.currency,
            },
            presentation_sign: sign,
            display: display_text(
                minor,
                self.currency.exponent(),
                sign == PresentationSign::Negated,
                self.currency.alpha3(),
            ),
        });
        Ok(())
    }

    /// The account lines of one section, by code, then its total. Returns
    /// the section's sum.
    fn section(&mut self, section: &Section<'_>, books: &Books<'_>) -> Result<i128, LedgerError> {
        let Section {
            account_type,
            key,
            label,
            sign,
            computed,
        } = *section;
        let (accounts, sums) = (books.accounts, books.sums);
        let mut members: Vec<(&str, &Account, i128)> = accounts
            .values()
            .filter(|account| account.account_type == account_type)
            .map(|account| {
                let sum = sums.get(&account.account_id.0).copied().unwrap_or(0);
                (account.code.as_str(), account, sum)
            })
            .collect();
        members.sort_by(|left, right| {
            left.0
                .cmp(right.0)
                .then(left.1.account_id.cmp(&right.1.account_id))
        });
        let mut total: i128 = 0;
        for (code, account, sum) in members {
            total += sum;
            if sum != 0 {
                self.push(code, &account.name, sum, sign)?;
            }
        }
        // A computed line (the balance sheet's current earnings) sits
        // before the total and counts in it; it is left out when zero.
        if let Some((computed_key, computed_label, computed_sum)) = computed {
            total += computed_sum;
            if computed_sum != 0 {
                self.push(computed_key, computed_label, computed_sum, sign)?;
            }
        }
        self.push(key, label, total, sign)?;
        Ok(total)
    }
}

/// `l1.posting.profit_and_loss`: Income and Expense over the selector's
/// range, one line per account with a non-zero balance by code, a total per
/// section and the result (D-148). Writes nothing.
///
/// Errors: `NotFound` for an unknown book; `Overflow` when a sum leaves the
/// range of the type.
pub fn profit_and_loss(
    ledger: &LedgerConnection,
    book_id: BookId,
    selector: &PeriodSelector,
) -> Result<Statement, LedgerError> {
    let book = check_book(ledger, book_id)?;
    let range = crate::period::resolve_selector(&ledger.connection, selector)?;
    let accounts = accounts_by_id(ledger)?;
    let sums = sums_by_account(&ledger.connection, book_id, range, true)?;
    let books = Books {
        accounts: &accounts,
        sums: &sums,
    };
    let mut builder = Builder {
        kind: StatementKind::ProfitAndLoss,
        selector: PeriodSelector::Range(range),
        currency: book.base_currency,
        lines: Vec::new(),
    };
    let income = builder.section(
        &Section {
            account_type: AccountType::Income,
            key: "total.income",
            label: "Total income",
            sign: PresentationSign::Negated,
            computed: None,
        },
        &books,
    )?;
    let expense = builder.section(
        &Section {
            account_type: AccountType::Expense,
            key: "total.expense",
            label: "Total expenses",
            sign: PresentationSign::AsIs,
            computed: None,
        },
        &books,
    )?;
    builder.push(
        "result",
        "Result",
        income + expense,
        PresentationSign::Negated,
    )?;
    Ok(Statement {
        book_id,
        kind: StatementKind::ProfitAndLoss,
        selector: *selector,
        lines: builder.lines,
        current_earnings: None,
    })
}

/// `l1.posting.balance_sheet`: Asset, Liability and Equity as at `as_at`,
/// with the computed current-earnings line of the Income and Expense
/// postings to that date, left out when it is zero (D-176). Every cell's
/// selector is the range from 0001-01-01 to `as_at` (D-177). Writes
/// nothing.
///
/// Errors: `NotFound` for an unknown book; `Overflow` when a sum leaves the
/// range of the type.
pub fn balance_sheet(
    ledger: &LedgerConnection,
    book_id: BookId,
    as_at: Date,
) -> Result<Statement, LedgerError> {
    let book = check_book(ledger, book_id)?;
    let range = DateRange {
        start: first_date()?,
        end: as_at,
    };
    let selector = PeriodSelector::Range(range);
    let accounts = accounts_by_id(ledger)?;
    let sums = sums_by_account(&ledger.connection, book_id, range, false)?;
    let earnings: i128 = accounts
        .values()
        .filter(|account| {
            matches!(
                account.account_type,
                AccountType::Income | AccountType::Expense
            )
        })
        .map(|account| sums.get(&account.account_id.0).copied().unwrap_or(0))
        .sum();
    let books = Books {
        accounts: &accounts,
        sums: &sums,
    };
    let mut builder = Builder {
        kind: StatementKind::BalanceSheet,
        selector,
        currency: book.base_currency,
        lines: Vec::new(),
    };
    builder.section(
        &Section {
            account_type: AccountType::Asset,
            key: "total.asset",
            label: "Total assets",
            sign: PresentationSign::AsIs,
            computed: None,
        },
        &books,
    )?;
    let liability = builder.section(
        &Section {
            account_type: AccountType::Liability,
            key: "total.liability",
            label: "Total liabilities",
            sign: PresentationSign::Negated,
            computed: None,
        },
        &books,
    )?;
    let equity = builder.section(
        &Section {
            account_type: AccountType::Equity,
            key: "total.equity",
            label: "Total equity",
            sign: PresentationSign::Negated,
            computed: Some(("current_earnings", "Current earnings", earnings)),
        },
        &books,
    )?;
    builder.push(
        "total.liabilities_and_equity",
        "Total liabilities and equity",
        liability + equity,
        PresentationSign::Negated,
    )?;
    Ok(Statement {
        book_id,
        kind: StatementKind::BalanceSheet,
        selector,
        lines: builder.lines,
        current_earnings: if earnings == 0 {
            None
        } else {
            Some(Money {
                minor: narrow(earnings)?,
                currency: book.base_currency,
            })
        },
    })
}

/// The accounts and dates a drill covers.
struct Scope {
    range: DateRange,
    accounts: Vec<i64>,
    /// Whether the close documents are left out, as a profit-and-loss cell leaves them out.
    exclude_closing: bool,
}

fn ids_of(accounts: &BTreeMap<i64, Account>, types: &[AccountType]) -> Vec<i64> {
    accounts
        .values()
        .filter(|account| types.contains(&account.account_type))
        .map(|account| account.account_id.0)
        .collect()
}

/// The scope of a statement cell: its row key names an account code or one
/// of the fixed totals.
fn scope_of_cell(
    cell: &StatementCellRef,
    accounts: &BTreeMap<i64, Account>,
) -> Result<Scope, LedgerError> {
    // A statement carries the range it resolved, so its cells name a range.
    let PeriodSelector::Range(range) = cell.selector else {
        return Err(LedgerError::ShapeInvalid);
    };
    use AccountType::{Asset, Equity, Expense, Income, Liability};
    let allowed: &[AccountType] = match cell.kind {
        StatementKind::ProfitAndLoss => &[Income, Expense],
        StatementKind::BalanceSheet => &[Asset, Liability, Equity],
    };
    let listed = match (cell.kind, cell.row_key.as_str()) {
        (StatementKind::ProfitAndLoss, "total.income") => ids_of(accounts, &[Income]),
        (StatementKind::ProfitAndLoss, "total.expense") => ids_of(accounts, &[Expense]),
        (StatementKind::ProfitAndLoss, "result") => ids_of(accounts, &[Income, Expense]),
        (StatementKind::BalanceSheet, "total.asset") => ids_of(accounts, &[Asset]),
        (StatementKind::BalanceSheet, "total.liability") => ids_of(accounts, &[Liability]),
        (StatementKind::BalanceSheet, "current_earnings") => ids_of(accounts, &[Income, Expense]),
        (StatementKind::BalanceSheet, "total.equity") => {
            ids_of(accounts, &[Equity, Income, Expense])
        }
        (StatementKind::BalanceSheet, "total.liabilities_and_equity") => {
            ids_of(accounts, &[Liability, Equity, Income, Expense])
        }
        (_, code) => accounts
            .values()
            .find(|account| account.code == code && allowed.contains(&account.account_type))
            .map(|account| vec![account.account_id.0])
            .ok_or(LedgerError::NotFound)?,
    };
    Ok(Scope {
        range,
        accounts: listed,
        exclude_closing: cell.kind == StatementKind::ProfitAndLoss,
    })
}

/// The postings of `scope`, by document date, document id and posting
/// index.
fn drill_scope(
    connection: &Connection,
    book_id: BookId,
    scope: &Scope,
) -> Result<DrillResult, LedgerError> {
    if scope.accounts.is_empty() {
        return Ok(DrillResult {
            postings: Vec::new(),
            documents: Vec::new(),
        });
    }
    let list = scope
        .accounts
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let mut statement = connection.prepare(&format!(
        "SELECT posting.document_id, posting.posting_index, posting.account_id, \
                posting.amount_minor \
         FROM l1_posting AS posting JOIN l1_document AS document USING (document_id) \
         WHERE document.book_id = ?1 AND document.date >= ?2 AND document.date <= ?3 \
           AND posting.account_id IN ({list}) \
           AND (?4 = 0 OR document.document_type <> 'year_end_close') \
         ORDER BY document.date, posting.document_id, posting.posting_index"
    ))?;
    let mut rows = statement.query(params![
        book_id.0,
        scope.range.start.to_string(),
        scope.range.end.to_string(),
        i64::from(scope.exclude_closing)
    ])?;
    collect(connection, &mut rows)
}

/// Reads posting rows `(document_id, posting_index, account_id,
/// amount_minor)` and loads each distinct document once.
fn collect(
    connection: &Connection,
    rows: &mut rusqlite::Rows<'_>,
) -> Result<DrillResult, LedgerError> {
    let mut postings = Vec::new();
    let mut seen: Vec<i64> = Vec::new();
    while let Some(row) = rows.next()? {
        let document_id: i64 = row.get(0)?;
        let posting_index: i64 = row.get(1)?;
        if !seen.contains(&document_id) {
            seen.push(document_id);
        }
        postings.push(DrilledPosting {
            reference: PostingRef {
                document_id: DocumentId(document_id),
                posting_index: u32::try_from(posting_index)
                    .map_err(|_| corrupt("a posting index"))?,
            },
            line: PostingLine {
                account_id: AccountId(row.get(2)?),
                amount_minor: row.get(3)?,
            },
        });
    }
    let mut documents = Vec::with_capacity(seen.len());
    for document_id in seen {
        let stored = load_document(connection, DocumentId(document_id))?
            .ok_or_else(|| corrupt("a posting of an unknown document"))?;
        documents.push(stored.view);
    }
    Ok(DrillResult {
        postings,
        documents,
    })
}

/// `l1.posting.drill_down`: the postings behind a trial-balance cell
/// (`Account`), a statement cell (`Cell`) or one document (`Document`),
/// with the documents they belong to. The postings sum exactly to the cell,
/// with no negation. Writes nothing.
///
/// Errors: `NotFound` for an unknown book, account, document or row key.
pub fn drill_down(
    ledger: &LedgerConnection,
    book_id: BookId,
    target: &DrillTarget,
) -> Result<DrillResult, LedgerError> {
    check_book(ledger, book_id)?;
    let connection = &ledger.connection;
    match target {
        DrillTarget::Document(document_id) => {
            let stored = load_document(connection, *document_id)?
                .filter(|stored| stored.view.intent.header.book_id == book_id)
                .ok_or(LedgerError::NotFound)?;
            let mut statement = connection.prepare(
                "SELECT document_id, posting_index, account_id, amount_minor \
                 FROM l1_posting WHERE document_id = ?1 ORDER BY posting_index",
            )?;
            let mut rows = statement.query([stored.view.document_id.0])?;
            collect(connection, &mut rows)
        }
        DrillTarget::Account(account_id, selector) => {
            let accounts = accounts_by_id(ledger)?;
            if !accounts.contains_key(&account_id.0) {
                return Err(LedgerError::NotFound);
            }
            let range = crate::period::resolve_selector(connection, selector)?;
            drill_scope(
                connection,
                book_id,
                &Scope {
                    range,
                    accounts: vec![account_id.0],
                    exclude_closing: false,
                },
            )
        }
        DrillTarget::Cell(cell) => {
            let accounts = accounts_by_id(ledger)?;
            let scope = scope_of_cell(cell, &accounts)?;
            drill_scope(connection, book_id, &scope)
        }
    }
}

#[cfg(test)]
mod tests;
