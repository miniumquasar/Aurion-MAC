//! `l5.close.build_checklist`: every item is computed from stored data and the inputs the L4
//! command supplies; nothing is ticked by hand and nothing is written.

use aurion_l1_ledger::audit::{self, AuditAction, AuditFilter, AuditRange};
use aurion_l1_ledger::chart::{self, AccountFlag, ChartFilter};
use aurion_l1_ledger::journal::list_manual_journal_drafts;
use aurion_l1_ledger::period::{self, StatutoryPeriodFilter, StatutoryPeriodState};
use aurion_l1_ledger::posting::{
    DateRange, DocumentFilter, DocumentType, PeriodSelector, list_documents, trial_balance,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, UtcTimestamp};
use aurion_l2_subledger::DocumentError;
use aurion_l2_subledger::documents::list_document_drafts;
use aurion_l2_subledger::matching::{ReconciliationState, list_reconciliations};
use aurion_l2_subledger::open_items::{
    OpenItemQuery, OpenItemSide, control_as_of, list_open_items,
};
use aurion_money::parse;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{Checklist, ChecklistItem, CloseMonth, EvidenceRow, ItemStatus, item_ids};

/// What L4 knows that the ledger does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseInputs {
    /// The time of the request.
    pub now: UtcTimestamp,
    /// The newest backup may be this many days old.
    pub backup_max_age_days: i64,
    /// How the last closing snapshot went.
    pub snapshot: SnapshotStatus,
    /// The items and flags the vault's pack declares.
    pub rules: Vec<PackRule>,
    /// The settings of the vault's pinned cartridge, by the pack's key names; empty when
    /// the vault pins none.
    pub configuration: aurion_cartridge_api::ConfigurationValues,
}

/// The last closing snapshot of the vault, as L4 keeps it outside the vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
#[ts(export)]
pub enum SnapshotStatus {
    /// The vault was never closed here, or nothing was kept.
    NoRecord,
    /// The last close wrote its snapshot.
    Succeeded,
    /// The last close did not; the text says why.
    Failed(String),
}

/// One checklist rule of a pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackRule {
    /// The item id the pack gives it.
    pub item_id: String,
    /// One of the five closed kinds.
    pub kind: String,
    /// The text key shown with it; for the two flags it is the legal note.
    pub label_key: String,
    /// The kind's parameters, when it has any.
    pub params: Option<serde_json::Value>,
}

/// Why a checklist or a close could not be made.
#[derive(Debug)]
pub enum CloseError {
    /// An L1 error passed through.
    Ledger(LedgerError),
    /// An L2 error passed through.
    Document(DocumentError),
}

impl CloseError {
    /// The error code.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            CloseError::Ledger(error) => error.code().to_owned(),
            CloseError::Document(error) => error.code().to_owned(),
        }
    }
}

impl From<LedgerError> for CloseError {
    fn from(error: LedgerError) -> Self {
        CloseError::Ledger(error)
    }
}

impl From<DocumentError> for CloseError {
    fn from(error: DocumentError) -> Self {
        CloseError::Document(error)
    }
}

/// The kind of a pack rule that attaches a legal note to the unallocated-items item.
pub const KIND_UNALLOCATED: &str = "UnallocatedPayment";
/// The kind of a pack rule that attaches a note to the Tax-account journals item.
pub const KIND_TAX_JOURNALS: &str = "ManualJournalOnTaxAccount";

fn row(object_ref: String, note: String, amount_minor: Option<i64>) -> EvidenceRow {
    EvidenceRow {
        object_ref,
        note,
        amount_minor,
    }
}

fn item(id: &str, failing: bool, evidence: Vec<EvidenceRow>) -> ChecklistItem {
    let status = if failing {
        ItemStatus::Fail
    } else {
        ItemStatus::Pass
    };
    ChecklistItem {
        id: id.to_owned(),
        status,
        evidence,
    }
}

/// An item that is listed for review when it has rows and passes when it has none.
fn listed(id: &str, evidence: Vec<EvidenceRow>) -> ChecklistItem {
    let status = if evidence.is_empty() {
        ItemStatus::Pass
    } else {
        ItemStatus::Review
    };
    ChecklistItem {
        id: id.to_owned(),
        status,
        evidence,
    }
}

fn note_of(inputs: &CloseInputs, kind: &str) -> String {
    inputs
        .rules
        .iter()
        .find(|rule| rule.kind == kind)
        .map(|rule| rule.label_key.clone())
        .unwrap_or_default()
}

fn beginning() -> Result<Date, LedgerError> {
    Date::from_ymd(1, 1, 1).ok_or(LedgerError::ShapeInvalid)
}

