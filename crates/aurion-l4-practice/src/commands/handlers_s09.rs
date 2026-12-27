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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct DriftReportArgs {
    /// The pin set number as typed; the kernel reads it (the screens parse no numbers).
    pub previous_pin_set: String,
    /// The newer pin set number as typed.
    pub current_pin_set: String,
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

/// The arguments of `statutory_calendar`: one day. The answer is the return periods of the
/// pinned cartridge's calendar that end in that day's calendar year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct StatutoryCalendarArgs {
    /// `YYYY-MM-DD`.
    pub date: String,
}

/// One return period of the pinned cartridge's calendar with the day its return is due.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CalendarPeriodView {
    /// The obligation the period belongs to.
    pub obligation: String,
    /// The period's code: the month it ends in.
    pub code: String,
    /// The first day, `YYYY-MM-DD`.
    pub start: String,
    /// The last day, `YYYY-MM-DD`.
    pub end: String,
    /// The last day for the return; absent when the pinned pack holds no deadline in force
    /// at the period's end.
    pub due_date: Option<String>,
    /// Whether public holidays were applied to `due_date`. When false, a public holiday on
    /// that day moves the deadline to the next working day.
    pub holidays_applied: bool,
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

/// One posted document that would price differently under the newer pin set (S10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DriftDocumentView {
    pub document_id: String,
    /// The rule version ids the document stored.
    pub stored: Vec<String>,
    /// The ids the newer pin set resolves for the same reference dates; `none` for a rule
    /// with no version in force.
    pub now_resolves: Vec<String>,
    /// The module version the document stored, `<cartridge>:<number>`.
    pub stored_module: String,
    #[ts(type = "number")]
    pub latest_module: u64,
}

/// The documents a pin-set change would re-price.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DriftReportView {
    pub documents: Vec<DriftDocumentView>,
}

/// The arguments of `document_tax` and `reproduce_document`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct DocumentTaxArgs {
    /// The posted document, as the id text of its receipt.
    pub document_id: String,
}

/// One tax component as the screens show it (S10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaxComponentView {
    #[ts(type = "number")]
    pub line_index: i64,
    #[ts(type = "number")]
    pub component_id: i64,
    pub role: String,
    pub base: String,
    pub tax: String,
    pub rate: String,
    pub rule_version_ids: Vec<String>,
}

/// The tax reference date of one line, with the override or the mark that applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReferenceDateView {
    #[ts(type = "number")]
    pub line_index: i64,
    pub reference_date: String,
    /// The date the cartridge computed, when a human overrode it.
    pub computed_date: Option<String>,
    /// Why, when a human overrode it.
    pub override_reason: Option<String>,
    /// A credit note line with no original line.
    pub no_original: bool,
}

/// What a posted document stored about its tax.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DocumentTaxView {
    pub document_id: String,
    pub pin_set_id: Option<String>,
    pub module_versions: Vec<String>,
    pub reference_dates: Vec<ReferenceDateView>,
    pub components: Vec<TaxComponentView>,
}

/// What `reproduce_document` recomputed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReproduceView {
    pub document_id: String,
    /// Whether the recomputed components equal the stored ones.
    pub equals_stored: bool,
    pub components: Vec<TaxComponentView>,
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
    /// Each configuration key with its kind, choices and default, for the screen that asks
    /// the cartridge's questions when a vault is created (S33).
    pub configuration: Vec<ConfigKeyView>,
    pub watch_list: Vec<WatchEntryView>,
}

