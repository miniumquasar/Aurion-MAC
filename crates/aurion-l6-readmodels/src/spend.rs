//! `l6.spend.spend_review`: the money going out that needs a person, over a range of dates. Bank
//! lines paid out that no posting matches yet, posted bills and bank spends with no file attached,
//! and spends on an account far over its usual size. Money is summed in whole minor units; only the
//! median shown is rounded, half up to the minor unit. Nothing is written, posted or drafted.

use std::collections::BTreeMap;

use aurion_l1_ledger::chart::{Account, AccountFlag, AccountId, ChartFilter, book, list_accounts};
use aurion_l1_ledger::posting::{
    DateRange, DocumentFilter, DocumentType, DocumentView, list_documents,
};
use aurion_l1_ledger::{Date, LedgerConnection};
use aurion_l2_subledger::documents::{
    AttachmentTarget, document_contact, list_attachments, list_contacts, money_text,
};
use aurion_l2_subledger::matching::{MatchState, StatementLineFilter, list_statement_lines};
use aurion_l4_practice::commands::CommandError;
use aurion_money::{Money, MoneyError, add, parse, sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::command_centre::count;
use crate::treasury::years_on;

/// `spend_review`: the range of dates, each `YYYY-MM-DD`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SpendReviewArgs {
    /// The first date; absent, with `to`, means the month of today.
    #[serde(default)]
    pub from: Option<String>,
    /// The last date.
    #[serde(default)]
    pub to: Option<String>,
}

/// A bank line paid out that no posting matches yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UncodedLine {
    /// The statement line, decimal text.
    pub line_id: String,
    /// The bank account, decimal text.
    pub bank_account_id: String,
    /// The bank account's code and name.
    pub bank: String,
    /// Its date.
    pub date: String,
    /// The description.
    pub description: String,
    /// The reference, when it has one.
    pub reference: Option<String>,
    /// Its signed amount, as stored.
    pub amount: String,
}

/// A posted bill or bank spend with no file attached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MissingReceipt {
    /// The posted document, decimal text.
    pub document_id: String,
    /// Its journal code and number.
    pub reference: String,
    /// Its accounting date.
    pub date: String,
    /// What it pays or owes, tax included.
    pub amount: String,
    /// The name of the contact it names, when it names one.
    pub counterparty: Option<String>,
}

/// A spend on an account more than three times the account's median of the prior twelve months.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UnusualItem {
    /// The posted document, decimal text.
    pub document_id: String,
    /// Its journal code and number.
    pub reference: String,
    /// Its accounting date.
    pub date: String,
    /// The account, decimal text.
    pub account_id: String,
    /// The account's code and name.
    pub account: String,
    /// What the document spends on the account.
    pub amount: String,
    /// The median of the account's earlier spends, rounded half up to the minor unit.
    pub median: String,
    /// How many earlier spends the median is of.
    pub earlier: u32,
}

/// The answer of `spend_review`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SpendView {
    /// The first date read.
    pub from: String,
    /// The last date read.
    pub to: String,
    /// The base currency.
    pub currency: String,
    /// The bank lines paid out and not yet coded, by date and then line.
    pub not_coded: Vec<UncodedLine>,
    /// The documents with no file, by date and then document.
    pub missing: Vec<MissingReceipt>,
    /// The unusual spends, by date, document and then account code.
    pub unusual: Vec<UnusualItem>,
    /// How many lines are not yet coded.
    pub not_coded_count: u32,
    /// How many documents have no file.
    pub missing_count: u32,
    /// How many spends are unusual.
    pub unusual_count: u32,
}

pub(crate) fn money(error: MoneyError) -> CommandError {
    CommandError::Other(error.code().to_owned())
}

/// Twice the median, so no half is lost: the middle amount doubled, or the two middle ones added.
fn twice_median(amounts: &mut [i64]) -> Option<i128> {
    amounts.sort_unstable();
    let middle = amounts.len() / 2;
    let upper = i128::from(*amounts.get(middle)?);
    if amounts.len() % 2 == 1 {
        Some(2 * upper)
    } else {
        Some(i128::from(*amounts.get(middle.checked_sub(1)?)?) + upper)
    }
}

