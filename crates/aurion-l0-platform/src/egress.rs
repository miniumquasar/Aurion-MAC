//! L0 `egress` (S38): the one gate that anything leaving the machine passes.
//!
//! The air-gap switch is read fail closed: any file that is missing, unreadable or not exactly the
//! text this module writes for Off reads as On (D-69). While it is On every request, `Loopback`
//! and `Remote` alike, fails with `AirGapOn` before any name resolution and before any socket is
//! opened (D-191). While it is Off a `Loopback` request is allowed only to the single port the
//! caller passes in `allowed_loopback_port` and only with feature tag `local_model`; a `Remote`
//! request is allowed only to a destination on the allow-list, for the feature that entry names.
//! The allow-list is per installation, empty by default and checked before name resolution.
//!
//! This module has no mock-free transport in S38 (S39 adds `loopback`): the caller passes a [`Resolver`] and a [`Transport`].
//! S38 uses the mock ones below; the real loopback transport arrives with S39 in files of this
//! module. L0 stores no per-vault setting and writes no audit row: it returns an [`EgressEvent`]
//! that the caller records (D-192).

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The file that holds the air-gap switch, in the installation's settings folder.
pub const AIR_GAP_FILE: &str = "air_gap.json";
/// The file that holds the egress allow-list, in the installation's settings folder.
pub const ALLOW_LIST_FILE: &str = "egress_allow_list.json";
/// The one feature tag a `Loopback` request may carry.
pub const LOCAL_MODEL_TAG: &str = "local_model";

/// The air-gap switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AirGap {
    /// Nothing leaves the machine.
    On,
    /// Requests that pass the gate may leave.
    Off,
}

/// Where a destination is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationClass {
    /// 127.0.0.1 or ::1 only.
    Loopback,
    /// Any other host.
    Remote,
}

/// A place a request goes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressDestination {
    /// Its class.
    pub class: DestinationClass,
    /// The host name or address.
    pub host: String,
    /// The port.
    pub port: u16,
}

impl EgressDestination {
    /// A `Loopback` destination; the host must be 127.0.0.1 or ::1.
    ///
    /// # Errors
    /// `DestinationInvalid` for any other host.
    pub fn loopback(host: &str, port: u16) -> Result<Self, EgressError> {
        if host == "127.0.0.1" || host == "::1" {
            Ok(Self {
                class: DestinationClass::Loopback,
                host: host.to_owned(),
                port,
            })
        } else {
            Err(EgressError::DestinationInvalid)
        }
    }

    /// A `Remote` destination.
    #[must_use]
    pub fn remote(host: &str, port: u16) -> Self {
        Self {
            class: DestinationClass::Remote,
            host: host.to_owned(),
            port,
        }
    }
}

/// One entry of the allow-list: a `Remote` destination and the feature it is allowed for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowListEntry {
    /// The destination.
    pub destination: EgressDestination,
    /// The feature the Owner named.
    pub feature: String,
}

/// The allow-list of an installation: empty by default, `Remote` destinations only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowList {
    /// The entries.
    pub entries: Vec<AllowListEntry>,
}

/// A payload that has passed the redaction filter. Its fields are private; the one construction
/// site is `l5.proposal.redact` (INV-R12). L0 never interprets the text fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactedPayload {
    body: Vec<u8>,
    record_count: usize,
    regime_set: Vec<String>,
    field_classes: Vec<String>,
    recipient: Option<String>,
    basis: Option<String>,
}

impl RedactedPayload {
    /// Builds a payload. Called only by `l5.proposal.redact`; `xtask check-human-actor` fails on
    /// any other call site outside test code.
    #[must_use]
    pub fn new(
        body: Vec<u8>,
        record_count: usize,
        regime_set: Vec<String>,
        field_classes: Vec<String>,
        recipient: Option<String>,
        basis: Option<String>,
    ) -> Self {
        Self {
            body,
            record_count,
            regime_set,
            field_classes,
            recipient,
            basis,
        }
    }

    /// The bytes that would be sent.
    #[must_use]
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// How many records the body holds.
    #[must_use]
    pub fn record_count(&self) -> usize {
        self.record_count
    }

