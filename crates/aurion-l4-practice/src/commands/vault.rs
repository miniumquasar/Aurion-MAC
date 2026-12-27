//! L4 `commands` for the vault (S03): `create_vault`, `open_vault`,
//! `close_vault`, `backup_vault`, `restore_vault`, `accept_restore` and
//! `save_vault_setting`, and the migration registry.
//!
//! The first three of these and `restore_vault` create or remove sessions,
//! which only `dispatch` owns, so `dispatch` routes them here before it looks
//! in the handler registry. Every call into the vault goes through L0; every
//! audit row goes through `l1.audit.append`, written as the Owner (D-21).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aurion_l0_platform::backup::{self, BackupTarget};
use aurion_l0_platform::crypto::{Credential, KdfParams, KeySlotKind};
use aurion_l0_platform::lock;
use aurion_l0_platform::vault_container::{self, MigrationUnit, VaultCreateSpec, VaultHandle};
use aurion_l0_platform::{FilePath, L0Error, VaultPath};
use aurion_l1_ledger::audit::{self, AuditActionSpec, AuditRange};
use aurion_l1_ledger::chart::{self, BookSpec};
use aurion_l1_ledger::posting::{self, BookId, DateRange, PeriodSelector};
use aurion_l1_ledger::{Date, LedgerConnection, UtcTimestamp};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::{CommandError, CommandName, CommandOutcome, CommandPayload, CommandRequest, Commands};
use crate::library::{self, VaultEntry};
use crate::permissions::{self, SessionView, SetupAnswers, VaultSettingChange};

/// What a person types to open a vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "text", rename_all = "snake_case")]
#[ts(export)]
pub enum CredentialArg {
    /// The passphrase.
    Passphrase(String),
    /// The printed recovery key.
    RecoveryKey(String),
}

impl From<CredentialArg> for Credential {
    fn from(arg: CredentialArg) -> Self {
        match arg {
            CredentialArg::Passphrase(text) => Credential::Passphrase(text),
            CredentialArg::RecoveryKey(text) => Credential::RecoveryKey(text),
        }
    }
}

/// `create_vault` (the `NewVaultSpec` of the blueprint): the path, the name,
/// the book's base currency, the Owner's name and passphrase, and the two
/// setup answers; with a cartridge, its id and the answers to its pack's keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateVaultArgs {
    /// The vault directory, `<Name>.aurion`.
    pub path: String,
    /// The vault's name, which is the book's entity name.
    pub name: String,
    /// The base currency, alpha-3, one of the compiled codes.
    pub base_currency: String,
    /// The creating Owner's user name.
    pub owner_name: String,
    /// The two setup answers.
    pub setup_answers: SetupAnswers,
    /// The Owner's passphrase.
    pub passphrase: String,
    /// Where the first ledger policy comes from; the Default policy when absent. A
    /// `Fixture` is accepted only in builds with the `test-fixtures` feature, and is
    /// never part of the channel types the UI sees (D-151).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(skip)]
    pub policy_source: Option<aurion_l1_ledger::period::PolicySource>,
    /// The cartridge whose installed pack sets up the book: its chart
    /// template, its ledger policy, its numbering scheme and its pin set (S09).
    /// Absent: the manual-tax book of Horizon 1.
    #[serde(default)]
    pub cartridge_id: Option<String>,
    /// The answers to the configuration keys of the cartridge's pack, by key. The cartridge
    /// checks them before anything is made on disk (its creation guard, S33), and each
    /// becomes the first version of its setting.
    #[serde(default)]
    pub cartridge_settings: std::collections::BTreeMap<String, String>,
}

/// `create_vault`'s result: the session, and the recovery key, shown once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NewVaultSession {
    /// The Owner's session, which holds the vault lock until `close_vault`.
    pub session: SessionView,
    /// The recovery key, 64 lowercase hex characters in groups of four.
    pub recovery_key: String,
}

/// `open_vault`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OpenVaultArgs {
    /// The vault directory.
    pub path: String,
    /// The passphrase or the recovery key.
    pub credential: CredentialArg,
}

/// `list_vaults` takes no arguments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ListVaultsArgs {}

/// `close_vault` takes no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CloseVaultArgs {}

/// What `close_vault` reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CloseReportView {
    /// The vault lock is released (always).
    pub lock_released: bool,
    /// Why the closing snapshot failed (from S13).
    pub snapshot_error: Option<String>,
}

/// `backup_vault`: a folder (the file is named `<Name>-<UTC stamp>.aurbak`,
/// D-198) or the full path of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BackupVaultArgs {
    /// The folder or the file.
    pub target: String,
}

/// What `backup_vault` made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BackupReceiptView {
    /// The backup file.
    pub path: String,
    /// The UTC stamp in its name.
    pub utc_stamp: String,
    /// SHA-256 of the file `MANIFEST.sha256`.
    pub manifest_sha256: String,
    /// How many linked blobs were missing or damaged when the backup was made: the backup
    /// carries what the vault held, and nothing is repaired (S13).
    #[serde(default)]
    pub attachment_problems: u32,
}

/// `restore_vault` (the `RestoreSpec` of the blueprint).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RestoreVaultArgs {
    /// The backup file.
    pub backup: String,
    /// The path the restored vault has after acceptance: an existing vault
    /// directory or a path that does not exist.
    pub destination: String,
    /// The passphrase or the recovery key of the backed-up vault.
    pub credential: CredentialArg,
}

/// One member of a backup file, checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MemberCheckView {
    /// The member's name.
    pub member: String,
    /// Its SHA-256.
    pub sha256: String,
    /// It matches `MANIFEST.sha256`.
    pub ok: bool,
}