/// `l5.close.build_checklist`: the checklist of `month`. Reads only.
pub fn build_checklist(
    ledger: &LedgerConnection,
    month: CloseMonth,
    inputs: &CloseInputs,
) -> Result<Checklist, CloseError> {
    let book = chart::book(ledger)?;
    let first = month.first_day();
    let last = month.last_day();
    let until_end = PeriodSelector::Range(DateRange {
        start: beginning()?,
        end: last,
    });
    let balances = trial_balance(ledger, book.book_id, &until_end)?;

    let mut items = vec![
        bank_reconciled(ledger, last, &balances)?,
        no_drafts(ledger, book.book_id, first, last)?,
        control_equals_open_items(ledger, last)?,
        unallocated(ledger, last, inputs)?,
        suspense_zero(ledger, &balances)?,
        trial_balance_and_chain(ledger, &balances)?,
        tax_manual_journals(ledger, book.book_id, first, last, inputs)?,
        statutory_period(ledger, book.book_id, first, last)?,
        backup_age(ledger, inputs)?,
        closing_snapshot(inputs),
    ];
    items.extend(super::rules::pack_items(
        ledger,
        book.book_id,
        first,
        last,
        inputs,
    )?);
    items.extend(turnover_watch(ledger, last, inputs)?);
    items.extend(return_reviews(ledger, last, inputs)?);
    Ok(Checklist::new(month, items))
}

/// The pinned cartridge's turnover watch (Germany's small-business limit): the total of the
/// calendar year to the month end against the limit in force. Over the limit it is listed
/// for review; a limit that cannot be read fails rather than passing by silence (D-106).
fn turnover_watch(
    ledger: &LedgerConnection,
    last: Date,
    inputs: &CloseInputs,
) -> Result<Option<ChecklistItem>, CloseError> {
    use aurion_l3_jurisdiction::report_maps::{ReturnError, turnover_watch};
    use aurion_l3_jurisdiction::tax_module::PinnedTaxDeterminer;
    let Some(determiner) = PinnedTaxDeterminer::load(ledger, inputs.configuration.clone())? else {
        return Ok(None);
    };
    let figure = turnover_watch(ledger, &determiner, last).map_err(|error| match error {
        ReturnError::Ledger(error) => error,
        _ => LedgerError::ShapeInvalid,
    })?;
    let Some(figure) = figure else {
        return Ok(None);
    };
    let mut evidence = vec![row(
        format!("watch:{}", figure.item_id),
        figure.note,
        Some(figure.total_minor),
    )];
    let status = match figure.limit_minor {
        Some(limit) => {
            evidence.push(row(
                format!("limit:{}", figure.item_id),
                "the limit in force at the month end".to_owned(),
                Some(limit),
            ));
            if figure.total_minor > limit { ItemStatus::Review } else { ItemStatus::Pass }
        }
        None => ItemStatus::Fail,
    };
    Ok(Some(ChecklistItem {
        id: figure.item_id,
        status,
        evidence,
    }))
}

/// What the cartridge asks to have reviewed on the return drafts of the periods that end in
/// the month (S29: tax booked on documents against the tax of the return), and about the
/// recapitulative statement (S25).
fn return_reviews(
    ledger: &LedgerConnection,
    last: Date,
    inputs: &CloseInputs,
) -> Result<Vec<ChecklistItem>, CloseError> {
    use aurion_l3_jurisdiction::report_maps::{ReturnError, period_reviews, recap_reviews};
    use aurion_l3_jurisdiction::tax_module::PinnedTaxDeterminer;
    let Some(determiner) = PinnedTaxDeterminer::load(ledger, inputs.configuration.clone())? else {
        return Ok(Vec::new());
    };
    let first = Date::from_ymd(last.year(), last.month(), 1).ok_or(LedgerError::ShapeInvalid)?;
    let ledger_error = |error| match error {
        ReturnError::Ledger(error) => error,
        _ => LedgerError::ShapeInvalid,
    };
    let mut reviews = period_reviews(ledger, &determiner, first, last).map_err(ledger_error)?;
    reviews.extend(recap_reviews(ledger, &determiner, first, last).map_err(ledger_error)?);
    Ok(reviews
        .into_iter()
        .map(|figure| ChecklistItem {
            status: if figure.pass { ItemStatus::Pass } else { ItemStatus::Review },
            evidence: vec![row(format!("return:{}", figure.item_id), figure.note, Some(figure.value_minor))],
            id: figure.item_id,
        })
        .collect())
}

