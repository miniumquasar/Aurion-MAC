//! The ledger connection that L1 works on.
//!
//! L1 never opens a file. The composition root opens the SQLite file, sets
//! `journal_mode=WAL`, `synchronous=FULL` and `foreign_keys=ON`, applies
//! [`MIGRATIONS`] to a new file and hands the connection over as a
//! [`LedgerConnection`].

use rusqlite::Connection;

use crate::LedgerError;
use crate::audit::ActionRegistry;
#[cfg(feature = "test-fixtures")]
use crate::fixtures::FaultPoint;

/// One schema migration of L1: its number, global across all layers and
/// contiguous from 1, its name and its statements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    /// The migration number.
    pub number: u32,
    /// The file name without its extension.
    pub name: &'static str,
    /// The statements, as one SQL text.
    pub sql: &'static str,
}

/// The migrations that L1 owns, in order.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 1,
        name: "0001_l1",
        sql: include_str!("../migrations/0001_l1.sql"),
    },
    Migration {
        number: 3,
        name: "0003_l1_s04",
        sql: include_str!("../migrations/0003_l1_s04.sql"),
    },
    Migration {
        number: 5,
        name: "0005_l1_s05",
        sql: include_str!("../migrations/0005_l1_s05.sql"),
    },
    Migration {
        number: 6,
        name: "0006_l1_s06",
        sql: include_str!("../migrations/0006_l1_s06.sql"),
    },
    Migration {
        number: 9,
        name: "0009_l1_s08",
        sql: include_str!("../migrations/0009_l1_s08.sql"),
    },
    Migration {
        number: 13,
        name: "0013_l1_s09",
        sql: include_str!("../migrations/0013_l1_s09.sql"),
    },
    Migration {
        number: 17,
        name: "0017_l1_s11",
        sql: include_str!("../migrations/0017_l1_s11.sql"),
    },
    Migration {
        number: 20,
        name: "0020_l1_s12",
        sql: include_str!("../migrations/0020_l1_s12.sql"),
    },
    Migration {
        number: 21,
        name: "0021_l1_s12",
        sql: include_str!("../migrations/0021_l1_s12.sql"),
    },
    Migration {
        number: 22,
        name: "0022_l1_s12",
        sql: include_str!("../migrations/0022_l1_s12.sql"),
    },
    Migration {
        number: 24,
        name: "0024_l1_s12",
        sql: include_str!("../migrations/0024_l1_s12.sql"),
    },
    Migration {
        number: 63,
        name: "0063_l1_fx",
        sql: include_str!("../migrations/0063_l1_fx.sql"),
    },
    Migration {
        number: 64,
        name: "0064_l1_group",
        sql: include_str!("../migrations/0064_l1_group.sql"),
    },
    Migration {
        number: 65,
        name: "0065_l1_books",
        sql: include_str!("../migrations/0065_l1_books.sql"),
    },
];

/// The migrations of L1 as units for `l0.vault_container.migrate`: opaque
/// statements, numbered globally, hashed over the text of the migration file
/// that `FROZEN.lock` holds.
#[must_use]
pub fn migration_units() -> Vec<aurion_l0_platform::vault_container::MigrationUnit> {
    use aurion_l0_platform::vault_container::{MigrationUnit, unit_hash};
    MIGRATIONS
        .iter()
        .map(|migration| {
            let statements = vec![migration.sql.to_owned()];
            MigrationUnit {
                owning_layer: "l1".to_owned(),
                number: migration.number,
                sha256: unit_hash(&statements),
                statements,
            }
        })
        .collect()
}

/// What a read function of L1 needs: a SQLite connection to read through.
/// A [`LedgerConnection`] and a [`crate::posting::UnitHandle`] both give one, so
/// the same read runs outside a unit and inside the transaction of one.
pub trait LedgerRead {
    /// The connection to read through.
    fn read_sql(&self) -> &Connection;
}

