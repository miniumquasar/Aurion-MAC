//! `l5.matcher.classify_with_model` (S39): the local model as a classifier behind the proposal
//! schema.
//!
//! The model is a separate process the user starts; the app only connects to it on loopback,
//! through `l0.egress.request`, while the air-gap is Off, on the one port the Owner set, with the
//! feature tag `local_model`. The request is redacted in `Local` mode. The answer is checked
//! against the closed sets of the request: an id outside them, a field outside the schema (an
//! amount, a confidence) or an unparsable answer rejects the whole answer and creates nothing
//! (`OutsideClosedSet`). Time-out or process loss gives no proposal (`ModelUnavailable`). A request
//! counts as sent once its first byte is written, and the `EGRESS_SENT` row is committed in the
//! hook, before the answer is read (D-192), so the row stays whatever follows.

use std::collections::BTreeSet;
use std::path::Path;

use aurion_l0_platform::egress::{
    self, EgressDestination, EgressError, EgressEvent, EgressEventKind, EgressPayload,
    EgressRequest, LOCAL_MODEL_TAG, Resolver, SentHook, Transport,
};
use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::chart::{ChartFilter, list_accounts};
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l2_subledger::documents::list_tax_codes;
use aurion_l2_subledger::ids::{ContactId, StatementLineId};
use aurion_l2_subledger::matching;
use aurion_l4_practice::permissions::{Session, local_model_setting};
use serde::Deserialize;

use crate::proposal::{
    ClassificationRequest, ClassifyRecord, NewProposal, ProposalId, ProposalPayload, Proposer,
    RedactError, RedactionMode, create_proposal_in, record_egress, redact,
};

/// Why a classification did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// The vault's local-model switch is off (or has no port).
    SwitchOff,
    /// The process did not answer: no listener, a time-out, or it was lost mid-request.
    ModelUnavailable,
    /// The answer holds an id outside the closed sets, or a field outside the schema.
    OutsideClosedSet,
    /// The gate refused the request.
    Gate(EgressError),
    /// The redaction filter refused.
    Redact(RedactError),
    /// A line could not be read, or a proposal could not be made.
    Storage(String),
}

impl ModelError {
    /// The error name.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Self::SwitchOff => "SwitchOff".to_owned(),
            Self::ModelUnavailable => "ModelUnavailable".to_owned(),
            Self::OutsideClosedSet => "OutsideClosedSet".to_owned(),
            Self::Gate(error) => error.code().to_owned(),
            Self::Redact(error) => error.code(),
            Self::Storage(cause) => format!("Storage({cause})"),
        }
    }
}

impl From<RedactError> for ModelError {
    fn from(error: RedactError) -> Self {
        Self::Redact(error)
    }
}

impl From<aurion_l1_ledger::LedgerError> for ModelError {
    fn from(error: aurion_l1_ledger::LedgerError) -> Self {
        Self::Storage(error.code().to_owned())
    }
}

impl From<crate::proposal::ProposalError> for ModelError {
    fn from(error: crate::proposal::ProposalError) -> Self {
        Self::Storage(error.code())
    }
}

/// One answer of the model: ids from the closed sets and words, nothing else.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    #[serde(rename = "ref")]
    reference: String,
    account_code: String,
    #[serde(default)]
    tax_code_id: Option<String>,
    #[serde(default)]
    contact_token: Option<String>,
    #[serde(default)]
    words: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answers {
    answers: Vec<Answer>,
}

/// Records the sent event in its own committed transaction, inside the transport (D-192).
struct Recorder<'a> {
    session: &'a mut Session,
    utc: UtcTimestamp,
}

impl SentHook for Recorder<'_> {
    fn sent(&mut self, event: &EgressEvent) -> Result<(), String> {
        record_egress(self.session, event, self.utc)
            .map(|_| ())
            .map_err(|error| error.code())
    }
}

/// The decimal text of a signed amount in minor units (two decimals).
fn minor_of(text: &str) -> Result<i64, ModelError> {
    let negative = text.starts_with('-');
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let value: i64 = digits
        .parse()
        .map_err(|_| ModelError::Storage("AmountText".to_owned()))?;
    Ok(if negative { -value } else { value })
}

