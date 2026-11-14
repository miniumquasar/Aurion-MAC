//! The composition root that `aurion-cli` and `aurion-app` share (S01).
//!
//! It opens the plain SQLite development file, hands the connection to L1,
//! creates the book on a new file, sets the clock, registers the audit
//! codes of the higher layers, authenticates the built-in user, attaches
//! the session and registers the command handlers.
//!
//! Scripts and selfcheck rows compose a fresh temporary ledger
//! ([`FreshLedger`]) with a [`FixtureClock`], which returns a fixed instant
//! that only its owner moves forward (D-182).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use aurion_l1_ledger::chart::{self, BookSpec};
use aurion_l1_ledger::posting::CurrentDate;
use aurion_l1_ledger::{LedgerConnection, LedgerError, MIGRATIONS, UtcTimestamp, audit};
use aurion_l4_practice::commands::{
    self, Clock, CommandError, CommandName, CommandPayload, CommandRequest, Commands,
    SELFCHECK_SPEC,
};
use aurion_l4_practice::permissions::{self, Session, SessionView};
use rusqlite::Connection;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tempfile::TempDir;

use crate::paths;
use crate::selfcheck::SelfcheckHandler;

/// The entity name of the development book (S01 and S02).
pub const DEVELOPMENT_ENTITY: &str = "AURION development";

/// The base currency of the development book (S01 and S02).
pub const DEVELOPMENT_CURRENCY: &str = "GBP";

/// A composed kernel: the command registry with its one attached session.
#[derive(Debug)]
pub struct Composition {
    /// The command registry: every S01 handler registered, the clock set.
    pub commands: Commands,
    /// The channel form of the attached session; its `session_id` goes on
    /// every dispatched request that needs a session.
    pub session: SessionView,
}

/// Composes the kernel on the ledger file at `ledger_file`, creating the
/// file, its schema and its book when the file is new. `app_dir` is `app/`,
/// which the `selfcheck` handler reads `SLICE` and the check report from.
pub fn compose(
    ledger_file: &Path,
    clock: Box<dyn Clock + Send>,
    app_dir: &Path,
) -> Result<Composition, String> {
    let mut ledger = open_ledger(ledger_file)?;
    audit::register_actions(&mut ledger, &permissions::audit_action_specs())
        .map_err(|error| format!("the audit codes of L4 cannot be registered: {error}"))?;

    match chart::book(&ledger) {
        Ok(_) => {}
        // A new file: its one book is created once (D-151).
        Err(LedgerError::NotFound) => {
            let base_currency = aurion_money::currency(DEVELOPMENT_CURRENCY)
                .map_err(|error| format!("{DEVELOPMENT_CURRENCY} is not a currency: {error}"))?;
            let spec = BookSpec {
                entity_name: DEVELOPMENT_ENTITY.to_owned(),
                base_currency,
            };
            permissions::create_development_book(&mut ledger, &spec)
                .map_err(|error| format!("the development book cannot be created: {error}"))?;
        }
        Err(error) => return Err(format!("the book cannot be read: {error}")),
    }

    let session = permissions::authenticate(ledger)
        .map_err(|error| format!("the built-in user cannot be authenticated: {error}"))?;
    let mut commands = Commands::new();
    commands.set_clock(clock);
    let session = commands.attach_session(session);
    commands::register_ledger_commands(&mut commands)
        .map_err(|error| format!("the ledger commands cannot be registered: {error}"))?;
    let (handler, _causes) = SelfcheckHandler::new(app_dir);
    commands
        .register(SELFCHECK_SPEC, Box::new(handler))
        .map_err(|error| format!("the selfcheck command cannot be registered: {error}"))?;
    Ok(Composition { commands, session })
}

