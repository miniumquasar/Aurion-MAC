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
use aurion_l4_practice::commands::vault::{CreateVaultArgs, NewVaultSession};
use aurion_l4_practice::commands::{
    self, Clock, CommandError, CommandName, CommandPayload, CommandRequest, Commands, KdfProfile,
    SELFCHECK_SPEC,
};
use aurion_l4_practice::permissions::{self, Session, SessionView, SetupAnswers};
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
    audit::register_actions(&mut ledger, &permissions::registered_audit_action_specs())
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
    aurion_l5_review::register(&mut commands)
        .map_err(|error| format!("the close commands cannot be registered: {error}"))?;
    aurion_l6_readmodels::register(&mut commands)
        .and_then(|()| aurion_l6_readmodels::register_charts(&mut commands))
        .map_err(|error| format!("the close commands cannot be registered: {error}"))?;
    let (handler, _causes) = SelfcheckHandler::new(app_dir);
    commands
        .register(SELFCHECK_SPEC, Box::new(handler))
        .map_err(|error| format!("the selfcheck command cannot be registered: {error}"))?;
    Ok(Composition { commands, session })
}

/// The fixed inputs of the vault every script and selfcheck row creates
/// (D-173): name, base currency GBP, a fixed test passphrase, the Owner's
/// name and the two setup answers.
pub const TEST_PASSPHRASE: &str = "correct-pass-1";
/// The Owner's user name in the fixed creation inputs.
pub const TEST_OWNER: &str = "Test Owner";

