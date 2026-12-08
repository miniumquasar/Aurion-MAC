//! The checks of S38: INV-R07, INV-R08 and INV-R13 and the scenarios of `s38-air-gap` and
//! `s38-redaction`. Every command goes through `l4.commands.dispatch`; the gate itself
//! (`l0.egress.request`) is called with a counting mock resolver and a mock transport that records
//! the bytes it is given, and each event it returns is recorded through `l1.audit.append` by the
//! caller, as D-192 says. INV-R12 is the `xtask` check `check-redacted-payload`. The golden files
//! are worked by hand (never from the program's output).

use std::path::PathBuf;

use aurion_l0_platform::egress::{
    self, AirGap, EgressDestination, EgressPayload, EgressRequest, MockResolver, MockTransport,
};
use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::chart::{AccountInput, AccountType, save_account};
use aurion_l2_subledger::documents::{ContactInput, ContactState, list_contacts, save_contact};
use aurion_l2_subledger::ids::ContactId;
use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
use aurion_l4_practice::commands::{
    AddDestinationArgs, AirGapStateArgs, AirGapStateView, AllowListArgs, AllowListView,
    CommandName, SetAirGapArgs,
};
use aurion_l4_practice::permissions::{EgressPrecondition, UsConsent, VaultSettingChange};
use aurion_l5_review::proposal::{
    ClassificationRequest, ClassifyRecord, RedactError, RedactionMode, egress_digest,
    record_egress, redact,
};
use serde_json::{Value, json};

use crate::harness::{Binding, Slice};
use crate::s36_checks::{World, audit_count, world};

/// The bindings of the rows first due at S38.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-R07",
        check: inv_r07,
    },
    Binding {
        id: "INV-R08",
        check: inv_r08,
    },
    Binding {
        id: "INV-R13",
        check: inv_r13,
    },
];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

const NAME: &str = "Northgate Supplies Ltd";
const SEEDS: [&str; 7] = [
    "XX00TEST0000000001",
    "pay@northgate.example",
    "+441234567890",
    "4929123456789012",
    "TAXID-TEST-1",
    "GB29NWBK60161331926819",
    "a@b.example",
];
const TODAY: &str = "2030-03-10";

/// A vault, the installation's settings folder and the mock resolver and transport.
pub(crate) struct Gate {
    pub(crate) w: World,
    pub(crate) dir: PathBuf,
    pub(crate) resolver: MockResolver,
    pub(crate) transport: MockTransport,
    seconds: u32,
    pub(crate) contact: ContactId,
}

pub(crate) fn gate() -> Result<Gate, String> {
    let mut w = world()?;
    let dir = w.lab.fresh.app_data_dir().to_path_buf();
    let at = "2030-03-06T12:00:00Z"
        .parse()
        .map_err(|error| format!("a time: {error}"))?;
    let session = w.lab.fresh.session()?;
    let (ledger, actor) = session.parts();
    save_contact(
        ledger,
        &ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: NAME.to_owned(),
            state: ContactState::Active,
        },
        actor,
        at,
    )
    .map_err(|error| format!("saves the contact: {error}"))?;
    let contact = list_contacts(ledger)
        .map_err(|error| format!("lists: {error}"))?
        .last()
        .ok_or("no contact")?
        .contact_id;
    save_account(
        ledger,
        &AccountInput {
            account_id: None,
            code: "9900".to_owned(),
            name: "Bank XX00TEST0000000001".to_owned(),
            alt_name: None,
            account_type: AccountType::Asset,
            flags: Default::default(),
            analysis_class: None,
            active: true,
        },
        actor,
        at,
    )
    .map_err(|error| format!("saves the account: {}", error.code()))?;
    Ok(Gate {
        w,
        dir,
        resolver: MockResolver::default(),
        transport: MockTransport::default(),
        seconds: 0,
        contact,
    })
}

impl Gate {
    /// The next instant, which the command clock is moved to as well.
    pub(crate) fn tick(&mut self) -> Result<UtcTimestamp, String> {
        self.seconds += 1;
        let text = format!(
            "2030-03-06T13:{:02}:{:02}Z",
            self.seconds / 60,
            self.seconds % 60
        );
        self.w.lab.at(&text)?;
        text.parse().map_err(|error| format!("{text}: {error}"))
    }