/// The verification of a backup file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BackupVerificationView {
    /// Every member matches.
    pub ok: bool,
    /// SHA-256 of the file `MANIFEST.sha256`: the backup's manifest hash.
    pub manifest_sha256: String,
    /// Every member.
    pub members: Vec<MemberCheckView>,
}

/// One ledger check of a restore or an open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LedgerCheckView {
    /// The check.
    pub name: String,
    /// `passed`, or `skipped` when its invariant is not due at the copy's
    /// schema version (D-117).
    pub outcome: String,
}

/// What `restore_vault` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RestoreResult {
    /// The staging directory the copy sits in.
    pub staging_path: String,
    /// The path the copy takes when it is accepted.
    pub destination: String,
    /// The session on the restored copy.
    pub session: SessionView,
    /// The backup file's verification.
    pub verification: BackupVerificationView,
    /// The ledger checks that ran on the copy.
    pub checks: Vec<LedgerCheckView>,
}

/// `accept_restore` acts on the restore recorded for the session (D-175). When a vault exists
/// at the destination, a passphrase of one of its own users is re-entered (AC28).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AcceptRestoreArgs {
    /// A passphrase that opens the vault the copy would replace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub live_passphrase: Option<String>,
}

impl std::fmt::Debug for AcceptRestoreArgs {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("AcceptRestoreArgs(..)")
    }
}

/// What `accept_restore` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReplaceReceiptView {
    /// The accepted vault's path.
    pub destination: String,
    /// Where the old vault was kept; absent when the destination did not exist.
    pub replaced_path: Option<String>,
}

/// `save_vault_setting`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SaveVaultSettingArgs {
    /// The change.
    pub change: VaultSettingChange,
}

/// A restore that `restore_vault` recorded for its session, for
/// `accept_restore` to act on.
#[derive(Debug, Clone)]
pub(crate) struct RestoreRecord {
    staging: VaultPath,
    destination: VaultPath,
    manifest_sha256: String,
}

/// How strong the Argon2id parameters of a new vault are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KdfProfile {
    /// The standard parameters of 05 section 2.
    #[default]
    Standard,
    /// The floor of 05 section 2, for tests and scripts that must stay fast.
    Floor,
}

fn l0(error: L0Error) -> CommandError {
    CommandError::Vault {
        code: error.code().to_owned(),
        detail: error.detail(),
    }
}

fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

/// `YYYYMMDDTHHMMSSZ`: the injected `UtcTimestamp` as D-198 writes it.
fn stamp(utc: UtcTimestamp) -> String {
    utc.to_string().replace(['-', ':'], "")
}

/// The vault's name for file names: its directory name without `.aurion`.
fn vault_stem(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.strip_suffix(".aurion")
        .map(str::to_owned)
        .unwrap_or(name)
}

/// The directory a vault sits in.
fn parent_of(path: &Path) -> PathBuf {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn whole_ledger() -> Result<PeriodSelector, CommandError> {
    let start = Date::from_ymd(1, 1, 1).ok_or(CommandError::ShapeInvalid)?;
    let end = Date::from_ymd(9999, 12, 31).ok_or(CommandError::ShapeInvalid)?;
    Ok(PeriodSelector::Range(DateRange { start, end }))
}

/// The checks of open and restore (D-186): the trial balance is zero over
/// every posting, and the audit chain verifies. The AR control check is due
/// from the schema version that holds the first `l2_` migration (S04, D-117);
/// the AP control and attachment hash checks are due from later migrations and
/// are skipped until then.
fn ledger_checks(
    ledger: &LedgerConnection,
    book_id: BookId,
) -> Result<Vec<LedgerCheckView>, CommandError> {
    let balance = posting::trial_balance(ledger, book_id, &whole_ledger()?)?;
    if balance.total.minor != 0 {
        return Err(other("LedgerCheckFailed"));
    }
    let chain = audit::verify_chain(ledger, &AuditRange::ALL)?;
    if !chain.ok {
        return Err(other("ChainBroken"));
    }
    let has_receivables = ledger
        .sqlite()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'l2_document_contact'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| CommandError::Ledger(error.into()))?
        > 0;
    if has_receivables
        && !aurion_l2_subledger::open_items::ar_control(ledger)
            .map_err(CommandError::from)?
            .matches()
    {
        return Err(other("LedgerCheckFailed"));
    }
    // The AP control check is due from the schema version that holds the S05
    // migration, which adds the received date to the document header (D-117).
    let has_payables = ledger
        .sqlite()
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('l1_document') WHERE name = 'received_date'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| CommandError::Ledger(error.into()))?
        > 0;
    if has_payables
        && !aurion_l2_subledger::open_items::ap_control(ledger)
            .map_err(CommandError::from)?
            .matches()
    {
        return Err(other("LedgerCheckFailed"));
    }
    let view = |name: &str, outcome: &str| LedgerCheckView {
        name: name.to_owned(),
        outcome: outcome.to_owned(),
    };
    Ok(vec![
        view("schema_version", "passed"),
        view("quick_check", "passed"),
        view("trial_balance_zero", "passed"),
        view("audit_chain", "passed"),
        view(
            "ar_control_equals_open_items",
            if has_receivables { "passed" } else { "skipped" },
        ),
        view(
            "ap_control_equals_open_items",
            if has_payables { "passed" } else { "skipped" },
        ),
        view("attachment_hashes", "skipped"),
    ])
}