/// The median of `earlier`, rounded half up, when `amount` is more than three times it and there
/// are at least five earlier amounts. The comparison is exact: three times is not unusual.
fn unusual(amount: i64, earlier: &mut [i64]) -> Option<i64> {
    if earlier.len() < 5 {
        return None;
    }
    let twice = twice_median(earlier)?;
    if 2 * i128::from(amount) > 3 * twice {
        i64::try_from((twice + 1).div_euclid(2)).ok()
    } else {
        None
    }
}

fn range(args: &SpendReviewArgs, today: Date) -> Result<(Date, Date), CommandError> {
    let read = |text: &str| text.parse::<Date>().map_err(|_| CommandError::ShapeInvalid);
    let (from, to) = match (&args.from, &args.to) {
        (None, None) => (today.month_start(), today.month_end()),
        (Some(from), Some(to)) => (read(from)?, read(to)?),
        _ => return Err(CommandError::ShapeInvalid),
    };
    if from > to || to.days_since(from) > 365 {
        return Err(CommandError::ShapeInvalid);
    }
    Ok((from, to))
}

fn label(account: &Account) -> String {
    format!("{} {}", account.code, account.name)
}

fn date_of(document: &DocumentView) -> Date {
    document.intent.header.dates.date
}

/// The journal code and number, as the continuous audit writes them.
fn reference(document: &DocumentView) -> String {
    let prefix = document
        .number_prefix
        .as_ref()
        .map(|prefix| format!("{prefix}-"))
        .unwrap_or_default();
    format!("{}-{prefix}{}", document.journal_code, document.number)
}

