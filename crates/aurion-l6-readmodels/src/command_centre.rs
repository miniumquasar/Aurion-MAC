//! `l6.command_centre.command_centre`: what needs a person today. Cash, the result of the month and
//! of the fiscal year so far, the close checks of the month (the Close screen's own inputs) and the
//! work waiting for a person, all read from the books as they stand. Money is the ledger's own sums
//! in whole minor units, written by the kernel and never divided; counts are printed, never
//! computed with. Nothing is written, posted or drafted.
//!
//! `client_status` is a cut of the same figures for the practice console: the open vault only,
//! read live and never kept outside it.

use aurion_l1_ledger::audit::{self, AuditAction, AuditFilter};
use aurion_l1_ledger::chart::{AccountFlag, ChartFilter, book, list_accounts};
use aurion_l1_ledger::journal::list_manual_journal_drafts;
use aurion_l1_ledger::period::{
    FiscalYearView, StatutoryPeriodFilter, StatutoryPeriodState, StatutoryPeriodView,
    list_fiscal_years, list_statutory_periods, lock_date,
};
use aurion_l1_ledger::posting::{BookId, DateRange, PeriodSelector, profit_and_loss};
use aurion_l1_ledger::{Date, LedgerConnection};
use aurion_l2_subledger::documents::{list_document_drafts, money_text};
use aurion_l2_subledger::matching::{MatchState, StatementLineFilter, list_statement_lines};
use aurion_l4_practice::commands::{Clock, CommandError};
use aurion_l4_practice::permissions::Session;
use aurion_l5_review::close::{Checklist, CloseMonth, ItemStatus, build_checklist, inputs_of};
use aurion_l5_review::matcher::list_match_proposals;
use aurion_l5_review::proposal::{ProposalError, list_queue};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::cash_flow::cash_at;

/// `command_centre`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CommandCentreArgs {}

/// The screen where a person does the waiting work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum WaitingScreen {
    /// The proposal queue.
    Proposals,
    /// Bank reconciliation.
    Reconcile,
    /// Manual journals.
    Journal,
    /// Statutory periods.
    Statutory,
}

/// One kind of work waiting for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WaitingRow {
    /// `coding_proposals`, `match_proposals`, `unmatched_lines`, `journal_drafts` or
    /// `statutory_overdue`.
    pub id: String,
    /// What the work is, in plain words.
    pub label: String,
    /// How many are waiting.
    pub count: u32,
    /// The screen where a person does it.
    pub screen: WaitingScreen,
}

/// The answer of `command_centre`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CommandCentreView {
    /// The date read, `YYYY-MM-DD`.
    pub today: String,
    /// The base currency.
    pub currency: String,
    /// Cash at the end of today.
    pub cash: String,
    /// The result from the first of the month to today, profit positive.
    pub month_result: String,
    /// The first day of the fiscal year that holds today; null when none does.
    pub year_from: Option<String>,
    /// The result from `year_from` to today; null with `year_from`.
    pub year_result: Option<String>,
    /// The month of the close checks, `YYYY-MM`.
    pub close_month: String,
    /// How many checks pass.
    pub checks_passed: u32,
    /// How many are listed for review.
    pub checks_review: u32,
    /// How many checks there are.
    pub checks_total: u32,
    /// The ids of the failing checks, in checklist order.
    pub failing: Vec<String>,
    /// The five kinds of waiting work, always in the same order.
    pub waiting: Vec<WaitingRow>,
}

/// `client_status`: no arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ClientStatusArgs {}

/// The answer of `client_status`: the open client's figures, read when asked. No amount, name or
/// ledger text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ClientStatusView {
    /// When they were read, `YYYY-MM-DDTHH:MM:SSZ`.
    pub read_at: String,
    /// The lock date, `YYYY-MM-DD`; null when none is set.
    pub lock_date: Option<String>,
    /// The month of the close checks, the one holding today, `YYYY-MM`.
    pub close_month: String,
    /// How many checks pass.
    pub checks_passed: u32,
    /// How many checks there are.
    pub checks_total: u32,
    /// Codings in the proposal queue and pending match proposals.
    pub open_proposals: u32,
    /// Manual journal drafts and document drafts not posted.
    pub unposted_drafts: u32,
    /// The day of the newest backup, `YYYY-MM-DD`; null when none was made.
    pub last_backup: Option<String>,
    /// Every check that does not pass, every open proposal and every unposted draft.
    pub attention: u32,
}

pub(crate) fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The first day of the fiscal year that holds `today`.
fn year_start(years: &[FiscalYearView], today: Date) -> Option<Date> {
    years
        .iter()
        .find(|year| year.start <= today && today <= year.end)
        .map(|year| year.start)
}

