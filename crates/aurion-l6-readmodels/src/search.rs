//! `l6.search.search_postings` (§28 local search): the posted documents of the open book whose
//! narrative or source reference holds the text, whose reference is the text, or one of whose
//! postings is the amount the text reads as in the base currency. Newest first, one page of
//! [`PAGE`]. The vault is the session's and the roles are the registry's, so no other book or
//! person's view is reached. Nothing is written.
//!
//! shortcut: the text is matched case-blind for ASCII letters only (SQLite `lower`); add a folded
//! search column when non-English narratives need it.

use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::{LedgerConnection, LedgerError};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::CommandError;
use aurion_money::{Money, MoneyText, parse};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The most documents one answer holds.
pub const PAGE: usize = 50;

/// `search_postings`: what to look for, and how many newer matches to skip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SearchPostingsArgs {
    /// Words of a narrative or source reference, a reference such as `GJ-12`, or an amount.
    pub text: String,
    /// The matches to skip, a multiple of the page; absent means the first page.
    #[serde(default)]
    pub skip: Option<u32>,
}

/// One posted document that matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchHit {
    /// The posted document, decimal text.
    pub document_id: String,
    /// Its journal code and number.
    pub reference: String,
    /// Its accounting date.
    pub date: String,
    /// Its narrative.
    pub narrative: String,
    /// Its source reference, when it has one.
    pub source_ref: Option<String>,
    /// The sum of its debits, in the base currency.
    pub amount: String,
}

/// The answer of `search_postings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchPostingsView {
    /// The text searched for, trimmed.
    pub text: String,
    /// The matches skipped.
    pub skip: u32,
    /// At most [`PAGE`] matches, newest first.
    pub hits: Vec<SearchHit>,
    /// The `skip` of the next page, when more matches follow this one.
    pub next_skip: Option<u32>,
}

const QUERY: &str = "SELECT document.document_id, journal.code, document.number_prefix, \
     COALESCE(document.fiscal_number, document.number), document.date, document.narrative, \
     document.source_ref, \
     (SELECT COALESCE(SUM(amount_minor), 0) FROM l1_posting AS line \
      WHERE line.document_id = document.document_id AND line.amount_minor > 0) \
     FROM l1_document AS document JOIN l1_journal AS journal USING (journal_id) \
     WHERE document.book_id = ?1 AND ( \
       instr(lower(document.narrative), ?2) > 0 \
       OR instr(lower(COALESCE(document.source_ref, '')), ?2) > 0 \
       OR lower(journal.code || '-' || COALESCE(document.number_prefix || '-', '') \
          || COALESCE(document.fiscal_number, document.number)) = ?2 \
       OR (?3 IS NOT NULL AND EXISTS (SELECT 1 FROM l1_posting AS line \
          WHERE line.document_id = document.document_id AND abs(line.amount_minor) = ?3))) \
     ORDER BY document.date DESC, document.document_id DESC LIMIT ?4 OFFSET ?5";

/// The amount `text` reads as in `currency`, in minor units and unsigned; `None` when it is not
/// an amount, so the text is matched as words only.
fn amount_of(text: &str, currency: &str) -> Option<i64> {
    let money = parse(&MoneyText {
        text: text.replace(',', ""),
        currency: currency.to_owned(),
    })
    .ok()?;
    money.minor.checked_abs().filter(|minor| *minor > 0)
}

/// `search_postings`: one page of the matching posted documents.
///
/// # Errors
/// `SearchTextInvalid` when the trimmed text is empty or over 100 characters; kernel errors.
pub fn search_postings(
    ledger: &LedgerConnection,
    args: &SearchPostingsArgs,
) -> Result<SearchPostingsView, CommandError> {
    let text = args.text.trim();
    if text.is_empty() || text.chars().count() > 100 {
        return Err(CommandError::Other("SearchTextInvalid".to_owned()));
    }
    let skip = args.skip.unwrap_or(0);
    let book = book(ledger)?;
    let currency = book.base_currency;
    let amount = amount_of(text, currency.alpha3());
    let book_id: i64 = book.book_id.to_string().parse().map_err(|_| CommandError::ShapeInvalid)?;
    let mut statement = ledger.sqlite().prepare(QUERY).map_err(LedgerError::from)?;
    let rows = statement
        .query_map(
            params![book_id, text.to_lowercase(), amount, PAGE as i64 + 1, i64::from(skip)],
            |row| {
                let prefix: Option<String> = row.get(2)?;
                let number: i64 = row.get(3)?;
                let code: String = row.get(1)?;
                let prefix = prefix.map(|prefix| format!("{prefix}-")).unwrap_or_default();
                Ok((
                    row.get::<_, i64>(0)?,
                    format!("{code}-{prefix}{number}"),
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            },
        )
        .map_err(LedgerError::from)?;
    let mut hits = Vec::new();
    for row in rows {
        let (document_id, reference, date, narrative, source_ref, minor) =
            row.map_err(LedgerError::from)?;
        hits.push(SearchHit {
            document_id: document_id.to_string(),
            reference,
            date,
            narrative,
            source_ref,
            amount: money_text(Money { minor, currency }).text,
        });
    }
    let next_skip = (hits.len() > PAGE).then(|| skip.saturating_add(PAGE as u32));
    hits.truncate(PAGE);
    Ok(SearchPostingsView {
        text: text.to_owned(),
        skip,
        hits,
        next_skip,
    })
}

#[cfg(test)]
mod tests {
    use super::amount_of;

    #[test]
    fn search_reads_an_amount_only_when_the_text_is_one() {
        assert_eq!(amount_of("120.50", "GBP"), Some(12_050));
        assert_eq!(amount_of("-1,200", "GBP"), Some(120_000));
        assert_eq!(amount_of("rent", "GBP"), None);
        assert_eq!(amount_of("0", "GBP"), None);
        assert_eq!(amount_of("1.234", "GBP"), None);
    }
}
