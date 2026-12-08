//! A stub model process for the S39 gate, compiled only under `test-fixtures` (INV-A02: the socket
//! code stays in this folder). `aurion-cli stub-model <port> <mode>` runs it. It answers each
//! request from the closed sets the request carries, or misbehaves on purpose.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};

use serde_json::{Value, json};

/// How the stub answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StubMode {
    /// A valid answer: the first account, the first tax code, the first contact token.
    Valid,
    /// An account code that is not in the request's closed set.
    UnknownId,
    /// A valid answer plus an `amount` field.
    AmountField,
    /// A valid answer plus a `confidence` field.
    ConfidenceField,
    /// Reads the request and ends the process without an answer.
    Die,
}

impl StubMode {
    /// The mode named on the command line.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "valid" => Some(Self::Valid),
            "unknown-id" => Some(Self::UnknownId),
            "amount-field" => Some(Self::AmountField),
            "confidence-field" => Some(Self::ConfidenceField),
            "die" => Some(Self::Die),
            _ => None,
        }
    }
}

/// The answer of a mode to a request body, or `None` when the stub is to die.
#[must_use]
pub fn answer_to(mode: StubMode, request: &[u8]) -> Option<Vec<u8>> {
    let value: Value = serde_json::from_slice(request).unwrap_or(Value::Null);
    let sets = &value["closed_sets"];
    let first = |set: &str, key: &str| sets[set][0][key].as_str().unwrap_or("").to_owned();
    let mut answers = Vec::new();
    for record in value["records"].as_array().into_iter().flatten() {
        let mut answer = json!({
            "ref": record["ref"],
            "account_code": first("accounts", "code"),
            "tax_code_id": first("tax_codes", "id"),
            "words": "classified",
        });
        match mode {
            StubMode::Valid => {}
            StubMode::UnknownId => answer["account_code"] = json!("NO-SUCH-CODE"),
            StubMode::AmountField => answer["amount"] = json!("100.00"),
            StubMode::ConfidenceField => answer["confidence"] = json!(0.99),
            StubMode::Die => return None,
        }
        answers.push(answer);
    }
    serde_json::to_vec(&json!({ "answers": answers })).ok()
}

/// Binds 127.0.0.1 on `port` (0 picks a free port).
///
/// # Errors
/// The text of the bind error.
pub fn bind(port: u16) -> Result<TcpListener, String> {
    TcpListener::bind(("127.0.0.1", port)).map_err(|error| error.to_string())
}

/// Serves requests on `listener` until the process ends or, in `Die` mode, after the first
/// request is read.
pub fn serve(listener: &TcpListener, mode: StubMode, received: &std::sync::atomic::AtomicUsize) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        received.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut request = Vec::new();
        if stream.read_to_end(&mut request).is_err() {
            continue;
        }
        match answer_to(mode, &request) {
            Some(answer) => {
                let _ = stream.write_all(&answer);
                let _ = stream.shutdown(Shutdown::Both);
            }
            None => return,
        }
    }
}