/// The statutory periods still Open after their last day; one ending today is not yet past it.
fn overdue(periods: &[StatutoryPeriodView], today: Date) -> u32 {
    count(
        periods
            .iter()
            .filter(|period| period.state == StatutoryPeriodState::Open && period.end < today)
            .count(),
    )
}

struct Progress {
    passed: u32,
    review: u32,
    total: u32,
    failing: Vec<String>,
}

/// A Review item is neither passed nor failing; the failing ids are the close's own.
fn progress(checklist: &Checklist) -> Progress {
    let items = &checklist.items;
    let with = |status: ItemStatus| {
        count(items.iter().filter(|item| item.status == status).count())
    };
    Progress {
        passed: with(ItemStatus::Pass),
        review: with(ItemStatus::Review),
        total: count(items.len()),
        failing: checklist.failing().into_iter().map(str::to_owned).collect(),
    }
}

/// Every check that does not pass (failing or for review), every open proposal, every unposted
/// draft.
fn attention(progress: &Progress, proposals: u32, drafts: u32) -> u32 {
    progress
        .total
        .saturating_sub(progress.passed)
        .saturating_add(proposals)
        .saturating_add(drafts)
}

/// The profit and loss result from `from` to `to`, as the kernel writes it.
fn result_text(
    ledger: &LedgerConnection,
    book_id: BookId,
    from: Date,
    to: Date,
) -> Result<String, CommandError> {
    let range = PeriodSelector::Range(DateRange {
        start: from,
        end: to,
    });
    Ok(profit_and_loss(ledger, book_id, &range)?
        .lines
        .into_iter()
        .find(|line| line.cell.row_key == "result")
        .map(|line| line.display.text)
        .unwrap_or_default())
}

fn row(id: &str, label: &str, count: u32, screen: WaitingScreen) -> WaitingRow {
    WaitingRow {
        id: id.to_owned(),
        label: label.to_owned(),
        count,
        screen,
    }
}

fn waiting(
    ledger: &LedgerConnection,
    book_id: BookId,
    today: Date,
) -> Result<Vec<WaitingRow>, CommandError> {
    let proposal = |error: ProposalError| CommandError::Other(error.code());
    // shortcut: counts by listing every pending proposal; use a COUNT query if the queue grows
    // large.
    let coding = list_queue(ledger).map_err(proposal)?.len();
    let matches = list_match_proposals(ledger, Some("pending"))
        .map_err(proposal)?
        .len();
    let banks = list_accounts(
        ledger,
        &ChartFilter {
            account_type: None,
            flags: Some([AccountFlag::ControlBank].into_iter().collect()),
            active: None,
        },
    )?;
    let unmatched = banks
        .iter()
        .map(|bank| {
            let filter = StatementLineFilter {
                bank_account: bank.account_id,
                state: MatchState::Unmatched,
            };
            list_statement_lines(ledger, &filter).map(|lines| lines.len())
        })
        .sum::<Result<usize, _>>()?;
    let drafts = list_manual_journal_drafts(ledger, book_id)?.len();
    let periods = list_statutory_periods(
        ledger,
        &StatutoryPeriodFilter {
            book_id,
            obligation: None,
            containing: None,
            state: None,
        },
    )?;
    Ok(vec![
        row(
            "coding_proposals",
            "Codings proposed for bank lines",
            count(coding),
            WaitingScreen::Proposals,
        ),
        row(
            "match_proposals",
            "Matches proposed between bank lines and postings",
            count(matches),
            WaitingScreen::Proposals,
        ),
        row(
            "unmatched_lines",
            "Bank lines not matched yet",
            count(unmatched),
            WaitingScreen::Reconcile,
        ),
        row(
            "journal_drafts",
            "Journal drafts waiting to be posted",
            count(drafts),
            WaitingScreen::Journal,
        ),
        row(
            "statutory_overdue",
            "Statutory periods open past their end",
            overdue(&periods, today),
            WaitingScreen::Statutory,
        ),
    ])
}

/// `l6.command_centre.command_centre` on the clock's date. Writes nothing.
///
/// # Errors
/// A kernel error, or `Other` with the code of the checklist or proposal error.
pub fn command_centre(
    session: &Session,
    clock: &dyn Clock,
) -> Result<CommandCentreView, CommandError> {
    let today = clock.today().0;
    let ledger = session.connection();
    let book = book(ledger)?;
    let book_id = book.book_id;
    let year_from = year_start(&list_fiscal_years(ledger, book_id)?.years, today);
    let year_result = year_from
        .map(|start| result_text(ledger, book_id, start, today))
        .transpose()?;
    let month = CloseMonth::containing(today);
    let checklist = build_checklist(ledger, month, &inputs_of(session, clock)?)
        .map_err(|error| CommandError::Other(error.code()))?;
    let progress = progress(&checklist);
    Ok(CommandCentreView {
        today: today.to_string(),
        currency: book.base_currency.alpha3().to_owned(),
        cash: money_text(cash_at(ledger, today)?).text,
        month_result: result_text(ledger, book_id, today.month_start(), today)?,
        year_from: year_from.map(|start| start.to_string()),
        year_result,
        close_month: month.to_string(),
        checks_passed: progress.passed,
        checks_review: progress.review,
        checks_total: progress.total,
        failing: progress.failing,
        waiting: waiting(ledger, book_id, today)?,
    })
}

