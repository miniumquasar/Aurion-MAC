//! `l5.proposal.redact` (S38): the redaction filter and the only construction site of a
//! `RedactedPayload` (INV-R12).
//!
//! Default deny: a record leaves only as the allowed field classes, for the records being
//! classified, and only after every condition holds (05_ARCHITECTURE.md section 10). `Cloud` mode
//! reads the vault's regime set and precondition record before every call and places no free text
//! in the payload (D-197). `Local` mode needs neither and adds the free text (narrative, account
//! names, tax code labels) after the masking of D-193. Contacts appear only as opaque tokens, kept
//! in the `l5_token_map` table of `ledger.db`: the map is never sent.

use std::collections::BTreeMap;

use aurion_l0_platform::egress::RedactedPayload;
use aurion_l1_ledger::LedgerError;
use aurion_l1_ledger::chart::{ChartFilter, list_accounts};
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l2_subledger::documents::{list_contacts, list_tax_codes};
use aurion_l4_practice::permissions::{Session, US_TAX_PREPARER, egress_precondition, regime_set};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ts_rs::TS;

/// Where a payload may go and what it may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RedactionMode {
    /// A `Remote` destination: needs the regime set and the precondition record; no free text.
    Cloud,
    /// The loopback model process: needs neither; adds the masked free text.
    Local,
}

/// The document types a record may name.
pub const DOCUMENT_TYPES: [&str; 4] = ["BankSpend", "BankReceive", "PurchaseBill", "SalesInvoice"];

/// One record to classify. Only the fields below exist; `other_fields` is for any field a caller
/// tries to add, and any entry refuses the call (`ForbiddenFieldPresent`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassifyRecord {
    /// The source record, decimal text.
    pub source_ref: String,
    /// The account code; must be in the chart.
    pub account_code: Option<String>,
    /// The tax code id; must be a known tax code.
    pub tax_code_id: Option<String>,
    /// One of [`DOCUMENT_TYPES`].
    pub document_type: String,
    /// The amount in minor units.
    pub amount_minor: i64,
    /// The currency, three upper-case letters.
    pub currency: String,
    /// The date, `YYYY-MM-DD`.
    pub date: String,
    /// The contact, decimal text; must be a known contact.
    pub contact_id: Option<String>,
    /// The narrative: free text.
    pub narrative: String,
    /// Any other field; always refused.
    pub other_fields: BTreeMap<String, String>,
}

/// What `redact` is asked for: the records being classified, named by source, and the records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassificationRequest {
    /// The records being classified.
    pub classify: Vec<String>,
    /// The records supplied; more than `classify` names refuses (`TooManyRecords`).
    pub records: Vec<ClassifyRecord>,
}

/// Why `redact` refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedactError {
    /// `Cloud` mode with an empty regime set.
    NoRegimeSet,
    /// `Cloud` mode with a missing, incomplete or expired precondition record.
    PreconditionMissing,
    /// A field outside the allowed classes, or a value outside its closed set.
    ForbiddenFieldPresent,
    /// More records than are being classified.
    TooManyRecords,
    /// No record to classify.
    NoRecords,
    /// The vault could not be read or written.
    Storage(String),
}

impl RedactError {
    /// The error name.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Self::NoRegimeSet => "NoRegimeSet".to_owned(),
            Self::PreconditionMissing => "PreconditionMissing".to_owned(),
            Self::ForbiddenFieldPresent => "ForbiddenFieldPresent".to_owned(),
            Self::TooManyRecords => "TooManyRecords".to_owned(),
            Self::NoRecords => "NoRecords".to_owned(),
            Self::Storage(cause) => format!("Storage({cause})"),
        }
    }
}

impl From<LedgerError> for RedactError {
    fn from(error: LedgerError) -> Self {
        Self::Storage(error.code().to_owned())
    }
}

impl From<aurion_l4_practice::commands::CommandError> for RedactError {
    fn from(error: aurion_l4_practice::commands::CommandError) -> Self {
        Self::Storage(format!("{error:?}"))
    }
}

