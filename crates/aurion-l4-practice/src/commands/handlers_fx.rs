//! The handler of `post_fx_realisation` (INV-X01): the realised exchange difference of a
//! foreign-currency invoice or bill and the receipt or payment allocated to it. The switch is
//! the vault's multi-currency later feature; L3 builds the intent and the person's command
//! posts it. No arithmetic on money here.

use aurion_l1_ledger::LedgerError;
use aurion_l1_ledger::posting::{
    self, CommitReceipt, CommitRequest, DocumentFilter, DocumentId, DocumentType, DocumentView, ProvenanceFacts,
};
use aurion_l2_subledger::open_items;
use aurion_l3_jurisdiction::unified_overlay::{self, OverlaySwitches, SettlementFacts};

use super::args::{LaterFeaturesArgs, PostFxRealisationArgs, PostRevaluationArgs};
use super::handlers::{READERS, WRITERS, add, touches_restricted};
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::{self, ActFacts, LaterFeatures, Session, later_feature_on};

/// The later-horizon switches of the session's vault: each overlay feature the Owner turned
/// on as a later feature (`VaultSettingChange::LaterFeature`, off by default).
pub(super) fn overlay_switches(session: &Session) -> Result<OverlaySwitches, CommandError> {
    Ok(OverlaySwitches {
        multi_currency: later_feature_on(session, "multi_currency")?,
        unified: later_feature_on(session, "unified")?,
        multi_book: later_feature_on(session, "multi_book")?,
        revaluation: later_feature_on(session, "fx_revaluation")?,
    })
}

fn later_features(
    session: &mut Session,
    _arguments: LaterFeaturesArgs,
    _clock: &dyn Clock,
) -> Result<LaterFeatures, CommandError> {
    let switches = overlay_switches(session)?;
    Ok(LaterFeatures {
        multi_currency: switches.multi_currency,
        unified: switches.unified,
        revaluation: switches.revaluation,
        multi_book: switches.multi_book,
    })
}

fn posted(session: &Session, document: DocumentId) -> Result<DocumentView, CommandError> {
    posting::posted_document(session.connection(), session.book_id(), document)?
        .ok_or(CommandError::Ledger(LedgerError::NotFound))
}

fn post_fx_realisation(
    session: &mut Session,
    arguments: PostFxRealisationArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let (today, utc) = (clock.today(), clock.now());
    let switches = overlay_switches(session)?;
    let (settled, paying) = (posted(session, arguments.settled)?, posted(session, arguments.paying)?);
    let (allocated_minor, date) = open_items::settlement(session.connection(), arguments.paying, arguments.settled)?
        .ok_or_else(|| CommandError::Other("NotAllocated".to_owned()))?;
    // The control account is the one account both documents post to.
    let shared: Vec<_> = settled
        .intent
        .postings
        .iter()
        .map(|line| line.account_id)
        .filter(|account| paying.intent.postings.iter().any(|line| line.account_id == *account))
        .collect();
    let Some(&control_account) = shared.first() else {
        return Err(CommandError::ShapeInvalid);
    };
    if shared.iter().any(|account| *account != control_account) {
        return Err(CommandError::ShapeInvalid);
    }
    // One live realisation per pair: a second would count the difference twice.
    let tag = unified_overlay::realisation_tag(&settled, &paying);
    let filter = DocumentFilter {
        book_id: session.book_id(),
        document_type: Some(DocumentType::FxRealisation),
        journal_code: None,
        range: None,
    };
    if posting::list_documents(session.connection(), &filter)?
        .iter()
        .any(|view| view.reversed_by.is_none() && view.intent.header.narrative.ends_with(&tag))
    {
        return Err(CommandError::Other("AlreadyRealised".to_owned()));
    }
    let facts = SettlementFacts {
        settled,
        paying,
        control_account,
        difference_account: arguments.difference_account,
        allocated_minor,
        date,
    };
    let intent = unified_overlay::fx_realisation(switches, &facts).map_err(|error| match error {
        unified_overlay::OverlayError::Ledger(error) => CommandError::Ledger(error),
        other => CommandError::Other(other.code().to_owned()),
    })?;
    let mut act = ActFacts::of(CommandName::PostFxRealisation);
    act.restricted_equity = touches_restricted(session, &[control_account, arguments.difference_account])?;
    permissions::authorize_act(session, &act)?;
    let (ledger, actor) = session.parts();
    let intent = posting::validate(ledger, intent, today)?;
    Ok(posting::commit(
        ledger,
        CommitRequest {
            intent,
            provenance: ProvenanceFacts::authored(actor, utc),
        },
        actor,
        &arguments.idempotency_key,
        utc,
    )?)
}

/// Posts the period-end revaluation of monetary open items and, in the same unit, its reversal
/// dated the next day, so a later realisation still measures from each document's own rate.
fn post_revaluation(
    session: &mut Session,
    arguments: PostRevaluationArgs,
    clock: &dyn Clock,
) -> Result<CommitReceipt, CommandError> {
    let (today, utc) = (clock.today(), clock.now());
    let switches = overlay_switches(session)?;
    let intent = unified_overlay::revaluation(session.connection(), switches, arguments.date, arguments.difference_account)
        .map_err(|error| match error {
            unified_overlay::OverlayError::Ledger(error) => CommandError::Ledger(error),
            other => CommandError::Other(other.code().to_owned()),
        })?;
    let accounts: Vec<_> = intent.postings.iter().map(|line| line.account_id).collect();
    let mut act = ActFacts::of(CommandName::PostRevaluation);
    act.restricted_equity = touches_restricted(session, &accounts)?;
    permissions::authorize_act(session, &act)?;
    let next_day = arguments.date.add_days(1).ok_or(CommandError::ShapeInvalid)?;
    let (ledger, actor) = session.parts();
    let intent = posting::validate(ledger, intent, today)?;
    let request = CommitRequest {
        intent,
        provenance: ProvenanceFacts::authored(actor, utc),
    };
    let (posted, _reversal) = posting::commit_reversing(ledger, request, next_day, actor, &arguments.idempotency_key, utc)?;
    Ok(posted)
}

/// Registers the multi-currency posting handlers.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::PostFxRealisation, WRITERS, post_fx_realisation)?;
    add(commands, CommandName::PostRevaluation, WRITERS, post_revaluation)?;
    add(commands, CommandName::LaterFeatures, READERS, later_features)
}