/// `l6.command_centre.client_status`: the open vault's figures for the practice console, on the
/// clock's date. Writes nothing.
///
/// # Errors
/// A kernel error, or `Other` with the code of the checklist, proposal or document error.
pub fn client_status(
    session: &Session,
    clock: &dyn Clock,
) -> Result<ClientStatusView, CommandError> {
    let today = clock.today().0;
    let ledger = session.connection();
    let book_id = session.book_id();
    let month = CloseMonth::containing(today);
    let checklist = build_checklist(ledger, month, &inputs_of(session, clock)?)
        .map_err(|error| CommandError::Other(error.code()))?;
    let progress = progress(&checklist);
    let proposal = |error: ProposalError| CommandError::Other(error.code());
    let open_proposals = count(
        list_queue(ledger).map_err(proposal)?.len()
            + list_match_proposals(ledger, Some("pending"))
                .map_err(proposal)?
                .len(),
    );
    let unposted_drafts = count(
        list_manual_journal_drafts(ledger, book_id)?.len() + list_document_drafts(ledger)?.len(),
    );
    let backups = AuditFilter {
        actions: Some(vec![AuditAction::new("BACKUP_MADE")?]),
        object_ref: None,
    };
    let last_backup = audit::list_events(ledger, &backups)?
        .into_iter()
        .map(|event| event.utc)
        .max();
    Ok(ClientStatusView {
        read_at: clock.now().to_string(),
        lock_date: lock_date(ledger, book_id)?.map(|date| date.to_string()),
        close_month: month.to_string(),
        checks_passed: progress.passed,
        checks_total: progress.total,
        open_proposals,
        unposted_drafts,
        last_backup: last_backup.map(|utc| utc.date().to_string()),
        attention: attention(&progress, open_proposals, unposted_drafts),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_l5_review::close::ChecklistItem;
    use ItemStatus::{Fail, Pass, Review};
    use StatutoryPeriodState::{Finalised, Open, Prepared};

    fn day(text: &str) -> Date {
        text.parse().expect("a date")
    }

    fn year(start: &str, end: &str) -> FiscalYearView {
        FiscalYearView {
            fiscal_year_id: "1".parse().expect("an id"),
            start: day(start),
            end: day(end),
            adjustment_period: false,
            closed: false,
        }
    }

    fn period(end: &str, state: StatutoryPeriodState) -> StatutoryPeriodView {
        StatutoryPeriodView {
            statutory_period_id: "1".parse().expect("an id"),
            obligation: "VAT".to_owned(),
            code: "Q".to_owned(),
            start: day("2029-10-01"),
            end: day(end),
            state,
        }
    }

    fn item(id: &str, status: ItemStatus) -> ChecklistItem {
        ChecklistItem {
            id: id.to_owned(),
            status,
            evidence: Vec::new(),
        }
    }

    #[test]
    fn command_centre_counts() {
        let years = [
            year("2029-04-01", "2030-03-31"),
            year("2030-04-01", "2031-03-31"),
        ];
        assert_eq!(year_start(&years, day("2030-03-31")), Some(day("2029-04-01")));
        assert_eq!(year_start(&years, day("2030-04-01")), Some(day("2030-04-01")));
        assert_eq!(year_start(&years, day("2031-04-01")), None);

        let periods = [
            period("2030-03-31", Open),
            period("2030-04-01", Open),
            period("2030-01-31", Prepared),
            period("2029-12-31", Finalised),
        ];
        assert_eq!(overdue(&periods, day("2030-04-01")), 1);

        let checklist = Checklist::new(
            CloseMonth::containing(day("2030-04-01")),
            vec![
                item("bank_reconciled", Pass),
                item("no_drafts_in_period", Review),
                item("suspense_zero", Fail),
                item("backup_age", Fail),
            ],
        );
        let progress = progress(&checklist);
        assert_eq!((progress.passed, progress.review, progress.total), (1, 1, 4));
        assert_eq!(progress.failing, ["suspense_zero", "backup_age"]);
        assert_eq!(attention(&progress, 2, 3), 8);
        assert_eq!(attention(&progress, u32::MAX, 1), u32::MAX);
    }
}