/// One configuration key a pack declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConfigKeyView {
    pub key: String,
    /// `bool` (the values `true` and `false`), `choice` or `text`.
    pub kind: String,
    /// The values of a `choice` key; empty for the other kinds.
    pub choices: Vec<String>,
    /// The value the cartridge reads when none is saved; empty where an answer is asked for.
    pub default: String,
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
pub(super) fn current_pin_set(session: &Session) -> Result<Option<i64>, CommandError> {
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
    // One pin per loaded cartridge (06 section 4.2): a pack named takes the place of the
    // pinned pack of its cartridge, a national pack that of the pinned national one, and the
    // vault's other pinned cartridges stay in the new set (S27).
    let names_national = loaded.iter().any(|pack| pack.pack.kind.as_str() == "national");
    let pinned = aurion_l3_jurisdiction::pin::pinned_packs(session.connection())
        .map_err(|_| CommandError::Other("Store".to_owned()))?;
    // A cartridge the vault pins for the first time passes its creation guard on the answers
    // saved for it: one that asks for an answer is set up when a vault is created (S33).
    for first in loaded.iter().filter(|pack| !pinned.iter().any(|(id, _)| *id == pack.pack.cartridge_id)) {
        // A session with no vault has no settings store, so it holds no answers.
        let saved = match session.vault() {
            Some(_) => super::cartridge_tax::configuration_of(session.connection().sqlite(), &first.pack.cartridge_id)
                .map_err(|_| CommandError::Other("Store".to_owned()))?,
            None => aurion_cartridge_api::ConfigurationValues::default(),
        };
        super::cartridge_tax::creation_guard(&first.pack, &saved)?;
    }
    for (cartridge_id, pack_version) in pinned {
        if arguments.packs.iter().any(|named| named.cartridge_id == cartridge_id) {
            continue;
        }
        let kept = load(config, &dir, &PackRef { cartridge_id, pack_version })?;
        if !(names_national && kept.pack.kind.as_str() == "national") {
            loaded.push(kept);
        }
    }
    let book = session.book_id();
    let (ledger, actor) = session.parts();
    let receipt = pin_pack_set(ledger, book, &loaded, actor, clock.now()).map_err(pin_failure)?;
    // The new pin set may offer cartridge tax codes the vault does not have yet (S10).
    super::cartridge_tax::seed_cartridge_tax_codes(ledger, actor, clock.now())?;
    // And tracking categories or values the book does not have yet (S16).
    super::cartridge_tax::seed_cartridge_tracking(ledger, actor, clock.now())?;
    Ok(PinReceiptView {
        pin_set_id: receipt.pin_set_id,
        audit_seq: receipt.audit_seq,
    })
}

fn drift(
    session: Option<&mut Session>,
    arguments: DriftReportArgs,
    _clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<DriftReportView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let current: i64 = arguments
        .current_pin_set
        .trim()
        .parse()
        .map_err(|_| CommandError::ShapeInvalid)?;
    let entries = aurion_l3_jurisdiction::tax_module::drift_report(session.connection(), current)?;
    Ok(DriftReportView {
        documents: entries
            .into_iter()
            .map(|entry| DriftDocumentView {
                document_id: entry.document_id.to_string(),
                stored: entry.stored,
                now_resolves: entry.now_resolves,
                stored_module: entry.stored_module,
                latest_module: entry.latest_module,
            })
            .collect(),
    })
}

fn document_id_of(text: &str) -> Result<aurion_l1_ledger::posting::DocumentId, CommandError> {
    text.parse().map_err(|_| CommandError::ShapeInvalid)
}

fn component_views(
    components: &[(i64, aurion_l1_ledger::posting::TaxComponent)],
    currency: aurion_money::CurrencyCode,
) -> Vec<TaxComponentView> {
    let text = |minor: i64| {
        aurion_l2_subledger::documents::money_text(aurion_money::Money { minor, currency }).text
    };
    components
        .iter()
        .map(|(line_index, component)| TaxComponentView {
            line_index: *line_index,
            component_id: component.component_id,
            role: format!("{:?}", component.role),
            base: text(component.base_minor),
            tax: text(component.tax_minor),
            rate: component.rate.clone(),
            rule_version_ids: component.rule_version_ids.clone(),
        })
        .collect()
}

