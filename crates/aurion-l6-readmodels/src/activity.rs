//! `l6.ratios.activity_statistics`: counts of the documents of a period by type and by provenance
//! colour, and of the proposals of the period by decision. The counts are read from
//! `l1.posting.list_documents`, `l5.proposal.colour_of` and the proposal states; nothing is kept
//! but the cache entry.

use std::collections::BTreeMap;

use aurion_l1_ledger::posting::{DateRange, DocumentFilter, list_documents};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError};
use aurion_l5_review::proposal::{Colour, colour_of};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// One count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CountRow {
    /// What is counted: a document type, a colour or a proposal state.
    pub key: String,
    /// How many.
    pub count: u32,
}

/// The activity of a period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ActivityStats {
    /// The first date.
    pub from: String,
    /// The last date.
    pub to: String,
    /// Documents by type (only types that occur).
    pub by_type: Vec<CountRow>,
    /// Documents by provenance colour (all four colours).
    pub by_colour: Vec<CountRow>,
    /// Proposals by decision (every state), by target date.
    pub by_decision: Vec<CountRow>,
}

const STATES: [&str; 6] = [
    "pending",
    "approved",
    "approved_edited",
    "rejected",
    "superseded",
    "expired",
];

fn colour_key(colour: Colour) -> &'static str {
    match colour {
        Colour::Purple => "purple",
        Colour::Amber => "amber",
        Colour::Green => "green",
        Colour::Blue => "blue",
    }
}

/// Counts the activity of `from` to `to`.
///
/// # Errors
/// Kernel errors.
pub fn activity_statistics(
    ledger: &LedgerConnection,
    from: Date,
    to: Date,
) -> Result<ActivityStats, LedgerError> {
    let book = aurion_l1_ledger::chart::book(ledger)?.book_id;
    let documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book,
            document_type: None,
            journal_code: None,
            range: Some(DateRange {
                start: from,
                end: to,
            }),
        },
    )?;
    let mut by_type: BTreeMap<String, u32> = BTreeMap::new();
    let mut by_colour: BTreeMap<&str, u32> = ["purple", "amber", "green", "blue"]
        .iter()
        .map(|key| (*key, 0))
        .collect();
    for document in &documents {
        *by_type
            .entry(document.intent.header.document_type.as_str().to_owned())
            .or_default() += 1;
        *by_colour
            .entry(colour_key(colour_of(&document.provenance)))
            .or_default() += 1;
    }
    let mut by_decision: BTreeMap<String, u32> = STATES
        .iter()
        .map(|state| ((*state).to_owned(), 0))
        .collect();
    let connection = ledger.sqlite();
    let mut statement = connection.prepare(
        "SELECT state, COUNT(*) FROM l5_proposal WHERE target_date >= ?1 AND target_date <= ?2 GROUP BY state",
    )?;
    let rows = statement.query_map(params![from.to_string(), to.to_string()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
    })?;
    for row in rows {
        let (state, count) = row?;
        by_decision.insert(state, count);
    }
    let rows = |map: BTreeMap<String, u32>| {
        map.into_iter()
            .map(|(key, count)| CountRow { key, count })
            .collect::<Vec<_>>()
    };
    Ok(ActivityStats {
        from: from.to_string(),
        to: to.to_string(),
        by_type: rows(by_type),
        by_colour: rows(
            by_colour
                .into_iter()
                .map(|(key, count)| (key.to_owned(), count))
                .collect(),
        ),
        by_decision: rows(by_decision),
    })
}