/// Whether the vault's schema has this table.
/// The (seq, hash, action) rows of a vault's audit chain, in order.
fn audit_chain(ledger: &LedgerConnection) -> Result<Vec<(i64, String, String)>, CommandError> {
    let read = || -> rusqlite::Result<Vec<(i64, String, String)>> {
        let mut statement = ledger
            .sqlite()
            .prepare("SELECT seq, hash, action FROM l1_audit_event ORDER BY seq")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect()
    };
    read().map_err(|error| CommandError::Ledger(error.into()))
}

fn has_table(ledger: &LedgerConnection, name: &str) -> Result<bool, CommandError> {
    ledger
        .sqlite()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .map_err(|error| CommandError::Ledger(error.into()))
}

/// How many linked blobs are missing and how many are damaged (never repaired).
fn attachment_problems(
    ledger: &LedgerConnection,
    keep: &vault_container::VaultKeep,
) -> Result<(u32, u32), CommandError> {
    let keys = aurion_l2_subledger::documents::referenced_blob_keys(ledger)
        .map_err(|error| CommandError::Other(error.code().to_owned()))?;
    let referenced: Vec<vault_container::BlobRef> = keys
        .iter()
        .map(|key| vault_container::BlobRef(key.as_str().to_owned()))
        .collect();
    let report = vault_container::check_blobs(keep, &referenced).map_err(l0)?;
    Ok((
        u32::try_from(report.missing.len()).unwrap_or(u32::MAX),
        u32::try_from(report.damaged.len()).unwrap_or(u32::MAX),
    ))
}

impl Commands {
    /// `l4.commands.register_migrations`: registers the units of one layer;
    /// the number is global across layers, so a number registered twice is
    /// refused with `DuplicateMigration` and nothing of that call is kept
    /// (D-188). Returns the highest registered number.
    pub fn register_migrations(&mut self, units: Vec<MigrationUnit>) -> Result<u32, CommandError> {
        let mut numbers: Vec<u32> = self.migrations.iter().map(|unit| unit.number).collect();
        for unit in &units {
            if numbers.contains(&unit.number) {
                return Err(other("DuplicateMigration"));
            }
            numbers.push(unit.number);
        }
        self.migrations.extend(units);
        self.migrations.sort_by_key(|unit| unit.number);
        Ok(self.migrations.last().map_or(0, |unit| unit.number))
    }

    /// Sets the audit codes (L4's and every higher layer's) that every vault
    /// connection the lifecycle commands open registers on itself (D-189).
    pub fn register_audit_actions(&mut self, specs: Vec<AuditActionSpec>) {
        self.audit_specs.extend(specs);
    }

    /// Sets the strength of the Argon2id parameters of new vaults.
    pub fn set_kdf_profile(&mut self, profile: KdfProfile) {
        self.kdf_profile = profile;
        permissions::use_floor_kdf(profile == KdfProfile::Floor);
    }

    /// `l0.vault_container.migrate` with the registered units: against the
    /// compiled `FROZEN.lock`, or in test builds the list that was stated.
    fn migrate_handle(
        &self,
        handle: &mut VaultHandle,
        receipt: &backup::BackupReceipt,
    ) -> Result<u32, CommandError> {
        #[cfg(any(test, feature = "test-fixtures"))]
        {
            if let Some(unit) = self.migration_fault {
                handle.arm_migration_fault(unit);
            }
            if let Some(lock_text) = &self.frozen_lock {
                return vault_container::migrate_against(
                    handle,
                    Some(receipt),
                    &self.migrations,
                    lock_text,
                )
                .map_err(l0);
            }
        }
        vault_container::migrate(handle, Some(receipt), &self.migrations).map_err(l0)
    }

