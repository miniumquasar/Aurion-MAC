//! The test data of 07 section 3, for the unit tests of this crate: the
//! chart CH and the manual journals JS, in minor units of GBP.

use std::collections::BTreeSet;

use aurion_money::MoneyText;

use crate::audit::testing::test_actor;
use crate::chart::{
    AccountFlag, AccountId, AccountInput, AccountType, BookSpec, ChartFilter, create_book,
    list_accounts, save_account,
};
use crate::connection::testing::{TestLedger, empty_ledger};
use crate::journal::{
    LineInput, ManualJournalInput, post_manual_journal_draft, save_manual_journal_draft,
};
use crate::posting::{BookId, CommitReceipt, CurrentDate, DocumentDates, IdempotencyKey};
use crate::{Date, LedgerError, UtcTimestamp};

pub(crate) fn utc(text: &str) -> UtcTimestamp {
    text.parse().expect("a UTC time")
}

pub(crate) fn date(text: &str) -> Date {
    text.parse().expect("a date")
}

pub(crate) fn key(text: &str) -> IdempotencyKey {
    IdempotencyKey::new(text).expect("a key")
}

/// The current date of every row of 07 section 3 that names no other.
pub(crate) fn today() -> CurrentDate {
    CurrentDate(date("2030-12-31"))
}

/// A ledger with one GBP book and the chart CH.
pub(crate) struct ChartLedger {
    pub(crate) test: TestLedger,
    pub(crate) book_id: BookId,
}

/// The chart CH: code, name, type and flags, in the order of 07 section 3.
const CH: &[(&str, &str, AccountType, &[AccountFlag])] = &[
    (
        "1000",
        "Bank",
        AccountType::Asset,
        &[AccountFlag::ControlBank],
    ),
    ("1010", "Cash", AccountType::Asset, &[]),
    (
        "1100",
        "Receivables",
        AccountType::Asset,
        &[AccountFlag::ControlAr],
    ),
    (
        "2000",
        "Payables",
        AccountType::Liability,
        &[AccountFlag::ControlAp],
    ),
    (
        "2200",
        "Tax",
        AccountType::Liability,
        &[AccountFlag::ControlTax],
    ),
    (
        "2210",
        "Deferred tax",
        AccountType::Liability,
        &[AccountFlag::ControlTax],
    ),
    (
        "3000",
        "Capital",
        AccountType::Equity,
        &[AccountFlag::RestrictedEquity],
    ),
    (
        "3100",
        "Retained earnings",
        AccountType::Equity,
        &[AccountFlag::RetainedEarnings],
    ),
    ("4000", "Sales", AccountType::Income, &[]),
    ("5000", "Purchases", AccountType::Expense, &[]),
    ("6000", "Rent", AccountType::Expense, &[]),
];

/// A ledger with the chart CH, saved at 2030-01-01T09:00:00Z. The accounts
/// take the ids 1 to 11 in the order of CH, and the audit rows 1 to 11.
pub(crate) fn chart_ledger() -> ChartLedger {
    let mut test = empty_ledger();
    let spec = BookSpec {
        entity_name: "AURION development".to_owned(),
        base_currency: aurion_money::currency("GBP").expect("GBP"),
    };
    let book_id = create_book(&mut test.ledger, &spec, &test_actor()).expect("creates the book");
    for (code, name, account_type, flags) in CH {
        let input = AccountInput {
            account_id: None,
            code: (*code).to_owned(),
            name: (*name).to_owned(),
            alt_name: None,
            account_type: *account_type,
            flags: flags.iter().copied().collect::<BTreeSet<_>>(),
            analysis_class: None,
            active: true,
        };
        save_account(
            &mut test.ledger,
            &input,
            &test_actor(),
            utc("2030-01-01T09:00:00Z"),
        )
        .expect("saves the account");
    }
    ChartLedger { test, book_id }
}

impl ChartLedger {
    /// The id of the account with this code.
    pub(crate) fn account(&self, code: &str) -> AccountId {
        list_accounts(&self.test.ledger, &ChartFilter::default())
            .expect("lists")
            .into_iter()
            .find(|account| account.code == code)
            .expect("an account of CH")
            .account_id
    }

    /// A manual journal in GBP: each line is an account code and a signed
    /// amount as text.
    pub(crate) fn journal(
        &self,
        on: &str,
        lines: &[(&str, &str)],
        narrative: &str,
    ) -> ManualJournalInput {
        ManualJournalInput {
            book_id: self.book_id,
            dates: DocumentDates { date: date(on) },
            adjustment: false,
            lines: lines
                .iter()
                .map(|(code, amount)| LineInput {
                    account_id: self.account(code),
                    amount: MoneyText {
                        text: (*amount).to_owned(),
                        currency: "GBP".to_owned(),
                    },
                    narrative: None,
                })
                .collect(),
            narrative: narrative.to_owned(),
        }
    }

    /// J1 of the set JS: 2030-01-05 Dr 1010 500000, Cr 3000 500000.
    pub(crate) fn j1(&self) -> ManualJournalInput {
        self.journal(
            "2030-01-05",
            &[("1010", "5000.00"), ("3000", "-5000.00")],
            "J1",
        )
    }

    /// J2 of the set JS: 2030-01-15 Dr 6000 120000, Cr 1010 120000.
    pub(crate) fn j2(&self) -> ManualJournalInput {
        self.journal(
            "2030-01-15",
            &[("6000", "1200.00"), ("1010", "-1200.00")],
            "J2",
        )
    }

    /// J3 of the set JS: 2030-01-20 Dr 1010 300000, Cr 4000 300000.
    pub(crate) fn j3(&self) -> ManualJournalInput {
        self.journal(
            "2030-01-20",
            &[("1010", "3000.00"), ("4000", "-3000.00")],
            "J3",
        )
    }

    /// Saves `input` as a draft and posts it with `key_text` at `at`.
    pub(crate) fn post(
        &mut self,
        input: &ManualJournalInput,
        key_text: &str,
        at: &str,
    ) -> Result<CommitReceipt, LedgerError> {
        let draft_id =
            save_manual_journal_draft(&mut self.test.ledger, input, None, &test_actor())?;
        post_manual_journal_draft(
            &mut self.test.ledger,
            draft_id,
            today(),
            &test_actor(),
            &key(key_text),
            utc(at),
        )
    }

    /// Posts J1, J2 and J3, each at 09:00 UTC on its own date.
    pub(crate) fn post_js(&mut self) -> [CommitReceipt; 3] {
        let (j1, j2, j3) = (self.j1(), self.j2(), self.j3());
        [
            self.post(&j1, "K-J1", "2030-01-05T09:00:00Z").expect("J1"),
            self.post(&j2, "K-J2", "2030-01-15T09:00:00Z").expect("J2"),
            self.post(&j3, "K-J3", "2030-01-20T09:00:00Z").expect("J3"),
        ]
    }

    /// The number of rows of a table.
    pub(crate) fn count(&self, table: &str) -> i64 {
        self.test
            .ledger
            .connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("counts")
    }

    /// The number of rows of documents, lines, postings and audit events.
    pub(crate) fn written(&self) -> [i64; 4] {
        [
            self.count("l1_document"),
            self.count("l1_line"),
            self.count("l1_posting"),
            self.count("l1_audit_event"),
        ]
    }
}