    pub(crate) fn setting(&mut self, change: VaultSettingChange) -> Result<(), String> {
        self.tick()?;
        let _: Value = self.w.lab.send(
            CommandName::SaveVaultSetting,
            &SaveVaultSettingArgs { change },
        )?;
        Ok(())
    }

    pub(crate) fn uk_cloud(&mut self) -> Result<(), String> {
        self.setting(VaultSettingChange::RegimeSet {
            regimes: vec!["UK".to_owned()],
        })?;
        self.setting(VaultSettingChange::EgressPrecondition {
            record: EgressPrecondition {
                processor_contract: "DPA-TEST-1".to_owned(),
                recipient: "mock-a.test".to_owned(),
                transfer_basis: [("UK".to_owned(), "IDTA".to_owned())].into(),
                consent: None,
            },
        })
    }

    pub(crate) fn local_model(&mut self, enabled: bool, port: Option<u16>) -> Result<(), String> {
        self.setting(VaultSettingChange::LaterFeature {
            feature: "local_model".to_owned(),
            enabled,
            port,
        })
    }

    pub(crate) fn record(&self, narrative: &str) -> ClassifyRecord {
        ClassifyRecord {
            source_ref: "1".to_owned(),
            account_code: Some("5000".to_owned()),
            tax_code_id: Some(self.w.t0.to_string()),
            document_type: "BankSpend".to_owned(),
            amount_minor: 45_000,
            currency: "GBP".to_owned(),
            date: "2030-03-04".to_owned(),
            contact_id: Some(self.contact.to_string()),
            narrative: narrative.to_owned(),
            other_fields: Default::default(),
        }
    }

    pub(crate) fn request_of(&self, narrative: &str) -> ClassificationRequest {
        ClassificationRequest {
            classify: vec!["1".to_owned()],
            records: vec![self.record(narrative)],
        }
    }

    pub(crate) fn payload(
        &mut self,
        request: &ClassificationRequest,
        mode: RedactionMode,
    ) -> Result<aurion_l0_platform::egress::RedactedPayload, RedactError> {
        let session = self.w.lab.fresh.session().map_err(RedactError::Storage)?;
        redact(session, request, mode, TODAY)
    }

    pub(crate) fn standard_payload(
        &mut self,
        mode: RedactionMode,
    ) -> Result<aurion_l0_platform::egress::RedactedPayload, String> {
        let request = self.request_of("Northgate Supplies Ltd inv 77");
        self.payload(&request, mode)
            .map_err(|error| format!("redact: {}", error.code()))
    }

    /// Sends a request through the gate and records its event; returns "sent" or the error name.
    pub(crate) fn send(
        &mut self,
        destination: EgressDestination,
        tag: &str,
        allowed_port: Option<u16>,
        mode: RedactionMode,
    ) -> Result<String, String> {
        let payload = self.standard_payload(mode)?;
        let outcome = egress::request(
            &self.dir,
            EgressRequest {
                destination,
                feature_tag: tag.to_owned(),
                payload: EgressPayload::Redacted(payload),
                allowed_loopback_port: allowed_port,
                sent_hook: None,
            },
            &mut self.resolver,
            &mut self.transport,
        );
        let (word, event) = match outcome {
            Ok(response) => ("sent".to_owned(), response.event),
            Err(failure) => (failure.error.code().to_owned(), *failure.event),
        };
        let utc = self.tick()?;
        let session = self.w.lab.fresh.session()?;
        record_egress(session, &event, utc).map_err(|error| error.code())?;
        Ok(word)
    }

    pub(crate) fn counts(&self) -> (usize, usize) {
        (self.resolver.calls, self.transport.calls())
    }

    pub(crate) fn rows(&self, code: &str) -> Result<i64, String> {
        audit_count(&self.w, code)
    }

    /// The digest of the newest audit row of `code`.
    pub(crate) fn digest_of_last(&self, code: &str) -> Result<String, String> {
        self.w
            .lab
            .fresh
            .raw()?
            .query_row(
                "SELECT payload_digest FROM l1_audit_event WHERE action = ?1 ORDER BY seq DESC LIMIT 1",
                [code],
                |row| row.get(0),
            )
            .map_err(|error| format!("the newest {code} row: {error}"))
    }