/// Letters for token number `index` (0-based): A, B, ..., Z, AA, AB, ...; no digit, so masking
/// never turns a token into `#`.
fn letters(mut index: usize) -> String {
    let mut text = String::new();
    loop {
        text.insert(0, char::from(b'A' + u8::try_from(index % 26).unwrap_or(0)));
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    text
}

/// The D-193 masking: every contact name becomes its token (case-insensitive for ASCII), then
/// every whitespace-separated word that holds a digit, `@` or `+` becomes `#`. Nothing else
/// changes.
fn mask(text: &str, names: &[(String, String)]) -> String {
    let mut replaced = text.to_owned();
    let mut ordered: Vec<&(String, String)> = names.iter().collect();
    ordered.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    for (name, token) in ordered {
        if name.is_empty() {
            continue;
        }
        let mut out = String::with_capacity(replaced.len());
        let bytes = replaced.as_bytes();
        let name_bytes = name.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            let window = bytes.get(at..at + name_bytes.len());
            if window.is_some_and(|window| window.eq_ignore_ascii_case(name_bytes)) {
                out.push_str(token);
                at += name_bytes.len();
            } else {
                // Copy one whole character.
                let width = replaced[at..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&replaced[at..at + width]);
                at += width;
            }
        }
        replaced = out;
    }
    let mut masked = String::with_capacity(replaced.len());
    let mut word = String::new();
    let flush = |word: &mut String, masked: &mut String| {
        if !word.is_empty() {
            if word
                .chars()
                .any(|c| c.is_ascii_digit() || c == '@' || c == '+')
            {
                masked.push('#');
            } else {
                masked.push_str(word);
            }
            word.clear();
        }
    };
    for character in replaced.chars() {
        if character.is_whitespace() {
            flush(&mut word, &mut masked);
            masked.push(character);
        } else {
            word.push(character);
        }
    }
    flush(&mut word, &mut masked);
    masked
}

fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// The tokens of every contact, allocating those that have none; in one L5 unit.
fn tokens_of_contacts(
    session: &mut Session,
    contacts: &[(String, String)],
) -> Result<BTreeMap<String, String>, RedactError> {
    let (ledger, actor) = session.parts();
    with_unit::<BTreeMap<String, String>, RedactError>(ledger, actor, LayerTag::L5, |unit| {
        let sql = unit.sql();
        let mut tokens = BTreeMap::new();
        for (id, name) in contacts {
            let found: Option<String> = sql
                .query_row(
                    "SELECT token FROM l5_token_map WHERE kind = 'contact' AND source_id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .ok();
            let token = if let Some(token) = found {
                token
            } else {
                let count: i64 = sql
                    .query_row("SELECT COUNT(*) FROM l5_token_map", [], |row| row.get(0))
                    .map_err(LedgerError::from)?;
                let token = format!("CP{}", letters(usize::try_from(count).unwrap_or(0)));
                sql.execute(
                    "INSERT INTO l5_token_map (token, kind, original, source_id) VALUES (?1, 'contact', ?2, ?3)",
                    params![token, name, id],
                )
                .map_err(LedgerError::from)?;
                token
            };
            tokens.insert(id.clone(), token);
        }
        Ok(tokens)
    })
}

struct Preconditions {
    regimes: Vec<String>,
    recipient: String,
    basis: String,
    amount_allowed: bool,
}

/// Reads the regime set and precondition record; refuses an empty set and a missing, incomplete
/// or expired record. `today` is `YYYY-MM-DD`.
fn cloud_preconditions(session: &Session, today: &str) -> Result<Preconditions, RedactError> {
    let regimes = regime_set(session)?;
    if regimes.is_empty() {
        return Err(RedactError::NoRegimeSet);
    }
    let record = egress_precondition(session)?.ok_or(RedactError::PreconditionMissing)?;
    if record.processor_contract.trim().is_empty()
        || regimes.iter().any(|regime| {
            record
                .transfer_basis
                .get(regime)
                .is_none_or(|basis| basis.trim().is_empty())
        })
    {
        return Err(RedactError::PreconditionMissing);
    }
    let mut amount_allowed = true;
    if regimes.iter().any(|regime| regime == US_TAX_PREPARER) {
        let consent = record
            .consent
            .as_ref()
            .ok_or(RedactError::PreconditionMissing)?;
        if consent.expires.as_str() < today
            || consent.dated.as_str() > today
            || consent.recipient != record.recipient
        {
            return Err(RedactError::PreconditionMissing);
        }
        amount_allowed = consent.covers_amount;
    }
    let basis = regimes
        .iter()
        .filter_map(|regime| {
            record
                .transfer_basis
                .get(regime)
                .map(|basis| format!("{regime}={basis}"))
        })
        .collect::<Vec<_>>()
        .join(";");
    Ok(Preconditions {
        regimes,
        recipient: record.recipient,
        basis,
        amount_allowed,
    })
}

/// `l5.proposal.redact`: builds the payload for the records being classified, or refuses. This is
/// the one construction site of a `RedactedPayload` (INV-R12). `today` is `YYYY-MM-DD`.
///
/// # Errors
/// `NoRegimeSet` and `PreconditionMissing` in `Cloud` mode, `ForbiddenFieldPresent`,
/// `TooManyRecords`, `NoRecords`, `Storage`.
pub fn redact(
    session: &mut Session,
    request: &ClassificationRequest,
    mode: RedactionMode,
    today: &str,
) -> Result<RedactedPayload, RedactError> {
    let conditions = match mode {
        RedactionMode::Cloud => Some(cloud_preconditions(session, today)?),
        RedactionMode::Local => None,
    };
    if request.records.is_empty() {
        return Err(RedactError::NoRecords);
    }
    if request.records.len() > request.classify.len()
        || request
            .records
            .iter()
            .any(|record| !request.classify.contains(&record.source_ref))
    {
        return Err(RedactError::TooManyRecords);
    }
    let accounts = list_accounts(session.connection(), &ChartFilter::default())?;
    let tax_codes = list_tax_codes(session.connection())
        .map_err(|error| RedactError::Storage(format!("{error:?}")))?;
    let contacts = list_contacts(session.connection())
        .map_err(|error| RedactError::Storage(format!("{error:?}")))?;
    let contact_pairs: Vec<(String, String)> = contacts
        .iter()
        .map(|contact| (contact.contact_id.to_string(), contact.name.clone()))
        .collect();
    let tokens = tokens_of_contacts(session, &contact_pairs)?;
    let names: Vec<(String, String)> = contact_pairs
        .iter()
        .filter_map(|(id, name)| tokens.get(id).map(|token| (name.clone(), token.clone())))
        .collect();
    let local = mode == RedactionMode::Local;
    let amount_allowed = conditions
        .as_ref()
        .is_none_or(|conditions| conditions.amount_allowed);

    let mut classes: Vec<&str> = vec!["currency", "document_type", "month"];
    if request.records.iter().any(|record| record.account_code.is_some()) {
        classes.push("account_code");
    }
    if request.records.iter().any(|record| record.tax_code_id.is_some()) {
        classes.push("tax_code_id");
    }
    if amount_allowed {
        classes.push("amount");
    }
    if request
        .records
        .iter()
        .any(|record| record.contact_id.is_some())
    {
        classes.push("counterparty_token");
    }
    if local {
        classes.push("narrative");
        if request.records.iter().any(|record| record.account_code.is_some()) {
            classes.push("account_name");
        }
        if request.records.iter().any(|record| record.tax_code_id.is_some()) {
            classes.push("tax_code_label");
        }
    }
    classes.sort_unstable();

    let mut records = Vec::new();
    for record in &request.records {
        if !record.other_fields.is_empty()
            || record.source_ref.is_empty()
            || record.source_ref.len() > 12
            || !record.source_ref.bytes().all(|b| b.is_ascii_digit())
            || !DOCUMENT_TYPES.contains(&record.document_type.as_str())
            || record.currency.len() != 3
            || !record.currency.bytes().all(|b| b.is_ascii_uppercase())
            || !is_date(&record.date)
        {
            return Err(RedactError::ForbiddenFieldPresent);
        }
        let account = match &record.account_code {
            None => None,
            Some(code) => Some(
                accounts
                    .iter()
                    .find(|account| account.code == *code)
                    .ok_or(RedactError::ForbiddenFieldPresent)?,
            ),
        };
        let tax = match &record.tax_code_id {
            None => None,
            Some(id) => Some(
                tax_codes
                    .iter()
                    .find(|code| code.tax_code_id.to_string() == *id)
                    .ok_or(RedactError::ForbiddenFieldPresent)?,
            ),
        };
        let token = match &record.contact_id {
            None => None,
            Some(id) => Some(tokens.get(id).ok_or(RedactError::ForbiddenFieldPresent)?),
        };
        let mut object = serde_json::Map::new();
        object.insert("ref".to_owned(), json!(record.source_ref));
        if let Some(account) = account {
            object.insert("account_code".to_owned(), json!(account.code));
        }
        object.insert("document_type".to_owned(), json!(record.document_type));
        object.insert("currency".to_owned(), json!(record.currency));
        object.insert("month".to_owned(), json!(&record.date[..7]));
        if let Some(tax) = tax {
            object.insert("tax_code_id".to_owned(), json!(tax.tax_code_id.to_string()));
        }
        if amount_allowed {
            object.insert("amount".to_owned(), json!(record.amount_minor.to_string()));
        }
        if let Some(token) = token {
            object.insert("counterparty_token".to_owned(), json!(token));
        }
        if local {
            object.insert(
                "narrative".to_owned(),
                json!(mask(&record.narrative, &names)),
            );
            if let Some(account) = account {
                object.insert(
                    "account_name".to_owned(),
                    json!(mask(&account.name, &names)),
                );
            }
            if let Some(tax) = tax {
                object.insert("tax_code_label".to_owned(), json!(mask(&tax.name, &names)));
            }
        }
        records.push(Value::Object(object));
    }

    // The closed sets the classifier chooses from.
    let account_set: Vec<Value> = accounts
        .iter()
        .map(|account| {
            if local {
                json!({"code": account.code, "name": mask(&account.name, &names)})
            } else {
                json!({"code": account.code})
            }
        })
        .collect();
    let tax_set: Vec<Value> = tax_codes
        .iter()
        .map(|code| {
            if local {
                json!({"id": code.tax_code_id.to_string(), "label": mask(&code.name, &names)})
            } else {
                json!({"id": code.tax_code_id.to_string()})
            }
        })
        .collect();
    let contact_set: Vec<&String> = tokens.values().collect();
    let body = json!({
        "mode": if local { "local" } else { "cloud" },
        "records": records,
        "closed_sets": {"accounts": account_set, "tax_codes": tax_set, "contacts": contact_set},
    });
    let bytes = serde_json::to_vec(&body).map_err(|_| RedactError::ForbiddenFieldPresent)?;
    Ok(RedactedPayload::new(
        bytes,
        records.len(),
        conditions
            .as_ref()
            .map(|conditions| conditions.regimes.clone())
            .unwrap_or_default(),
        classes.iter().map(|class| (*class).to_owned()).collect(),
        conditions
            .as_ref()
            .map(|conditions| conditions.recipient.clone()),
        conditions
            .as_ref()
            .map(|conditions| conditions.basis.clone()),
    ))
}

/// The audit payload of an egress event: what the row's digest stands for. A sent `Remote` request
/// holds the regime set, the field classes, the recipient and the basis; a sent `Loopback` one
/// the destination class, the port, the record count and the field classes (D-191).
#[must_use]
pub fn egress_payload(event: &aurion_l0_platform::egress::EgressEvent) -> Value {
    use aurion_l0_platform::egress::DestinationClass;
    let class = match event.destination.class {
        DestinationClass::Loopback => "loopback",
        DestinationClass::Remote => "remote",
    };
    let mut object = serde_json::Map::new();
    object.insert("destination_class".to_owned(), json!(class));
    object.insert("host".to_owned(), json!(event.destination.host));
    object.insert("port".to_owned(), json!(event.destination.port));
    object.insert("feature".to_owned(), json!(event.feature_tag));
    object.insert("record_count".to_owned(), json!(event.record_count));
    object.insert("field_classes".to_owned(), json!(event.field_classes));
    if event.destination.class == DestinationClass::Remote {
        object.insert("regime_set".to_owned(), json!(event.regime_set));
        object.insert("recipient".to_owned(), json!(event.recipient));
        object.insert("basis".to_owned(), json!(event.basis));
    }
    if let Some(error) = event.error {
        object.insert("error".to_owned(), json!(error.code()));
    }
    Value::Object(object)
}

/// The digest an egress row carries: SHA-256 of the canonical JSON of [`egress_payload`].
#[must_use]
pub fn egress_digest(payload: &Value) -> String {
    use sha2::{Digest, Sha256};
    let text = serde_json::to_string(payload).unwrap_or_default();
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Records the event of `l0.egress.request` through `l1.audit.append`: `EGRESS_SENT` for a sent
/// request and `EGRESS_REFUSED` for a refused one, in a unit of its own. Returns the audit
/// sequence number. This is what the caller of `request` does (D-192); the rows are never purged.
///
/// # Errors
/// `Storage` when the row cannot be written.
pub fn record_egress(
    session: &mut Session,
    event: &aurion_l0_platform::egress::EgressEvent,
    utc: aurion_l1_ledger::UtcTimestamp,
) -> Result<i64, RedactError> {
    use aurion_l0_platform::egress::EgressEventKind;
    use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft};
    let code = match event.kind {
        EgressEventKind::Sent => "EGRESS_SENT",
        EgressEventKind::Refused => "EGRESS_REFUSED",
    };
    let digest = egress_digest(&egress_payload(event));
    let object_ref = format!("egress:{}:{}", event.destination.host, event.destination.port);
    let (ledger, actor) = session.parts();
    with_unit::<i64, RedactError>(ledger, actor, LayerTag::L5, |unit| {
        let appended = unit.append_audit(
            &AuditEventDraft {
                action: AuditAction::new(code)?,
                object_ref: object_ref.clone(),
                payload_digest: digest.clone(),
                utc,
            },
        )?;
        Ok(appended.seq)
    })
}

#[cfg(test)]
mod tests;
