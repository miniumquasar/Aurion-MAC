//! The egress commands of S38: `set_air_gap`, `air_gap_state`, `add_destination` and `allow_list`.
//! The switch and the allow-list belong to the installation, not to a vault, and live in files of
//! the application data folder that `l0.egress` reads fail closed (D-69). The handlers write the
//! audit rows `AIR_GAP_CHANGED` and `POLICY_CHANGED`; both commands need a session, so a vault is
//! open when they run.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use aurion_l0_platform::egress::{self, AirGap, DestinationClass, EgressDestination};
use aurion_l1_ledger::audit::{ActorRef, AuditAction, AuditEventDraft, MasterDataReceipt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::{
    Clock, CommandError, CommandHandler, CommandName, CommandOutcome, CommandPayload, CommandSpec,
    Commands, FeatureTag,
};
use crate::permissions::{Role, Session, digest_of};

/// Where the installation's egress settings are, shared by the handlers and the dispatcher. Unset
/// means every read is fail closed (air-gap On, allow-list empty).
#[derive(Debug, Default)]
pub struct EgressDir(Mutex<Option<PathBuf>>);

impl EgressDir {
    /// Sets the folder.
    pub fn set(&self, path: PathBuf) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
    }

    /// The folder, when set.
    #[must_use]
    pub fn get(&self) -> Option<PathBuf> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The air-gap state: On unless a folder is set and reads Off.
    #[must_use]
    pub fn air_gap(&self) -> AirGap {
        self.get()
            .map_or(AirGap::On, |dir| egress::air_gap_state(&dir))
    }
}

/// `set_air_gap`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SetAirGapArgs {
    /// `true` switches the air-gap On, `false` Off.
    pub on: bool,
}

/// `air_gap_state`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AirGapStateArgs {}

/// One feature of the application and whether it needs the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FeatureView {
    /// The feature.
    pub feature: String,
    /// `offline-ok` or `needs-network`.
    pub tag: String,
    /// Whether the feature can be used now.
    pub available: bool,
    /// Why not, when it cannot.
    pub reason: Option<String>,
}

/// The air-gap state and the feature list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AirGapStateView {
    /// `true` while nothing may leave the machine.
    pub on: bool,
    /// The features.
    pub features: Vec<FeatureView>,
}

/// `add_destination`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AddDestinationArgs {
    /// The host name of a `Remote` destination.
    pub host: String,
    /// The port.
    pub port: u16,
    /// The feature the destination is allowed for.
    pub feature: String,
}

/// `allow_list`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct AllowListArgs {}

/// One allow-list entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AllowListEntryView {
    /// The host.
    pub host: String,
    /// The port.
    pub port: u16,
    /// The feature.
    pub feature: String,
}

/// The allow-list of the installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AllowListView {
    /// The entries.
    pub entries: Vec<AllowListEntryView>,
}

fn feature_list(air_gap_on: bool) -> Vec<FeatureView> {
    let blocked = air_gap_on.then(|| "The air-gap is On: nothing leaves this machine.".to_owned());
    vec![
        FeatureView {
            feature: "books, close and review".to_owned(),
            tag: "offline-ok".to_owned(),
            available: true,
            reason: None,
        },
        FeatureView {
            feature: "local model classifier".to_owned(),
            tag: "needs-network".to_owned(),
            available: !air_gap_on,
            reason: blocked,
        },
    ]
}

fn state_view(dir: &EgressDir) -> AirGapStateView {
    let on = dir.air_gap() == AirGap::On;
    AirGapStateView {
        on,
        features: feature_list(on),
    }
}

fn refused(error: egress::EgressError) -> CommandError {
    CommandError::Other(error.code().to_owned())
}

fn dir_of(dir: &EgressDir) -> Result<PathBuf, CommandError> {
    dir.get()
        .ok_or_else(|| CommandError::Other("SettingsUnwritable".to_owned()))
}