    pub(crate) fn air_gap_on(&mut self) -> Result<bool, String> {
        self.tick()?;
        let view: AirGapStateView = self
            .w
            .lab
            .send(CommandName::AirGapState, &AirGapStateArgs {})?;
        Ok(view.on)
    }

    pub(crate) fn set_air_gap(&mut self, on: bool) -> Result<String, String> {
        self.tick()?;
        Ok(self
            .w
            .lab
            .outcome(CommandName::SetAirGap, &SetAirGapArgs { on }))
    }

    pub(crate) fn add_destination(&mut self, host: &str, port: u16, feature: &str) -> Result<String, String> {
        self.tick()?;
        Ok(self.w.lab.outcome(
            CommandName::AddDestination,
            &AddDestinationArgs {
                host: host.to_owned(),
                port,
                feature: feature.to_owned(),
            },
        ))
    }

    pub(crate) fn allow_list(&mut self) -> Result<usize, String> {
        self.tick()?;
        let view: AllowListView = self.w.lab.send(CommandName::AllowList, &AllowListArgs {})?;
        Ok(view.entries.len())
    }
}

pub(crate) fn loopback(port: u16) -> Result<EgressDestination, String> {
    EgressDestination::loopback("127.0.0.1", port).map_err(|error| error.code().to_owned())
}

pub(crate) fn mock(host: &str) -> EgressDestination {
    EgressDestination::remote(host, 443)
}