    /// The regime set copied by `redact` (empty in `Local` mode).
    #[must_use]
    pub fn regime_set(&self) -> &[String] {
        &self.regime_set
    }

    /// The field classes the body holds.
    #[must_use]
    pub fn field_classes(&self) -> &[String] {
        &self.field_classes
    }

    /// The recipient named by the precondition record (`Cloud` mode only).
    #[must_use]
    pub fn recipient(&self) -> Option<&str> {
        self.recipient.as_deref()
    }

    /// The transfer basis named by the precondition record (`Cloud` mode only).
    #[must_use]
    pub fn basis(&self) -> Option<&str> {
        self.basis.as_deref()
    }
}

/// What a request carries. Through Horizon 4 the only variant is `Redacted`; a new variant needs
/// a blueprint revision with its own single construction site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressPayload {
    /// A payload built by the redaction filter.
    Redacted(RedactedPayload),
}

/// Called once the first byte of a request is written and before any byte of the answer is read
/// (D-192). An error closes the connection unread.
pub trait SentHook {
    /// Records the sent event.
    ///
    /// # Errors
    /// Any text: the request then fails with `TransportFailed`.
    fn sent(&mut self, event: &EgressEvent) -> Result<(), String>;
}

/// One request through the gate.
pub struct EgressRequest<'a> {
    /// Where it goes.
    pub destination: EgressDestination,
    /// The feature that asks.
    pub feature_tag: String,
    /// What it carries.
    pub payload: EgressPayload,
    /// The Owner-set local-model port, read by the caller from its setting (D-189).
    pub allowed_loopback_port: Option<u16>,
    /// The hook called after the first byte is written.
    pub sent_hook: Option<&'a mut dyn SentHook>,
}

/// Every refusal of the gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EgressError {
    /// The air-gap is On.
    AirGapOn,
    /// A `Remote` destination not on the allow-list, a feature that is not the entry's, or a
    /// `Loopback` port or tag that is not the allowed one.
    DestinationNotAllowed,
    /// A `Loopback` host that is not 127.0.0.1 or ::1, or a `Loopback` entry for the allow-list.
    DestinationInvalid,
    /// The name did not resolve, the connection failed or the hook failed.
    TransportFailed,
    /// A settings file could not be written.
    SettingsUnwritable,
}

impl EgressError {
    /// The error name.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::AirGapOn => "AirGapOn",
            Self::DestinationNotAllowed => "DestinationNotAllowed",
            Self::DestinationInvalid => "DestinationInvalid",
            Self::TransportFailed => "TransportFailed",
            Self::SettingsUnwritable => "SettingsUnwritable",
        }
    }
}

/// Whether the event is a request that was sent or one that was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EgressEventKind {
    /// The first byte was written.
    Sent,
    /// Nothing was sent.
    Refused,
}

/// What the caller records through `l1.audit.append` (D-192).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressEvent {
    /// Sent or refused.
    pub kind: EgressEventKind,
    /// The destination.
    pub destination: EgressDestination,
    /// The feature tag of the request.
    pub feature_tag: String,
    /// Records in the payload.
    pub record_count: usize,
    /// Field classes in the payload.
    pub field_classes: Vec<String>,
    /// Regime set of the payload.
    pub regime_set: Vec<String>,
    /// Recipient of the payload.
    pub recipient: Option<String>,
    /// Basis of the payload.
    pub basis: Option<String>,
    /// The refusing error, when Refused.
    pub error: Option<EgressError>,
}

/// A failed request: the error and the event to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressFailure {
    /// Why.
    pub error: EgressError,
    /// The event: Refused, or Sent when the failure came after the first byte.
    pub event: Box<EgressEvent>,
}

/// A request that went through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressResponse {
    /// The answer bytes.
    pub answer: Vec<u8>,
    /// The Sent event.
    pub event: EgressEvent,
}

/// Turns a host name into an address; called only after every check passed.
pub trait Resolver {
    /// Resolves `host`.
    ///
    /// # Errors
    /// Any text.
    fn resolve(&mut self, host: &str) -> Result<String, String>;
}

