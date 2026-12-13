//! The handlers of the S12 commands: tracking categories and values, and the opening
//! trial balance import. Each takes the book from the session, the date and the time from
//! the clock and calls the kernel function it is named after; none does arithmetic on
//! money. The role check by command name is `l4.permissions`; `authorize_act` runs here
//! after the facts are read and before any write (D-170).

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::{self, AccountId, TrackingCategory};
use aurion_l1_ledger::posting::ProvenanceFacts;
use aurion_l2_subledger::documents;

use super::args::{ListTrackingArgs, SaveTrackingArgs};
use super::handlers::{READERS, WRITERS, add};
use super::{Clock, CommandError, CommandName, Commands};
use crate::import::ImportMode;
use crate::import_opening::{self, ImportOpeningBalancesArgs, OpeningImportResult};
use crate::permissions::{self, ActFacts, Session};

fn save_tracking(
    session: &mut Session,
    arguments: SaveTrackingArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(chart::save_tracking(ledger, &arguments.tracking, actor, utc)?)
}

fn list_tracking(
    session: &mut Session,
    _arguments: ListTrackingArgs,
    _clock: &dyn Clock,
) -> Result<Vec<TrackingCategory>, CommandError> {
    Ok(chart::list_tracking(session.connection())?)
}

/// Whether any of `accounts` carries the restricted-equity flag (D-170).
fn touches_restricted(session: &Session, accounts: &[AccountId]) -> Result<bool, CommandError> {
    let all = chart::list_accounts(session.connection(), &chart::ChartFilter::default())?;
    Ok(accounts.iter().any(|id| {
        all.iter().any(|account| {
            account.account_id == *id && account.flags.contains(&chart::AccountFlag::RestrictedEquity)
        })
    }))
}

/// `l4.import.import_opening_balances`: reads the file under the mapping. A file with any
/// row error stores nothing and lists its errors. Preview adds the totals and whether they
/// balance; Commit posts the OpeningBalance document in journal OB, and refuses a file whose
/// debits and credits differ with `Unbalanced`.
fn import_opening_balances(
    session: &mut Session,
    arguments: ImportOpeningBalancesArgs,
    clock: &dyn Clock,
) -> Result<OpeningImportResult, CommandError> {
    let request = &arguments.import;
    let read = import_opening::read_opening(session, request)?;
    let lines = u64::try_from(read.input.lines.len()).unwrap_or(u64::MAX);
    let mut result = OpeningImportResult {
        digest: None,
        lines,
        skipped_zero: read.skipped_zero,
        debit_total: None,
        credit_total: None,
        balanced: false,
        opening_exists: documents::has_live_opening(session.connection())
            .map_err(|error| CommandError::Other(error.code().to_owned()))?,
        entity_name: chart::book(session.connection())?.entity_name,
        earlier_documents: documents::documents_dated_before(session.connection(), read.input.date)
            .map_err(|error| CommandError::Other(error.code().to_owned()))?,
        errors: read.errors,
        document: None,
    };
    if !result.errors.is_empty() {
        return Ok(result);
    }
    let digest = crate::import::digest_of(&read.input)?;
    result.digest = Some(digest.clone());
    let (debit, credit) = documents::opening_totals(session.connection(), &read.input)
        .map_err(|error| CommandError::Other(error.code().to_owned()))?;
    result.balanced = debit == credit;
    result.debit_total = Some(debit);
    result.credit_total = Some(credit);
    if result.balanced && lines > 0 {
        // The builder's own checks (a contact on every receivable line, one account per
        // line) run on a Preview too, so a file that would be refused is refused now.
        documents::build_opening(session.connection(), &read.input)
            .map_err(|error| CommandError::Other(error.code().to_owned()))?;
    }
    match request.mode {
        ImportMode::Preview => Ok(result),
        ImportMode::Commit => {
            crate::import::check_preview(request.preview_digest.as_deref(), &digest)?;
            if !result.balanced {
                return Err(CommandError::Other("Unbalanced".to_owned()));
            }
            let accounts: Vec<AccountId> = read.input.lines.iter().map(|line| line.account_id).collect();
            let mut facts = ActFacts::of(CommandName::ImportOpeningBalances);
            facts.restricted_equity = touches_restricted(session, &accounts)?;
            permissions::authorize_act(session, &facts)?;
            let (today, utc) = (clock.today(), clock.now());
            let (ledger, actor) = session.parts();
            let provenance = ProvenanceFacts::authored(actor, utc);
            let receipt = documents::post_opening(
                ledger,
                &read.input,
                &provenance,
                actor,
                &arguments.idempotency_key,
                utc,
                today,
            )
            .map_err(|error| CommandError::Other(error.code().to_owned()))?;
            result.document = Some(receipt);
            Ok(result)
        }
    }
}

/// Registers the handlers of S12.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::SaveTracking, WRITERS, save_tracking)?;
    add(commands, CommandName::ListTracking, READERS, list_tracking)?;
    add(
        commands,
        CommandName::ImportOpeningBalances,
        WRITERS,
        import_opening_balances,
    )
}
