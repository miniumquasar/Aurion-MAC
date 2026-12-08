//! The checks of S39: INV-R09, the "From S39" case of INV-R07 and the scenarios of `s39-closed-set`,
//! `s39-switch-off`, `s39-loopback`, `s39-model-absent-close` and `s39-model-killed-close`. The
//! stub model process is the listener of `aurion-l0-platform::egress::stub` run on a thread; the
//! app reaches it through the real loopback transport. The golden files are worked by hand (never
//! from the program's output).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use aurion_l0_platform::egress::loopback::LoopbackTransport;
use aurion_l0_platform::egress::stub::{StubMode, bind, serve};
use aurion_l0_platform::egress::{
    self, AirGap, EgressDestination, EgressPayload, EgressRequest, MockResolver,
};
use aurion_l2_subledger::documents::LineCoding;
use aurion_l2_subledger::ids::StatementLineId;
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::CodeStatementLineArgs;
use aurion_l5_review::matcher::ClassifyWithModelArgs;
use aurion_l5_review::proposal::{ListQueueArgs, ProposalQueue, RedactionMode, egress_digest};
use serde_json::{Value, json};

use crate::harness::{Binding, Slice};
use crate::s38_checks::{Gate, gate, loopback, mock};

/// The bindings of the rows first due at S39.
pub const BINDINGS: &[Binding] = &[Binding {
    id: "INV-R09",
    check: inv_r09,
}];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

/// A stub model process on a free port: its port and the count of requests it received.
fn stub(mode: StubMode) -> Result<(u16, Arc<AtomicUsize>), String> {
    let listener = bind(0)?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let received = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&received);
    thread::spawn(move || serve(&listener, mode, &counter));
    Ok((port, received))
}

/// A free port nobody listens on.
fn dead_port() -> Result<u16, String> {
    let listener = bind(0)?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    drop(listener);
    Ok(port)
}

fn classify(g: &mut Gate, lines: &[StatementLineId]) -> Result<String, String> {
    g.tick()?;
    Ok(g.w.lab.outcome(
        CommandName::ClassifyWithModel,
        &ClassifyWithModelArgs {
            line_ids: lines.iter().map(ToString::to_string).collect(),
        },
    ))
}

fn queue(g: &mut Gate) -> Result<ProposalQueue, String> {
    g.tick()?;
    g.w.lab.send(CommandName::ListQueue, &ListQueueArgs {})
}

fn off(g: &Gate) -> Result<(), String> {
    egress::set_air_gap(&g.dir, AirGap::Off)
        .map(|_| ())
        .map_err(|error| error.code().to_owned())
}

/// The field classes of a model request: no account, tax code or contact is sent for a line that
/// is not coded yet.
const MODEL_CLASSES: [&str; 5] = ["amount", "currency", "document_type", "month", "narrative"];

pub fn closed_set() -> Result<Value, String> {
    let mut g = gate()?;
    off(&g)?;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s39-closed-set"));
    out.insert("note".to_owned(), json!("The stub answers with an id outside the closed set, then with an amount field, then with a confidence field. Each whole answer is rejected with OutsideClosedSet, no proposal is made, and each request that was sent leaves exactly one EGRESS_SENT row. A valid answer makes one pending proposal whose proposer is the model."));
    let line = g.w.line("2030-03-04", "-450.00", "RENT 77")?;
    for (key, mode) in [
        ("unknown_id", StubMode::UnknownId),
        ("amount_field", StubMode::AmountField),
        ("confidence_field", StubMode::ConfidenceField),
        ("valid_answer", StubMode::Valid),
    ] {
        let (port, received) = stub(mode)?;
        g.local_model(true, Some(port))?;
        let rows = g.rows("EGRESS_SENT")?;
        let outcome = classify(&mut g, &[line])?;
        let proposals = queue(&mut g)?.proposals;
        let mut entry = json!({
            "outcome": outcome,
            "stub_received": received.load(Ordering::SeqCst),
            "egress_sent_rows": g.rows("EGRESS_SENT")? - rows,
            "proposals_in_queue": proposals.len(),
        });
        if mode == StubMode::Valid {
            entry["proposer"] = json!(
                proposals
                    .first()
                    .map(|view| serde_json::to_value(view.proposer).unwrap_or(Value::Null))
                    .unwrap_or(Value::Null)
            );
        }
        out.insert(key.to_owned(), entry);
    }
    Ok(Value::Object(out))
}