/// Writes a request and reads its answer.
pub trait Transport {
    /// Opens a connection to `address:port`, writes `body`, calls `first_byte` once the first byte
    /// is written, and reads the answer only if `first_byte` returned `Ok`.
    ///
    /// # Errors
    /// Any text.
    fn send(
        &mut self,
        address: &str,
        port: u16,
        body: &[u8],
        first_byte: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Vec<u8>, String>;
}

/// A resolver that counts its calls and answers with the host itself.
#[derive(Debug, Default)]
pub struct MockResolver {
    /// How many names were resolved.
    pub calls: usize,
}

impl Resolver for MockResolver {
    fn resolve(&mut self, host: &str) -> Result<String, String> {
        self.calls += 1;
        Ok(host.to_owned())
    }
}

/// A transport that records every body it is given and answers with a fixed answer.
#[derive(Debug, Default)]
pub struct MockTransport {
    /// What each call was given: address, port and body.
    pub captures: Vec<(String, u16, Vec<u8>)>,
    /// The answer returned to every call.
    pub answer: Vec<u8>,
}

impl MockTransport {
    /// How many requests reached the transport.
    #[must_use]
    pub fn calls(&self) -> usize {
        self.captures.len()
    }
}

impl Transport for MockTransport {
    fn send(
        &mut self,
        address: &str,
        port: u16,
        body: &[u8],
        first_byte: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Vec<u8>, String> {
        self.captures
            .push((address.to_owned(), port, body.to_vec()));
        first_byte()?;
        Ok(self.answer.clone())
    }
}

/// The state of the air-gap switch of the installation whose settings are in `dir`. A missing,
/// unreadable or unrecognised file reads as On.
#[must_use]
pub fn air_gap_state(dir: &Path) -> AirGap {
    let Ok(text) = fs::read_to_string(dir.join(AIR_GAP_FILE)) else {
        return AirGap::On;
    };
    match serde_json::from_str::<AirGapFile>(&text) {
        Ok(AirGapFile {
            air_gap: AirGap::Off,
        }) => AirGap::Off,
        _ => AirGap::On,
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AirGapFile {
    air_gap: AirGap,
}

/// Sets the air-gap switch and returns the state before.
///
/// # Errors
/// `SettingsUnwritable` when the file cannot be written.
pub fn set_air_gap(dir: &Path, state: AirGap) -> Result<AirGap, EgressError> {
    let before = air_gap_state(dir);
    let text = serde_json::to_string(&AirGapFile { air_gap: state })
        .map_err(|_| EgressError::SettingsUnwritable)?;
    write_replace(dir, AIR_GAP_FILE, &text)?;
    Ok(before)
}

/// The allow-list of the installation; empty when the file is missing or unreadable.
#[must_use]
pub fn allow_list(dir: &Path) -> AllowList {
    fs::read_to_string(dir.join(ALLOW_LIST_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<AllowList>(&text).ok())
        .map(|list| AllowList {
            entries: list
                .entries
                .into_iter()
                .filter(|entry| entry.destination.class == DestinationClass::Remote)
                .collect(),
        })
        .unwrap_or_default()
}

/// Adds a `Remote` destination for a named feature. An entry for the same host and port is
/// replaced.
///
/// # Errors
/// `DestinationInvalid` for a `Loopback` destination or an empty host or feature;
/// `SettingsUnwritable` when the file cannot be written.
pub fn add_destination(
    dir: &Path,
    destination: &EgressDestination,
    feature: &str,
) -> Result<(), EgressError> {
    let loopback_name = matches!(destination.host.as_str(), "127.0.0.1" | "::1" | "localhost");
    if destination.class != DestinationClass::Remote
        || loopback_name
        || destination.host.trim().is_empty()
        || feature.trim().is_empty()
    {
        return Err(EgressError::DestinationInvalid);
    }
    let mut list = allow_list(dir);
    list.entries.retain(|entry| {
        entry.destination.host != destination.host || entry.destination.port != destination.port
    });
    list.entries.push(AllowListEntry {
        destination: destination.clone(),
        feature: feature.to_owned(),
    });
    let text = serde_json::to_string(&list).map_err(|_| EgressError::SettingsUnwritable)?;
    write_replace(dir, ALLOW_LIST_FILE, &text)
}

fn write_replace(dir: &Path, name: &str, text: &str) -> Result<(), EgressError> {
    fs::create_dir_all(dir).map_err(|_| EgressError::SettingsUnwritable)?;
    let temporary = dir.join(format!("{name}.tmp"));
    fs::write(&temporary, text).map_err(|_| EgressError::SettingsUnwritable)?;
    fs::rename(&temporary, dir.join(name)).map_err(|_| EgressError::SettingsUnwritable)
}

fn event_of(
    kind: EgressEventKind,
    request: &EgressRequest<'_>,
    error: Option<EgressError>,
) -> EgressEvent {
    let EgressPayload::Redacted(payload) = &request.payload;
    EgressEvent {
        kind,
        destination: request.destination.clone(),
        feature_tag: request.feature_tag.clone(),
        record_count: payload.record_count(),
        field_classes: payload.field_classes().to_vec(),
        regime_set: payload.regime_set().to_vec(),
        recipient: payload.recipient().map(str::to_owned),
        basis: payload.basis().map(str::to_owned),
        error,
    }
}

/// `l0.egress.request`: sends a request through the gate.
///
/// Order: the air-gap switch, then the destination rules, then name resolution, then the
/// transport. No automatic retry.
///
/// # Errors
/// An [`EgressFailure`] whose event is Refused for every error but a `TransportFailed` after the
/// first byte, whose event is Sent (D-192).
pub fn request(
    dir: &Path,
    mut request: EgressRequest<'_>,
    resolver: &mut dyn Resolver,
    transport: &mut dyn Transport,
) -> Result<EgressResponse, EgressFailure> {
    let refuse = |request: &EgressRequest<'_>, error: EgressError| EgressFailure {
        error,
        event: Box::new(event_of(EgressEventKind::Refused, request, Some(error))),
    };
    if air_gap_state(dir) == AirGap::On {
        return Err(refuse(&request, EgressError::AirGapOn));
    }
    match request.destination.class {
        DestinationClass::Loopback => {
            if request.destination.host != "127.0.0.1" && request.destination.host != "::1" {
                return Err(refuse(&request, EgressError::DestinationInvalid));
            }
            let port_ok = request.allowed_loopback_port == Some(request.destination.port);
            if !port_ok || request.feature_tag != LOCAL_MODEL_TAG {
                return Err(refuse(&request, EgressError::DestinationNotAllowed));
            }
        }
        DestinationClass::Remote => {
            let listed = allow_list(dir).entries.into_iter().any(|entry| {
                entry.destination == request.destination && entry.feature == request.feature_tag
            });
            if !listed {
                return Err(refuse(&request, EgressError::DestinationNotAllowed));
            }
        }
    }
    let address = if request.destination.class == DestinationClass::Loopback {
        request.destination.host.clone()
    } else {
        match resolver.resolve(&request.destination.host) {
            Ok(address) => address,
            Err(_) => return Err(refuse(&request, EgressError::TransportFailed)),
        }
    };
    let sent = event_of(EgressEventKind::Sent, &request, None);
    let EgressPayload::Redacted(payload) = &request.payload;
    let body = payload.body().to_vec();
    let port = request.destination.port;
    let hook = request.sent_hook.take();
    let mut hook_slot = hook;
    let mut first_byte = || match hook_slot.as_deref_mut() {
        Some(hook) => hook.sent(&sent),
        None => Ok(()),
    };
    let mut written = false;
    let mut first_byte_marked = || {
        written = true;
        first_byte()
    };
    match transport.send(&address, port, &body, &mut first_byte_marked) {
        Ok(answer) => Ok(EgressResponse {
            answer,
            event: event_of(EgressEventKind::Sent, &request, None),
        }),
        Err(_) if written => Err(EgressFailure {
            error: EgressError::TransportFailed,
            event: Box::new(event_of(EgressEventKind::Sent, &request, None)),
        }),
        Err(_) => Err(refuse(&request, EgressError::TransportFailed)),
    }
}

pub mod loopback;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod stub;

#[cfg(test)]
mod tests;