/// Classifies the uncoded statement `lines` with the local model and creates one `proposer:model`
/// proposal for each answer, or none.
///
/// # Errors
/// See [`ModelError`].
#[allow(clippy::too_many_arguments)]
pub fn classify_with_model(
    session: &mut Session,
    settings_dir: &Path,
    lines: &[StatementLineId],
    resolver: &mut dyn Resolver,
    transport: &mut dyn Transport,
    today: &str,
    utc: UtcTimestamp,
) -> Result<Vec<ProposalId>, ModelError> {
    let setting =
        local_model_setting(session).map_err(|error| ModelError::Storage(format!("{error:?}")))?;
    let port = match (setting.enabled, setting.port) {
        (true, Some(port)) => port,
        _ => return Err(ModelError::SwitchOff),
    };
    let mut records = Vec::new();
    let mut classify = Vec::new();
    for line in lines {
        let view = matching::statement_line(session.connection(), *line)
            .map_err(|error| ModelError::Storage(format!("{error:?}")))?;
        if view.matched {
            continue;
        }
        let spend = view.amount.text.starts_with('-');
        classify.push(line.to_string());
        records.push(ClassifyRecord {
            source_ref: line.to_string(),
            account_code: None,
            tax_code_id: None,
            document_type: if spend { "BankSpend" } else { "BankReceive" }.to_owned(),
            amount_minor: minor_of(&view.amount.text)?,
            currency: view.amount.currency.clone(),
            date: view.date.to_string(),
            contact_id: None,
            narrative: view.description.clone(),
            other_fields: Default::default(),
        });
    }
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let payload = redact(
        session,
        &ClassificationRequest { classify, records },
        RedactionMode::Local,
        today,
    )?;
    let request = EgressRequest {
        destination: EgressDestination::loopback("127.0.0.1", port).map_err(ModelError::Gate)?,
        feature_tag: LOCAL_MODEL_TAG.to_owned(),
        payload: EgressPayload::Redacted(payload),
        allowed_loopback_port: Some(port),
        sent_hook: None,
    };
    let outcome = {
        let mut recorder = Recorder { session, utc };
        let request = EgressRequest {
            sent_hook: Some(&mut recorder),
            ..request
        };
        egress::request(settings_dir, request, resolver, transport)
    };
    let answer = match outcome {
        Ok(response) => response.answer,
        Err(failure) => {
            if failure.event.kind == EgressEventKind::Refused {
                record_egress(session, &failure.event, utc)?;
            }
            return Err(match failure.error {
                EgressError::TransportFailed => ModelError::ModelUnavailable,
                other => ModelError::Gate(other),
            });
        }
    };
    let parsed: Answers =
        serde_json::from_slice(&answer).map_err(|_| ModelError::OutsideClosedSet)?;
    let accounts = list_accounts(session.connection(), &ChartFilter::default())?;
    let tax_codes = list_tax_codes(session.connection())
        .map_err(|error| ModelError::Storage(format!("{error:?}")))?;
    let tokens: Vec<(String, String)> = {
        let sql = session.connection().sqlite();
        let mut statement = sql
            .prepare("SELECT token, source_id FROM l5_token_map")
            .map_err(aurion_l1_ledger::LedgerError::from)?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(aurion_l1_ledger::LedgerError::from)?;
        rows.collect::<Result<_, _>>()
            .map_err(aurion_l1_ledger::LedgerError::from)?
    };
    let asked: BTreeSet<String> = lines.iter().map(ToString::to_string).collect();
    let mut seen = BTreeSet::new();
    let mut proposals = Vec::new();
    for item in &parsed.answers {
        if !asked.contains(&item.reference)
            || !seen.insert(item.reference.clone())
            || item.words.chars().count() > 120
        {
            return Err(ModelError::OutsideClosedSet);
        }
        let account = accounts
            .iter()
            .find(|account| account.code == item.account_code)
            .ok_or(ModelError::OutsideClosedSet)?;
        let tax = match &item.tax_code_id {
            None => None,
            Some(id) => Some(
                tax_codes
                    .iter()
                    .find(|code| code.tax_code_id.to_string() == *id)
                    .ok_or(ModelError::OutsideClosedSet)?
                    .tax_code_id,
            ),
        };
        let contact = match &item.contact_token {
            None => None,
            Some(token) => {
                let source = &tokens
                    .iter()
                    .find(|(candidate, _)| candidate == token)
                    .ok_or(ModelError::OutsideClosedSet)?
                    .1;
                Some(
                    source
                        .parse::<ContactId>()
                        .map_err(|_| ModelError::OutsideClosedSet)?,
                )
            }
        };
        let line: StatementLineId = item
            .reference
            .parse()
            .map_err(|_| ModelError::OutsideClosedSet)?;
        proposals.push(NewProposal {
            proposer: Proposer::Model,
            line,
            payload: ProposalPayload {
                account_id: account.account_id,
                tax_code_id: tax,
                contact_id: contact,
                narrative: item.words.clone(),
                tracking: Vec::new(),
                rule_id: None,
            },
            pin_set_id: None,
        });
    }
    let (ledger, actor) = session.parts();
    let made = with_unit::<Vec<ProposalId>, ModelError>(ledger, actor, LayerTag::L5, |unit| {
        proposals
            .iter()
            .map(|input| create_proposal_in(unit, input, utc).map_err(ModelError::from))
            .collect()
    })?;
    Ok(made)
}