/// The `s38-air-gap` scenario.
pub fn air_gap() -> Result<Value, String> {
    let mut g = gate()?;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s38-air-gap"));
    out.insert("note".to_owned(), json!("The air-gap gate: On by default and fail closed, Owner-only switch, loopback only to the Owner-set port with the tag local_model, Remote only to a listed destination for its own feature, every outcome recorded as an audit row."));
    let put = |out: &mut serde_json::Map<String, Value>, key: &str, value: Value| {
        out.insert(key.to_owned(), value);
    };

    // A fresh installation reads On, and the local model is shown disabled with its reason.
    let view: AirGapStateView = {
        g.tick()?;
        g.w.lab
            .send(CommandName::AirGapState, &AirGapStateArgs {})?
    };
    put(&mut out, "fresh_install_air_gap_on", json!(view.on));
    let model = view
        .features
        .iter()
        .find(|feature| feature.tag == "needs-network")
        .ok_or("no needs-network feature")?;
    put(
        &mut out,
        "needs_network_feature_disabled_with_reason",
        json!(!model.available && model.reason.is_some()),
    );
    put(
        &mut out,
        "offline_ok_features_available",
        json!(
            view.features
                .iter()
                .filter(|feature| feature.tag == "offline-ok")
                .all(|feature| feature.available)
        ),
    );

    // A Remote request while On: AirGapOn before resolution, nothing sent, EGRESS_REFUSED.
    let outcome = g.send(
        mock("mock-a.test"),
        "cloud_model",
        None,
        RedactionMode::Local,
    )?;
    put(
        &mut out,
        "remote_while_on",
        json!({"outcome": outcome, "resolver": g.counts().0, "transport": g.counts().1,
               "egress_refused_rows": g.rows("EGRESS_REFUSED")?}),
    );

    // An unreadable setting behaves as On: the file says Off, then is corrupted.
    egress::set_air_gap(&g.dir, AirGap::Off).map_err(|error| error.code().to_owned())?;
    std::fs::write(g.dir.join(egress::AIR_GAP_FILE), "{ not json")
        .map_err(|error| format!("corrupts the setting: {error}"))?;
    let corrupt = g.send(
        mock("mock-a.test"),
        "cloud_model",
        None,
        RedactionMode::Local,
    )?;
    put(
        &mut out,
        "corrupt_setting_reads_on",
        json!({"outcome": corrupt, "app_shows_on": g.air_gap_on()?, "transport": g.counts().1}),
    );

    // The Owner turns the local model on for the vault at port 50051.
    g.local_model(true, Some(50_051))?;
    let loop_on = g.send(
        loopback(50_051)?,
        "local_model",
        Some(50_051),
        RedactionMode::Local,
    )?;
    put(
        &mut out,
        "loopback_while_on",
        json!({"outcome": loop_on, "transport": g.counts().1}),
    );

    // Switching off without the Owner role is refused.
    g.w.lab.add_users()?;
    g.w.lab.switch("P")?;
    let preparer = g.set_air_gap(false)?;
    g.w.lab.switch("O")?;
    put(
        &mut out,
        "preparer_switch_off",
        json!({"outcome": preparer, "air_gap_still_on": g.air_gap_on()?}),
    );

    // The Owner switches it off: one AIR_GAP_CHANGED row.
    let before = g.rows("AIR_GAP_CHANGED")?;
    let owner = g.set_air_gap(false)?;
    put(
        &mut out,
        "owner_switch_off",
        json!({"outcome": owner, "air_gap_on": g.air_gap_on()?,
               "air_gap_changed_rows": g.rows("AIR_GAP_CHANGED")? - before}),
    );

    // With the air-gap Off the same loopback request reaches the mock transport.
    let sent_before = g.rows("EGRESS_SENT")?;
    let sent = g.send(
        loopback(50_051)?,
        "local_model",
        Some(50_051),
        RedactionMode::Local,
    )?;
    let digest = g.digest_of_last("EGRESS_SENT")?;
    let payload = g.standard_payload(RedactionMode::Local)?;
    let expected = egress_digest(&json!({
        "destination_class": "loopback", "host": "127.0.0.1", "port": 50_051,
        "feature": "local_model", "record_count": 1, "field_classes": payload.field_classes(),
    }));
    put(
        &mut out,
        "loopback_off_allowed_port",
        json!({"outcome": sent, "transport": g.counts().1,
               "egress_sent_rows": g.rows("EGRESS_SENT")? - sent_before,
               "row_holds_class_port_records_and_field_classes": digest == expected}),
    );

    // Another port, another tag and no allowed port are each DestinationNotAllowed.
    let transport_before = g.counts().1;
    let refused_before = g.rows("EGRESS_REFUSED")?;
    let other_port = g.send(
        loopback(50_052)?,
        "local_model",
        Some(50_051),
        RedactionMode::Local,
    )?;
    let other_tag = g.send(
        loopback(50_051)?,
        "cloud_model",
        Some(50_051),
        RedactionMode::Local,
    )?;
    let no_port = g.send(loopback(50_051)?, "local_model", None, RedactionMode::Local)?;
    put(
        &mut out,
        "loopback_other_port_tag_or_no_port",
        json!({"outcomes": [other_port, other_tag, no_port],
               "transport_unchanged": g.counts().1 == transport_before,
               "egress_refused_rows": g.rows("EGRESS_REFUSED")? - refused_before}),
    );

    // An empty allow-list refuses every Remote destination.
    g.uk_cloud()?;
    let empty = g.send(
        mock("mock-a.test"),
        "cloud_model",
        None,
        RedactionMode::Cloud,
    )?;
    put(
        &mut out,
        "empty_allow_list",
        json!({"outcome": empty, "resolver": g.counts().0, "transport_unchanged": g.counts().1 == transport_before}),
    );

    // The Owner adds mock-a.test for cloud_model; a preparer cannot; a loopback host is invalid.
    let policy_before = g.rows("POLICY_CHANGED")?;
    let added = g.add_destination("mock-a.test", 443, "cloud_model")?;
    let loopback_entry = g.add_destination("127.0.0.1", 443, "local_model")?;
    g.w.lab.switch("P")?;
    let by_preparer = g.add_destination("mock-b.test", 443, "cloud_model")?;
    g.w.lab.switch("O")?;
    put(
        &mut out,
        "add_destination",
        json!({"owner": added, "loopback_host": loopback_entry, "preparer": by_preparer,
               "allow_list_entries": g.allow_list()?,
               "policy_changed_rows": g.rows("POLICY_CHANGED")? - policy_before}),
    );

    // A feature other than the entry's, and an unlisted destination, are refused before resolution.
    let resolver_before = g.counts().0;
    let other_feature = g.send(
        mock("mock-a.test"),
        "other_feature",
        None,
        RedactionMode::Cloud,
    )?;
    let unlisted = g.send(
        mock("mock-b.test"),
        "cloud_model",
        None,
        RedactionMode::Cloud,
    )?;
    put(
        &mut out,
        "other_feature_and_unlisted",
        json!({"outcomes": [other_feature, unlisted],
               "resolver_unchanged": g.counts().0 == resolver_before,
               "transport_unchanged": g.counts().1 == transport_before}),
    );

    // The listed destination for its own feature is sent, with regime set, classes, recipient, basis.
    let remote = g.send(
        mock("mock-a.test"),
        "cloud_model",
        None,
        RedactionMode::Cloud,
    )?;
    let digest = g.digest_of_last("EGRESS_SENT")?;
    let cloud = g.standard_payload(RedactionMode::Cloud)?;
    let expected = egress_digest(&json!({
        "destination_class": "remote", "host": "mock-a.test", "port": 443,
        "feature": "cloud_model", "record_count": 1, "field_classes": cloud.field_classes(),
        "regime_set": ["UK"], "recipient": "mock-a.test", "basis": "UK=IDTA",
    }));
    put(
        &mut out,
        "listed_destination_sent",
        json!({"outcome": remote, "resolver_total": g.counts().0, "transport_total": g.counts().1,
               "row_holds_regime_classes_recipient_basis": digest == expected}),
    );

    // Back On: the loopback request is refused with AirGapOn; the transport receives nothing.
    let on_again = g.set_air_gap(true)?;
    let transport_now = g.counts().1;
    let blocked = g.send(
        loopback(50_051)?,
        "local_model",
        Some(50_051),
        RedactionMode::Local,
    )?;
    let blocked_remote = g.send(
        mock("mock-a.test"),
        "cloud_model",
        None,
        RedactionMode::Cloud,
    )?;
    put(
        &mut out,
        "air_gap_on_again",
        json!({"switch": on_again, "outcomes": [blocked, blocked_remote],
               "transport_unchanged": g.counts().1 == transport_now}),
    );
    put(
        &mut out,
        "audit_rows",
        json!({"air_gap_changed": g.rows("AIR_GAP_CHANGED")?,
               "egress_sent": g.rows("EGRESS_SENT")?,
               "egress_refused": g.rows("EGRESS_REFUSED")?}),
    );
    Ok(Value::Object(out))
}