pub fn switch_off() -> Result<Value, String> {
    let mut g = gate()?;
    off(&g)?;
    let (port, received) = stub(StubMode::Valid)?;
    let line = g.w.line("2030-03-04", "-450.00", "RENT 77")?;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s39-switch-off"));
    out.insert("note".to_owned(), json!("With the air-gap Off and the vault switch off no request reaches the process. The Owner switching the local model on writes one POLICY_CHANGED row; then the request reaches it; switched off again, it does not."));
    let outcome = classify(&mut g, &[line])?;
    out.insert(
        "switch_off".to_owned(),
        json!({"outcome": outcome, "stub_received": received.load(Ordering::SeqCst),
               "egress_sent_rows": g.rows("EGRESS_SENT")?}),
    );
    let policy = g.rows("POLICY_CHANGED")?;
    g.local_model(true, Some(port))?;
    let on = classify(&mut g, &[line])?;
    out.insert(
        "switch_on".to_owned(),
        json!({"policy_changed_rows": g.rows("POLICY_CHANGED")? - policy,
               "outcome": on, "stub_received": received.load(Ordering::SeqCst)}),
    );
    g.local_model(false, None)?;
    let line_two = g.w.line("2030-03-05", "-60.00", "PARKING")?;
    let again = classify(&mut g, &[line_two])?;
    out.insert(
        "switched_off_again".to_owned(),
        json!({"outcome": again, "stub_received": received.load(Ordering::SeqCst)}),
    );
    Ok(Value::Object(out))
}

/// A request straight through the gate with the real transport.
fn direct(
    g: &mut Gate,
    destination: EgressDestination,
    tag: &str,
    allowed: Option<u16>,
) -> Result<String, String> {
    let payload = g.standard_payload(RedactionMode::Local)?;
    let outcome = egress::request(
        &g.dir,
        EgressRequest {
            destination,
            feature_tag: tag.to_owned(),
            payload: EgressPayload::Redacted(payload),
            allowed_loopback_port: allowed,
            sent_hook: None,
        },
        &mut MockResolver::default(),
        &mut LoopbackTransport::default(),
    );
    Ok(match outcome {
        Ok(_) => "sent".to_owned(),
        Err(failure) => failure.error.code().to_owned(),
    })
}

pub fn loopback_scenario() -> Result<Value, String> {
    let mut g = gate()?;
    let (port, received) = stub(StubMode::Valid)?;
    let line = g.w.line("2030-03-04", "-450.00", "RENT 77")?;
    g.local_model(true, Some(port))?;
    let mut out = serde_json::Map::new();
    out.insert("script".to_owned(), json!("s39-loopback"));
    out.insert("note".to_owned(), json!("With the air-gap Off, the vault switch On and an empty regime set the stub is reached on the Owner-set port with the tag local_model, and EGRESS_SENT records the loopback class, the port, the record count and the field classes. Another port or tag is DestinationNotAllowed and the stub receives nothing. With the air-gap On classify_with_model is FeatureNeedsNetwork, a loopback request is AirGapOn, a Remote one is AirGapOn, the stub receives nothing and a bank line is still coded by hand."));

    // Air-gap On first: nothing reaches the stub.
    let on_classify = classify(&mut g, &[line])?;
    let on_loopback = direct(&mut g, loopback(port)?, "local_model", Some(port))?;
    let on_remote = direct(&mut g, mock("mock-a.test"), "cloud_model", None)?;
    g.tick()?;
    let account_id = g.w.lab.account("5000")?;
    let tax = g.w.t0;
    let contact = g.contact;
    let key = aurion_l1_ledger::posting::IdempotencyKey::new("s39-hand")
        .map_err(|error| format!("a key: {error}"))?;
    let hand = g.w.lab.outcome(
        CommandName::CodeStatementLine,
        &CodeStatementLineArgs {
            coding: LineCoding {
                line,
                account_id,
                tax_code_id: Some(tax),
                contact_id: Some(contact),
                narrative: "RENT 77".to_owned(),
                tracking: Vec::new(),
            },
            idempotency_key: key,
        },
    );
    out.insert(
        "air_gap_on".to_owned(),
        json!({"classify": on_classify, "loopback": on_loopback, "remote": on_remote,
               "stub_received": received.load(Ordering::SeqCst), "hand_coding": hand,
               "proposals_in_queue": queue(&mut g)?.proposals.len()}),
    );

    // Off: the Owner-set port with the right tag reaches the stub.
    off(&g)?;
    let line_two = g.w.line("2030-03-05", "-60.00", "PARKING 5")?;
    let rows = g.rows("EGRESS_SENT")?;
    let sent = classify(&mut g, &[line_two])?;
    let digest = g.digest_of_last("EGRESS_SENT")?;
    let expected = egress_digest(&json!({
        "destination_class": "loopback", "host": "127.0.0.1", "port": port,
        "feature": "local_model", "record_count": 1, "field_classes": MODEL_CLASSES,
    }));
    out.insert(
        "air_gap_off".to_owned(),
        json!({"outcome": sent, "stub_received": received.load(Ordering::SeqCst),
               "egress_sent_rows": g.rows("EGRESS_SENT")? - rows,
               "row_holds_class_port_records_and_field_classes": digest == expected}),
    );
    let other_port = direct(
        &mut g,
        loopback(port.wrapping_add(1))?,
        "local_model",
        Some(port),
    )?;
    let other_tag = direct(&mut g, loopback(port)?, "cloud_model", Some(port))?;
    out.insert(
        "other_port_or_tag".to_owned(),
        json!({"outcomes": [other_port, other_tag],
               "stub_received_unchanged": received.load(Ordering::SeqCst) == 1}),
    );
    Ok(Value::Object(out))
}

