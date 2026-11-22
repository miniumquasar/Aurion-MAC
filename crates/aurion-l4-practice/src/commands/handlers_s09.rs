//! The handlers of the S09 commands: load a signed pack, list the packs
//! stored on this computer, pin a set of packs, read the rule version in force
//! on a date and the other things a pack carries. Each calls the L0 or L3
//! function it is named after and does no arithmetic. The role checks are
//! `l4.permissions`: the Owner installs and pins, every user reads.
//!
//! Installed packs live in one folder per computer, set by the composition
//! root (`Commands::set_pack_store`). A vault keeps its own copy of every rule
//! version it pins, so a vault works without the file (D-78).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use aurion_l0_platform::FilePath;
use aurion_l0_platform::updates::{InstallError, install_pack};
use aurion_l3_jurisdiction::rate_tables::{RateError, resolve_rule_versions};
use aurion_l3_jurisdiction::verify::LoadedPack;
use aurion_l3_jurisdiction::{PackError, PinError, compiled_cartridges, pin_pack_set};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use serde_json::Value;

use super::handlers::READERS;
use super::{
    Clock, CommandError, CommandHandler, CommandName, CommandOutcome, CommandPayload, CommandSpec,
    Commands, FeatureTag,
};
use crate::permissions::{Role, Session};

const OWNER: &[Role] = &[Role::Owner];

/// Where installed packs are kept, shared by the handlers and set once.
#[derive(Debug, Default)]
pub struct PackConfig {
    store: Mutex<Option<PathBuf>>,
    /// Test builds: a key set that replaces the compiled one.
    #[cfg(any(test, feature = "test-fixtures"))]
    trusted: Mutex<Option<aurion_l0_platform::crypto::TrustedKeySet>>,
}

impl PackConfig {
    /// `l3.rate_tables.verify_pack` against the compiled key set, or in a test
    /// build against the key set a test supplied.
    fn verify(&self, file: &FilePath) -> Result<LoadedPack, PackError> {
        #[cfg(any(test, feature = "test-fixtures"))]
        if let Some(set) = self
            .trusted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            return aurion_l3_jurisdiction::verify::verify_pack_with_keys(
                file,
                set,
                &compiled_cartridges(),
            );
        }
        aurion_l3_jurisdiction::verify_pack(file, &compiled_cartridges())
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn trust_for_tests(&self, set: aurion_l0_platform::crypto::TrustedKeySet) {
        *self.trusted.lock().unwrap_or_else(PoisonError::into_inner) = Some(set);
    }

    pub(super) fn set(&self, path: PathBuf) {
        *self.store.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
    }

    fn dir(&self) -> Result<PathBuf, CommandError> {
        self.store
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| CommandError::Other("PackStoreNotSet".to_owned()))
    }
}

/// A pack named by its cartridge and version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PackRef {
    pub cartridge_id: String,
    #[ts(type = "number")]
    pub pack_version: u64,
}

/// The arguments of `install_pack`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct InstallPackArgs {
    /// The path of the `.aurpack` file on this computer.
    pub path: String,
}

/// The arguments of `pin_pack_set`: the installed packs the vault pins, as a
/// whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PinPackSetArgs {
    pub packs: Vec<PackRef>,
}

/// The arguments of `drift_report`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct DriftReportArgs {
    #[ts(type = "number")]
    pub previous_pin_set: i64,
    #[ts(type = "number")]
    pub current_pin_set: i64,
}

/// The arguments of `list_packs`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct ListPacksArgs {}

/// The arguments of `rule_in_force`: the rules and one date, read from the
/// current pin set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct RuleInForceArgs {
    pub rule_ids: Vec<String>,
    /// `YYYY-MM-DD`.
    pub date: String,
}

/// The arguments of `list_rule_versions`: every version of one rule in the
/// current pin set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct ListRuleVersionsArgs {
    pub rule_id: String,
}

/// The arguments of `pack_info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PackInfoArgs {
    pub cartridge_id: String,
    #[ts(type = "number")]
    pub pack_version: u64,
}

/// A pack as the screens show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PackView {
    pub cartridge_id: String,
    pub kind: String,
    #[ts(type = "number")]
    pub pack_version: u64,
    #[ts(type = "number")]
    pub module_version: u64,
    pub covers_from: String,
    pub manifest_digest: String,


}