/// Opens the ledger file, creating it when absent, with the connection
/// settings of migration 0001, and applies the migrations to a file that
/// has no schema yet, all in one transaction.
fn open_ledger(ledger_file: &Path) -> Result<LedgerConnection, String> {
    let shown = ledger_file.display();
    let failed = |error: rusqlite::Error| format!("the ledger file {shown}: {error}");
    let mut connection = Connection::open(ledger_file).map_err(failed)?;
    let mode: String = connection
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
        .map_err(failed)?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(format!(
            "the ledger file {shown} cannot use journal_mode=WAL (it is {mode})"
        ));
    }
    connection
        .pragma_update(None, "synchronous", "FULL")
        .map_err(failed)?;
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(failed)?;

    let has_schema: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'l1_book')",
            [],
            |row| row.get(0),
        )
        .map_err(failed)?;
    if !has_schema {
        // A half-applied schema would be worse than none: all migrations
        // apply, or the file keeps no table.
        let transaction = connection.transaction().map_err(failed)?;
        for migration in MIGRATIONS {
            transaction
                .execute_batch(migration.sql)
                .map_err(|error| format!("migration {} does not apply: {error}", migration.name))?;
        }
        transaction.commit().map_err(failed)?;
    }
    LedgerConnection::new(connection)
        .map_err(|error| format!("the ledger file {shown} cannot be used: {error}"))
}

/// A clock that returns a fixed instant, which only its owner moves
/// forward (D-182). Clones share the instant: the composition holds one
/// clone, the script or check that owns the ledger holds another and sets
/// the instant before each step. No system clock is read.
#[derive(Debug, Clone)]
pub struct FixtureClock {
    instant: Arc<Mutex<UtcTimestamp>>,
}

impl FixtureClock {
    /// A clock at `start`.
    pub fn new(start: UtcTimestamp) -> Self {
        FixtureClock {
            instant: Arc::new(Mutex::new(start)),
        }
    }

    /// The instant the clock returns.
    pub fn instant(&self) -> UtcTimestamp {
        *self.instant.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Moves the clock to `instant`.
    ///
    /// # Panics
    ///
    /// When `instant` is before the clock's instant: a fixture clock never
    /// goes back, so a script that tries is wrong.
    pub fn set(&self, instant: UtcTimestamp) {
        let mut current = self.instant.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            instant >= *current,
            "a fixture clock never goes back: {instant} is before {current}"
        );
        *current = instant;
    }
}

impl Clock for FixtureClock {
    fn today(&self) -> CurrentDate {
        CurrentDate(self.instant().date())
    }

    fn now(&self) -> UtcTimestamp {
        self.instant()
    }
}

/// A composition on a new ledger file in a temporary directory, with a
/// fixture clock: what every script and every S01 selfcheck row works on.
/// The directory lives as long as this value.
#[derive(Debug)]
pub struct FreshLedger {
    /// The command registry; dropped before the directory, so the ledger
    /// connection is closed when the directory is removed.
    pub commands: Commands,
    /// The attached session of the built-in user.
    pub session: SessionView,
    /// The clock the handlers read; set it before each step.
    pub clock: FixtureClock,
    directory: TempDir,
}

impl FreshLedger {
    /// The file name of the ledger inside the temporary directory.
    const FILE: &'static str = "ledger.db";

    /// Composes a new ledger whose clock starts at `start`.
    pub fn new(start: UtcTimestamp) -> Result<Self, String> {
        let directory = tempfile::tempdir()
            .map_err(|error| format!("no temporary directory for a ledger: {error}"))?;
        let clock = FixtureClock::new(start);
        let Composition { commands, session } = compose(
            &directory.path().join(Self::FILE),
            Box::new(clock.clone()),
            &paths::app_dir(),
        )?;
        Ok(FreshLedger {
            commands,
            session,
            clock,
            directory,
        })
    }

    /// The temporary directory, for files a check makes beside the ledger.
    pub fn directory(&self) -> &Path {
        self.directory.path()
    }

    /// The ledger file.
    pub fn ledger_file(&self) -> PathBuf {
        self.directory.path().join(Self::FILE)
    }

    /// The attached session, for work on the kernel itself.
    pub fn session(&mut self) -> Result<&mut Session, String> {
        self.commands
            .session_mut(&self.session.session_id)
            .ok_or_else(|| "the attached session is not in the session table".to_owned())
    }