impl LedgerRead for LedgerConnection {
    fn read_sql(&self) -> &Connection {
        &self.connection
    }
}

/// How a second book recognises a document intent under its policy set: L3's pipeline,
/// handed to L1 by the layer that opens the connection, so L1 never calls up (INV-X03).
pub type Recogniser = Box<
    dyn Fn(&crate::posting::DocumentIntent, &crate::books::SecondBook) -> Result<Vec<crate::posting::PostingLine>, LedgerError>
        + Send
        + Sync,
>;

/// An open SQLite connection handed to L1: the development file in S01 and
/// S02. It also carries the audit codes and actor kinds registered on it
/// for the life of the process (`l1.audit.register_actions`).
pub struct LedgerConnection {
    pub(crate) connection: Connection,
    pub(crate) registry: ActionRegistry,
    /// The second-book recogniser, when the opening layer gave one.
    pub(crate) recogniser: Option<Recogniser>,
    #[cfg(feature = "test-fixtures")]
    pub(crate) armed: Vec<FaultPoint>,
    /// Fault points at which the process dies instead of the operation
    /// failing (INV-V04).
    #[cfg(feature = "test-fixtures")]
    pub(crate) crash_armed: Vec<FaultPoint>,
}

impl std::fmt::Debug for LedgerConnection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LedgerConnection")
            .field("registry", &self.registry)
            .field("recogniser", &self.recogniser.is_some())
            .finish_non_exhaustive()
    }
}

impl LedgerConnection {
    /// Takes over an open connection. It must have `foreign_keys=ON`: the
    /// ledger's references are part of its integrity, so a connection
    /// without them is refused (`StorageFailed`).
    pub fn new(connection: Connection) -> Result<Self, LedgerError> {
        let foreign_keys: i64 =
            connection.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        if foreign_keys != 1 {
            return Err(LedgerError::StorageFailed(
                "the connection does not have foreign_keys=ON".to_owned(),
            ));
        }
        Ok(LedgerConnection {
            connection,
            registry: ActionRegistry::default(),
            recogniser: None,
            #[cfg(feature = "test-fixtures")]
            armed: Vec::new(),
            #[cfg(feature = "test-fixtures")]
            crash_armed: Vec::new(),
        })
    }

    /// Arms a fault point: the next time the kernel reaches it, the
    /// operation fails there once with `StorageFailed` and the point is
    /// disarmed. Armed only by a script or a selfcheck row, never through a
    /// UI command.
    #[cfg(feature = "test-fixtures")]
    pub fn arm(&mut self, point: FaultPoint) {
        if !self.armed.contains(&point) {
            self.armed.push(point);
        }
    }

    /// Arms a crash at a fault point: the next time the kernel reaches it
    /// the process dies on the spot, inside the open transaction, as a kill
    /// would end it (INV-V04, script `s03-crash`). Armed only by a script
    /// or a selfcheck row, never through a UI command.
    #[cfg(feature = "test-fixtures")]
    pub fn arm_crash(&mut self, point: FaultPoint) {
        if !self.crash_armed.contains(&point) {
            self.crash_armed.push(point);
        }
    }

    /// Runs `body` in one SQLite transaction: its writes are committed
    /// together when it returns a value and rolled back together when it
    /// returns an error. Before the unit of work of S04, every write
    /// function of L1 is one such unit by itself.
    pub(crate) fn unit<T>(
        &mut self,
        body: impl FnOnce(&mut Unit<'_>) -> Result<T, LedgerError>,
    ) -> Result<T, LedgerError> {
        let transaction = self.connection.transaction()?;
        let mut unit = Unit {
            connection: &transaction,
            registry: &self.registry,
            recogniser: self.recogniser.as_ref(),
            #[cfg(feature = "test-fixtures")]
            armed: &mut self.armed,
            #[cfg(feature = "test-fixtures")]
            crash_armed: &self.crash_armed,
        };
        let value = body(&mut unit)?;
        transaction.commit()?;
        Ok(value)
    }
}

impl LedgerConnection {
    /// The SQLite connection, for a reader outside L1: L4 reads its own
    /// `l4_` tables with it and hands it to the SQLite backup API. L1 tables
    /// are written only through L1 functions.
    #[must_use]
    pub fn sqlite(&self) -> &Connection {
        &self.connection
    }