    /// Test builds: checks migrations against this frozen list.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn set_frozen_lock(&mut self, text: Option<String>) {
        self.frozen_lock = text;
    }

    /// Test builds: arms the fault point `migration.unit(n)` for the next
    /// `open_vault`. Armed only by a script or a selfcheck row, never by a
    /// UI command.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn arm_migration_fault(&mut self, unit: Option<u32>) {
        self.migration_fault = unit;
    }

    /// The highest registered migration number.
    fn highest_unit(&self) -> u32 {
        self.migrations.last().map_or(0, |unit| unit.number)
    }

    fn new_kdf(&self) -> Result<KdfParams, CommandError> {
        match self.kdf_profile {
            KdfProfile::Standard => KdfParams::standard_random(),
            KdfProfile::Floor => KdfParams::floor_random(),
        }
        .map_err(l0)
    }

    fn ledger_of(
        &self,
        handle: VaultHandle,
    ) -> Result<(LedgerConnection, vault_container::VaultKeep), CommandError> {
        let (connection, keep) = handle.split();
        let mut ledger = LedgerConnection::new(connection)?;
        ledger.set_recogniser(Some(super::handlers_books::recogniser()));
        audit::register_actions(&mut ledger, &self.audit_specs)?;
        Ok((ledger, keep))
    }

    /// Whether the command is one of the vault lifecycle, which `dispatch`
    /// routes here.
    pub(crate) fn is_vault_command(command: CommandName) -> bool {
        matches!(
            command,
            CommandName::CreateVault
                | CommandName::OpenVault
                | CommandName::CloseVault
                | CommandName::BackupVault
                | CommandName::RestoreVault
                | CommandName::AcceptRestore
                | CommandName::SaveVaultSetting
                | CommandName::ListVaults
                | CommandName::LicenceStatus
                | CommandName::EnterLicence
        )
    }

    /// Runs one vault command, in the order of `dispatch`: the session is
    /// found and `authorize` has the first word before anything is done.
    pub(crate) fn run_vault(
        &mut self,
        request: &CommandRequest,
    ) -> Result<CommandOutcome, CommandError> {
        let clock = self.clock.as_deref().ok_or(CommandError::ClockNotSet)?;
        let (utc, today) = (clock.now(), clock.today().0.to_string());
        let command = request.command;
        let payload = &request.payload;
        let pre_session = matches!(
            command,
            CommandName::CreateVault
                | CommandName::OpenVault
                | CommandName::RestoreVault
                | CommandName::ListVaults
                | CommandName::LicenceStatus
                | CommandName::EnterLicence
        );
        // An ended licence (H2) takes no new vault; a new vault starts its own trial. Backup,
        // restore and licence entry stay open.
        if command == CommandName::CreateVault
            && let Some(code) = crate::licensing::licence_refusal(self.app_data.as_deref(), &mut self.licence_cache, &today, None)?
        {
            return Err(other(code));
        }
        let session_id = if pre_session {
            None
        } else {
            let id = request
                .session_id
                .as_deref()
                .ok_or(CommandError::NoSession)?;
            let session = self.sessions.get(id).ok_or(CommandError::NoSession)?;
            permissions::authorize(session, command)?;
            // Read-only books (H2) take no setting.
            if command == CommandName::SaveVaultSetting
                && let Some(code) = crate::licensing::licence_refusal(
                    self.app_data.as_deref(),
                    &mut self.licence_cache,
                    &today,
                    Some(session.connection()),
                )?
            {
                return Err(other(code));
            }
            Some(id.to_owned())
        };
        match command {
            CommandName::CreateVault => {
                CommandOutcome::of(&self.create_vault(payload.read()?, utc)?)
            }
            CommandName::OpenVault => CommandOutcome::of(&self.open_vault(payload.read()?, utc)?),
            CommandName::RestoreVault => {
                CommandOutcome::of(&self.restore_vault(payload.read()?, utc)?)
            }
            CommandName::ListVaults => {
                let _: ListVaultsArgs = payload.read()?;
                CommandOutcome::of(&self.list_vaults())
            }
            CommandName::LicenceStatus | CommandName::EnterLicence => {
                let file = self
                    .app_data
                    .as_ref()
                    .map(|dir| dir.join("licence.json"))
                    .ok_or_else(|| other("LicenceStoreFailed"))?;
                if command == CommandName::LicenceStatus {
                    let _: crate::licensing::LicenceStatusArgs = payload.read()?;
                    return CommandOutcome::of(&crate::licensing::status(&file, &today)?);
                }
                let args: crate::licensing::EnterLicenceArgs = payload.read()?;
                self.licence_cache = None;
                CommandOutcome::of(&crate::licensing::enter(&file, &args.text, &today)?)
            }
            CommandName::CloseVault => {
                let _: CloseVaultArgs = payload.read()?;
                CommandOutcome::of(&self.close_vault(&session_id.unwrap_or_default(), utc)?)
            }
            CommandName::BackupVault => CommandOutcome::of(&self.backup_vault(
                &session_id.unwrap_or_default(),
                payload.read()?,
                utc,
            )?),
            CommandName::AcceptRestore => {
                let args: AcceptRestoreArgs = payload.read()?;
                CommandOutcome::of(&self.accept_restore(
                    &session_id.unwrap_or_default(),
                    args.live_passphrase.as_deref(),
                    utc,
                )?)
            }
            CommandName::SaveVaultSetting => {
                let args: SaveVaultSettingArgs = payload.read()?;
                let session = self
                    .sessions
                    .get_mut(&session_id.unwrap_or_default())
                    .ok_or(CommandError::NoSession)?;
                CommandOutcome::of(&permissions::save_vault_setting(
                    session,
                    &args.change,
                    utc,
                )?)
            }
            _ => Err(CommandError::UnknownCommand),
        }
    }

    // ---- create ------------------------------------------------------------

    /// `l4.commands.create_vault`. The creation act: the path check, the
    /// directory and the vault lock (D-185), every registered unit on the
    /// empty vault in one transaction with no backup, the Owner and the slot
    /// bindings (D-172), the book, the first setup-answers version, and the
    /// one audit row `VAULT_CREATED`. A failure anywhere removes what was
    /// made.
    fn create_vault(
        &mut self,
        args: CreateVaultArgs,
        utc: UtcTimestamp,
    ) -> Result<NewVaultSession, CommandError> {
        let currency =
            aurion_money::currency(&args.base_currency).map_err(|_| other("UnknownCurrency"))?;
        let path = VaultPath(PathBuf::from(&args.path));
        vault_container::check_path(&path).map_err(l0)?;
        // The pack is found and verified before anything is made on disk.
        let pack = match &args.cartridge_id {
            Some(id) => Some(super::handlers_s09::latest_installed(&self.pack_config, id)?),
            None => None,
        };
        // The cartridge's creation guard: a business it does not serve gets no vault (S33).
        match &pack {
            Some(loaded) => super::cartridge_tax::creation_guard(
                &loaded.pack,
                &aurion_cartridge_api::ConfigurationValues(args.cartridge_settings.clone()),
            )?,
            None if args.cartridge_settings.is_empty() => {}
            None => return Err(CommandError::ShapeInvalid),
        }
        let created = vault_container::create(VaultCreateSpec {
            path: path.clone(),
            name: args.name.clone(),
            base_currency: currency.alpha3().to_owned(),
            kdf: self.new_kdf()?,
            credential: Credential::Passphrase(args.passphrase.clone()),
        })
        .map_err(l0)?;
        let recovery_key = created.recovery_key.clone();
        let user_slot = created.user_slot_id;
        match self.finish_creation(created.handle, user_slot.0, &args, pack.as_ref(), currency, utc) {
            Ok(session) => {
                let view = session.view();
                self.note_in_library(&path, &args.name, utc);
                self.sessions.insert(view.session_id.clone(), session);
                Ok(NewVaultSession {
                    session: view,
                    recovery_key,
                })
            }
            Err(error) => {
                // The handle and its lock are gone; the directory is ours.
                let _ = std::fs::remove_dir_all(&path.0);
                Err(error)
            }
        }
    }

    fn finish_creation(
        &self,
        mut handle: VaultHandle,
        user_slot: u32,
        args: &CreateVaultArgs,
        pack: Option<&aurion_l3_jurisdiction::LoadedPack>,
        currency: aurion_money::CurrencyCode,
        utc: UtcTimestamp,
    ) -> Result<permissions::Session, CommandError> {
        vault_container::migrate(&mut handle, None, &self.migrations).map_err(l0)?;
        let slots = vault_container::read_key_slots(&handle.keep).map_err(l0)?;
        let recovery_slot = slots
            .slots
            .iter()
            .find(|slot| slot.kind == KeySlotKind::Recovery)
            .map(|slot| slot.id.0)
            .ok_or_else(|| l0(L0Error::RecoverySlotMissing))?;
        let (mut ledger, keep) = self.ledger_of(handle)?;
        permissions::bind_owner(&mut ledger, &args.owner_name, user_slot, recovery_slot)?;
        let actor = permissions::creation_actor()?;
        // The pack's book data: the chart template, the policy and the rest.
        let book_data = match pack {
            Some(loaded) => Some(
                aurion_l3_jurisdiction::book_data::pack_book_data(&loaded.pack)
                    .map_err(|error| other(error.code()))?,
            ),
            None => None,
        };
        let pack_policy = book_data
            .as_ref()
            .and_then(|data| data.ledger_policy)
            .map(aurion_l1_ledger::period::PolicySource::Pack);
        let policy_source = args
            .policy_source
            .or(pack_policy)
            .unwrap_or(aurion_l1_ledger::period::PolicySource::Default);
        let book_id = chart::create_book_with_policy(
            &mut ledger,
            &BookSpec {
                entity_name: args.name.clone(),
                base_currency: currency,
            },
            &actor,
            &policy_source.policy(),
            policy_source.as_text(),
        )?;
        permissions::store_first_setup_answers(&mut ledger, &args.setup_answers)?;
        if let (Some(loaded), Some(data)) = (pack, &book_data) {
            // The chart template, then the pin set: the rule versions are
            // copied into the vault, and the numbering scheme is set (S09).
            chart::apply_template(&mut ledger, &template_accounts(data)?, &actor, utc)?;
            aurion_l3_jurisdiction::pin_pack_set(
                &mut ledger,
                book_id,
                std::slice::from_ref(loaded),
                &actor,
                utc,
            )
            .map_err(|error| match error {
                aurion_l3_jurisdiction::PinError::Ledger(ledger_error) => {
                    CommandError::Ledger(ledger_error)
                }
                other_error => other(other_error.code()),
            })?;
            // One vault tax code for each code the cartridge offers (S10).
            super::cartridge_tax::seed_cartridge_tax_codes(&mut ledger, &actor, utc)?;
            // And one tracking category for each the pack declares (S16).
            super::cartridge_tax::seed_cartridge_tracking(&mut ledger, &actor, utc)?;
        }
        // The row's reference and digest derive only from the fixed creation
        // inputs and the book: no vault id, key, salt or nonce (D-173).
        permissions::record_as(
            &mut ledger,
            &actor.actor_ref(),
            "VAULT_CREATED",
            format!("book:{book_id}"),
            &json!({
                "vault_name": args.name,
                "base_currency": currency.alpha3(),
                "setup_answers": {
                    "multi_country": args.setup_answers.multi_country,
                    "multi_currency": args.setup_answers.multi_currency,
                },
                "book_id": book_id.to_string(),
            }),
            utc,
        )?;
        let mut session = permissions::authenticate_vault(ledger, keep)?;
        // The answers the vault is created on: the first version of each setting, as the Owner.
        if let Some(cartridge_id) = &args.cartridge_id {
            for (key, value) in &args.cartridge_settings {
                permissions::write_vault_setting(
                    &mut session,
                    format!("cartridge.{cartridge_id}.{key}"),
                    value.clone(),
                    utc,
                )?;
            }
        }
        Ok(session)
    }

    // ---- open --------------------------------------------------------------

    /// `l4.commands.open_vault`: the sequence of D-30. Any failure opens
    /// nothing and releases the vault lock.
    fn open_vault(
        &mut self,
        args: OpenVaultArgs,
        utc: UtcTimestamp,
    ) -> Result<SessionView, CommandError> {
        let path = VaultPath(PathBuf::from(&args.path));
        let credential: Credential = args.credential.into();
        vault_container::check_path(&path).map_err(l0)?;
        let guard = lock::acquire(&path).map_err(l0)?;
        let mut handle = vault_container::open(&path, &credential, guard).map_err(l0)?;

        let before = handle.schema_version();
        let highest = self.highest_unit();
        if before > highest {
            return Err(l0(L0Error::SchemaNewer));
        }
        let migrated = if before < highest {
            // An automatic backup comes first, beside the vault.
            let name = format!("{}-{}.aurbak", vault_stem(&path.0), stamp(utc));
            let receipt = backup::write_backup(
                &handle.keep,
                &handle.connection,
                &BackupTarget::External(FilePath(parent_of(&path.0).join(name))),
                &stamp(utc),
            )
            .map_err(l0)?;
            let after = self.migrate_handle(&mut handle, &receipt)?;
            Some((before, after, receipt))
        } else {
            None
        };

        let (ledger, keep) = self.ledger_of(handle)?;
        let book_id = chart::book(&ledger)?.book_id;
        ledger_checks(&ledger, book_id)?;
        if let Some(dir) = &self.app_data
            && !super::anchor::holds(dir, self.anchor_keychain.as_deref(), &keep.vault_id, &keep.path.0, &ledger)
        {
            return Err(other("ChainCut"));
        }
        let mut session = permissions::authenticate_vault(ledger, keep)?;
        if let (Some(dir), Some(keep)) = (&self.app_data, session.vault()) {
            let record = super::close_status::read(dir, &keep.vault_id);
            session.set_last_close(record);
        }
        if let Some((from, to, receipt)) = migrated {
            permissions::record(
                &mut session,
                "SCHEMA_MIGRATED",
                format!("schema:{to}"),
                &json!({"from": from, "to": to, "backup_manifest": receipt.manifest_sha256}),
                utc,
            )?;
        }
        permissions::record(
            &mut session,
            "VAULT_OPENED",
            format!("book:{book_id}"),
            &json!({"book_id": book_id.to_string()}),
            utc,
        )?;
        let view = session.view();
        let name = chart::book(session.connection())
            .map_or_else(|_| vault_stem(&path.0), |book| book.entity_name);
        self.note_in_library(&path, &name, utc);
        self.sessions.insert(view.session_id.clone(), session);
        Ok(view)
    }

    // ---- library -----------------------------------------------------------

    /// The snapshot folder and stamp of a close, when the host has an application data
    /// folder.
    fn snapshot_target(&self, utc: UtcTimestamp) -> Option<vault_container::SnapshotTarget> {
        self.app_data
            .as_ref()
            .map(|dir| vault_container::SnapshotTarget {
                folder: dir.join("snapshots"),
                utc_stamp: stamp(utc),
            })
    }

    /// Adds the vault to the library index, or refreshes it. The index is a convenience: a
    /// write that fails never fails the create or the open.
    fn note_in_library(&self, path: &VaultPath, name: &str, utc: UtcTimestamp) {
        if let Some(dir) = &self.app_data {
            let _ = library::record_opened(
                &dir.join("library.json"),
                VaultEntry {
                    path: path.0.display().to_string(),
                    name: name.to_owned(),
                    last_opened: utc.to_string(),
                },
            );
        }
    }

    /// `l4.library.list_vaults`: the client vaults the library knows, most recently opened
    /// first. Needs no session and reads no vault.
    fn list_vaults(&self) -> Vec<VaultEntry> {
        self.app_data
            .as_ref()
            .map(|dir| library::list_entries(&dir.join("library.json")))
            .unwrap_or_default()
    }

    // ---- close and backup --------------------------------------------------

    /// `l4.commands.close_vault`: writes `VAULT_CLOSED`, removes the session, writes the
    /// automatic local snapshot (D-26, S13) and always releases the vault lock. A snapshot
    /// that fails is reported in the `CloseReportView`; the lock is released regardless. A
    /// host with no application data folder writes no snapshot.
    fn close_vault(
        &mut self,
        session_id: &str,
        utc: UtcTimestamp,
    ) -> Result<CloseReportView, CommandError> {
        let mut session = self
            .sessions
            .remove(session_id)
            .ok_or(CommandError::NoSession)?;
        let book_id = session.book_id();
        // The lock is released whether or not the row can be written.
        let written = permissions::record(
            &mut session,
            "VAULT_CLOSED",
            format!("book:{book_id}"),
            &json!({"book_id": book_id.to_string()}),
            utc,
        );
        let vault_id = session.vault().map(|keep| keep.vault_id.clone());
        if let (Some(dir), Some(keep)) = (&self.app_data, session.vault()) {
            super::anchor::write(dir, self.anchor_keychain.as_deref(), &keep.vault_id, &keep.path.0, session.connection());
        }
        let (ledger, keep) = session.into_parts();
        let connection = ledger.into_sqlite();
        let report = match keep {
            Some(keep) => vault_container::close_parts_with_snapshot(
                connection,
                keep,
                self.snapshot_target(utc).as_ref(),
            ),
            None => vault_container::CloseReport {
                snapshot_error: None,
                lock_released: true,
            },
        };
        // The next open reads this: the month-end checklist reports a failed closing snapshot.
        if let (Some(dir), Some(id), Some(_)) =
            (&self.app_data, &vault_id, self.snapshot_target(utc))
        {
            super::close_status::write(dir, id, report.snapshot_error.as_deref());
        }
        written?;
        Ok(CloseReportView {
            lock_released: report.lock_released,
            snapshot_error: report.snapshot_error,
        })
    }

    /// `l4.commands.backup_vault`: writes the backup file, then `BACKUP_MADE`.
    fn backup_vault(
        &mut self,
        session_id: &str,
        args: BackupVaultArgs,
        utc: UtcTimestamp,
    ) -> Result<BackupReceiptView, CommandError> {
        let session = self
            .sessions
            .get_mut(session_id)
            .ok_or(CommandError::NoSession)?;
        let keep = session.vault().ok_or_else(|| other("NotAVault"))?;
        let target = PathBuf::from(&args.target);
        let file = if target.is_dir() {
            target.join(format!(
                "{}-{}.aurbak",
                vault_stem(&keep.path.0),
                stamp(utc)
            ))
        } else {
            target
        };
        // The blobs are checked before they are copied: a backup is a faithful copy, so a
        // missing or damaged blob is reported, not repaired and not hidden (S13).
        let (missing, damaged) = attachment_problems(session.connection(), keep)?;
        let receipt = backup::write_backup(
            keep,
            session.connection().sqlite(),
            &BackupTarget::External(FilePath(file)),
            &stamp(utc),
        )
        .map_err(l0)?;
        let manifest = receipt.manifest_sha256.clone().unwrap_or_default();
        permissions::record(
            session,
            "BACKUP_MADE",
            format!("backup:{}", receipt.utc_stamp),
            &json!({"manifest_sha256": manifest}),
            utc,
        )?;
        Ok(BackupReceiptView {
            path: receipt.path.0.display().to_string(),
            utc_stamp: receipt.utc_stamp,
            manifest_sha256: manifest,
            attachment_problems: missing + damaged,
        })
    }

    // ---- restore -----------------------------------------------------------

    /// `l4.commands.restore_vault` (D-180). Nothing outside the staging
    /// directory is touched; when a step fails the copy is closed, its lock
    /// released and the staging directory this call made is removed.
    fn restore_vault(
        &mut self,
        args: RestoreVaultArgs,
        utc: UtcTimestamp,
    ) -> Result<RestoreResult, CommandError> {
        let destination = VaultPath(PathBuf::from(&args.destination));
        vault_container::check_path(&destination).map_err(l0)?;
        let file = FilePath(PathBuf::from(&args.backup));
        let verified = backup::verify_backup(&file).map_err(l0)?;
        let name = destination
            .0
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or(CommandError::ShapeInvalid)?;
        let staging =
            VaultPath(parent_of(&destination.0).join(format!("{name}.restoring-{}", stamp(utc))));
        backup::unpack_backup(&file, &staging).map_err(l0)?;

        match self.open_restored(&staging, &file, args.credential.into()) {
            Ok((session, checks)) => {
                let view = session.view();
                self.sessions.insert(view.session_id.clone(), session);
                self.restores.insert(
                    view.session_id.clone(),
                    RestoreRecord {
                        staging: staging.clone(),
                        destination: destination.clone(),
                        manifest_sha256: verified.manifest_sha256.clone(),
                    },
                );
                Ok(RestoreResult {
                    staging_path: staging.0.display().to_string(),
                    destination: destination.0.display().to_string(),
                    session: view,
                    verification: BackupVerificationView {
                        ok: verified.ok,
                        manifest_sha256: verified.manifest_sha256,
                        members: verified
                            .members
                            .into_iter()
                            .map(|m| MemberCheckView {
                                member: m.member,
                                sha256: m.sha256,
                                ok: m.ok,
                            })
                            .collect(),
                    },
                    checks,
                })
            }
            Err(error) => match std::fs::remove_dir_all(&staging.0) {
                Ok(()) => Err(error),
                Err(removal) => Err(CommandError::Vault {
                    code: error.code().to_owned(),
                    detail: format!(
                        "{error}; the staging directory {} could not be removed: {removal}",
                        staging.0.display()
                    ),
                }),
            },
        }
    }

    /// Lock, open and authenticate the staging directory without migrating,
    /// then run the checks at the backup's schema version.
    fn open_restored(
        &self,
        staging: &VaultPath,
        file: &FilePath,
        credential: Credential,
    ) -> Result<(permissions::Session, Vec<LedgerCheckView>), CommandError> {
        let guard = lock::acquire(staging).map_err(l0)?;
        let handle = vault_container::open(staging, &credential, guard).map_err(l0)?;
        if handle.schema_version() > self.highest_unit() {
            return Err(l0(L0Error::SchemaNewer));
        }
        let (ledger, keep) = self.ledger_of(handle)?;
        // A format 2 listing must carry the tag of this vault's key (WP02 item 4).
        backup::check_tag(file, &keep).map_err(l0)?;
        let book_id = chart::book(&ledger)?.book_id;
        let mut checks = ledger_checks(&ledger, book_id)?;
        // The attachment hashes are due from the migration that holds `l2_attachment`
        // (S13, D-117): every linked blob must be there and verify, else the copy is refused.
        if has_table(&ledger, "l2_attachment")? {
            let problems = attachment_problems(&ledger, &keep)?;
            if problems.0 + problems.1 > 0 {
                return Err(other("HashMismatch"));
            }
            for check in &mut checks {
                if check.name == "attachment_hashes" {
                    "passed".clone_into(&mut check.outcome);
                }
            }
        }
        let session = permissions::authenticate_vault(ledger, keep)?;
        Ok((session, checks))
    }

    /// `l4.commands.accept_restore`, in the order of D-180: the Owner check
    /// (already made by `authorize`), proof that no process holds an
    /// existing destination, `RESTORE_ACCEPTED` in the copy, the copy
    /// closed, then `l0.backup.replace_vault`.
    fn accept_restore(
        &mut self,
        session_id: &str,
        live_passphrase: Option<&str>,
        utc: UtcTimestamp,
    ) -> Result<ReplaceReceiptView, CommandError> {
        let record = self
            .restores
            .get(session_id)
            .cloned()
            .ok_or_else(|| other("NoRestorePending"))?;
        let destination_exists = record.destination.0.exists();
        if destination_exists {
            let guard = match lock::acquire(&record.destination) {
                Ok(proof) => proof,
                Err(L0Error::HeldBy(_)) => return Err(other("VaultLocked")),
                Err(error) => return Err(l0(error)),
            };
            // AC28: the live vault is opened with a passphrase of its own users, and the copy
            // replaces it only when the live audit chain holds nothing the copy lacks but
            // backups, openings, closings and accepted restores, which change no books. A live
            // vault too damaged to open is replaced (and kept, below).
            let passphrase = live_passphrase.ok_or_else(|| other("PassphraseRequired"))?;
            match vault_container::open(&record.destination, &Credential::Passphrase(passphrase.to_owned()), guard) {
                Ok(handle) => {
                    let (live, keep) = self.ledger_of(handle)?;
                    let live_chain = audit_chain(&live);
                    let _ = vault_container::close_parts(live.into_sqlite(), keep);
                    let copy = self.sessions.get(session_id).ok_or(CommandError::NoSession)?;
                    let copy_chain = audit_chain(copy.connection())?;
                    let live_chain = live_chain?;
                    let common = live_chain.len().min(copy_chain.len());
                    let same = |pair: (&(i64, String, String), &(i64, String, String))| pair.0.0 == pair.1.0 && pair.0.1 == pair.1.1;
                    if !live_chain.iter().zip(&copy_chain).all(same)
                        || live_chain[common..]
                            .iter()
                            .any(|(_, _, action)| !matches!(action.as_str(), "BACKUP_MADE" | "VAULT_OPENED" | "VAULT_CLOSED" | "RESTORE_ACCEPTED"))
                    {
                        return Err(other("LiveVaultNewer"));
                    }
                }
                Err(L0Error::WrongKey) => return Err(l0(L0Error::WrongKey)),
                Err(_) => {}
            }
        }
        let name = record
            .destination
            .0
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or(CommandError::ShapeInvalid)?;
        let replaced = destination_exists.then(|| {
            VaultPath(
                parent_of(&record.destination.0).join(format!("{name}.replaced-{}", stamp(utc))),
            )
        });

        let mut session = self
            .sessions
            .remove(session_id)
            .ok_or(CommandError::NoSession)?;
        // The session was removed, so a failure from here closes the copy.
        self.restores.remove(session_id);
        let book_id = session.book_id();
        let written = permissions::record(
            &mut session,
            "RESTORE_ACCEPTED",
            format!("book:{book_id}"),
            &json!({
                "manifest_sha256": record.manifest_sha256,
                "destination": record.destination.0.display().to_string(),
                "replaced": replaced.as_ref().map(|r| r.0.display().to_string()),
            }),
            utc,
        );
        // The restored copy's head replaces the live vault's on this computer.
        if let (Some(dir), Some(keep), true) = (&self.app_data, session.vault(), written.is_ok()) {
            super::anchor::write(dir, self.anchor_keychain.as_deref(), &keep.vault_id, &record.destination.0, session.connection());
        }
        let (ledger, keep) = session.into_parts();
        let connection = ledger.into_sqlite();
        if let Some(keep) = keep {
            let _ = vault_container::close_parts(connection, keep);
        }
        written?;
        let receipt =
            backup::replace_vault(&record.staging, &record.destination, replaced.as_ref())
                .map_err(l0)?;
        Ok(ReplaceReceiptView {
            destination: receipt.destination.0.display().to_string(),
            replaced_path: receipt.replaced_path.map(|p| p.0.display().to_string()),
        })
    }
}