/// What `pin_pack_set` leaves behind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PinReceiptView {
    #[ts(type = "number")]
    pub pin_set_id: i64,
    #[ts(type = "number")]
    pub audit_seq: i64,
}

/// The documents a pin-set change would re-price. Empty until S10.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DriftReportView {
    pub documents: Vec<String>,
}

/// One rule version as the screens show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RuleVersionView {
    pub cartridge_id: String,
    #[ts(type = "number")]
    pub pack_version: u64,
    pub rule_id: String,
    #[ts(type = "number")]
    pub version: u64,
    pub valid_from: String,
    /// The payload as JSON text; empty for a tombstone.
    pub payload: String,
    pub tombstone: bool,
    pub source: String,
}

/// The versions in force on a date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RuleVersionSetView {
    pub date: String,
    #[ts(type = "number")]
    pub pin_set_id: i64,
    pub versions: Vec<RuleVersionView>,
}

/// Every version of one rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RuleVersionListView {
    #[ts(type = "number")]
    pub pin_set_id: i64,
    pub versions: Vec<RuleVersionView>,
}

/// One announced change that is not yet law.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WatchEntryView {
    pub date: String,
    pub description: String,
    pub source: String,
}

/// What a pack declares besides its rates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PackInfoView {
    pub cartridge_id: String,
    #[ts(type = "number")]
    pub pack_version: u64,
    pub obligations: Vec<String>,
    pub configuration_keys: Vec<String>,
    pub watch_list: Vec<WatchEntryView>,
}

fn pack_failure(error: &PackError) -> CommandError {
    CommandError::Vault {
        code: error.code().to_owned(),
        detail: match error {
            PackError::ContentInvalid(why) => why.clone(),
            other => other.code().to_owned(),
        },
    }
}

fn pin_failure(error: PinError) -> CommandError {
    match error {
        PinError::Ledger(error) => CommandError::Ledger(error),
        other => CommandError::Other(other.code().to_owned()),
    }
}

fn rate_failure(error: &RateError) -> CommandError {
    match error {
        RateError::NoRuleInForce { rule_id, date } => CommandError::Vault {
            code: "NoRuleInForce".to_owned(),
            detail: format!("no rule version of {rule_id} is in force on {date}"),
        },
        other => CommandError::Other(other.code().to_owned()),
    }
}

fn file_of(dir: &std::path::Path, cartridge_id: &str, pack_version: u64) -> FilePath {
    FilePath(dir.join(format!("{cartridge_id}-{pack_version}.aurpack")))
}

fn load(
    config: &PackConfig,
    dir: &std::path::Path,
    reference: &PackRef,
) -> Result<LoadedPack, CommandError> {
    config
        .verify(&file_of(dir, &reference.cartridge_id, reference.pack_version))
        .map_err(|error| pack_failure(&error))
}

/// The pin set the vault is on now, if it has one.
fn current_pin_set(session: &Session) -> Result<Option<i64>, CommandError> {
    session
        .connection()
        .sqlite()
        .query_row("SELECT MAX(pin_set_id) FROM l3_pin_set", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .map_err(|error| CommandError::Other(format!("Store: {error}")))
}

fn view_of(pack: &LoadedPack) -> PackView {
    PackView {
        cartridge_id: pack.pack.cartridge_id.clone(),
        kind: pack.pack.kind.as_str().to_owned(),
        pack_version: pack.pack.pack_version,
        module_version: pack.pack.module_version,
        covers_from: pack.pack.covers_from.clone(),
        manifest_digest: pack.pack.manifest_digest.clone(),
    }
}

fn install(
    _session: Option<&mut Session>,
    arguments: InstallPackArgs,
    _clock: &dyn Clock,
    config: &PackConfig,
) -> Result<PackView, CommandError> {
    let dir = config.dir()?;
    let loaded = config
        .verify(&FilePath(PathBuf::from(&arguments.path)))
        .map_err(|error| pack_failure(&error))?;
    install_pack(&loaded.file, &dir).map_err(|error| match error {
        InstallError::PackVersionExists => CommandError::Other("PackVersionExists".to_owned()),
        InstallError::Store(why) => CommandError::Vault {
            code: "PackStoreUnwritable".to_owned(),
            detail: why,
        },
    })?;
    Ok(view_of(&loaded))
}

fn list_packs(
    _session: Option<&mut Session>,
    _arguments: ListPacksArgs,
    _clock: &dyn Clock,
    config: &PackConfig,
) -> Result<Vec<PackView>, CommandError> {
    let dir = config.dir()?;
    let mut views = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(views);
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "aurpack"))
        .collect();
    paths.sort();
    for path in paths {
        // A stored file that no longer verifies is not offered.
        if let Ok(loaded) = config.verify(&FilePath(path)) {
            views.push(view_of(&loaded));
        }
    }
    Ok(views)
}