    /// A second connection to the ledger file, with `foreign_keys=ON`, for
    /// the raw SQL that a row needs.
    pub fn raw(&self) -> Result<Connection, String> {
        let connection = Connection::open(self.ledger_file())
            .map_err(|error| format!("a second connection to the ledger: {error}"))?;
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(|error| format!("a second connection to the ledger: {error}"))?;
        Ok(connection)
    }

    /// Dispatches `command` with `arguments` in the attached session and
    /// reads the outcome as `R`.
    pub fn dispatch<A: Serialize, R: DeserializeOwned>(
        &mut self,
        command: CommandName,
        arguments: &A,
    ) -> Result<R, CommandError> {
        let response = self.commands.dispatch(CommandRequest {
            session_id: Some(self.session.session_id.clone()),
            command,
            payload: CommandPayload::of(arguments)?,
        });
        response.result?.read()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> UtcTimestamp {
        text.parse().expect("a UTC time")
    }

    #[test]
    fn a_fixture_clock_returns_its_instant_and_its_date() {
        let clock = FixtureClock::new(at("2030-01-01T09:00:00Z"));
        let owner = clock.clone();
        assert_eq!(clock.now(), at("2030-01-01T09:00:00Z"));
        owner.set(at("2030-01-05T23:59:59Z"));
        assert_eq!(clock.now(), at("2030-01-05T23:59:59Z"));
        assert_eq!(
            clock.today(),
            CurrentDate("2030-01-05".parse().expect("a date"))
        );
        owner.set(at("2030-01-05T23:59:59Z"));
        assert_eq!(clock.now(), at("2030-01-05T23:59:59Z"));
    }

    #[test]
    #[should_panic(expected = "never goes back")]
    fn a_fixture_clock_never_goes_back() {
        let clock = FixtureClock::new(at("2030-01-05T09:00:00Z"));
        clock.set(at("2030-01-05T08:59:59Z"));
    }

    #[test]
    fn a_new_file_gets_the_schema_and_the_one_book() {
        let mut fresh = FreshLedger::new(at("2030-01-01T09:00:00Z")).expect("composes");
        assert_eq!(fresh.session.user_id.to_string(), "1");
        let session = fresh.session().expect("the session is attached");
        let book = chart::book(session.connection()).expect("the book");
        assert_eq!(book.entity_name, DEVELOPMENT_ENTITY);
        assert_eq!(book.base_currency.alpha3(), DEVELOPMENT_CURRENCY);
        assert_eq!(book.book_id, session.book_id());
        // create_book writes no audit row of its own (D-151).
        let events =
            audit::list_events(session.connection(), &Default::default()).expect("the audit rows");
        assert_eq!(events, Vec::new());

        let raw = fresh.raw().expect("a raw connection");
        let mode: String = raw
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("reads");
        assert_eq!(mode, "wal");
        let journals: i64 = raw
            .query_row(
                "SELECT COUNT(*) FROM l1_journal WHERE code = 'GJ'",
                [],
                |row| row.get(0),
            )
            .expect("counts");
        assert_eq!(journals, 1);
    }

    #[test]
    fn an_existing_file_is_opened_without_a_second_book() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let file = directory.path().join("ledger.db");
        let clock = || Box::new(FixtureClock::new(at("2030-01-01T09:00:00Z")));
        let first = compose(&file, clock(), &paths::app_dir()).expect("composes a new file");
        drop(first);
        let mut second = compose(&file, clock(), &paths::app_dir()).expect("opens the file");
        let session_id = second.session.session_id.clone();
        let session = second
            .commands
            .session_mut(&session_id)
            .expect("the session is attached");
        let raw = Connection::open(&file).expect("opens");
        let books: i64 = raw
            .query_row("SELECT COUNT(*) FROM l1_book", [], |row| row.get(0))
            .expect("counts");
        assert_eq!(books, 1);
        assert_eq!(
            chart::book(session.connection()).expect("the book").book_id,
            second.session.book_id
        );
    }

    #[test]
    fn the_selfcheck_command_is_registered() {
        let mut fresh = FreshLedger::new(at("2030-01-01T09:00:00Z")).expect("composes");
        let report = fresh.commands.selfcheck().expect("selfcheck runs");
        assert_eq!(report.rows.len(), 75);
    }
}
