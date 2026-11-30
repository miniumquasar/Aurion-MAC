//! A fresh development ledger and a fixed clock for the unit tests of this
//! crate.

use aurion_l1_ledger::chart::BookSpec;
use aurion_l1_ledger::posting::CurrentDate;
use aurion_l1_ledger::{LedgerConnection, MIGRATIONS, UtcTimestamp};
use rusqlite::Connection;
use tempfile::TempDir;

use crate::commands::{Clock, Commands, register_ledger_commands};
use crate::permissions::{self, Session, SessionView};

/// A clock that always returns one instant.
pub(crate) struct FixedClock(pub(crate) UtcTimestamp);

impl FixedClock {
    pub(crate) fn at(text: &str) -> FixedClock {
        FixedClock(text.parse().expect("a UTC time"))
    }
}

impl Clock for FixedClock {
    fn today(&self) -> CurrentDate {
        CurrentDate(self.0.date())
    }

    fn now(&self) -> UtcTimestamp {
        self.0
    }
}

/// A clock that tests move: every clone reads and sets the same instant.
#[derive(Clone)]
pub(crate) struct SharedClock(std::sync::Arc<std::sync::Mutex<UtcTimestamp>>);

impl SharedClock {
    pub(crate) fn at(text: &str) -> SharedClock {
        SharedClock(std::sync::Arc::new(std::sync::Mutex::new(
            text.parse().expect("a UTC time"),
        )))
    }

    /// Moves the clock forward by whole seconds.
    pub(crate) fn advance(&self, seconds: i64) {
        let mut now = self.0.lock().expect("the clock");
        let unix = now.unix_seconds() + seconds;
        *now = UtcTimestamp::from_unix_seconds(unix).expect("a UTC time");
    }
}

impl Clock for SharedClock {
    fn today(&self) -> CurrentDate {
        CurrentDate(self.0.lock().expect("the clock").date())
    }

    fn now(&self) -> UtcTimestamp {
        *self.0.lock().expect("the clock")
    }
}

/// A ledger file in a temporary directory, which lives as long as this
/// value.
pub(crate) struct TestFile {
    directory: TempDir,
}

impl TestFile {
    pub(crate) fn new() -> TestFile {
        TestFile {
            directory: tempfile::tempdir().expect("a temporary directory"),
        }
    }

    /// A raw connection to the file, with the settings the composition root
    /// gives it.
    pub(crate) fn raw(&self) -> Connection {
        let connection = Connection::open(self.directory.path().join("ledger.db")).expect("opens");
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .expect("sets WAL");
        connection
            .pragma_update(None, "synchronous", "FULL")
            .expect("sets synchronous");
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .expect("sets foreign_keys");
        connection
    }

    /// The file with the L1 schema and no book.
    pub(crate) fn empty_ledger(&self) -> LedgerConnection {
        let connection = self.raw();
        for migration in MIGRATIONS {
            connection
                .execute_batch(migration.sql)
                .expect("the migration applies");
        }
        LedgerConnection::new(connection).expect("a ledger connection")
    }

    /// The file with the schema and the development book.
    pub(crate) fn ledger_with_book(&self) -> LedgerConnection {
        let mut ledger = self.empty_ledger();
        permissions::create_development_book(&mut ledger, &development_book())
            .expect("creates the book");
        ledger
    }

    /// An authenticated session on the file.
    pub(crate) fn session(&self) -> Session {
        permissions::authenticate(self.ledger_with_book()).expect("authenticates")
    }

    /// The file with the L1 and L2 schemas and the development book.
    pub(crate) fn ledger_with_subledger(&self) -> LedgerConnection {
        let connection = self.raw();
        for migration in MIGRATIONS {
            connection
                .execute_batch(migration.sql)
                .expect("the migration applies");
        }
        for (_, _, sql) in aurion_l2_subledger::MIGRATIONS {
            connection.execute_batch(sql).expect("the migration applies");
        }
        let mut ledger = LedgerConnection::new(connection).expect("a ledger connection");
        permissions::create_development_book(&mut ledger, &development_book())
            .expect("creates the book");
        ledger
    }
}

pub(crate) fn development_book() -> BookSpec {
    BookSpec {
        entity_name: "AURION development".to_owned(),
        base_currency: aurion_money::currency("GBP").expect("GBP"),
    }
}

/// A registry with the S01 ledger commands, a clock fixed at `at` and one
/// attached session on a fresh ledger.
pub(crate) fn composed(file: &TestFile, at: &str) -> (Commands, SessionView) {
    let mut commands = Commands::new();
    commands.set_clock(Box::new(FixedClock::at(at)));
    register_ledger_commands(&mut commands).expect("registers");
    let view = commands.attach_session(file.session());
    (commands, view)
}

/// [`composed`] on a file that also holds the L2 schema.
pub(crate) fn composed_with_subledger(file: &TestFile, at: &str) -> (Commands, SessionView) {
    let mut commands = Commands::new();
    commands.set_clock(Box::new(FixedClock::at(at)));
    register_ledger_commands(&mut commands).expect("registers");
    let session = permissions::authenticate(file.ledger_with_subledger()).expect("authenticates");
    let view = commands.attach_session(session);
    (commands, view)
}