/// The empty argument payload of a command that takes none.
pub fn empty_payload() -> Result<CommandPayload, CommandError> {
    CommandPayload::of(&serde_json::json!({}))
}

/// The migrations of L4 and L2 as units for `l0.vault_container.migrate`.
/// L2 may not depend on L0, so this layer wraps the text its crate exports.
#[must_use]
pub fn migration_units() -> Vec<MigrationUnit> {
    use aurion_l0_platform::vault_container::unit_hash;
    let unit = |layer: &str, number: u32, text: &str| {
        let statements = vec![text.to_owned()];
        MigrationUnit {
            owning_layer: layer.to_owned(),
            number,
            sha256: unit_hash(&statements),
            statements,
        }
    };
    let mut units = vec![unit("l4", 2, include_str!("../../migrations/0002_l4.sql"))];
    units.push(unit("l4", 11, include_str!("../../migrations/0011_l4_s08.sql")));
    units.push(unit("l4", 62, include_str!("../../migrations/0062_l4_exchange.sql")));
    units.extend(
        aurion_l2_subledger::MIGRATIONS
            .iter()
            .map(|(number, _, text)| unit("l2", *number, text)),
    );
    units.extend(
        aurion_l3_jurisdiction::MIGRATIONS
            .iter()
            .map(|(number, _, text)| unit("l3", *number, text)),
    );
    units
}