fn pin_set(
    session: Option<&mut Session>,
    arguments: PinPackSetArgs,
    clock: &dyn Clock,
    config: &PackConfig,
) -> Result<PinReceiptView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let dir = config.dir()?;
    let mut loaded = Vec::new();
    for reference in &arguments.packs {
        loaded.push(load(config, &dir, reference)?);
    }
    let book = session.book_id();
    let (ledger, actor) = session.parts();
    let receipt = pin_pack_set(ledger, book, &loaded, actor, clock.now()).map_err(pin_failure)?;
    Ok(PinReceiptView {
        pin_set_id: receipt.pin_set_id,
        audit_seq: receipt.audit_seq,
    })
}

fn drift(
    _session: Option<&mut Session>,
    arguments: DriftReportArgs,
    _clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<DriftReportView, CommandError> {
    let report = aurion_l3_jurisdiction::drift_report(
        arguments.previous_pin_set,
        arguments.current_pin_set,
    );
    Ok(DriftReportView {
        documents: report.documents,
    })
}

fn rule_in_force(
    session: Option<&mut Session>,
    arguments: RuleInForceArgs,
    _clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<RuleVersionSetView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let pin_set = current_pin_set(session)?
        .ok_or_else(|| CommandError::Other("NoPinSet".to_owned()))?;
    if !aurion_l3_jurisdiction::content::is_date(&arguments.date) {
        return Err(CommandError::ShapeInvalid);
    }
    let ids: Vec<&str> = arguments.rule_ids.iter().map(String::as_str).collect();
    let set = resolve_rule_versions(session.connection().sqlite(), pin_set, &ids, &arguments.date)
        .map_err(|error| rate_failure(&error))?;
    Ok(RuleVersionSetView {
        date: set.date,
        pin_set_id: pin_set,
        versions: set
            .versions
            .into_iter()
            .map(|record| RuleVersionView {
                cartridge_id: record.cartridge_id,
                pack_version: record.pack_version,
                rule_id: record.rule_id,
                version: record.version,
                valid_from: record.valid_from,
                payload: record.payload.to_string(),
                tombstone: false,
                source: record.source,
            })
            .collect(),
    })
}

fn list_rule_versions(
    session: Option<&mut Session>,
    arguments: ListRuleVersionsArgs,
    _clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<RuleVersionListView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let pin_set = current_pin_set(session)?
        .ok_or_else(|| CommandError::Other("NoPinSet".to_owned()))?;
    let connection = session.connection().sqlite();
    let store = |error: rusqlite::Error| CommandError::Other(format!("Store: {error}"));
    let mut statement = connection
        .prepare(
            "SELECT r.cartridge_id, r.pack_version, r.rule_id, r.version, r.valid_from, r.tombstone, r.payload, r.source
               FROM l3_rule_version r
               JOIN l3_pin_set_pack p ON p.cartridge_id = r.cartridge_id AND p.pack_version = r.pack_version
              WHERE p.pin_set_id = ?1 AND r.rule_id = ?2
              ORDER BY r.valid_from, r.version",
        )
        .map_err(store)?;
    let rows = statement
        .query_map(rusqlite::params![pin_set, arguments.rule_id], |row| {
            let tombstone: i64 = row.get(5)?;
            let payload: Option<String> = row.get(6)?;
            Ok(RuleVersionView {
                cartridge_id: row.get(0)?,
                pack_version: u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                rule_id: row.get(2)?,
                version: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                valid_from: row.get(4)?,
                payload: payload.unwrap_or_default(),
                tombstone: tombstone == 1,
                source: row.get(7)?,
            })
        })
        .map_err(store)?;
    let versions = rows.collect::<Result<Vec<_>, _>>().map_err(store)?;
    Ok(RuleVersionListView { pin_set_id: pin_set, versions })
}

fn pack_info(
    _session: Option<&mut Session>,
    arguments: PackInfoArgs,
    _clock: &dyn Clock,
    config: &PackConfig,
) -> Result<PackInfoView, CommandError> {
    let dir = config.dir()?;
    let loaded = load(
        config,
        &dir,
        &PackRef {
            cartridge_id: arguments.cartridge_id,
            pack_version: arguments.pack_version,
        },
    )?;
    let mut watch_list = Vec::new();
    if let Some(file) = loaded
        .pack
        .data
        .iter()
        .find(|file| file.class == aurion_cartridge_api::ContentClass::WatchList)
    {
        let value: Value = serde_json::from_slice(&file.bytes).map_err(|_| CommandError::ShapeInvalid)?;
        for entry in value.get("entries").and_then(Value::as_array).into_iter().flatten() {
            let field = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            watch_list.push(WatchEntryView {
                date: field("date"),
                description: field("description"),
                source: field("source"),
            });
        }
    }
    Ok(PackInfoView {
        cartridge_id: loaded.pack.cartridge_id.clone(),
        pack_version: loaded.pack.pack_version,
        obligations: loaded.pack.obligations.iter().map(|id| id.0.clone()).collect(),
        configuration_keys: loaded
            .pack
            .configuration_schema
            .keys
            .iter()
            .map(|key| key.key.clone())
            .collect(),
        watch_list,
    })
}

/// A handler made of one function over the session, the argument struct, the
/// clock and the pack settings.
struct PackHandler<A, R> {
    run: PackRun<A, R>,
    config: Arc<PackConfig>,
}

impl<A, R> CommandHandler for PackHandler<A, R>
where
    A: for<'de> Deserialize<'de>,
    R: Serialize,
{
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &CommandPayload,
        clock: &dyn Clock,
    ) -> Result<CommandOutcome, CommandError> {
        // A pre-session command gets none; the others fail inside the handler.
        let arguments: A = payload.read()?;
        let result = (self.run)(session, arguments, clock, &self.config)?;
        CommandOutcome::of(&result)
    }
}