fn audit(
    session: &mut Session,
    code: &str,
    object_ref: String,
    payload: &serde_json::Value,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let actor_ref: ActorRef = actor.actor_ref();
    let digest = digest_of(payload);
    ledger.write_unit::<MasterDataReceipt, CommandError>(|unit| {
        let appended = unit.append_audit(
            &AuditEventDraft {
                action: AuditAction::new(code)?,
                object_ref: object_ref.clone(),
                payload_digest: digest.clone(),
                utc,
            },
            &actor_ref,
        )?;
        Ok(MasterDataReceipt {
            object_ref: object_ref.clone(),
            version: 1,
            before_digest: None,
            after_digest: digest.clone(),
            audit_seq: appended.seq,
        })
    })
}

struct Handler {
    dir: Arc<EgressDir>,
    name: CommandName,
}

impl CommandHandler for Handler {
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &CommandPayload,
        clock: &dyn Clock,
    ) -> Result<CommandOutcome, CommandError> {
        let session = session.ok_or(CommandError::NoSession)?;
        match self.name {
            CommandName::AirGapState => {
                let _: AirGapStateArgs = payload.read()?;
                CommandOutcome::of(&state_view(&self.dir))
            }
            CommandName::SetAirGap => {
                let arguments: SetAirGapArgs = payload.read()?;
                let dir = dir_of(&self.dir)?;
                let target = if arguments.on {
                    AirGap::On
                } else {
                    AirGap::Off
                };
                let before = egress::set_air_gap(&dir, target).map_err(refused)?;
                let word = |state: AirGap| if state == AirGap::On { "on" } else { "off" };
                audit(
                    session,
                    "AIR_GAP_CHANGED",
                    "setting:air_gap".to_owned(),
                    &json!({"before": word(before), "after": word(target)}),
                    clock,
                )?;
                CommandOutcome::of(&state_view(&self.dir))
            }
            CommandName::AddDestination => {
                let arguments: AddDestinationArgs = payload.read()?;
                let dir = dir_of(&self.dir)?;
                let destination = EgressDestination::remote(&arguments.host, arguments.port);
                egress::add_destination(&dir, &destination, &arguments.feature).map_err(refused)?;
                audit(
                    session,
                    "POLICY_CHANGED",
                    format!("egress:{}:{}", arguments.host, arguments.port),
                    &json!({"host": arguments.host, "port": arguments.port, "feature": arguments.feature}),
                    clock,
                )?;
                CommandOutcome::of(&allow_view(&self.dir))
            }
            CommandName::AllowList => {
                let _: AllowListArgs = payload.read()?;
                CommandOutcome::of(&allow_view(&self.dir))
            }
            _ => Err(CommandError::UnknownCommand),
        }
    }
}

fn allow_view(dir: &EgressDir) -> AllowListView {
    let entries = dir
        .get()
        .map(|dir| egress::allow_list(&dir).entries)
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.destination.class == DestinationClass::Remote)
        .map(|entry| AllowListEntryView {
            host: entry.destination.host,
            port: entry.destination.port,
            feature: entry.feature,
        })
        .collect();
    AllowListView { entries }
}

/// Registers the four egress commands. The Owner switches the air-gap and adds a destination;
/// every user reads the state and the list.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    let readers: &'static [Role] = &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer];
    let owner: &'static [Role] = &[Role::Owner];
    for (name, roles) in [
        (CommandName::AirGapState, readers),
        (CommandName::AllowList, readers),
        (CommandName::SetAirGap, owner),
        (CommandName::AddDestination, owner),
    ] {
        let spec = CommandSpec {
            name,
            roles,
            feature_tag: FeatureTag::OfflineOk,
            pre_session: false,
        };
        let handler = Handler {
            dir: Arc::clone(&commands.egress_dir),
            name,
        };
        commands.register(spec, Box::new(handler))?;
    }
    Ok(())
}