    /// Sets how every second book of the vault recognises the documents this connection
    /// commits; replaces an earlier one and returns it.
    pub fn set_recogniser(&mut self, recogniser: Option<Recogniser>) -> Option<Recogniser> {
        std::mem::replace(&mut self.recogniser, recogniser)
    }

    /// Gives the SQLite connection back, for `l0.vault_container.close`.
    #[must_use]
    pub fn into_sqlite(self) -> Connection {
        self.connection
    }

    /// Runs `body` in one SQLite transaction on this connection, with the
    /// audit writer of the same transaction, so a row of the caller's own
    /// layer and its audit row commit together or not at all. It stands in
    /// for the unit of work of S04 (`l1.posting.with_unit`), which replaces
    /// it and binds the table-prefix authorizer.
    pub fn write_unit<T, E: From<LedgerError>>(
        &mut self,
        body: impl FnOnce(&OuterUnit<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let transaction = self.connection.transaction().map_err(LedgerError::from)?;
        let unit = OuterUnit {
            connection: &transaction,
            registry: &self.registry,
        };
        let value = body(&unit)?;
        transaction.commit().map_err(LedgerError::from)?;
        Ok(value)
    }
}

/// What a caller outside L1 works with inside [`LedgerConnection::write_unit`].
pub struct OuterUnit<'a> {
    connection: &'a Connection,
    registry: &'a ActionRegistry,
}

impl OuterUnit<'_> {
    /// The connection, inside the open transaction.
    #[must_use]
    pub fn sql(&self) -> &Connection {
        self.connection
    }

    /// Appends an audit row in this transaction (`l1.audit.append`).
    pub fn append_audit(
        &self,
        draft: &crate::audit::AuditEventDraft,
        actor: &crate::audit::ActorRef,
    ) -> Result<crate::audit::AuditEventRef, LedgerError> {
        crate::audit::append_in(self.connection, self.registry, draft, actor)
    }
}

/// What a write function works with inside its transaction.
pub(crate) struct Unit<'a> {
    /// The connection, inside the open transaction.
    pub(crate) connection: &'a Connection,
    /// The audit codes and actor kinds registered on the connection.
    pub(crate) registry: &'a ActionRegistry,
    /// The second-book recogniser of the connection.
    pub(crate) recogniser: Option<&'a Recogniser>,
    #[cfg(feature = "test-fixtures")]
    armed: &'a mut Vec<FaultPoint>,
    #[cfg(feature = "test-fixtures")]
    crash_armed: &'a [FaultPoint],
}