/// A pack handler: the session (absent before a vault is open), the arguments,
/// the clock and the pack store.
type PackRun<A, R> = fn(Option<&mut Session>, A, &dyn Clock, &PackConfig) -> Result<R, CommandError>;

fn add_pack<A, R>(
    commands: &mut Commands,
    name: CommandName,
    roles: &'static [Role],
    pre_session: bool,
    run: PackRun<A, R>,
) -> Result<(), CommandError>
where
    A: for<'de> Deserialize<'de> + 'static,
    R: Serialize + 'static,
{
    let config = Arc::clone(&commands.pack_config);
    let spec = CommandSpec {
        name,
        roles,
        feature_tag: FeatureTag::OfflineOk,
        pre_session,
    };
    commands
        .register(spec, Box::new(PackHandler { run, config }))
        .map(|_| ())
}

/// Registers the S09 handlers. Every role set here is also the table of
/// `l4.permissions.roles_of`, which `authorize` applies.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add_pack(commands, CommandName::InstallPack, OWNER, true, install)?;
    add_pack(commands, CommandName::PinPackSet, OWNER, false, pin_set)?;
    add_pack(commands, CommandName::DriftReport, READERS, true, drift)?;
    add_pack(commands, CommandName::ListPacks, READERS, true, list_packs)?;
    add_pack(commands, CommandName::RuleInForce, READERS, false, rule_in_force)?;
    add_pack(commands, CommandName::ListRuleVersions, READERS, false, list_rule_versions)?;
    add_pack(commands, CommandName::PackInfo, READERS, true, pack_info)?;
    Ok(())
}

/// The installed pack of `cartridge_id` with the highest pack version, verified
/// again against the compiled key set (or the test key set in a test build).
pub(super) fn latest_installed(
    config: &PackConfig,
    cartridge_id: &str,
) -> Result<LoadedPack, CommandError> {
    let dir = config.dir()?;
    let prefix = format!("{cartridge_id}-");
    let mut best: Option<u64> = None;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix(&prefix) else {
                continue;
            };
            let Some(number) = rest.strip_suffix(".aurpack") else {
                continue;
            };
            if let Ok(version) = number.parse::<u64>() {
                best = best.max(Some(version));
            }
        }
    }
    let version = best.ok_or_else(|| CommandError::Other("PackNotInstalled".to_owned()))?;
    load(
        config,
        &dir,
        &PackRef {
            cartridge_id: cartridge_id.to_owned(),
            pack_version: version,
        },
    )
}