fn document_tax(
    session: Option<&mut Session>,
    arguments: DocumentTaxArgs,
    _clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<DocumentTaxView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let document = document_id_of(&arguments.document_id)?;
    let book = aurion_l1_ledger::chart::book(session.connection())?;
    let view = aurion_l1_ledger::posting::list_documents(
        session.connection(),
        &aurion_l1_ledger::posting::DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )?
    .into_iter()
    .find(|candidate| candidate.document_id == document)
    .ok_or(CommandError::Ledger(aurion_l1_ledger::LedgerError::NotFound))?;
    let header = &view.intent.header;
    let records: serde_json::Value = header
        .reference_date_overrides
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    let reference_dates = records
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|record| {
            Some(ReferenceDateView {
                line_index: record["line"].as_i64()?,
                reference_date: record["reference_date"].as_str()?.to_owned(),
                computed_date: record["computed"].as_str().map(str::to_owned),
                override_reason: record["override_reason"].as_str().map(str::to_owned),
                no_original: record["no_original"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    let components: Vec<(i64, aurion_l1_ledger::posting::TaxComponent)> = view
        .intent
        .tax_components
        .iter()
        .map(|entry| (entry.line_index, entry.component.clone()))
        .collect();
    Ok(DocumentTaxView {
        document_id: arguments.document_id,
        pin_set_id: header.pin_set_id.clone(),
        module_versions: header.module_versions.clone(),
        reference_dates,
        components: component_views(&components, book.base_currency),
    })
}

fn reproduce_document(
    session: Option<&mut Session>,
    arguments: DocumentTaxArgs,
    _clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<ReproduceView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let document = document_id_of(&arguments.document_id)?;
    let currency = aurion_l1_ledger::chart::book(session.connection())?.base_currency;
    let reproduced = aurion_l3_jurisdiction::tax_module::reproduce(session.connection(), document)
        .map_err(|error| CommandError::Other(format!("{error:?}")))?;
    Ok(ReproduceView {
        document_id: arguments.document_id,
        equals_stored: reproduced.equals_stored,
        components: component_views(&reproduced.components, currency),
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

/// The `statutory_calendar` command (S18): reads the calendar of the pinned national
/// cartridge through L3 (`calendar::pinned_calendar`) and keeps the periods that end in the
/// year of the day asked for. Nothing is stored; a vault whose cartridge has no calendar for its settings
/// gets an empty list.
fn statutory_calendar(
    session: Option<&mut Session>,
    arguments: StatutoryCalendarArgs,
    _clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<Vec<CalendarPeriodView>, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let pin_set = current_pin_set(session)?
        .ok_or_else(|| CommandError::Other("NoPinSet".to_owned()))?;
    if !aurion_l3_jurisdiction::content::is_date(&arguments.date) {
        return Err(CommandError::ShapeInvalid);
    }
    let sqlite = session.connection().sqlite();
    let periods = aurion_l3_jurisdiction::calendar::pinned_calendar(
        sqlite,
        pin_set,
        |cartridge_id| {
            super::cartridge_tax::configuration_of(sqlite, cartridge_id)
                .map_err(|error| RateError::Store(format!("{error:?}")))
        },
        &arguments.date,
    )
    .map_err(|error| rate_failure(&error))?;
    let year = arguments.date.get(..4).unwrap_or_default();
    Ok(periods
        .into_iter()
        .filter(|entry| entry.period.end.starts_with(year))
        .map(|entry| CalendarPeriodView {
            obligation: entry.obligation,
            code: entry.period.code,
            start: entry.period.start,
            end: entry.period.end,
            holidays_applied: entry.due.as_ref().is_some_and(|due| due.holidays_applied),
            due_date: entry.due.map(|due| due.date),
        })
        .collect())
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
        configuration: loaded
            .pack
            .configuration_schema
            .keys
            .iter()
            .map(|key| {
                let (kind, choices) = match &key.kind {
                    aurion_cartridge_api::ConfigKind::Bool => ("bool", Vec::new()),
                    aurion_cartridge_api::ConfigKind::Choice(choices) => ("choice", choices.clone()),
                    aurion_cartridge_api::ConfigKind::Text => ("text", Vec::new()),
                };
                ConfigKeyView {
                    key: key.key.clone(),
                    kind: kind.to_owned(),
                    choices,
                    default: key.default.clone(),
                }
            })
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

/// The arguments of `get_return_draft` and `prepare_return` (S11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct ReturnArgs {
    /// The statutory period, as id text.
    pub statutory_period_id: String,
}

/// One stored component that sums into a box, for the drill (S11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DrillRefView {
    pub document_id: String,
    #[ts(type = "number")]
    pub line_index: i64,
    #[ts(type = "number")]
    pub component_id: i64,
    pub base: String,
    pub tax: String,
}

/// One box of a return draft (S11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReturnBoxView {
    pub box_id: String,
    pub label: String,
    pub value: String,
    pub direction: Option<String>,
    pub drill: Vec<DrillRefView>,
}

/// A return draft (S11): the boxes shown, the boxes left out and the notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReturnDraftView {
    pub obligation: String,
    pub statutory_period_id: String,
    pub period_code: String,
    pub start: String,
    pub end: String,
    pub layout_valid_from: String,
    pub boxes: Vec<ReturnBoxView>,
    pub omitted: Vec<String>,
    pub notes: Vec<String>,
}

fn return_error(error: aurion_l3_jurisdiction::report_maps::ReturnError) -> CommandError {
    use aurion_l3_jurisdiction::report_maps::ReturnError;
    match error {
        ReturnError::Ledger(error) => CommandError::Ledger(error),
        other => CommandError::Other(other.code().to_owned()),
    }
}

fn return_view(
    draft: aurion_l3_jurisdiction::report_maps::ReturnDraft,
    currency: aurion_money::CurrencyCode,
) -> ReturnDraftView {
    let text = |minor: i64| {
        aurion_l2_subledger::documents::money_text(aurion_money::Money { minor, currency }).text
    };
    ReturnDraftView {
        obligation: draft.obligation,
        statutory_period_id: draft.statutory_period_id,
        period_code: draft.period_code,
        start: draft.start,
        end: draft.end,
        layout_valid_from: draft.layout_valid_from,
        boxes: draft
            .boxes
            .into_iter()
            .map(|entry| ReturnBoxView {
                box_id: entry.box_id,
                label: entry.label,
                // AC22: a box the cartridge presents in whole units drops the minor units.
                value: if entry.whole_units { (entry.value_minor / 10_i64.pow(u32::from(currency.exponent()))).to_string() } else { text(entry.value_minor) },
                direction: entry.direction,
                drill: entry
                    .drill
                    .into_iter()
                    .map(|part| DrillRefView {
                        document_id: part.document_id,
                        line_index: part.line_index,
                        component_id: part.component_id,
                        base: text(part.base_minor),
                        tax: text(part.tax_minor),
                    })
                    .collect(),
            })
            .collect(),
        omitted: draft.omitted,
        notes: draft.notes,
    }
}

fn period_selector(
    text: &str,
) -> Result<aurion_l3_jurisdiction::report_maps::PeriodSelector, CommandError> {
    Ok(aurion_l3_jurisdiction::report_maps::PeriodSelector::Statutory(
        text.parse().map_err(|_| CommandError::ShapeInvalid)?,
    ))
}

/// `l3.report_maps.build_return_draft` through a command: the live draft of a statutory
/// period; it writes nothing.
fn get_return_draft(
    session: Option<&mut Session>,
    arguments: ReturnArgs,
    _clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<ReturnDraftView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let selector = period_selector(&arguments.statutory_period_id)?;
    let determiner = super::cartridge_tax::pinned_for(session)?;
    let currency = aurion_l1_ledger::chart::book(session.connection())?.base_currency;
    let draft = aurion_l3_jurisdiction::report_maps::build_return_draft(
        session.connection(),
        &determiner,
        selector,
    )
    .map_err(return_error)?;
    Ok(return_view(draft, currency))
}

/// `l3.report_maps.prepare_return` through a command: builds the draft and moves the period
/// to Prepared in one unit.
fn prepare_return(
    session: Option<&mut Session>,
    arguments: ReturnArgs,
    clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<ReturnDraftView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    crate::engagement::hold(session, "tax_returns")?;
    crate::registers::hold_risks(session, "tax_returns", clock.today().0)?;
    let selector = period_selector(&arguments.statutory_period_id)?;
    let determiner = super::cartridge_tax::pinned_for(session)?;
    let currency = aurion_l1_ledger::chart::book(session.connection())?.base_currency;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let draft = aurion_l3_jurisdiction::report_maps::prepare_return(
        ledger,
        &determiner,
        selector,
        actor,
        utc,
    )
    .map_err(return_error)?;
    Ok(return_view(draft, currency))
}

/// The vault setting that holds the VAT registration number a handoff file names (AC24).
pub const VAT_REGISTRATION_KEY: &str = "vat_registration";

/// The arguments of `write_vat_handoff` (AC24).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct WriteVatHandoffArgs {
    /// The statutory period, as id text.
    pub statutory_period_id: String,
    /// A path that does not exist yet.
    pub save_to: String,
}

/// The arguments of `check_vat_handoff` (AC24).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct CheckVatHandoffArgs {
    /// The statutory period, as id text.
    pub statutory_period_id: String,
    /// The file the filing product gave back.
    pub read_from: String,
}

/// One row of a handoff's history (AC24).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct VatHandoffEventView {
    /// generated, received, reconciled or refused.
    pub state: String,
    #[ts(type = "number")]
    pub attempt: i64,
    #[ts(type = "number")]
    pub source_version: i64,
    pub file_digest: String,
    pub differences: Vec<String>,
    pub utc: String,
}

/// What a handoff command did, and the handoff's whole history (AC24). `state` is never
/// "filed": AURION files nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct VatHandoffView {
    /// generated, received, reconciled or refused.
    pub state: String,
    /// The differences a check found; empty after a write.
    pub differences: Vec<String>,
    /// The file written or read.
    pub path: String,
    pub history: Vec<VatHandoffEventView>,
}