#[cfg(feature = "test-fixtures")]
impl Unit<'_> {
    /// Fails once at `point` when it is armed.
    pub(crate) fn fault(&mut self, point: FaultPoint) -> Result<(), LedgerError> {
        if self.crash_armed.contains(&point) {
            // The transaction is open and uncommitted: nothing runs after
            // this, as after a kill.
            std::process::abort();
        }
        match self.armed.iter().position(|armed| *armed == point) {
            Some(index) => {
                self.armed.remove(index);
                Err(LedgerError::StorageFailed(format!(
                    "fault point {} fired",
                    point.name()
                )))
            }
            None => Ok(()),
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    //! A fresh ledger file for the unit tests of this crate.

    use rusqlite::Connection;
    use tempfile::TempDir;

    use super::{LedgerConnection, MIGRATIONS};

    /// A ledger in a temporary directory, which lives as long as this value.
    pub(crate) struct TestLedger {
        pub(crate) ledger: LedgerConnection,
        directory: TempDir,
    }

    impl TestLedger {
        /// A second raw connection to the same file, for the raw SQL that a
        /// test needs.
        pub(crate) fn raw(&self) -> Connection {
            let connection =
                Connection::open(self.directory.path().join("ledger.db")).expect("opens");
            connection
                .pragma_update(None, "foreign_keys", "ON")
                .expect("sets foreign_keys");
            connection
        }
    }

    /// A new ledger file with the L1 schema and no book.
    pub(crate) fn empty_ledger() -> TestLedger {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let connection = Connection::open(directory.path().join("ledger.db")).expect("opens");
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .expect("sets WAL");
        connection
            .pragma_update(None, "synchronous", "FULL")
            .expect("sets synchronous");
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .expect("sets foreign_keys");
        for migration in MIGRATIONS {
            connection
                .execute_batch(migration.sql)
                .expect("the migration applies");
        }
        TestLedger {
            ledger: LedgerConnection::new(connection).expect("a ledger connection"),
            directory,
        }
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::testing::empty_ledger;
    use super::*;

    #[test]
    fn the_migration_applies_to_a_fresh_file() {
        let test = empty_ledger();
        let tables: i64 = test
            .ledger
            .connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name LIKE 'l1\\_%' ESCAPE '\\'",
                [],
                |row| row.get(0),
            )
            .expect("counts");
        assert_eq!(tables, 29);
        let other: i64 = test
            .ledger
            .connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'l1\\_%' ESCAPE '\\' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'",
                [],
                |row| row.get(0),
            )
            .expect("counts");
        assert_eq!(other, 0, "every table carries the prefix l1_");
    }

    #[test]
    fn every_table_is_strict() {
        let test = empty_ledger();
        let mut statement = test
            .ledger
            .connection
            .prepare(
                "SELECT name, strict FROM pragma_table_list WHERE name LIKE 'l1\\_%' ESCAPE '\\'",
            )
            .expect("prepares");
        let rows: Vec<(String, i64)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("queries")
            .collect::<Result<_, _>>()
            .expect("reads");
        assert_eq!(rows.len(), 29);
        for (name, strict) in rows {
            assert_eq!(strict, 1, "{name} is STRICT");
        }
    }

    #[test]
    fn the_migrations_of_l1_are_numbered_in_increasing_order_from_one() {
        // Unit numbers are global across layers (D-188): L1's are 1 and 3,
        // L4's is 2, so L1's own numbers are increasing but not contiguous.
        assert_eq!(MIGRATIONS[0].number, 1);
        assert_eq!(MIGRATIONS[0].name, "0001_l1");
        for pair in MIGRATIONS.windows(2) {
            assert!(pair[0].number < pair[1].number);
        }
        assert_eq!(MIGRATIONS[1].name, "0003_l1_s04");
    }

    #[test]
    fn a_connection_without_foreign_keys_is_refused() {
        let connection = Connection::open_in_memory().expect("opens");
        connection
            .pragma_update(None, "foreign_keys", "OFF")
            .expect("sets foreign_keys");
        let refused = LedgerConnection::new(connection).expect_err("refused");
        assert_eq!(refused.code(), "StorageFailed");
    }

    #[test]
    fn the_bundled_sqlite_is_at_least_3_51_3() {
        // 05 section 2, "Ledger store": the bundled SQLite is 3.51.3 or later.
        assert!(
            rusqlite::version_number() >= 3_051_003,
            "{}",
            rusqlite::version()
        );
    }

    #[test]
    fn every_l1_unit_is_frozen_and_its_hash_is_that_of_its_file() {
        use aurion_l0_platform::vault_container::FROZEN_LOCK;
        let units = crate::connection::migration_units();
        assert_eq!(units.len(), MIGRATIONS.len());
        for unit in &units {
            assert!(
                FROZEN_LOCK
                    .lines()
                    .any(|line| line.starts_with(&format!("{}  ", unit.sha256))),
                "unit {} is not in FROZEN.lock",
                unit.number
            );
        }
        assert_eq!(units[0].number, 1);
    }
}