fn bank_reconciled(
    ledger: &LedgerConnection,
    last: Date,
    balances: &aurion_l1_ledger::posting::TrialBalance,
) -> Result<ChecklistItem, CloseError> {
    let banks = chart::list_accounts(
        ledger,
        &ChartFilter {
            account_type: None,
            flags: Some([AccountFlag::ControlBank].into_iter().collect()),
            active: None,
        },
    )?;
    let mut evidence = Vec::new();
    for bank in banks {
        // A bank account with nothing posted up to the month end has nothing to reconcile.
        if !balances
            .rows
            .iter()
            .any(|row| row.account_id == bank.account_id)
        {
            continue;
        }
        let latest = list_reconciliations(ledger, bank.account_id)?
            .into_iter()
            .filter(|status| {
                status.state == ReconciliationState::Finalised && status.superseded_by.is_none()
            })
            .map(|status| status.statement_date)
            .max();
        if latest.is_none_or(|date| date < last) {
            let how = latest.map_or_else(|| "never".to_owned(), |date| date.to_string());
            evidence.push(row(
                format!("account:{}", bank.account_id),
                format!("{} reconciled to {how}", bank.code),
                None,
            ));
        }
    }
    Ok(item(
        item_ids::BANK_RECONCILED,
        !evidence.is_empty(),
        evidence,
    ))
}

fn no_drafts(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
) -> Result<ChecklistItem, CloseError> {
    let within = |date: Date| date >= first && date <= last;
    let mut evidence = Vec::new();
    for draft in list_manual_journal_drafts(ledger, book)? {
        if within(draft.input.dates.date) {
            evidence.push(row(
                format!("manual_journal_draft:{}", draft.draft_id),
                format!("dated {}", draft.input.dates.date),
                None,
            ));
        }
    }
    for draft in list_document_drafts(ledger)? {
        if within(draft.input.dates.date) {
            evidence.push(row(
                format!("draft:{}", draft.draft_id),
                format!("dated {}", draft.input.dates.date),
                None,
            ));
        }
    }
    Ok(item(item_ids::NO_DRAFTS, !evidence.is_empty(), evidence))
}

fn control_equals_open_items(
    ledger: &LedgerConnection,
    last: Date,
) -> Result<ChecklistItem, CloseError> {
    let mut evidence = Vec::new();
    for (side, name) in [
        (OpenItemSide::Receivable, "receivables"),
        (OpenItemSide::Payable, "payables"),
    ] {
        let figures = control_as_of(ledger, side, last)?;
        if !figures.matches() {
            evidence.push(row(
                format!("control:{name}"),
                format!(
                    "control {} open items {}",
                    figures.control_minor, figures.open_items_minor
                ),
                Some(
                    figures
                        .control_minor
                        .saturating_sub(figures.open_items_minor),
                ),
            ));
        }
    }
    Ok(item(
        item_ids::CONTROL_EQUALS_OPEN_ITEMS,
        !evidence.is_empty(),
        evidence,
    ))
}

fn unallocated(
    ledger: &LedgerConnection,
    last: Date,
    inputs: &CloseInputs,
) -> Result<ChecklistItem, CloseError> {
    let note = note_of(inputs, KIND_UNALLOCATED);
    let mut evidence = Vec::new();
    for side in [OpenItemSide::Receivable, OpenItemSide::Payable] {
        let query = OpenItemQuery {
            side,
            contact_id: None,
            as_of: Some(last),
        };
        for open in list_open_items(ledger, &query)? {
            if !matches!(
                open.document_type,
                DocumentType::CustomerReceipt | DocumentType::SupplierPayment
            ) {
                continue;
            }
            let amount = parse(&open.open).map_err(|_| LedgerError::ShapeInvalid)?;
            evidence.push(row(
                format!("document:{}", open.document_id),
                format!("{}-{} {note}", open.journal_code, open.number)
                    .trim()
                    .to_owned(),
                Some(amount.minor),
            ));
        }
    }
    Ok(listed(item_ids::UNALLOCATED, evidence))
}

fn suspense_zero(
    ledger: &LedgerConnection,
    balances: &aurion_l1_ledger::posting::TrialBalance,
) -> Result<ChecklistItem, CloseError> {
    let suspense = chart::list_accounts(
        ledger,
        &ChartFilter {
            account_type: None,
            flags: Some([AccountFlag::Suspense].into_iter().collect()),
            active: None,
        },
    )?;
    let mut evidence = Vec::new();
    for account in suspense {
        let balance = balances
            .rows
            .iter()
            .find(|row| row.account_id == account.account_id)
            .map_or(0, |row| row.balance.minor);
        if balance != 0 {
            evidence.push(row(
                format!("account:{}", account.account_id),
                format!("{} holds a balance", account.code),
                Some(balance),
            ));
        }
    }
    Ok(item(
        item_ids::SUSPENSE_ZERO,
        !evidence.is_empty(),
        evidence,
    ))
}

