//! A ledger with the L1 and L2 schema and a small chart, for the tests of `close`.

use std::collections::BTreeSet;

use aurion_l1_ledger::audit::testing::test_actor;
use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{
    AccountFlag, AccountId, AccountInput, AccountType, BookSpec, ChartFilter, create_book,
    list_accounts, save_account,
};
use aurion_l1_ledger::journal::{
    LineInput, ManualJournalInput, post_manual_journal_draft, save_manual_journal_draft,
};
use aurion_l1_ledger::posting::{CurrentDate, DocumentDates, IdempotencyKey};
use aurion_l1_ledger::{Date, LedgerConnection, MIGRATIONS, UtcTimestamp};
use aurion_money::MoneyText;
use rusqlite::Connection;

const CHART: &[(&str, &str, AccountType, &[AccountFlag])] = &[
    (
        "1000",
        "Bank",
        AccountType::Asset,
        &[AccountFlag::ControlBank],
    ),
    (
        "1001",
        "Bank 2",
        AccountType::Asset,
        &[AccountFlag::ControlBank],
    ),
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
    (
        "9999",
        "Suspense",
        AccountType::Asset,
        &[AccountFlag::Suspense],
    ),
];

pub(crate) struct Bench {
    pub(crate) ledger: LedgerConnection,
    pub(crate) actor: HumanActor,
    ticks: i64,
}

pub(crate) fn utc(text: &str) -> UtcTimestamp {
    text.parse().expect("a UTC time")
}

pub(crate) fn date(text: &str) -> Date {
    text.parse().expect("a date")
}

pub(crate) fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    }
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
    // The units of L2, L3 and L4, in the order a vault applies them.
    for unit in aurion_l4_practice::commands::migration_units() {
        for statement in unit.statements {
            connection
                .execute_batch(&statement)
                .expect("an L4 migration");
        }
    }
    // The units of L5 (S36).
    for unit in crate::migration_units() {
        for statement in unit.statements {
            connection
                .execute_batch(&statement)
                .expect("an L5 migration");
        }
    }
    let mut ledger = LedgerConnection::new(connection).expect("a ledger");
    let mut specs = aurion_l4_practice::permissions::registered_audit_action_specs();
    specs.extend(crate::audit_action_specs());
    aurion_l1_ledger::audit::register_actions(&mut ledger, &specs).expect("registers");
    let actor = test_actor();
    create_book(
        &mut ledger,
        &BookSpec {
            entity_name: "Close test".to_owned(),
            base_currency: aurion_money::currency("GBP").expect("GBP"),
        },
        &actor,
    )
    .expect("a book");
    for (code, name, account_type, flags) in CHART {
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
    /// The ledger as an Owner's session (the built-in user of the development file).
    pub(crate) fn into_session(self) -> aurion_l4_practice::permissions::Session {
        aurion_l4_practice::permissions::authenticate(self.ledger).expect("a session")
    }

    pub(crate) fn account(&self, code: &str) -> AccountId {
        list_accounts(&self.ledger, &ChartFilter::default())
            .expect("lists")
            .into_iter()
            .find(|account| account.code == code)
            .expect("an account of the chart")
            .account_id
    }

    pub(crate) fn tick(&mut self) -> UtcTimestamp {
        self.ticks += 1;
        UtcTimestamp::from_unix_seconds(1_900_000_000 + self.ticks).expect("a time")
    }

    fn journal(&self, on: &str, lines: &[(&str, &str)]) -> ManualJournalInput {
        let book = aurion_l1_ledger::chart::book(&self.ledger).expect("a book");
        ManualJournalInput {
            book_id: book.book_id,
            dates: DocumentDates::on(date(on)),
            adjustment: false,
            lines: lines
                .iter()
                .map(|(code, amount)| LineInput {
                    account_id: self.account(code),
                    amount: gbp(amount),
                    narrative: None,
                })
                .collect(),
            narrative: "test".to_owned(),
        }
    }

    /// A manual journal saved as a draft and left unposted.
    pub(crate) fn draft_journal(&mut self, on: &str, lines: &[(&str, &str)]) {
        let input = self.journal(on, lines);
        save_manual_journal_draft(&mut self.ledger, &input, None, &self.actor).expect("saves");
    }

    /// A manual journal posted on `on`. Lines are (account code, signed amount).
    pub(crate) fn post_journal(&mut self, on: &str, lines: &[(&str, &str)], key: &str) {
        let input = self.journal(on, lines);
        let draft =
            save_manual_journal_draft(&mut self.ledger, &input, None, &self.actor).expect("saves");
        let at = self.tick();
        post_manual_journal_draft(
            &mut self.ledger,
            draft,
            CurrentDate(date("2030-12-31")),
            &self.actor,
            &IdempotencyKey::new(key).expect("a key"),
            at,
        )
        .expect("posts");
    }

    /// A `BACKUP_MADE` row written at `at`.
    pub(crate) fn backup_made(&mut self, at: &str) {
        let draft = AuditEventDraft {
            action: AuditAction::new("BACKUP_MADE").expect("an action"),
            object_ref: "vault:test".to_owned(),
            payload_digest: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                .to_owned(),
            utc: utc(at),
        };
        aurion_l1_ledger::audit::append(&mut self.ledger, &draft, &self.actor.actor_ref())
            .expect("appends");
    }
}