fn handoff_view(
    session: &Session,
    period_id: aurion_l1_ledger::period::StatutoryPeriodId,
    (state, differences, path): (String, Vec<String>, String),
) -> Result<VatHandoffView, CommandError> {
    let history = aurion_l3_jurisdiction::handoff::history(session.connection(), period_id)
        .map_err(return_error)?
        .into_iter()
        .map(|event| VatHandoffEventView {
            state: event.state,
            attempt: event.attempt,
            source_version: event.source_version,
            file_digest: event.file_digest,
            differences: event.detail.lines().map(str::to_owned).filter(|line| !line.is_empty()).collect(),
            utc: event.utc,
        })
        .collect();
    Ok(VatHandoffView { state, differences, path, history })
}

fn registration(session: &Session) -> Result<String, CommandError> {
    crate::permissions::vault_setting(session, VAT_REGISTRATION_KEY)?
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| CommandError::Other("RegistrationMissing".to_owned()))
}

/// `l3.handoff` through a command: writes the handoff file of the period's newest prepared
/// return to a path that does not exist yet, then records it as generated. A second file of
/// the same return is the next attempt of the same handoff.
fn write_vat_handoff(
    session: Option<&mut Session>,
    arguments: WriteVatHandoffArgs,
    clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<VatHandoffView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let period_id = arguments.statutory_period_id.parse().map_err(|_| CommandError::ShapeInvalid)?;
    let registration = registration(session)?;
    let file = aurion_l3_jurisdiction::handoff::handoff_file(session.connection(), period_id, &registration)
        .map_err(return_error)?;
    let text = serde_json::to_string_pretty(&file).map_err(|_| CommandError::ShapeInvalid)?;
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&arguments.save_to)
        .and_then(|mut target| std::io::Write::write_all(&mut target, text.as_bytes()));
    if written.is_err() {
        return Err(CommandError::Other("HandoffFileUnwritable".to_owned()));
    }
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    aurion_l3_jurisdiction::handoff::record_generated(ledger, &file, &text, period_id, actor, utc)
        .map_err(return_error)?;
    handoff_view(session, period_id, ("generated".to_owned(), Vec::new(), arguments.save_to))
}

