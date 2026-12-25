//! The handler of `post_fx_realisation` (INV-X01): the realised exchange difference of a
//! foreign-currency invoice or bill and the receipt or payment allocated to it. The switch is
//! the vault's own multi-currency setup answer; L3 builds the intent and the person's command
//! posts it. No arithmetic on money here.

use aurion_l1_ledger::LedgerError;
use aurion_l1_ledger::posting::{self, CommitReceipt, CommitRequest, DocumentId, DocumentView, ProvenanceFacts};
use aurion_l2_subledger::open_items;
use aurion_l3_jurisdiction::unified_overlay::{self, OverlaySwitches, SettlementFacts};

use super::args::{PostFxRealisationArgs, ViewSetupAnswersArgs};
use super::handlers::{READERS, WRITERS, add, touches_restricted};
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::{self, ActFacts, Session, SetupAnswers, vault_setting};

/// The later-horizon switches of the session's vault. Multi-currency follows its setup
/// answer; the unified gate is on (approved G04), since a vault opts in by the Owner
/// declaring its empty book a group book. Second books stay off until they have a screen.
pub(super) fn overlay_switches(session: &Session) -> Result<OverlaySwitches, CommandError> {
    let answers = setup_answers(session)?;
    Ok(OverlaySwitches {
        multi_currency: answers.multi_currency,
        unified: true,
        multi_book: false,
    })
}

/// The newest setup answers of the vault; both no when none is stored.
fn setup_answers(session: &Session) -> Result<SetupAnswers, CommandError> {
    match vault_setting(session, "setup_answers")? {
        Some(text) => serde_json::from_str(&text).map_err(|_| CommandError::ShapeInvalid),
        None => Ok(SetupAnswers { multi_country: false, multi_currency: false }),
    }
}

fn view_setup_answers(
    session: &mut Session,
    _arguments: ViewSetupAnswersArgs,
    _clock: &dyn Clock,
) -> Result<SetupAnswers, CommandError> {
    setup_answers(session)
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

/// Registers the multi-currency posting handler.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::PostFxRealisation, WRITERS, post_fx_realisation)?;
    add(commands, CommandName::ViewSetupAnswers, READERS, view_setup_answers)
}