/// The text of a payload.
fn text_of(payload: &aurion_l0_platform::egress::RedactedPayload) -> String {
    String::from_utf8_lossy(payload.body()).into_owned()
}

fn keys_of(payload: &aurion_l0_platform::egress::RedactedPayload) -> Result<Vec<String>, String> {
    let value: Value =
        serde_json::from_slice(payload.body()).map_err(|error| format!("{error}"))?;
    let record = value["records"][0]
        .as_object()
        .ok_or("no record in the payload")?;
    Ok(record.keys().cloned().collect())
}

fn code_of<T>(result: Result<T, RedactError>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(error) => error.code(),
    }
}

/// The `s38-redaction` scenario.
pub fn redaction() -> Result<Value, String> {
    let mut g = gate()?;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s38-redaction"));
    out.insert("note".to_owned(), json!("The redaction filter: Cloud mode needs the regime set and the precondition record and carries no free text; Local mode masks the free text; forbidden values reach no payload."));

    // Cloud mode: empty regime set, then a missing basis, then a complete record.
    let request = g.request_of("Northgate Supplies Ltd inv 77");
    out.insert(
        "cloud_empty_regime_set".to_owned(),
        json!(code_of(g.payload(&request, RedactionMode::Cloud))),
    );
    g.setting(VaultSettingChange::RegimeSet {
        regimes: vec!["UK".to_owned()],
    })?;
    g.setting(VaultSettingChange::EgressPrecondition {
        record: EgressPrecondition {
            processor_contract: "DPA-TEST-1".to_owned(),
            recipient: "mock-a.test".to_owned(),
            transfer_basis: Default::default(),
            consent: None,
        },
    })?;
    out.insert(
        "cloud_missing_basis".to_owned(),
        json!(code_of(g.payload(&request, RedactionMode::Cloud))),
    );
    g.uk_cloud()?;
    let cloud = g
        .payload(&request, RedactionMode::Cloud)
        .map_err(|e| e.code())?;
    let body = text_of(&cloud);
    out.insert(
        "cloud_payload".to_owned(),
        json!({
            "record_keys": keys_of(&cloud)?,
            "records": cloud.record_count(),
            "no_free_text": !body.contains("narrative") && !body.contains("account_name")
                && !body.contains("tax_code_label") && !body.contains("Bank XX") && !body.contains("Bank #"),
            "no_contact_name": !body.contains("Northgate"),
            "month_only": body.contains("\"2030-03\"") && !body.contains("2030-03-04"),
        }),
    );

    // A second record that is not being classified.
    let mut two = g.request_of("x");
    let mut extra = g.record("y");
    extra.source_ref = "2".to_owned();
    two.records.push(extra);
    out.insert(
        "extra_record".to_owned(),
        json!({"outcome": code_of(g.payload(&two, RedactionMode::Cloud)), "transport": g.counts().1}),
    );

    // The capture holds only the record classified and no token-map entry.
    egress::set_air_gap(&g.dir, AirGap::Off).map_err(|e| e.code().to_owned())?;
    egress::add_destination(&g.dir, &mock("mock-a.test"), "cloud_model")
        .map_err(|e| e.code().to_owned())?;
    let sent = g.send(
        mock("mock-a.test"),
        "cloud_model",
        None,
        RedactionMode::Cloud,
    )?;
    let captured = g
        .transport
        .captures
        .last()
        .map(|(_, _, body)| String::from_utf8_lossy(body).into_owned())
        .unwrap_or_default();
    let originals: Vec<String> = {
        let raw = g.w.lab.fresh.raw()?;
        let mut statement = raw
            .prepare("SELECT original FROM l5_token_map")
            .map_err(|e| format!("{e}"))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| format!("{e}"))?;
        rows.collect::<Result<_, _>>().map_err(|e| format!("{e}"))?
    };
    let captured_value: Value = serde_json::from_str(&captured).map_err(|e| format!("{e}"))?;
    out.insert(
        "capture".to_owned(),
        json!({"outcome": sent,
               "records": captured_value["records"].as_array().map_or(0, Vec::len),
               "holds_no_original_of_the_token_map": originals.iter().all(|name| !captured.contains(name.as_str())),
               "token_map_rows": originals.len()}),
    );

    // Local mode: no regime set and no precondition needed; the free text is masked.
    g.setting(VaultSettingChange::RegimeSet { regimes: vec![] })?;
    let local = g
        .payload(&request, RedactionMode::Local)
        .map_err(|e| e.code())?;
    let value: Value = serde_json::from_slice(local.body()).map_err(|e| format!("{e}"))?;
    let token = value["records"][0]["counterparty_token"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let mut local_keys = keys_of(&local)?;
    let mut cloud_keys = keys_of(&cloud)?;
    local_keys
        .retain(|key| !["narrative", "account_name", "tax_code_label"].contains(&key.as_str()));
    cloud_keys.sort();
    local_keys.sort();
    out.insert(
        "local_payload".to_owned(),
        json!({
            "needs_no_regime_set": true,
            "same_field_classes_plus_free_text": local_keys == cloud_keys,
            "narrative_reads": value["records"][0]["narrative"] == json!(format!("{token} inv #")),
            "account_name_is_masked_text": value["records"][0]["account_name"].is_string(),
            "no_contact_name": !text_of(&local).contains("Northgate"),
        }),
    );
    out.insert(
        "cloud_after_the_set_is_emptied".to_owned(),
        json!(code_of(g.payload(&request, RedactionMode::Cloud))),
    );

    // The narrative of a party that is not in master data: every number, address and phone masked.
    let hostile =
        "PAY GB29NWBK60161331926819 4929123456789012 a@b.example +441234567890 TAXID-TEST-2";
    let masked = g
        .payload(&g.request_of(hostile), RedactionMode::Local)
        .map_err(|e| e.code())?;
    let masked_value: Value = serde_json::from_slice(masked.body()).map_err(|e| format!("{e}"))?;
    out.insert(
        "local_narrative_of_an_unknown_party".to_owned(),
        json!({"reads": masked_value["records"][0]["narrative"],
               "none_of_the_five_strings_present": !["GB29NWBK60161331926819", "4929123456789012",
                   "a@b.example", "+441234567890", "TAXID-TEST-2"].iter().any(|seed| text_of(&masked).contains(seed))}),
    );

    // An account named with a bank account number reaches no Cloud payload and no unmasked Local one.
    let mut account = g.request_of("x");
    account.records[0].account_code = Some("9900".to_owned());
    g.uk_cloud()?;
    let cloud_account = g
        .payload(&account, RedactionMode::Cloud)
        .map_err(|e| e.code())?;
    let local_account = g
        .payload(&account, RedactionMode::Local)
        .map_err(|e| e.code())?;
    let local_account_value: Value =
        serde_json::from_slice(local_account.body()).map_err(|e| format!("{e}"))?;
    out.insert(
        "account_named_with_a_bank_account_number".to_owned(),
        json!({"cloud_holds_it": text_of(&cloud_account).contains("XX00TEST0000000001"),
               "local_holds_it": text_of(&local_account).contains("XX00TEST0000000001"),
               "local_account_name": local_account_value["records"][0]["account_name"]}),
    );

    // US tax preparer: no amount unless the consent covers it.
    let consent = |covers: bool| UsConsent {
        signed_by: "Owner".to_owned(),
        dated: "2030-01-01".to_owned(),
        expires: "2030-12-31".to_owned(),
        recipient: "mock-a.test".to_owned(),
        purpose: "classification".to_owned(),
        covers_amount: covers,
    };
    g.setting(VaultSettingChange::RegimeSet {
        regimes: vec!["US_TAX_PREPARER".to_owned()],
    })?;
    let mut us = Vec::new();
    for covers in [false, true] {
        g.setting(VaultSettingChange::EgressPrecondition {
            record: EgressPrecondition {
                processor_contract: "DPA-TEST-1".to_owned(),
                recipient: "mock-a.test".to_owned(),
                transfer_basis: [("US_TAX_PREPARER".to_owned(), "consent".to_owned())].into(),
                consent: Some(consent(covers)),
            },
        })?;
        let payload = g
            .payload(&request, RedactionMode::Cloud)
            .map_err(|e| e.code())?;
        us.push(text_of(&payload).contains("45000"));
    }
    let local_us = g
        .payload(&request, RedactionMode::Local)
        .map_err(|e| e.code())?;
    out.insert(
        "us_tax_preparer_amount".to_owned(),
        json!({"consent_does_not_cover": us[0], "consent_covers": us[1],
               "local_mode_includes_amount": text_of(&local_us).contains("45000")}),
    );

    // The property: every seed in every input field that takes text, in both modes.
    g.uk_cloud()?;
    let mut leaked = 0;
    let mut cases = 0;
    for seed in SEEDS {
        for mode in [RedactionMode::Cloud, RedactionMode::Local] {
            let mut seeded = g.request_of(&format!("{seed} {NAME} {seed}"));
            seeded.records[0].source_ref = "1".to_owned();
            let payload = g.payload(&seeded, mode).map_err(|e| e.code())?;
            cases += 1;
            let body = text_of(&payload);
            if body.contains(seed) || body.contains(NAME) {
                leaked += 1;
            }
        }
        // The seed as a field of its own is refused.
        let mut forbidden = g.request_of("x");
        forbidden.records[0]
            .other_fields
            .insert("seeded".to_owned(), (*seed).to_owned());
        for mode in [RedactionMode::Cloud, RedactionMode::Local] {
            cases += 1;
            if code_of(g.payload(&forbidden, mode)) != "ForbiddenFieldPresent" {
                leaked += 1;
            }
        }
    }
    out.insert(
        "property".to_owned(),
        json!({"seeds": SEEDS.len(), "cases": cases, "leaks": leaked}),
    );
    Ok(Value::Object(out))
}