/// The registered restore records, keyed by session (used by the type that
/// holds them).
pub(crate) type Restores = BTreeMap<String, RestoreRecord>;

/// The accounts of a pack's chart template as the inputs `save_account` takes.
/// A template names code, name and type; flags and control kinds come from
/// later slices.
fn template_accounts(
    data: &aurion_l3_jurisdiction::book_data::PackBookData,
) -> Result<Vec<aurion_l1_ledger::chart::AccountInput>, CommandError> {
    use aurion_l1_ledger::chart::{AccountInput, AccountType};
    data.chart
        .iter()
        .map(|account| {
            let account_type = match account.account_type.as_str() {
                "asset" => AccountType::Asset,
                "liability" => AccountType::Liability,
                "equity" => AccountType::Equity,
                "income" => AccountType::Income,
                "expense" => AccountType::Expense,
                _ => return Err(other("ContentInvalid")),
            };
            // An account the pack's role map names for a tax role carries the Tax control flag.
            let mut flags = std::collections::BTreeSet::new();
            if data.roles.entries.iter().any(|entry| {
                entry.account == account.code && entry.role != "rounding_difference"
            }) {
                flags.insert(aurion_l1_ledger::chart::AccountFlag::ControlTax);
            }
            Ok(AccountInput {
                account_id: None,
                code: account.code.clone(),
                name: account.name.clone(),
                alt_name: None,
                account_type,
                flags,
                analysis_class: None,
                active: true,
            })
        })
        .collect()
}