/// `l3.handoff.check_returned` through a command: reads the file a filing product gave back
/// and records whether it is refused, received or reconciled.
fn check_vat_handoff(
    session: Option<&mut Session>,
    arguments: CheckVatHandoffArgs,
    clock: &dyn Clock,
    _config: &PackConfig,
) -> Result<VatHandoffView, CommandError> {
    let session = session.ok_or(CommandError::NoSession)?;
    let period_id = arguments.statutory_period_id.parse().map_err(|_| CommandError::ShapeInvalid)?;
    let registration = registration(session)?;
    let text = std::fs::read_to_string(&arguments.read_from)
        .map_err(|_| CommandError::Other("FileUnreadable".to_owned()))?;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let check = aurion_l3_jurisdiction::handoff::check_returned(ledger, period_id, &registration, &text, actor, utc)
        .map_err(return_error)?;
    handoff_view(session, period_id, (check.state, check.differences, arguments.read_from))
}

/// Registers the S09 handlers. Every role set here is also the table of
/// `l4.permissions.roles_of`, which `authorize` applies.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add_pack(commands, CommandName::InstallPack, OWNER, true, install)?;
    add_pack(commands, CommandName::PinPackSet, OWNER, false, pin_set)?;
    add_pack(commands, CommandName::DriftReport, OWNER, false, drift)?;
    add_pack(commands, CommandName::DocumentTax, READERS, false, document_tax)?;
    add_pack(commands, CommandName::ReproduceDocument, READERS, false, reproduce_document)?;
    add_pack(commands, CommandName::GetReturnDraft, READERS, false, get_return_draft)?;
    add_pack(commands, CommandName::PrepareReturn, OWNER, false, prepare_return)?;
    add_pack(commands, CommandName::WriteVatHandoff, OWNER, false, write_vat_handoff)?;
    add_pack(commands, CommandName::CheckVatHandoff, OWNER, false, check_vat_handoff)?;
    add_pack(commands, CommandName::ListPacks, READERS, true, list_packs)?;
    add_pack(commands, CommandName::RuleInForce, READERS, false, rule_in_force)?;
    add_pack(commands, CommandName::ListRuleVersions, READERS, false, list_rule_versions)?;
    add_pack(commands, CommandName::StatutoryCalendar, READERS, false, statutory_calendar)?;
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