/// INV-R07 air_gap_fails_closed.
fn inv_r07(_slice: Slice) -> Result<(), String> {
    let v = air_gap()?;
    ensure!(
        v["fresh_install_air_gap_on"] == json!(true),
        "a fresh install reads Off"
    );
    ensure!(
        v["remote_while_on"]["outcome"] == "AirGapOn"
            && v["remote_while_on"]["resolver"] == 0
            && v["remote_while_on"]["transport"] == 0
            && v["remote_while_on"]["egress_refused_rows"] == 1,
        "a Remote request while On: {}",
        v["remote_while_on"]
    );
    ensure!(
        v["corrupt_setting_reads_on"]["outcome"] == "AirGapOn"
            && v["corrupt_setting_reads_on"]["app_shows_on"] == json!(true),
        "a corrupt setting does not read On"
    );
    ensure!(
        v["loopback_while_on"]["outcome"] == "AirGapOn" && v["loopback_while_on"]["transport"] == 0,
        "a loopback request while On: {}",
        v["loopback_while_on"]
    );
    ensure!(
        v["preparer_switch_off"]["outcome"] == "RedLine"
            && v["preparer_switch_off"]["air_gap_still_on"] == json!(true),
        "a Preparer switched the air-gap off"
    );
    ensure!(
        v["owner_switch_off"]["air_gap_changed_rows"] == 1
            && v["owner_switch_off"]["air_gap_on"] == json!(false),
        "the Owner's switch: {}",
        v["owner_switch_off"]
    );
    ensure!(
        v["empty_allow_list"]["outcome"] == "DestinationNotAllowed",
        "an empty allow-list sent"
    );
    ensure!(
        v["listed_destination_sent"]["outcome"] == "sent",
        "the listed destination was refused"
    );
    ensure!(
        v["air_gap_on_again"]["outcomes"] == json!(["AirGapOn", "AirGapOn"])
            && v["air_gap_on_again"]["transport_unchanged"] == json!(true),
        "the air-gap On again: {}",
        v["air_gap_on_again"]
    );
    Ok(())
}