/// `classify_with_model`: the uncoded statement lines to classify.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ClassifyWithModelArgs {
    /// The lines, decimal text.
    pub line_ids: Vec<String>,
}

/// The proposals the model made.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct ClassifiedView {
    /// The proposals, decimal text.
    pub proposals: Vec<String>,
}

struct Handler {
    dir: std::sync::Arc<aurion_l4_practice::commands::EgressDir>,
}

impl aurion_l4_practice::commands::CommandHandler for Handler {
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &aurion_l4_practice::commands::CommandPayload,
        clock: &dyn aurion_l4_practice::commands::Clock,
    ) -> Result<
        aurion_l4_practice::commands::CommandOutcome,
        aurion_l4_practice::commands::CommandError,
    > {
        use aurion_l4_practice::commands::{CommandError, CommandOutcome};
        let session = session.ok_or(CommandError::NoSession)?;
        let arguments: ClassifyWithModelArgs = payload.read()?;
        let lines = arguments
            .line_ids
            .iter()
            .map(|text| text.parse::<StatementLineId>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| CommandError::ShapeInvalid)?;
        let dir = self
            .dir
            .get()
            .ok_or_else(|| CommandError::Other("SettingsUnwritable".to_owned()))?;
        let today = clock.today().0.to_string();
        let made = classify_with_model(
            session,
            &dir,
            &lines,
            &mut egress::MockResolver::default(),
            &mut egress::loopback::LoopbackTransport::default(),
            &today,
            clock.now(),
        )
        .map_err(|error| CommandError::Other(error.code()))?;
        CommandOutcome::of(&ClassifiedView {
            proposals: made.iter().map(ToString::to_string).collect(),
        })
    }
}

/// Registers `classify_with_model`: tagged `needs-network`, so `dispatch` refuses it with
/// `FeatureNeedsNetwork` while the air-gap is On (D-191).
///
/// # Errors
/// `DuplicateCommand` when it is already registered.
pub fn register(
    commands: &mut aurion_l4_practice::commands::Commands,
) -> Result<(), aurion_l4_practice::commands::CommandError> {
    use aurion_l4_practice::commands::{CommandName, CommandSpec, FeatureTag};
    use aurion_l4_practice::permissions::Role;
    let spec = CommandSpec {
        name: CommandName::ClassifyWithModel,
        roles: &[Role::Owner, Role::Reviewer, Role::Preparer],
        feature_tag: FeatureTag::NeedsNetwork,
        pre_session: false,
    };
    let handler = Handler {
        dir: commands.egress_dir(),
    };
    commands.register(spec, Box::new(handler)).map(|_| ())
}