/// A command registry for vaults: the clock, the strength of the key
/// derivation, the migrations of every layer registered through
/// `l4.commands.register_migrations` (D-188), the audit codes of the higher
/// layers, the ledger commands and the `selfcheck` handler.
pub fn vault_commands(
    clock: Box<dyn Clock + Send>,
    kdf: KdfProfile,
    app_dir: &Path,
) -> Result<Commands, String> {
    let mut commands = Commands::new();
    commands.set_clock(clock);
    commands.set_kdf_profile(kdf);
    commands.set_pack_store(crate::paths::pack_store());
    for units in [
        aurion_l1_ledger::migration_units(),
        commands::migration_units(),
    ] {
        commands
            .register_migrations(units)
            .map_err(|error| format!("the migrations cannot be registered: {error}"))?;
    }
    commands.register_audit_actions(permissions::registered_audit_action_specs());
    commands::register_ledger_commands(&mut commands)
        .map_err(|error| format!("the ledger commands cannot be registered: {error}"))?;
    aurion_l5_review::register(&mut commands)
        .map_err(|error| format!("the close commands cannot be registered: {error}"))?;
    aurion_l6_readmodels::register(&mut commands)
        .and_then(|()| aurion_l6_readmodels::register_charts(&mut commands))
        .map_err(|error| format!("the close commands cannot be registered: {error}"))?;
    let (handler, _causes) = SelfcheckHandler::new(app_dir);
    commands
        .register(SELFCHECK_SPEC, Box::new(handler))
        .map_err(|error| format!("the selfcheck command cannot be registered: {error}"))?;
    Ok(commands)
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

/// A composition on a new vault in a temporary directory, created through
/// `create_vault` with the fixed inputs of D-173, with a fixture clock: what
/// every script and every selfcheck row works on. The directory lives as
/// long as this value.
#[derive(Debug)]
pub struct FreshLedger {
    /// The command registry; dropped before the directory, so the vault is
    /// closed when the directory is removed.
    pub commands: Commands,
    /// The Owner's session, returned by `create_vault`.
    pub session: SessionView,
    /// The recovery key `create_vault` showed once.
    pub recovery_key: String,
    /// The clock the handlers read; set it before each step.
    pub clock: FixtureClock,
    plain_copies: std::cell::Cell<u32>,
    directory: TempDir,
    /// The pack folder of this ledger alone, beside the vault directory.
    _pack_store: TempDir,
    /// The application data folder of this ledger alone (library index and closing
    /// snapshots, S13): a script never writes the folder of the person running it.
    app_data: TempDir,
}

impl FreshLedger {
    /// The vault directory's name inside the temporary directory.
    pub const VAULT: &'static str = "Test.aurion";

    /// Composes a new vault whose clock starts at `start`; the creation act
    /// is stamped with `start`.
    pub fn new(start: UtcTimestamp) -> Result<Self, String> {
        Self::new_with_policy(start, None)
    }

    /// Composes a new vault whose first ledger policy comes from `policy_source`
    /// (the Default policy when absent); the `Fixture` source exists only in builds
    /// with `test-fixtures`.
    pub fn new_with_policy(
        start: UtcTimestamp,
        policy_source: Option<aurion_l1_ledger::period::PolicySource>,
    ) -> Result<Self, String> {
        Self::build(start, policy_source, &[], None, false, &[])
    }

    /// Composes a new vault created with the cartridge `cartridge_id`. The packs in
    /// `packs` are installed first, into a pack folder of this ledger alone, which
    /// trusts the public test key (S09).
    #[cfg(feature = "test-fixtures")]
    pub fn new_with_cartridge(
        start: UtcTimestamp,
        packs: &[&Path],
        cartridge_id: &str,
    ) -> Result<Self, String> {
        Self::build(start, None, packs, Some(cartridge_id), false, &[])
    }

    /// Like `new_with_cartridge`, with `settings` as the answers to the cartridge's
    /// configuration keys (its creation guard, S33) and the setup answers as given.
    #[cfg(feature = "test-fixtures")]
    pub fn new_with_cartridge_settings(
        start: UtcTimestamp,
        packs: &[&Path],
        cartridge_id: &str,
        unified_answers: bool,
        settings: &[(&str, &str)],
    ) -> Result<Self, String> {
        Self::build(start, None, packs, Some(cartridge_id), unified_answers, settings)
    }

    /// Like `new_with_cartridge`, with both setup answers yes (INV-C07).
    #[cfg(feature = "test-fixtures")]
    pub fn new_with_cartridge_unified_answers(
        start: UtcTimestamp,
        packs: &[&Path],
        cartridge_id: &str,
    ) -> Result<Self, String> {
        Self::build(start, None, packs, Some(cartridge_id), true, &[])
    }

    /// Composes a new vault with no cartridge, in a pack folder of its own that
    /// trusts the public test key, with `packs` installed (S09).
    #[cfg(feature = "test-fixtures")]
    pub fn new_with_installed(start: UtcTimestamp, packs: &[&Path]) -> Result<Self, String> {
        Self::build(start, None, packs, None, false, &[])
    }

    fn build(
        start: UtcTimestamp,
        policy_source: Option<aurion_l1_ledger::period::PolicySource>,
        packs: &[&Path],
        cartridge_id: Option<&str>,
        unified_answers: bool,
        settings: &[(&str, &str)],
    ) -> Result<Self, String> {
        let directory = tempfile::tempdir()
            .map_err(|error| format!("no temporary directory for a vault: {error}"))?;
        let clock = FixtureClock::new(start);
        let mut commands = vault_commands(
            Box::new(clock.clone()),
            KdfProfile::Floor,
            &paths::app_dir(),
        )?;
        // A ledger never reads or writes the pack folder of the person running it.
        let store = tempfile::tempdir()
            .map_err(|error| format!("the pack folder cannot be made: {error}"))?;
        commands.set_pack_store(store.path().to_path_buf());
        let app_data = tempfile::tempdir()
            .map_err(|error| format!("the application data folder cannot be made: {error}"))?;
        commands.set_app_data_dir(app_data.path().to_path_buf());
        #[cfg(feature = "test-fixtures")]
        commands.trust_keys_for_tests(aurion_l0_platform::updates::testing::trusted_for_tests());
        // The lab runs licensed: its clocks run past the 60-day trial of an unlicensed copy.
        #[cfg(feature = "test-fixtures")]
        {
            use aurion_l0_platform::licence::{self, Licence, TEST_LICENCE_KEY};
            licence::trust_for_tests(TEST_LICENCE_KEY, aurion_l0_platform::crypto::TEST_PUBLIC_KEY);
            let start = licence::day_of("2020-01-01").unwrap_or(0);
            let held = Licence { serial: 1, term_months: u8::MAX, issued: start, start, machine: [0; 5], holder: "AURION lab".to_owned() };
            let text = licence::write_key(
                &held.payload(TEST_LICENCE_KEY),
                &aurion_l0_platform::updates::testing::TEST_SECRET,
            );
            commands
                .dispatch(CommandRequest {
                    session_id: None,
                    command: CommandName::EnterLicence,
                    payload: CommandPayload::of(&aurion_l4_practice::licensing::EnterLicenceArgs { text })
                        .map_err(|error| error.to_string())?,
                })
                .result
                .map_err(|error| format!("the lab licence is refused: {error}"))?;
        }
        for pack in packs {
            let response = commands.dispatch(CommandRequest {
                session_id: None,
                command: CommandName::InstallPack,
                payload: CommandPayload::of(&aurion_l4_practice::commands::InstallPackArgs {
                    path: pack.display().to_string(),
                })
                .map_err(|error| error.to_string())?,
            });
            response
                .result
                .map_err(|error| format!("the pack {} is not installed: {error}", pack.display()))?;
        }
        let args = CreateVaultArgs {
            path: directory.path().join(Self::VAULT).display().to_string(),
            name: DEVELOPMENT_ENTITY.to_owned(),
            base_currency: DEVELOPMENT_CURRENCY.to_owned(),
            owner_name: TEST_OWNER.to_owned(),
            setup_answers: SetupAnswers {
                multi_country: unified_answers,
                multi_currency: unified_answers,
            },
            passphrase: TEST_PASSPHRASE.to_owned(),
            policy_source,
            cartridge_id: cartridge_id.map(str::to_owned),
            cartridge_settings: settings
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        };
        let response = commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::CreateVault,
            payload: CommandPayload::of(&args).map_err(|error| error.to_string())?,
        });
        let created: NewVaultSession = response
            .result
            .and_then(|outcome| outcome.read())
            .map_err(|error| {
                // A refused creation leaves no vault folder (S33).
                let left = if directory.path().join(Self::VAULT).exists() { " (the vault folder was left behind)" } else { "" };
                format!("the test vault cannot be created: {error}{left}")
            })?;
        Ok(FreshLedger {
            commands,
            session: created.session,
            recovery_key: created.recovery_key,
            clock,
            plain_copies: std::cell::Cell::new(0),
            directory,
            _pack_store: store,
            app_data,
        })
    }

    /// The temporary directory, for files a check makes beside the vault.
    pub fn directory(&self) -> &Path {
        self.directory.path()
    }

    /// The application data folder of this ledger: `library.json` and `snapshots/`.
    pub fn app_data_dir(&self) -> &Path {
        self.app_data.path()
    }

    /// The vault directory.
    pub fn vault_path(&self) -> PathBuf {
        self.directory.path().join(Self::VAULT)
    }

    /// The ledger file inside the vault.
    pub fn ledger_file(&self) -> PathBuf {
        self.vault_path().join("ledger.db")
    }

    /// The attached session, for work on the kernel itself.
    pub fn session(&mut self) -> Result<&mut Session, String> {
        self.commands
            .session_mut(&self.session.session_id)
            .ok_or_else(|| "the attached session is not in the session table".to_owned())
    }

    /// A plaintext snapshot of the vault as it is now, opened with
    /// `foreign_keys=ON`, for the raw SQL a row needs. The vault holds an
    /// exclusive lock and its file is encrypted, so no second connection can
    /// open it; the snapshot is made by SQLCipher's own export through the
    /// session's connection. Every call takes a new one.
    pub fn raw(&self) -> Result<Connection, String> {
        let session = self
            .commands
            .session(&self.session.session_id)
            .ok_or_else(|| "the attached session is not in the session table".to_owned())?;
        let number = self.plain_copies.get() + 1;
        self.plain_copies.set(number);
        let copy = self.directory.path().join(format!("plain-{number}.db"));
        let shown = copy.display();
        session
            .connection()
            .sqlite()
            .execute_batch(&format!(
                "ATTACH DATABASE '{shown}' AS plain KEY ''; SELECT sqlcipher_export('plain'); DETACH DATABASE plain;"
            ))
            .map_err(|error| format!("a plaintext snapshot of the vault: {error}"))?;
        let connection =
            Connection::open(&copy).map_err(|error| format!("opening the snapshot: {error}"))?;
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(|error| format!("the snapshot: {error}"))?;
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
    fn a_new_vault_has_the_one_book_the_owner_and_exactly_one_audit_row() {
        let mut fresh = FreshLedger::new(at("2030-01-01T09:00:00Z")).expect("composes");
        assert_eq!(fresh.session.user_id.to_string(), "1");
        assert_eq!(
            fresh.session.role,
            aurion_l4_practice::permissions::Role::Owner
        );
        let session = fresh.session().expect("the session is attached");
        let book = chart::book(session.connection()).expect("the book");
        assert_eq!(book.entity_name, DEVELOPMENT_ENTITY);
        assert_eq!(book.base_currency.alpha3(), DEVELOPMENT_CURRENCY);
        assert_eq!(book.book_id, session.book_id());
        // The creation act writes exactly one audit row, first in the chain,
        // and no VAULT_OPENED follows it (D-173).
        let events =
            audit::list_events(session.connection(), &Default::default()).expect("the audit rows");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action.as_str(), "VAULT_CREATED");
        assert_eq!(events[0].seq, 1);

        let raw = fresh.raw().expect("a plaintext snapshot");
        let journals: i64 = raw
            .query_row(
                "SELECT COUNT(*) FROM l1_journal WHERE code = 'GJ'",
                [],
                |row| row.get(0),
            )
            .expect("counts");
        assert_eq!(journals, 1);
        // The vault file itself is no plain SQLite.
        let plain = Connection::open(fresh.ledger_file()).expect("opens");
        assert!(
            plain
                .query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r
                    .get::<_, i64>(0))
                .is_err()
        );
    }

    #[test]
    fn answers_for_a_cartridge_are_refused_where_no_cartridge_is_named() {
        // The answers belong to a cartridge's pack: with none named there is nothing to check
        // them against, and nothing is made on disk.
        let refused = FreshLedger::build(at("2030-01-01T09:00:00Z"), None, &[], None, false, &[("cash", "true")]);
        assert_eq!(refused.err().as_deref(), Some("the test vault cannot be created: ShapeInvalid"));
    }

    #[test]
    fn the_snapshot_keeps_the_triggers_of_the_vault() {
        let fresh = FreshLedger::new(at("2030-01-01T09:00:00Z")).expect("composes");
        let raw = fresh.raw().expect("a plaintext snapshot");
        let triggers: i64 = raw
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger'",
                [],
                |row| row.get(0),
            )
            .expect("counts");
        assert!(triggers > 0);
        assert!(raw.execute("DELETE FROM l1_audit_event", []).is_err());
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