fn trial_balance_and_chain(
    ledger: &LedgerConnection,
    balances: &aurion_l1_ledger::posting::TrialBalance,
) -> Result<ChecklistItem, CloseError> {
    let mut evidence = Vec::new();
    if balances.total.minor != 0 {
        evidence.push(row(
            "trial_balance".to_owned(),
            "the trial balance does not sum to zero".to_owned(),
            Some(balances.total.minor),
        ));
    }
    let chain = audit::verify_chain(ledger, &AuditRange::ALL)?;
    if !chain.ok {
        evidence.push(row(
            chain
                .first_bad_seq
                .map_or_else(|| "audit".to_owned(), |seq| format!("audit_event:{seq}")),
            "the audit chain does not verify".to_owned(),
            None,
        ));
    }
    Ok(item(
        item_ids::TRIAL_BALANCE_AND_CHAIN,
        !evidence.is_empty(),
        evidence,
    ))
}

fn tax_manual_journals(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
    inputs: &CloseInputs,
) -> Result<ChecklistItem, CloseError> {
    let note = note_of(inputs, KIND_TAX_JOURNALS);
    let tax: Vec<_> = chart::list_accounts(
        ledger,
        &ChartFilter {
            account_type: None,
            flags: Some([AccountFlag::ControlTax].into_iter().collect()),
            active: None,
        },
    )?
    .into_iter()
    .map(|account| account.account_id)
    .collect();
    let documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book,
            document_type: Some(DocumentType::ManualJournal),
            journal_code: None,
            range: Some(DateRange {
                start: first,
                end: last,
            }),
        },
    )?;
    let mut evidence = Vec::new();
    for document in documents {
        let amount: i128 = document
            .intent
            .postings
            .iter()
            .filter(|posting| tax.contains(&posting.account_id))
            .map(|posting| i128::from(posting.amount_minor))
            .sum();
        let touches = document
            .intent
            .postings
            .iter()
            .any(|posting| tax.contains(&posting.account_id));
        if touches {
            evidence.push(row(
                format!("document:{}", document.document_id),
                format!("{}-{} {note}", document.journal_code, document.number)
                    .trim()
                    .to_owned(),
                i64::try_from(amount).ok(),
            ));
        }
    }
    Ok(listed(item_ids::TAX_MANUAL_JOURNALS, evidence))
}

fn statutory_period(
    ledger: &LedgerConnection,
    book: aurion_l1_ledger::posting::BookId,
    first: Date,
    last: Date,
) -> Result<ChecklistItem, CloseError> {
    let periods = period::list_statutory_periods(
        ledger,
        &StatutoryPeriodFilter {
            book_id: book,
            obligation: None,
            containing: None,
            state: None,
        },
    )?;
    let mut evidence = Vec::new();
    for statutory in periods {
        if statutory.end >= first
            && statutory.end <= last
            && statutory.state == StatutoryPeriodState::Open
        {
            evidence.push(row(
                format!("statutory_period:{}", statutory.statutory_period_id),
                format!(
                    "{} {} ends {} and is still Open",
                    statutory.obligation, statutory.code, statutory.end
                ),
                None,
            ));
        }
    }
    Ok(item(
        item_ids::STATUTORY_PERIOD,
        !evidence.is_empty(),
        evidence,
    ))
}

fn backup_age(
    ledger: &LedgerConnection,
    inputs: &CloseInputs,
) -> Result<ChecklistItem, CloseError> {
    let filter = AuditFilter {
        actions: Some(vec![AuditAction::new("BACKUP_MADE")?]),
        object_ref: None,
    };
    let newest = audit::list_events(ledger, &filter)?
        .into_iter()
        .map(|event| event.utc)
        .max();
    let mut evidence = Vec::new();
    match newest {
        None => evidence.push(row(
            "backup".to_owned(),
            "no backup has been made".to_owned(),
            None,
        )),
        Some(at) => {
            let age_days = inputs
                .now
                .unix_seconds()
                .saturating_sub(at.unix_seconds())
                .div_euclid(86_400);
            if age_days > inputs.backup_max_age_days {
                evidence.push(row(
                    "backup".to_owned(),
                    format!(
                        "the newest backup is {age_days} days old (limit {})",
                        inputs.backup_max_age_days
                    ),
                    Some(age_days),
                ));
            }
        }
    }
    Ok(item(item_ids::BACKUP_AGE, !evidence.is_empty(), evidence))
}

fn closing_snapshot(inputs: &CloseInputs) -> ChecklistItem {
    match &inputs.snapshot {
        SnapshotStatus::Failed(detail) => item(
            item_ids::CLOSING_SNAPSHOT,
            true,
            vec![row("snapshot".to_owned(), detail.clone(), None)],
        ),
        SnapshotStatus::NoRecord | SnapshotStatus::Succeeded => {
            item(item_ids::CLOSING_SNAPSHOT, false, Vec::new())
        }
    }
}
