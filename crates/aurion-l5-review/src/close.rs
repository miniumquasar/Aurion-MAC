//! L5 `close`: the month-end checklist types and its digest (S14).
//!
//! A checklist is computed from stored data and is never ticked by hand. Each item passes, fails
//! or is listed for review; only a failing item stops the close. The digest covers the month and
//! every item with its evidence, so a close that names a digest cannot succeed on a checklist
//! that has changed since the reviewer saw it.

use std::fmt;
use std::str::FromStr;

use aurion_l1_ledger::Date;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use ts_rs::TS;

mod build;
mod commands;
mod rules;

pub use self::commands::{
    BuildChecklistArgs, CloseMonthArgs, MonthClosedView, inputs_of, register,
};
pub use self::rules::{KIND_REQUIRED_CATEGORY, KIND_UNPAID_BILL_WINDOW, KIND_UNTAGGED_LINE};

pub use self::build::{
    CloseError, CloseInputs, KIND_TAX_JOURNALS, KIND_UNALLOCATED, PackRule, SnapshotStatus,
    build_checklist,
};

#[cfg(test)]
mod build_tests;
#[cfg(test)]
mod commands_tests;
#[cfg(test)]
pub(crate) mod testing;

/// A calendar month, written `YYYY-MM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, TS)]
#[ts(type = "string")]
pub struct CloseMonth(Date);

impl CloseMonth {
    /// The month of `year` and `month` (1 to 12); `None` for anything else.
    #[must_use]
    pub fn new(year: i32, month: u8) -> Option<CloseMonth> {
        Date::from_ymd(year, month, 1).map(CloseMonth)
    }

    /// The month that contains `date`.
    #[must_use]
    pub fn containing(date: Date) -> CloseMonth {
        CloseMonth(date.month_start())
    }

    /// The first day of the month.
    #[must_use]
    pub fn first_day(self) -> Date {
        self.0
    }

    /// The last day of the month.
    #[must_use]
    pub fn last_day(self) -> Date {
        self.0.month_end()
    }
}

impl fmt::Display for CloseMonth {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:04}-{:02}", self.0.year(), self.0.month())
    }
}

impl FromStr for CloseMonth {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bytes = text.as_bytes();
        let shaped = bytes.len() == 7
            && bytes[4] == b'-'
            && bytes
                .iter()
                .enumerate()
                .all(|(i, b)| i == 4 || b.is_ascii_digit());
        if !shaped {
            return Err(());
        }
        let year: i32 = text[..4].parse().map_err(|_| ())?;
        let month: u8 = text[5..].parse().map_err(|_| ())?;
        CloseMonth::new(year, month).ok_or(())
    }
}

impl Serialize for CloseMonth {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CloseMonth {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <String as Deserialize>::deserialize(deserializer)?;
        text.parse()
            .map_err(|()| serde::de::Error::custom("a month is written YYYY-MM"))
    }
}

/// How an item stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ItemStatus {
    /// Nothing to act on.
    Pass,
    /// Stops the close until the cause is cleared.
    Fail,
    /// Listed for the reviewer to look at; never stops the close by itself.
    Review,
}

/// One row of evidence behind an item: what the reviewer drills into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EvidenceRow {
    /// The record concerned, as `<kind>:<id>`.
    pub object_ref: String,
    /// A short note in plain text (a legal note from the cartridge goes here).
    pub note: String,
    /// An amount in minor units when the row has one. Shown, never computed with in the UI.
    // serde writes an i64 as a JSON number, so the channel type is `number`, not ts-rs's `bigint`.
    #[ts(type = "number | null")]
    pub amount_minor: Option<i64>,
}

/// The ids of the items every vault has. A cartridge's own items carry the ids its pack gives.
pub mod item_ids {
    /// Bank accounts reconciled to the period end.
    pub const BANK_RECONCILED: &str = "bank_reconciled";
    /// No draft dated in the period.
    pub const NO_DRAFTS: &str = "no_drafts_in_period";
    /// AR and AP control accounts equal their open items.
    pub const CONTROL_EQUALS_OPEN_ITEMS: &str = "control_equals_open_items";
    /// Unallocated receipts and payments, listed.
    pub const UNALLOCATED: &str = "unallocated_receipts_payments";
    /// Suspense accounts are zero.
    pub const SUSPENSE_ZERO: &str = "suspense_zero";
    /// Trial balance zero and the audit chain verifies.
    pub const TRIAL_BALANCE_AND_CHAIN: &str = "trial_balance_and_chain";
    /// Manual journals to Tax control accounts, listed for review.
    pub const TAX_MANUAL_JOURNALS: &str = "manual_journals_to_tax_accounts";
    /// The statutory period that ends in the month is Prepared or Finalised.
    pub const STATUTORY_PERIOD: &str = "statutory_period_prepared";
    /// The newest backup is not older than the limit.
    pub const BACKUP_AGE: &str = "backup_age";
    /// The last closing snapshot did not fail.
    pub const CLOSING_SNAPSHOT: &str = "closing_snapshot";
}

/// One checklist item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChecklistItem {
    /// The item id (see [`item_ids`], or a pack's own).
    pub id: String,
    /// How it stands.
    pub status: ItemStatus,
    /// The rows behind it, in a fixed order.
    pub evidence: Vec<EvidenceRow>,
}