/// INV-R13 egress_refuses_unlisted_destination.
fn inv_r13(_slice: Slice) -> Result<(), String> {
    let v = air_gap()?;
    ensure!(
        v["empty_allow_list"]["outcome"] == "DestinationNotAllowed",
        "the empty allow-list: {}",
        v["empty_allow_list"]
    );
    ensure!(
        v["other_feature_and_unlisted"]["outcomes"]
            == json!(["DestinationNotAllowed", "DestinationNotAllowed"])
            && v["other_feature_and_unlisted"]["resolver_unchanged"] == json!(true),
        "the unlisted and other-feature requests: {}",
        v["other_feature_and_unlisted"]
    );
    ensure!(
        v["listed_destination_sent"]["outcome"] == "sent"
            && v["listed_destination_sent"]["row_holds_regime_classes_recipient_basis"]
                == json!(true),
        "the listed destination: {}",
        v["listed_destination_sent"]
    );
    ensure!(
        v["add_destination"]["preparer"] == "RedLine"
            && v["add_destination"]["loopback_host"] == "DestinationInvalid"
            && v["add_destination"]["allow_list_entries"] == 1,
        "the allow-list commands: {}",
        v["add_destination"]
    );
    ensure!(
        v["loopback_off_allowed_port"]["outcome"] == "sent"
            && v["loopback_off_allowed_port"]["row_holds_class_port_records_and_field_classes"]
                == json!(true),
        "the loopback request to the allowed port: {}",
        v["loopback_off_allowed_port"]
    );
    ensure!(
        v["loopback_other_port_tag_or_no_port"]["outcomes"]
            == json!([
                "DestinationNotAllowed",
                "DestinationNotAllowed",
                "DestinationNotAllowed"
            ])
            && v["loopback_other_port_tag_or_no_port"]["transport_unchanged"] == json!(true),
        "the other loopback requests: {}",
        v["loopback_other_port_tag_or_no_port"]
    );
    Ok(())
}