/// The toy month of S14 closes with the model absent or killed in the middle of a request.
fn model_close(killed: bool) -> Result<Value, String> {
    let mut probe = Value::Null;
    let toy = crate::s14_checks::toy_month_close_with(&mut |uk, lines| {
        let dir = uk.lab.fresh.app_data_dir().to_path_buf();
        egress::set_air_gap(&dir, AirGap::Off).map_err(|error| error.code().to_owned())?;
        let port = if killed {
            stub(StubMode::Die)?.0
        } else {
            dead_port()?
        };
        let _: Value = uk.lab.send(
            CommandName::SaveVaultSetting,
            &aurion_l4_practice::commands::vault::SaveVaultSettingArgs {
                change: aurion_l4_practice::permissions::VaultSettingChange::LaterFeature {
                    feature: "local_model".to_owned(),
                    enabled: true,
                    port: Some(port),
                },
            },
        )?;
        let count = |uk: &crate::uk_checks::UkLab, code: &str| -> Result<i64, String> {
            Ok(uk
                .lab
                .audit_actions()?
                .iter()
                .filter(|(_, name)| name == code)
                .count() as i64)
        };
        let outcome = uk.lab.outcome(
            CommandName::ClassifyWithModel,
            &ClassifyWithModelArgs {
                line_ids: lines.iter().map(ToString::to_string).collect(),
            },
        );
        let proposals: ProposalQueue = uk.lab.send(CommandName::ListQueue, &ListQueueArgs {})?;
        probe = json!({
            "outcome": outcome,
            "proposals_in_queue": proposals.proposals.len(),
            "egress_sent_rows": count(uk, "EGRESS_SENT")?,
            "egress_refused_rows": count(uk, "EGRESS_REFUSED")?,
        });
        Ok(())
    })?;
    let closed =
        toy["closed"]["lock_date"] == json!("2030-03-31") && toy["closed"]["moved"] == json!(true);
    let mut out = serde_json::Map::new();
    out.insert(
        "script".to_owned(),
        json!(if killed {
            "s39-model-killed-close"
        } else {
            "s39-model-absent-close"
        }),
    );
    out.insert(
        "note".to_owned(),
        json!(if killed {
            "The toy month of S14 closes after the model process is killed in the middle of a request: the request was sent once (one EGRESS_SENT row), no proposal remains, and the month closes."
        } else {
            "The toy month of S14 closes with no model process: the connection is refused before any byte is written (one EGRESS_REFUSED row, no EGRESS_SENT row), no proposal remains, and the month closes."
        }),
    );
    out.insert("classify".to_owned(), probe);
    out.insert("month_closed".to_owned(), json!(closed));
    Ok(Value::Object(out))
}

pub fn model_absent_close() -> Result<Value, String> {
    model_close(false)
}

pub fn model_killed_close() -> Result<Value, String> {
    model_close(true)
}

/// INV-R09 model_output_outside_closed_set_is_rejected.
fn inv_r09(_slice: Slice) -> Result<(), String> {
    let v = closed_set()?;
    for key in ["unknown_id", "amount_field", "confidence_field"] {
        ensure!(
            v[key]["outcome"] == "OutsideClosedSet"
                && v[key]["proposals_in_queue"] == 0
                && v[key]["egress_sent_rows"] == 1,
            "{key}: {}",
            v[key]
        );
    }
    ensure!(
        v["valid_answer"]["outcome"] == "ok" && v["valid_answer"]["proposals_in_queue"] == 1,
        "the valid answer: {}",
        v["valid_answer"]
    );
    Ok(())
}

/// The "From S39" case of INV-R07: with the air-gap On the classifier is refused, the stub
/// receives nothing and no proposal is made.
pub fn inv_r07_from_s39() -> Result<(), String> {
    let v = loopback_scenario()?;
    let on = &v["air_gap_on"];
    ensure!(
        on["classify"] == "FeatureNeedsNetwork"
            && on["loopback"] == "AirGapOn"
            && on["remote"] == "AirGapOn"
            && on["stub_received"] == 0
            && on["proposals_in_queue"] == 0
            && on["hand_coding"] == "ok",
        "the air-gap On: {on}"
    );
    Ok(())
}