/// The checklist of one month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Checklist {
    /// The month.
    pub month: CloseMonth,
    /// The items, in the order they were built.
    pub items: Vec<ChecklistItem>,
    /// SHA-256 of the month and the items, lower-case hex.
    pub digest: String,
}

/// The digest of a month and its items: SHA-256 of their JSON, whose field order is fixed.
#[must_use]
pub fn checklist_digest(month: CloseMonth, items: &[ChecklistItem]) -> String {
    let text = serde_json::to_string(&(month.to_string(), items)).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Checklist {
    /// A checklist of `items`, with its digest.
    #[must_use]
    pub fn new(month: CloseMonth, items: Vec<ChecklistItem>) -> Checklist {
        let digest = checklist_digest(month, &items);
        Checklist {
            month,
            items,
            digest,
        }
    }

    /// Whether no item fails. An item listed for review does not stop the close.
    #[must_use]
    pub fn is_clear(&self) -> bool {
        self.items
            .iter()
            .all(|item| item.status != ItemStatus::Fail)
    }

    /// The ids of the failing items, in order.
    #[must_use]
    pub fn failing(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter(|item| item.status == ItemStatus::Fail)
            .map(|item| item.id.as_str())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn month(text: &str) -> CloseMonth {
        text.parse().expect("a month")
    }

    fn item(id: &str, status: ItemStatus, note: &str) -> ChecklistItem {
        ChecklistItem {
            id: id.to_owned(),
            status,
            evidence: vec![EvidenceRow {
                object_ref: "document:1".to_owned(),
                note: note.to_owned(),
                amount_minor: Some(1250),
            }],
        }
    }

    #[test]
    fn a_month_is_written_year_dash_month_and_nothing_else() {
        assert_eq!(month("2030-02").to_string(), "2030-02");
        for bad in [
            "2030-2",
            "2030-13",
            "2030-00",
            "30-02",
            "2030/02",
            "2030-02-01",
            " 2030-02",
            "",
        ] {
            assert!(bad.parse::<CloseMonth>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_month_knows_its_first_and_last_day_leap_years_included() {
        assert_eq!(month("2030-02").first_day().to_string(), "2030-02-01");
        assert_eq!(month("2030-02").last_day().to_string(), "2030-02-28");
        assert_eq!(month("2032-02").last_day().to_string(), "2032-02-29");
        assert_eq!(month("2030-12").last_day().to_string(), "2030-12-31");
        let date: Date = "2030-04-17".parse().expect("a date");
        assert_eq!(CloseMonth::containing(date), month("2030-04"));
    }

    #[test]
    fn a_month_is_json_text() {
        let text = serde_json::to_string(&month("2030-02")).expect("writes");
        assert_eq!(text, "\"2030-02\"");
        let back: CloseMonth = serde_json::from_str(&text).expect("reads");
        assert_eq!(back, month("2030-02"));
        assert!(serde_json::from_str::<CloseMonth>("\"2030-14\"").is_err());
    }

    #[test]
    fn the_digest_is_stable_and_64_hex_digits() {
        let items = vec![item("a", ItemStatus::Pass, "n")];
        let first = checklist_digest(month("2030-02"), &items);
        assert_eq!(first, checklist_digest(month("2030-02"), &items));
        assert_eq!(first.len(), 64);
        assert!(
            first
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
    }

    #[test]
    fn the_digest_changes_with_the_month_a_status_a_row_or_the_order() {
        let base = vec![
            item("a", ItemStatus::Pass, "n"),
            item("b", ItemStatus::Fail, "n"),
        ];
        let digest = checklist_digest(month("2030-02"), &base);
        assert_ne!(digest, checklist_digest(month("2030-03"), &base));
        let mut status = base.clone();
        status[0].status = ItemStatus::Review;
        assert_ne!(digest, checklist_digest(month("2030-02"), &status));
        let mut note = base.clone();
        note[1].evidence[0].note = "changed".to_owned();
        assert_ne!(digest, checklist_digest(month("2030-02"), &note));
        let mut amount = base.clone();
        amount[1].evidence[0].amount_minor = Some(1251);
        assert_ne!(digest, checklist_digest(month("2030-02"), &amount));
        let mut order = base.clone();
        order.reverse();
        assert_ne!(digest, checklist_digest(month("2030-02"), &order));
    }

    #[test]
    fn only_a_failing_item_stops_the_close() {
        let clear = Checklist::new(
            month("2030-02"),
            vec![
                item("a", ItemStatus::Pass, "n"),
                item("b", ItemStatus::Review, "n"),
            ],
        );
        assert!(clear.is_clear());
        assert!(clear.failing().is_empty());
        let stopped = Checklist::new(
            month("2030-02"),
            vec![
                item("a", ItemStatus::Fail, "n"),
                item("b", ItemStatus::Pass, "n"),
            ],
        );
        assert!(!stopped.is_clear());
        assert_eq!(stopped.failing(), ["a"]);
        assert_eq!(
            stopped.digest,
            checklist_digest(month("2030-02"), &stopped.items)
        );
    }
}