/// `l6.spend.spend_review` over the range of `args`, or the month of `today`. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for one date without the other, a date that does not read, dates out of order
/// or more than 365 days apart; `Other` with the code of a refused sum; kernel errors.
pub fn spend_review(
    ledger: &LedgerConnection,
    args: &SpendReviewArgs,
    today: Date,
) -> Result<SpendView, CommandError> {
    let (from, to) = range(args, today)?;
    let inside = |date: Date| from <= date && date <= to;
    let book = book(ledger)?;
    let base = book.base_currency;
    let zero = Money {
        minor: 0,
        currency: base,
    };
    let accounts = list_accounts(ledger, &ChartFilter::default())?;
    let by_id: BTreeMap<AccountId, &Account> = accounts
        .iter()
        .map(|account| (account.account_id, account))
        .collect();

    let mut lines = Vec::new();
    for bank in accounts
        .iter()
        .filter(|account| account.flags.contains(&AccountFlag::ControlBank))
    {
        let filter = StatementLineFilter {
            bank_account: bank.account_id,
            state: MatchState::Unmatched,
        };
        for line in list_statement_lines(ledger, &filter)? {
            if inside(line.date) && parse(&line.amount).map_err(money)?.minor < 0 {
                lines.push((bank, line));
            }
        }
    }
    lines.sort_by_key(|(_, line)| (line.date, line.line_id));
    let not_coded: Vec<UncodedLine> = lines
        .into_iter()
        .map(|(bank, line)| UncodedLine {
            line_id: line.line_id.to_string(),
            bank_account_id: bank.account_id.to_string(),
            bank: label(bank),
            date: line.date.to_string(),
            description: line.description,
            reference: line.reference,
            amount: line.amount.text,
        })
        .collect();

    // A year before the range too, for the earlier spends the unusual test weighs.
    let start = years_on(from, -1).ok_or(CommandError::ShapeInvalid)?;
    let mut documents = Vec::new();
    for document_type in [DocumentType::PurchaseBill, DocumentType::BankSpend] {
        let filter = DocumentFilter {
            book_id: book.book_id,
            document_type: Some(document_type),
            journal_code: None,
            range: Some(DateRange { start, end: to }),
        };
        documents.extend(
            list_documents(ledger, &filter)?
                .into_iter()
                .filter(|document| {
                    !document.intent.header.reversal && document.reversed_by.is_none()
                }),
        );
    }
    documents.sort_by_key(|document| (date_of(document), document.document_id));

    let names: BTreeMap<_, _> = list_contacts(ledger)?
        .into_iter()
        .map(|contact| (contact.contact_id, contact.name))
        .collect();
    let pays = |account: &AccountId| {
        by_id.get(account).is_some_and(|account| {
            account.flags.contains(&AccountFlag::ControlAp)
                || account.flags.contains(&AccountFlag::ControlBank)
        })
    };
    let mut missing = Vec::new();
    for document in documents
        .iter()
        .filter(|document| inside(date_of(document)))
    {
        let target = AttachmentTarget::Document(document.document_id);
        if !list_attachments(ledger, target)?.is_empty() {
            continue;
        }
        let mut credits = zero;
        for posting in &document.intent.postings {
            if posting.amount_minor < 0 && pays(&posting.account_id) {
                let amount = Money {
                    minor: posting.amount_minor,
                    currency: base,
                };
                credits = add(credits, amount).map_err(money)?;
            }
        }
        let counterparty = document_contact(ledger, document.document_id)?
            .and_then(|contact| names.get(&contact).cloned());
        missing.push(MissingReceipt {
            document_id: document.document_id.to_string(),
            reference: reference(document),
            date: date_of(document).to_string(),
            amount: money_text(sub(zero, credits).map_err(money)?).text,
            counterparty,
        });
    }

    // Each account's spends, one per document, in date and document order.
    let mut entries: BTreeMap<AccountId, Vec<(&DocumentView, i64)>> = BTreeMap::new();
    for document in &documents {
        let mut sums: BTreeMap<AccountId, Money> = BTreeMap::new();
        for posting in &document.intent.postings {
            let plain = by_id
                .get(&posting.account_id)
                .is_some_and(|account| account.flags.is_empty());
            if posting.amount_minor > 0 && plain {
                let amount = Money {
                    minor: posting.amount_minor,
                    currency: base,
                };
                let sum = sums.get(&posting.account_id).copied().unwrap_or(zero);
                sums.insert(posting.account_id, add(sum, amount).map_err(money)?);
            }
        }
        for (account, sum) in sums {
            entries
                .entry(account)
                .or_default()
                .push((document, sum.minor));
        }
    }
    let mut flagged = Vec::new();
    for (account_id, spends) in &entries {
        let Some(account) = by_id.get(account_id) else {
            continue;
        };
        for (document, amount) in spends
            .iter()
            .filter(|(document, _)| inside(date_of(document)))
        {
            let date = date_of(document);
            let floor = years_on(date, -1).ok_or(CommandError::ShapeInvalid)?;
            // shortcut: rescans an account's entries per entry; index by date if a year holds many
            // thousands.
            let mut earlier: Vec<i64> = spends
                .iter()
                .filter(|(other, _)| floor <= date_of(other) && date_of(other) < date)
                .map(|(_, spend)| *spend)
                .collect();
            let Some(median) = unusual(*amount, &mut earlier) else {
                continue;
            };
            let key = (date, document.document_id, account.code.clone());
            flagged.push((
                key,
                UnusualItem {
                    document_id: document.document_id.to_string(),
                    reference: reference(document),
                    date: date.to_string(),
                    account_id: account_id.to_string(),
                    account: label(account),
                    amount: money_text(Money {
                        minor: *amount,
                        currency: base,
                    })
                    .text,
                    median: money_text(Money {
                        minor: median,
                        currency: base,
                    })
                    .text,
                    earlier: count(earlier.len()),
                },
            ));
        }
    }
    flagged.sort_by(|(left, _), (right, _)| left.cmp(right));
    let unusual: Vec<UnusualItem> = flagged.into_iter().map(|(_, item)| item).collect();

    Ok(SpendView {
        from: from.to_string(),
        to: to.to_string(),
        currency: base.alpha3().to_owned(),
        not_coded_count: count(not_coded.len()),
        missing_count: count(missing.len()),
        unusual_count: count(unusual.len()),
        not_coded,
        missing,
        unusual,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spend_unusual_median() {
        assert_eq!(twice_median(&mut []), None);
        assert_eq!(twice_median(&mut [5, 1, 3]), Some(6));
        assert_eq!(twice_median(&mut [4, 1, 3, 2]), Some(5));

        assert_eq!(unusual(1000, &mut [100; 4]), None);

        let mut earlier = [500, 100, 400, 200, 300];
        assert_eq!(unusual(901, &mut earlier), Some(300));
        assert_eq!(unusual(900, &mut earlier), None);

        // The median is 100.5, shown as 101; 301 is under three times it, 302 over.
        let mut earlier = [100, 100, 100, 101, 200, 200];
        assert_eq!(unusual(302, &mut earlier), Some(101));
        assert_eq!(unusual(301, &mut earlier), None);
    }
}
