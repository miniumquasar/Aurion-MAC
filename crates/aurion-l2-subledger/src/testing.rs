//! A ledger with the chart CH for the unit tests of this crate.

use std::collections::BTreeSet;

use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::audit::testing::test_actor;
use aurion_l1_ledger::chart::{
    AccountFlag, AccountId, AccountInput, AccountType, BookSpec, ChartFilter, create_book,
    list_accounts, save_account,
};
use aurion_l1_ledger::posting::{CurrentDate, IdempotencyKey};
use aurion_l1_ledger::{Date, LedgerConnection, MIGRATIONS, UtcTimestamp};
use rusqlite::Connection;

/// CH of 07 section 3: code, name, type, flags.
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

/// A ledger in memory with L1 and L2 migrations applied, one GBP book and CH.
pub(crate) struct Bench {
    pub(crate) ledger: LedgerConnection,
    pub(crate) actor: HumanActor,
    pub(crate) ticks: i64,
}

pub(crate) fn utc(text: &str) -> UtcTimestamp {
    text.parse().expect("a UTC time")
}

pub(crate) fn date(text: &str) -> Date {
    text.parse().expect("a date")
}

pub(crate) fn key(text: &str) -> IdempotencyKey {
    IdempotencyKey::new(text).expect("a key")
}

pub(crate) fn today() -> CurrentDate {
    CurrentDate(date("2030-12-31"))
}

pub(crate) fn bench() -> Bench {
    let connection = Connection::open_in_memory().expect("opens");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys");
    for migration in MIGRATIONS {
        connection
            .execute_batch(migration.sql)
            .expect("an L1 migration");
    }
    for (_, _, sql) in crate::MIGRATIONS {
        connection.execute_batch(sql).expect("an L2 migration");
    }
    let mut ledger = LedgerConnection::new(connection).expect("a ledger");
    aurion_l1_ledger::audit::register_actions(&mut ledger, &crate::audit_action_specs())
        .expect("registers");
    let actor = test_actor();
    let spec = BookSpec {
        entity_name: "AURION development".to_owned(),
        base_currency: aurion_money::currency("GBP").expect("GBP"),
    };
    create_book(&mut ledger, &spec, &actor).expect("a book");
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
        save_account(&mut ledger, &input, &actor, utc("2030-01-01T09:00:00Z")).expect("saves");
    }
    Bench {
        ledger,
        actor,
        ticks: 0,
    }
}

impl Bench {
    /// The account with this code.
    pub(crate) fn account(&self, code: &str) -> AccountId {
        list_accounts(&self.ledger, &ChartFilter::default())
            .expect("lists")
            .into_iter()
            .find(|account| account.code == code)
            .expect("an account of CH")
            .account_id
    }

    /// The next instant: one second after the last, on 2030-02-01.
    pub(crate) fn tick(&mut self) -> UtcTimestamp {
        self.ticks += 1;
        let seconds = 9 * 3600 + self.ticks;
        utc(&format!(
            "2030-02-01T{:02}:{:02}:{:02}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        ))
    }

    /// Every row that `sql` selects, as text, to compare a record before and after.
    pub(crate) fn raw_dump(&self, sql: &str) -> String {
        let mut statement = self.ledger.sqlite().prepare(sql).expect("prepares");
        let columns = statement.column_count();
        let rows = statement
            .query_map([], |row| {
                let mut text = String::new();
                for index in 0..columns {
                    let value: rusqlite::types::Value = row.get(index)?;
                    text.push_str(&format!("{value:?}|"));
                }
                Ok(text)
            })
            .expect("queries");
        rows.map(|row| row.expect("reads"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn count(&self, table: &str) -> i64 {
        self.ledger
            .sqlite()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("counts")
    }
}
