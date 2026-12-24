//! `l2.open_items.aged_list` (S06): the open items of a side as at a date, aged by
//! the days past their due date into the buckets of the vault setting
//! `aged_buckets`. A document without a due date is aged from its accounting
//! date. The buckets of every row, and of the whole list, add up to the total,
//! and the total equals the balance of the control account as at the date
//! (INV-S06).

use std::collections::BTreeMap;

use aurion_l1_ledger::chart;
use aurion_l1_ledger::posting::DocumentId;
use aurion_l1_ledger::{Date, LedgerError, LedgerRead};
use aurion_money::MoneyText;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{OpenItemSide, control_balance, minor_text, open_documents};
use crate::DocumentError;
use crate::ids::ContactId;

/// The buckets of an aged list: the upper bounds in days past due of every bucket
/// but the last, the first being 0 (not due). The stored form is the bounds
/// joined by `,` with no spaces (D-179); the PRODUCT default is `0,30,60,90`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgedBuckets {
    bounds: Vec<u32>,
}

impl AgedBuckets {
    /// The stored form of the PRODUCT default: not due, 1-30, 31-60, 61-90, over 90.
    pub const DEFAULT: &'static str = "0,30,60,90";

    /// Reads the stored form.
    ///
    /// Errors: `ShapeInvalid` for text that is not whole numbers joined by `,`
    /// with no spaces, in strictly ascending order, the first being 0.
    pub fn parse(text: &str) -> Result<AgedBuckets, DocumentError> {
        let invalid = || DocumentError::Ledger(LedgerError::ShapeInvalid);
        let mut bounds = Vec::new();
        for part in text.split(',') {
            if part.is_empty()
                || !part.bytes().all(|byte| byte.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
            {
                return Err(invalid());
            }
            bounds.push(part.parse::<u32>().map_err(|_| invalid())?);
        }
        let ascending = bounds.windows(2).all(|pair| pair[0] < pair[1]);
        if bounds.first() != Some(&0) || !ascending || bounds.len() > 12 {
            return Err(invalid());
        }
        Ok(AgedBuckets { bounds })
    }

    /// The stored form.
    #[must_use]
    pub fn stored(&self) -> String {
        self.bounds
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The label of each bucket: "Not due", "1-30", ..., "Over 90".
    #[must_use]
    pub fn labels(&self) -> Vec<String> {
        let mut labels = vec!["Not due".to_owned()];
        for pair in self.bounds.windows(2) {
            labels.push(format!("{}-{}", pair[0] + 1, pair[1]));
        }
        labels.push(format!("Over {}", self.bounds.last().copied().unwrap_or(0)));
        labels
    }

    /// The bucket of an item that is `days` past due (zero or less is not due).
    fn index(&self, days: i64) -> usize {
        if days <= 0 {
            return 0;
        }
        self.bounds
            .iter()
            .skip(1)
            .position(|bound| days <= i64::from(*bound))
            .map_or(self.bounds.len(), |at| at + 1)
    }
}

impl Default for AgedBuckets {
    fn default() -> Self {
        AgedBuckets {
            bounds: vec![0, 30, 60, 90],
        }
    }
}

impl Serialize for AgedBuckets {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.stored())
    }
}

impl<'de> Deserialize<'de> for AgedBuckets {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        AgedBuckets::parse(&text).map_err(|_| {
            serde::de::Error::custom("aged buckets are ascending whole numbers from 0")
        })
    }
}

/// The question `aged_list` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgedListQuery {
    /// The side.
    pub side: OpenItemSide,
    /// The date the list is as at.
    pub as_of: Date,
    /// The buckets: the vault setting, passed in by the L4 handler.
    pub buckets: AgedBuckets,
    /// Only the items of this contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<ContactId>,
}

/// One item of an aged list, with its bucket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgedItem {
    /// The document, to drill to.
    pub document_id: DocumentId,
    /// The journal it is numbered in.
    pub journal_code: String,
    /// Its number.
    pub number: i64,
    /// The contact.
    pub contact_id: ContactId,
    /// The accounting date.
    pub date: Date,
    /// The due date, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_date: Option<Date>,
    /// For an opening balance line, its index in the document (S12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_index: Option<i64>,
    /// What is open on it as at the date; negative for an unallocated receipt or payment.
    pub open: MoneyText,
    /// The index of its bucket.
    pub bucket: u32,
}

/// One contact's row of an aged list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgedRow {
    /// The contact.
    pub contact_id: ContactId,
    /// The amount in each bucket.
    pub buckets: Vec<MoneyText>,
    /// The sum of the buckets.
    pub total: MoneyText,
}

/// An aged list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgedList {
    /// The side.
    pub side: OpenItemSide,
    /// The date it is as at.
    pub as_of: Date,
    /// The label of each bucket.
    pub bucket_labels: Vec<String>,
    /// One row per contact, in contact order.
    pub rows: Vec<AgedRow>,
    /// The items, to drill to documents.
    pub items: Vec<AgedItem>,
    /// The amount in each bucket over every row.
    pub bucket_totals: Vec<MoneyText>,
    /// The sum of every bucket.
    pub total: MoneyText,
    /// The balance of the control account as at the date, as an amount owed.
    pub control_total: MoneyText,
}

/// `l2.open_items.aged_list`: the open items as at `as_of` in their buckets. Writes
/// nothing. A contact filter limits the rows and the items; the totals then
/// cover that contact only, and `control_total` stays the whole control balance.
pub fn aged_list(
    ledger: &(impl LedgerRead + ?Sized),
    query: &AgedListQuery,
) -> Result<AgedList, DocumentError> {
    let currency = chart::book(ledger)?.base_currency;
    let count = query.buckets.labels().len();
    let mut per_contact: BTreeMap<ContactId, Vec<i64>> = BTreeMap::new();
    let mut totals = vec![0_i64; count];
    let mut items = Vec::new();
    for document in open_documents(ledger, query.side, Some(query.as_of))? {
        if query
            .contact_id
            .is_some_and(|wanted| wanted != document.contact)
        {
            continue;
        }
        let dates = document.view.intent.header.dates;
        let age_from = document.due_date.unwrap_or(dates.date);
        let bucket = query.buckets.index(query.as_of.days_since(age_from));
        per_contact
            .entry(document.contact)
            .or_insert_with(|| vec![0; count])[bucket] += document.open_base;
        totals[bucket] += document.open_base;
        items.push(AgedItem {
            document_id: document.view.document_id,
            journal_code: document.view.journal_code.clone(),
            number: document.view.number,
            contact_id: document.contact,
            date: dates.date,
            due_date: document.due_date,
            line_index: document.line,
            open: minor_text(document.open_base, currency),
            bucket: u32::try_from(bucket).map_err(|_| LedgerError::ShapeInvalid)?,
        });
    }
    let rows = per_contact
        .into_iter()
        .map(|(contact_id, amounts)| AgedRow {
            contact_id,
            total: minor_text(amounts.iter().sum(), currency),
            buckets: amounts
                .into_iter()
                .map(|minor| minor_text(minor, currency))
                .collect(),
        })
        .collect();
    Ok(AgedList {
        side: query.side,
        as_of: query.as_of,
        bucket_labels: query.buckets.labels(),
        rows,
        items,
        total: minor_text(totals.iter().sum(), currency),
        bucket_totals: totals
            .into_iter()
            .map(|minor| minor_text(minor, currency))
            .collect(),
        control_total: minor_text(
            control_balance(ledger, query.side, Some(query.as_of))?,
            currency,
        ),
    })
}