/// INV-R08 redaction_blocks_forbidden_fields.
fn inv_r08(_slice: Slice) -> Result<(), String> {
    let v = redaction()?;
    ensure!(
        v["cloud_empty_regime_set"] == "NoRegimeSet",
        "an empty regime set: {}",
        v["cloud_empty_regime_set"]
    );
    ensure!(
        v["cloud_missing_basis"] == "PreconditionMissing",
        "a missing basis: {}",
        v["cloud_missing_basis"]
    );
    ensure!(
        v["extra_record"]["outcome"] == "TooManyRecords",
        "an extra record: {}",
        v["extra_record"]
    );
    ensure!(
        v["cloud_payload"]["no_free_text"] == json!(true)
            && v["cloud_payload"]["no_contact_name"] == json!(true),
        "a Cloud payload holds free text: {}",
        v["cloud_payload"]
    );
    ensure!(
        v["capture"]["records"] == 1
            && v["capture"]["holds_no_original_of_the_token_map"] == json!(true),
        "the capture: {}",
        v["capture"]
    );
    ensure!(
        v["us_tax_preparer_amount"]["consent_does_not_cover"] == json!(false),
        "an amount was sent without consent"
    );
    ensure!(
        v["property"]["leaks"] == 0,
        "a seeded value reached a payload: {}",
        v["property"]
    );
    Ok(())
}
