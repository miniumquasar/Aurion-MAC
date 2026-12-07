//! The ledger checks of S01 and S02: INV-L01 to L05, L13, L14 and, for
//! accounts, L16 (S01), INV-L06 and L08 (S02), written from the rows of
//! 07_INVARIANTS.md section 5.
//!
//! Each check works on a fresh temporary ledger composed with a fixture
//! clock, as the built-in user of `l4.permissions`, with the current date
//! 2030-12-31 (07 section 3). It calls the kernel through the session, and
//! `l4.commands.dispatch` where a row says "Dispatch". Raw SQL goes through
//! a second connection to the same file. A check returns the first failing
//! expectation as its cause. Every commit a check makes is followed by a
//! trial balance over all dates whose total must be 0 (INV-L02: "the total
//! is 0 after every commit in every other test").
//!
//! Only the cases before a row's first "From Snn" marker exist at the slice
//! of a row, so no check reads its slice yet.

use std::collections::BTreeMap;
use std::fmt::Display;

use aurion_l1_ledger::audit::{
    self, ActorRef, AuditAction, AuditEvent, AuditEventDraft, AuditFilter, AuditRange,
    MasterDataReceipt, UserId,
};
use aurion_l1_ledger::chart::{self, AccountId, ChartFilter};
use aurion_l1_ledger::fixtures::{self, FaultPoint};
use aurion_l1_ledger::journal::{self, LineInput, ManualJournalDraftId, ManualJournalInput};
use aurion_l1_ledger::posting::{
    self, CommitReceipt, CommitRequest, CurrentDate, DateRange, Decision, DocumentDates,
    DocumentFilter, DocumentId, DocumentIntent, DocumentType, DocumentView, DrillResult,
    DrillTarget, IdempotencyKey, IntentHeader, IntentLine, Origin, PeriodSelector, PostingLine,
    PresentationSign, ProvenanceFacts, Statement,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, UtcTimestamp};
use aurion_l4_practice::commands::args::{
    BalanceSheetArgs, DrillDownArgs, ProfitAndLossArgs, SaveManualJournalDraftArgs,
};
use aurion_l4_practice::commands::{CommandError, CommandName, PostedDocumentUse};
use aurion_l4_practice::permissions::Session;
use aurion_money::MoneyText;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ffi};

use crate::compose::FreshLedger;
use crate::harness::{Binding, Slice};
use crate::test_data::{self, CH, J1, J2, J3, JournalEntry};

/// The bindings of the S01 ledger rows, joined to the binding table.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-L01",
        check: inv_l01,
    },
    Binding {
        id: "INV-L02",
        check: inv_l02,
    },
    Binding {
        id: "INV-L03",
        check: inv_l03,
    },
    Binding {
        id: "INV-L04",
        check: inv_l04,
    },
    Binding {
        id: "INV-L05",
        check: inv_l05,
    },
    Binding {
        id: "INV-L13",
        check: inv_l13,
    },
    Binding {
        id: "INV-L14",
        check: inv_l14,
    },
    Binding {
        id: "INV-L16",
        check: inv_l16,
    },
    Binding {
        id: "INV-L06",
        check: inv_l06,
    },
    Binding {
        id: "INV-L08",
        check: inv_l08,
    },
];

/// Returns the cause when the condition does not hold.
macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

/// The current date of every S01 row (07 section 3).
const CURRENT_DATE: &str = "2030-12-31";

/// The first instant of a check's clock: on the current date.
const START: &str = "2030-12-31T09:00:00Z";

pub(crate) fn date(text: &str) -> Result<Date, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a date: {error}"))
}

pub(crate) fn current() -> Result<CurrentDate, String> {
    date(CURRENT_DATE).map(CurrentDate)
}

pub(crate) fn key(text: &str) -> Result<IdempotencyKey, String> {
    IdempotencyKey::new(text).map_err(|error| format!("{text} is not a key: {error}"))
}

/// An id as the integer the schema stores.
pub(crate) fn raw_id(id: impl Display) -> Result<i64, String> {
    let text = id.to_string();
    text.parse()
        .map_err(|_| format!("the id {text} is not a whole number"))
}

/// A kernel result in a cause: the error code, or "success".
fn shown<T>(result: &Result<T, LedgerError>) -> String {
    match result {
        Ok(_) => "success".to_owned(),
        Err(error) => error.to_string(),
    }
}

/// A channel result in a cause: the error code, or "success".
fn shown_command<T>(result: &Result<T, CommandError>) -> String {
    match result {
        Ok(_) => "success".to_owned(),
        Err(error) => error.to_string(),
    }
}

/// The refusal text of the abort triggers on an insert-only table.
pub(crate) const INSERT_ONLY: &str = "insert-only";

/// Runs raw SQL that an abort trigger of the schema must refuse with
/// `refusal` in its text (SQLITE_CONSTRAINT_TRIGGER). Success, and any
/// other failure, is a cause: a foreign-key or unique error would also
/// stop the statement, but it proves nothing about the trigger.
pub(crate) fn must_abort(raw: &Connection, sql: &str, refusal: &str) -> Result<(), String> {
    match raw.execute(sql, []) {
        Ok(changed) => Err(format!(
            "raw SQL is not refused ({changed} rows changed): {sql}"
        )),
        Err(rusqlite::Error::SqliteFailure(failure, Some(message)))
            if failure.extended_code == ffi::SQLITE_CONSTRAINT_TRIGGER
                && message.contains(refusal) =>
        {
            Ok(())
        }
        Err(error) => Err(format!(
            "raw SQL is not refused by its trigger ({error}): {sql}"
        )),
    }
}

/// Every row that `sql` selects, as text, to compare a record before and
/// after an act.
pub(crate) fn dump(raw: &Connection, sql: &str) -> Result<String, String> {
    let failed = |error: rusqlite::Error| format!("{sql}: {error}");
    let mut statement = raw.prepare(sql).map_err(failed)?;
    let columns = statement.column_count();
    let mut rows = statement.query([]).map_err(failed)?;
    let mut text = String::new();
    while let Some(row) = rows.next().map_err(failed)? {
        for index in 0..columns {
            let cell = match row.get_ref(index).map_err(failed)? {
                ValueRef::Null => "NULL".to_owned(),
                ValueRef::Integer(value) => value.to_string(),
                ValueRef::Real(value) => format!("real {value:?}"),
                ValueRef::Text(value) => format!("{:?}", String::from_utf8_lossy(value)),
                ValueRef::Blob(value) => format!("blob {value:?}"),
            };
            text.push_str(&cell);
            text.push('|');
        }
        text.push('\n');
    }
    Ok(text)
}

/// The rows a posted document consists of.
fn document_rows(raw: &Connection, document: i64) -> Result<String, String> {
    let mut text = String::new();
    for table in ["l1_document", "l1_line", "l1_posting"] {
        text.push_str(&dump(
            raw,
            &format!("SELECT * FROM {table} WHERE document_id = {document} ORDER BY 2"),
        )?);
    }
    Ok(text)
}

/// The columns of `l1_document` in migration 0001, for a raw REPLACE that
/// rewrites a posted document.
const DOCUMENT_COLUMNS: &str = "document_id, book_id, journal_id, number, document_type, date, \
     adjustment, reversal, reverses_document_id, narrative, origin, source_ref, decision, \
     approved_by, approved_at, group_ref, guardrails_clear, pin_set_id, module_versions, \
     reference_date_overrides, idempotency_key";

/// The numbers of posted rows: documents, lines, postings, audit rows.
type RowCounts = [i64; 4];

/// A fresh ledger, its chart and its clock, for one check.
pub(crate) struct Bench {
    pub(crate) fresh: FreshLedger,
    /// How many instants the bench has handed out.
    ticks: u32,
    /// The account of each CH code.
    accounts: BTreeMap<&'static str, AccountId>,
    /// The receipt of each account's creation.
    created: BTreeMap<&'static str, MasterDataReceipt>,
}

impl Bench {
    /// A fresh ledger with its book and no account.
    pub(crate) fn new() -> Result<Bench, String> {
        let start = START
            .parse()
            .map_err(|error| format!("{START} is not a UTC time: {error}"))?;
        Ok(Bench {
            fresh: FreshLedger::new(start)?,
            ticks: 0,
            accounts: BTreeMap::new(),
            created: BTreeMap::new(),
        })
    }

    /// A fresh ledger with CH saved, in order.
    pub(crate) fn with_ch() -> Result<Bench, String> {
        let mut bench = Bench::new()?;
        for entry in CH {
            let utc = bench.tick()?;
            let input = entry.input(None);
            let (ledger, actor) = bench.session()?.parts();
            let receipt = chart::save_account(ledger, &input, actor, utc)
                .map_err(|error| format!("CH: saving {} fails: {error}", entry.code))?;
            let account_id = receipt
                .object_ref
                .strip_prefix("account:")
                .and_then(|id| id.parse().ok())
                .ok_or_else(|| format!("CH: {} is saved as {}", entry.code, receipt.object_ref))?;
            bench.accounts.insert(entry.code, account_id);
            bench.created.insert(entry.code, receipt);
        }
        Ok(bench)
    }

    /// The next instant, one second after the last, on the current date.
    /// The fixture clock is moved to it, so that the kernel calls of a
    /// check and its dispatched commands see the same time.
    pub(crate) fn tick(&mut self) -> Result<UtcTimestamp, String> {
        let base: UtcTimestamp = START
            .parse()
            .map_err(|error| format!("{START} is not a UTC time: {error}"))?;
        let seconds = 9 * 3600 + self.ticks;
        self.ticks += 1;
        let hour = u8::try_from(seconds / 3600).map_err(|_| "too many instants".to_owned())?;
        let minute = u8::try_from(seconds / 60 % 60).map_err(|_| "too many instants".to_owned())?;
        let second = u8::try_from(seconds % 60).map_err(|_| "too many instants".to_owned())?;
        let instant = UtcTimestamp::from_date_and_time(base.date(), hour, minute, second)
            .ok_or_else(|| "too many instants for one day".to_owned())?;
        self.fresh.clock.set(instant);
        Ok(instant)
    }

    pub(crate) fn session(&mut self) -> Result<&mut Session, String> {
        self.fresh.session()
    }

    pub(crate) fn ledger(&mut self) -> Result<&LedgerConnection, String> {
        Ok(self.fresh.session()?.connection())
    }

    pub(crate) fn account(&self, code: &str) -> Result<AccountId, String> {
        self.accounts
            .get(code)
            .copied()
            .ok_or_else(|| format!("account {code} is not in the chart"))
    }

    fn code_of(&self, account_id: AccountId) -> String {
        self.accounts
            .iter()
            .find(|(_, id)| **id == account_id)
            .map_or_else(
                || format!("account {account_id}"),
                |(code, _)| (*code).to_owned(),
            )
    }

    /// A manual journal of GBP lines given as code and decimal text.
    pub(crate) fn input(
        &self,
        on: &str,
        lines: &[(&str, &str)],
        narrative: &str,
    ) -> Result<ManualJournalInput, String> {
        let mut inputs = Vec::new();
        for (code, amount) in lines {
            inputs.push(LineInput {
                account_id: self.account(code)?,
                amount: MoneyText {
                    text: (*amount).to_owned(),
                    currency: test_data::CURRENCY.to_owned(),
                },
                narrative: None,
            });
        }
        Ok(ManualJournalInput {
            book_id: self.fresh.session.book_id,
            dates: DocumentDates::on(date(on)?),
            adjustment: false,
            lines: inputs,
            narrative: narrative.to_owned(),
        })
    }

    pub(crate) fn journal(&self, journal: &JournalEntry) -> Result<ManualJournalInput, String> {
        self.input(journal.date, journal.lines, journal.name)
    }

    pub(crate) fn save_draft(
        &mut self,
        input: &ManualJournalInput,
    ) -> Result<ManualJournalDraftId, String> {
        let (ledger, actor) = self.session()?.parts();
        journal::save_manual_journal_draft(ledger, input, None, actor)
            .map_err(|error| format!("saving the draft {}: {error}", input.narrative))
    }

    /// Posts a draft with `posting_key`; the kernel's result, checked for a
    /// zero trial balance when it is a commit.
    pub(crate) fn try_post(
        &mut self,
        draft: ManualJournalDraftId,
        posting_key: &str,
    ) -> Result<Result<CommitReceipt, LedgerError>, String> {
        let utc = self.tick()?;
        let posting_key = key(posting_key)?;
        let current = current()?;
        let (ledger, actor) = self.session()?.parts();
        let result =
            journal::post_manual_journal_draft(ledger, draft, current, actor, &posting_key, utc);
        if result.is_ok() {
            self.total_is_zero()?;
        }
        Ok(result)
    }

    /// Saves a journal of JS as a draft and posts it.
    pub(crate) fn post(
        &mut self,
        journal: &JournalEntry,
        posting_key: &str,
    ) -> Result<(ManualJournalDraftId, CommitReceipt), String> {
        let input = self.journal(journal)?;
        let draft = self.save_draft(&input)?;
        let receipt = self
            .try_post(draft, posting_key)?
            .map_err(|error| format!("posting {}: {error}", journal.name))?;
        Ok((draft, receipt))
    }

    /// Reverses a manual journal; the kernel's result, checked for a zero
    /// trial balance when it is a commit.
    fn try_reverse(
        &mut self,
        document: DocumentId,
        on: Option<&str>,
        posting_key: &str,
    ) -> Result<Result<CommitReceipt, LedgerError>, String> {
        let utc = self.tick()?;
        let posting_key = key(posting_key)?;
        let on = on.map(date).transpose()?;
        let (ledger, actor) = self.session()?.parts();
        let result =
            journal::reverse_manual_journal(ledger, document, on, actor, &posting_key, utc);
        if result.is_ok() {
            self.total_is_zero()?;
        }
        Ok(result)
    }

    /// The trial balance from `start` to `end`: (code, balance) rows in the
    /// kernel's order, and the total.
    pub(crate) fn trial_balance(
        &mut self,
        start: &str,
        end: &str,
    ) -> Result<(Vec<(String, i64)>, i64), String> {
        let selector = PeriodSelector::Range(DateRange {
            start: date(start)?,
            end: date(end)?,
        });
        let book_id = self.fresh.session.book_id;
        let balance = posting::trial_balance(self.ledger()?, book_id, &selector)
            .map_err(|error| format!("the trial balance {start} to {end}: {error}"))?;
        ensure!(
            balance.total.currency.alpha3() == test_data::CURRENCY,
            "the trial balance total is in {}",
            balance.total.currency.alpha3()
        );
        let rows = balance
            .rows
            .iter()
            .map(|row| (self.code_of(row.account_id), row.balance.minor))
            .collect();
        Ok((rows, balance.total.minor))
    }

    /// INV-L02: the trial balance over all dates totals 0.
    pub(crate) fn total_is_zero(&mut self) -> Result<(), String> {
        let (rows, total) = self.trial_balance("0001-01-01", "9999-12-31")?;
        let sum: i64 = rows.iter().map(|(_, balance)| balance).sum();
        ensure!(
            total == 0 && sum == 0,
            "after a commit the trial balance totals {total} (rows sum to {sum}), not 0"
        );
        Ok(())
    }

    pub(crate) fn digest(&mut self) -> Result<String, String> {
        fixtures::ledger_digest(self.ledger()?).map_err(|error| format!("the digest D: {error}"))
    }

    pub(crate) fn events(&mut self) -> Result<Vec<AuditEvent>, String> {
        audit::list_events(self.ledger()?, &AuditFilter::default())
            .map_err(|error| format!("the audit rows: {error}"))
    }

    pub(crate) fn documents(&mut self) -> Result<Vec<DocumentView>, String> {
        let filter = DocumentFilter {
            book_id: self.fresh.session.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        };
        posting::list_documents(self.ledger()?, &filter)
            .map_err(|error| format!("the posted documents: {error}"))
    }

    pub(crate) fn document(&mut self, document: DocumentId) -> Result<DocumentView, String> {
        self.documents()?
            .into_iter()
            .find(|view| view.document_id == document)
            .ok_or_else(|| format!("document {document} is not listed"))
    }

    pub(crate) fn raw(&self) -> Result<Connection, String> {
        self.fresh.raw()
    }

    pub(crate) fn count(&self, sql: &str) -> Result<i64, String> {
        self.raw()?
            .query_row(sql, [], |row| row.get(0))
            .map_err(|error| format!("{sql}: {error}"))
    }

    pub(crate) fn row_counts(&self) -> Result<RowCounts, String> {
        Ok([
            self.count("SELECT COUNT(*) FROM l1_document")?,
            self.count("SELECT COUNT(*) FROM l1_line")?,
            self.count("SELECT COUNT(*) FROM l1_posting")?,
            self.count("SELECT COUNT(*) FROM l1_audit_event")?,
        ])
    }

    /// The postings of a document as (code, amount) in stored order.
    pub(crate) fn postings_of(&self, view: &DocumentView) -> Vec<(String, i64)> {
        view.intent
            .postings
            .iter()
            .map(|posting| (self.code_of(posting.account_id), posting.amount_minor))
            .collect()
    }
}

/// INV-L01 debits_equal_credits_on_every_commit: an unbalanced manual
/// journal is refused by `build_manual_journal` and, as a hand-made intent
/// that passes `validate`, by `commit`, which writes nothing; the corrected
/// journal commits with postings that sum to 0.
pub fn inv_l01(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let unbalanced = bench.input(
        "2030-01-15",
        &[("6000", "100.00"), ("1010", "-99.99")],
        "INV-L01",
    )?;
    let before = bench.row_counts()?;

    let built = journal::build_manual_journal(bench.ledger()?, &unbalanced);
    ensure!(
        matches!(built, Err(LedgerError::Unbalanced)),
        "build_manual_journal of the unbalanced draft returns {}, not Unbalanced",
        shown(&built)
    );

    // The commit path: an intent made by hand, so that the refusal is
    // commit's own and not build_manual_journal's.
    let (rent, cash) = (bench.account("6000")?, bench.account("1010")?);
    let line = |account_id, amount_minor| IntentLine {
        account_id,
        amount_minor,
        narrative: None,
        tracking: Vec::new(),
    };
    let intent = DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::ManualJournal,
            book_id: bench.fresh.session.book_id,
            dates: DocumentDates::on(date("2030-01-15")?),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "INV-L01".to_owned(),
        },
        lines: vec![line(rent, 10000), line(cash, -9999)],
        tax_components: Vec::new(),
        postings: vec![
            PostingLine {
                account_id: rent,
                amount_minor: 10000,
            },
            PostingLine {
                account_id: cash,
                amount_minor: -9999,
            },
        ],
    };
    let validated = posting::validate(bench.ledger()?, intent, current()?)
        .map_err(|error| format!("validate refuses the hand-made unbalanced intent: {error}"))?;
    let utc = bench.tick()?;
    let posting_key = key("inv-l01")?;
    let (ledger, actor) = bench.session()?.parts();
    let request = CommitRequest {
        intent: validated,
        provenance: ProvenanceFacts::authored(actor, utc),
    };
    let committed = posting::commit(ledger, request, actor, &posting_key, utc);
    ensure!(
        matches!(committed, Err(LedgerError::Unbalanced)),
        "commit of the unbalanced intent returns {}, not Unbalanced",
        shown(&committed)
    );
    let after = bench.row_counts()?;
    ensure!(
        after == before,
        "the refused commit wrote rows: documents, lines, postings, audit rows {before:?} became {after:?}"
    );

    // Corrected, the same journal commits; the same key is free, because
    // the refused commit kept nothing.
    let corrected = bench.input(
        "2030-01-15",
        &[("6000", "100.00"), ("1010", "-100.00")],
        "INV-L01",
    )?;
    let intent = journal::build_manual_journal(bench.ledger()?, &corrected)
        .map_err(|error| format!("build_manual_journal of the corrected draft: {error}"))?;
    let validated = posting::validate(bench.ledger()?, intent, current()?)
        .map_err(|error| format!("validate of the corrected intent: {error}"))?;
    let utc = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let request = CommitRequest {
        intent: validated,
        provenance: ProvenanceFacts::authored(actor, utc),
    };
    let receipt = posting::commit(ledger, request, actor, &posting_key, utc)
        .map_err(|error| format!("commit of the corrected journal: {error}"))?;
    bench.total_is_zero()?;
    ensure!(
        receipt.number == 1 && receipt.journal_code == "GJ",
        "the corrected journal is {} {}, not GJ 1: the refused commit took a number",
        receipt.journal_code,
        receipt.number
    );
    let document = raw_id(receipt.document_id)?;
    for table in ["l1_line", "l1_posting"] {
        let rows = bench.count(&format!(
            "SELECT COUNT(*) FROM {table} WHERE document_id = {document}"
        ))?;
        let sum = bench.count(&format!(
            "SELECT COALESCE(SUM(amount_minor), 0) FROM {table} WHERE document_id = {document}"
        ))?;
        ensure!(
            rows == 2 && sum == 0,
            "{table} of the corrected journal: {rows} rows summing to {sum}, not 2 rows summing to 0"
        );
    }
    Ok(())
}

/// INV-L02 trial_balance_is_zero: with JS posted, the January trial
/// balance is 1010 +680000, 3000 -500000, 4000 -300000, 6000 +120000,
/// total 0.
pub fn inv_l02(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    for (journal, posting_key) in [(J1, "inv-l02-j1"), (J2, "inv-l02-j2"), (J3, "inv-l02-j3")] {
        bench.post(&journal, posting_key)?;
    }
    let (rows, total) = bench.trial_balance("2030-01-01", "2030-01-31")?;
    let expected: Vec<(String, i64)> = [
        ("1010", 680_000),
        ("3000", -500_000),
        ("4000", -300_000),
        ("6000", 120_000),
    ]
    .iter()
    .map(|(code, balance)| ((*code).to_owned(), *balance))
    .collect();
    ensure!(
        rows == expected,
        "the trial balance 2030-01-01 to 2030-01-31 is {rows:?}, not {expected:?}"
    );
    ensure!(total == 0, "the trial balance totals {total}, not 0");
    Ok(())
}

/// INV-L03 posted_document_cannot_be_updated_or_deleted: raw UPDATE and
/// DELETE on J2's rows and on an audit row abort; no command edits or
/// deletes a posted document; saving J2's posted draft is `NotADraft`; D
/// and the audit rows are unchanged; J2 reads origin human, decision
/// authored; a Draft update succeeds and writes no audit row.
pub fn inv_l03(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    bench.post(&J1, "inv-l03-j1")?;
    let (j2_draft, j2) = bench.post(&J2, "inv-l03-j2")?;
    bench.post(&J3, "inv-l03-j3")?;
    let digest = bench.digest()?;
    let events = bench.events()?;

    let document = raw_id(j2.document_id)?;
    let seq = j2.audit_seq;
    let raw = bench.raw()?;
    for sql in [
        format!(
            "UPDATE l1_posting SET amount_minor = amount_minor + 1 WHERE document_id = {document}"
        ),
        format!("DELETE FROM l1_posting WHERE document_id = {document}"),
        format!(
            "UPDATE l1_line SET amount_minor = amount_minor + 1 WHERE document_id = {document}"
        ),
        format!("DELETE FROM l1_line WHERE document_id = {document}"),
        format!("UPDATE l1_document SET narrative = 'changed' WHERE document_id = {document}"),
        format!("UPDATE l1_document SET origin = 'rule' WHERE document_id = {document}"),
        format!("DELETE FROM l1_document WHERE document_id = {document}"),
        format!("UPDATE l1_audit_event SET utc = '2031-01-01T00:00:00Z' WHERE seq = {seq}"),
        format!("DELETE FROM l1_audit_event WHERE seq = {seq}"),
        // REPLACE deletes the row it conflicts with without firing the
        // DELETE triggers, so each insert-only table refuses it as well.
        format!(
            "INSERT OR REPLACE INTO l1_posting \
             (document_id, posting_index, account_id, amount_minor, txn_currency, txn_amount_minor) \
             SELECT document_id, posting_index, account_id, amount_minor + 1, txn_currency, \
             txn_amount_minor FROM l1_posting WHERE document_id = {document}"
        ),
        format!(
            "REPLACE INTO l1_line (document_id, line_index, account_id, amount_minor, narrative) \
             SELECT document_id, line_index, account_id, amount_minor + 1, narrative \
             FROM l1_line WHERE document_id = {document}"
        ),
        format!(
            "INSERT OR REPLACE INTO l1_document ({DOCUMENT_COLUMNS}) \
             SELECT {} FROM l1_document WHERE document_id = {document}",
            DOCUMENT_COLUMNS.replace("narrative", "'changed'")
        ),
        format!(
            "REPLACE INTO l1_audit_event \
             (seq, utc, actor, action, object_ref, payload_digest, prev_hash, hash) \
             SELECT seq, '2031-01-01T00:00:00Z', actor, action, object_ref, payload_digest, \
             prev_hash, hash FROM l1_audit_event WHERE seq = {seq}"
        ),
    ] {
        must_abort(&raw, &sql, INSERT_ONLY)?;
    }
    drop(raw);

    // The commands whose arguments take a posted DocumentId; the type of
    // their use has no edit and no delete, so each one only reverses or
    // reads.
    let uses: Vec<(CommandName, PostedDocumentUse)> = CommandName::ALL
        .iter()
        .filter_map(|name| name.posted_document_use().map(|used| (*name, used)))
        .collect();
    for (name, used) in &uses {
        match used {
            PostedDocumentUse::Reverse | PostedDocumentUse::Read => {}
        }
        ensure!(
            CommandName::ALL.contains(name),
            "{name} takes a posted document and is not a command"
        );
    }
    ensure!(
        uses.contains(&(
            CommandName::ReverseManualJournal,
            PostedDocumentUse::Reverse
        )),
        "reverse_manual_journal is not listed as taking a posted document: {uses:?}"
    );

    // Dispatch: J2's draft is posted, so saving it is refused.
    let input = bench.journal(&J2)?;
    let args =
        |draft_id: Option<ManualJournalDraftId>, input: &ManualJournalInput, narrative: &str| {
            SaveManualJournalDraftArgs {
                draft_id,
                date: input.dates.date,
                adjustment: input.adjustment,
                lines: input.lines.clone(),
                narrative: narrative.to_owned(),
            }
        };
    let saved: Result<ManualJournalDraftId, CommandError> = bench.fresh.dispatch(
        CommandName::SaveManualJournalDraft,
        &args(Some(j2_draft), &input, "J2 changed"),
    );
    ensure!(
        matches!(saved, Err(CommandError::Ledger(LedgerError::NotADraft))),
        "save_manual_journal_draft of J2's posted draft returns {}, not NotADraft",
        shown_command(&saved)
    );

    // A Draft is updatable, and saving it writes no audit row.
    let draft: ManualJournalDraftId = bench
        .fresh
        .dispatch(
            CommandName::SaveManualJournalDraft,
            &args(None, &input, "a draft"),
        )
        .map_err(|error| format!("saving a new draft: {error}"))?;
    let updated: ManualJournalDraftId = bench
        .fresh
        .dispatch(
            CommandName::SaveManualJournalDraft,
            &args(Some(draft), &input, "a draft, updated"),
        )
        .map_err(|error| format!("updating a draft: {error}"))?;
    ensure!(
        updated == draft,
        "updating draft {draft} returns draft {updated}"
    );
    let book_id = bench.fresh.session.book_id;
    let drafts = journal::list_manual_journal_drafts(bench.ledger()?, book_id)
        .map_err(|error| format!("the drafts: {error}"))?;
    ensure!(
        drafts
            .iter()
            .any(|view| view.draft_id == draft && view.input.narrative == "a draft, updated"),
        "draft {draft} does not read as updated"
    );

    ensure!(bench.digest()? == digest, "D changed");
    ensure!(bench.events()? == events, "the audit rows changed");
    let view = bench.document(j2.document_id)?;
    ensure!(
        view.provenance.origin == Origin::Human && view.provenance.decision == Decision::Authored,
        "J2 reads origin {:?}, decision {:?}",
        view.provenance.origin,
        view.provenance.decision
    );
    Ok(())
}

/// INV-L04 reversal_restores_position: J2's reversal is a flagged
/// ManualJournal in GJ numbered 4 that negates J2 exactly with one
/// `DOCUMENT_REVERSED` row, brings the trial balance back to T0 and leaves
/// J2's rows as they were; a second reversal and a reversal of the
/// reversal are refused and write nothing; an undated reversal takes the
/// original's date.
pub fn inv_l04(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let (_, j1) = bench.post(&J1, "inv-l04-j1")?;
    let (_, j3) = bench.post(&J3, "inv-l04-j3")?;
    let (t0, _) = bench.trial_balance("2030-01-01", "2030-01-31")?;
    let (_, j2) = bench.post(&J2, "inv-l04-j2")?;
    let numbers = [j1.number, j3.number, j2.number];
    ensure!(
        numbers == [1, 2, 3],
        "J1, J3 and J2 are numbered {numbers:?}, not 1, 2, 3"
    );
    let j2_rows = document_rows(&bench.raw()?, raw_id(j2.document_id)?)?;
    let events_before = bench.events()?.len();

    let reversal = bench
        .try_reverse(j2.document_id, Some("2030-01-16"), "inv-l04-r1")?
        .map_err(|error| format!("reversing J2: {error}"))?;
    ensure!(
        reversal.journal_code == "GJ" && reversal.number == 4 && !reversal.replayed,
        "J2's reversal is {} {} (replayed {}), not GJ 4",
        reversal.journal_code,
        reversal.number,
        reversal.replayed
    );
    let view = bench.document(reversal.document_id)?;
    let header = &view.intent.header;
    ensure!(
        header.document_type == DocumentType::ManualJournal
            && header.reversal
            && header.reverses_document_id == Some(j2.document_id)
            && header.dates.date == date("2030-01-16")?,
        "J2's reversal reads type {:?}, reversal {}, reverses {:?}, dated {}",
        header.document_type,
        header.reversal,
        header.reverses_document_id,
        header.dates.date
    );
    let mut postings = bench.postings_of(&view);
    postings.sort();
    let expected = vec![("1010".to_owned(), 120_000), ("6000".to_owned(), -120_000)];
    ensure!(
        postings == expected,
        "J2's reversal posts {postings:?}, not Cr 6000 120000 and Dr 1010 120000"
    );
    let events = bench.events()?;
    let reversed: Vec<&AuditEvent> = events
        .iter()
        .filter(|event| event.action.as_str() == AuditAction::DOCUMENT_REVERSED)
        .collect();
    ensure!(
        events.len() == events_before + 1
            && reversed.len() == 1
            && reversed[0].seq == reversal.audit_seq
            && reversed[0].object_ref == format!("document:{}", reversal.document_id),
        "the reversal wrote {} audit rows, {} of them DOCUMENT_REVERSED, not one DOCUMENT_REVERSED row on document:{}",
        events.len() - events_before,
        reversed.len(),
        reversal.document_id
    );

    let (t1, _) = bench.trial_balance("2030-01-01", "2030-01-31")?;
    let mut per_account: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for (code, balance) in &t0 {
        per_account.entry(code.clone()).or_default().0 = *balance;
    }
    for (code, balance) in &t1 {
        per_account.entry(code.clone()).or_default().1 = *balance;
    }
    for (code, (before, after)) in &per_account {
        ensure!(
            before == after,
            "after the reversal {code} is {after}, not {before} as in T0"
        );
    }

    ensure!(
        document_rows(&bench.raw()?, raw_id(j2.document_id)?)? == j2_rows,
        "J2's rows changed when it was reversed"
    );
    let original = bench.document(j2.document_id)?;
    ensure!(
        original.reversed_by == Some(reversal.document_id),
        "J2 reads reversed by {:?}, not {}",
        original.reversed_by,
        reversal.document_id
    );

    let digest = bench.digest()?;
    let counts = bench.row_counts()?;
    let again = bench.try_reverse(j2.document_id, Some("2030-01-16"), "inv-l04-r2")?;
    ensure!(
        matches!(again, Err(LedgerError::AlreadyReversed)),
        "a second reversal of J2 returns {}, not AlreadyReversed",
        shown(&again)
    );
    let of_reversal = bench.try_reverse(reversal.document_id, None, "inv-l04-r3")?;
    ensure!(
        matches!(of_reversal, Err(LedgerError::ReversalOfReversal)),
        "the reversal of the reversal returns {}, not ReversalOfReversal",
        shown(&of_reversal)
    );
    ensure!(
        bench.digest()? == digest && bench.row_counts()? == counts,
        "a refused reversal wrote something"
    );

    let undated = bench
        .try_reverse(j3.document_id, None, "inv-l04-r4")?
        .map_err(|error| format!("reversing J3 with no date: {error}"))?;
    let on = bench
        .document(undated.document_id)?
        .intent
        .header
        .dates
        .date;
    ensure!(
        on == date(J3.date)?,
        "J3's undated reversal is dated {on}, not {}",
        J3.date
    );
    Ok(())
}

/// INV-L05 audit_chain_is_unbroken_and_every_commit_writes_a_row: with JS
/// posted, the chain verifies, is gapless and chained, and each row holds
/// its injected time; a commit that fails at `commit.before_audit` leaves
/// nothing; a copy with row 2's payload digest altered fails at 2; an
/// unregistered code or actor kind is `UnknownAction` and writes no row.
pub fn inv_l05(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    // Each instant handed out is the one injected into a write function:
    // CH used the first eleven, the posts take the next three.
    let mut injected: Vec<UtcTimestamp> = Vec::new();
    for (journal, posting_key) in [(J1, "inv-l05-j1"), (J2, "inv-l05-j2"), (J3, "inv-l05-j3")] {
        bench.post(&journal, posting_key)?;
        injected.push(bench.fresh.clock.instant());
    }

    let events = bench.events()?;
    let posted: Vec<&AuditEvent> = events
        .iter()
        .filter(|event| event.action.as_str() == AuditAction::DOCUMENT_POSTED)
        .collect();
    ensure!(
        posted.len() == 3,
        "{} DOCUMENT_POSTED rows, not 3",
        posted.len()
    );
    for (index, event) in events.iter().enumerate() {
        let seq = i64::try_from(index + 1).map_err(|_| "too many audit rows".to_owned())?;
        ensure!(
            event.seq == seq,
            "the audit row at position {seq} has seq {}: the sequence has a gap",
            event.seq
        );
        let previous = match index {
            0 => "0".repeat(64),
            _ => events[index - 1].hash.clone(),
        };
        ensure!(
            event.prev_hash == previous,
            "the previous hash of audit row {seq} is not the hash of the row before it"
        );
    }
    for (event, utc) in posted.iter().zip(&injected) {
        ensure!(
            event.utc == *utc,
            "DOCUMENT_POSTED row {} holds {}, not the injected {utc}",
            event.seq,
            event.utc
        );
    }
    let chain = audit::verify_chain(bench.ledger()?, &AuditRange::ALL)
        .map_err(|error| format!("verify_chain: {error}"))?;
    ensure!(
        chain.ok && chain.first_bad_seq.is_none(),
        "the chain does not verify: first bad seq {:?}",
        chain.first_bad_seq
    );

    // A fourth commit that fails between its posting insert and its audit
    // insert.
    let digest = bench.digest()?;
    let counts = bench.row_counts()?;
    let fourth = bench.input(
        "2030-01-25",
        &[("6000", "50.00"), ("1010", "-50.00")],
        "the fourth commit",
    )?;
    let draft = bench.save_draft(&fourth)?;
    bench
        .session()?
        .parts()
        .0
        .arm(FaultPoint::CommitBeforeAudit);
    let point = FaultPoint::CommitBeforeAudit.name();
    let failed = bench.try_post(draft, "inv-l05-fourth")?;
    ensure!(
        matches!(&failed, Err(LedgerError::StorageFailed(cause)) if cause.contains(point)),
        "the commit with {point} armed returns {}, not StorageFailed naming {point}",
        shown(&failed)
    );
    ensure!(
        bench.row_counts()? == counts && bench.digest()? == digest,
        "the failed commit left rows: documents, lines, postings, audit rows {counts:?} became {:?}",
        bench.row_counts()?
    );
    // Sent again with nothing armed, the same commit takes the number the
    // failed one did not: the point fired once, inside the commit.
    let retried = bench
        .try_post(draft, "inv-l05-fourth")?
        .map_err(|error| format!("the fourth commit sent again with nothing armed: {error}"))?;
    ensure!(
        retried.journal_code == "GJ" && retried.number == 4 && !retried.replayed,
        "the fourth commit sent again is {} {} (replayed {}), not GJ 4",
        retried.journal_code,
        retried.number,
        retried.replayed
    );
    let events = bench.events()?;

    // A copy of the file with the audit trigger dropped and row 2's payload
    // digest altered. VACUUM INTO, because the ledger is in WAL mode and the
    // file alone can miss committed rows.
    let copy = bench.fresh.directory().join("copy.db");
    let copy_path = copy
        .to_str()
        .ok_or_else(|| "the copy's path is not text".to_owned())?
        .to_owned();
    bench
        .raw()?
        .execute("VACUUM INTO ?1", [&copy_path])
        .map_err(|error| format!("copying the ledger: {error}"))?;
    let tampered = Connection::open(&copy).map_err(|error| format!("opening the copy: {error}"))?;
    tampered
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|error| format!("the copy: {error}"))?;
    tampered
        .execute_batch("DROP TRIGGER l1_audit_event_no_update")
        .map_err(|error| format!("dropping the audit trigger on the copy: {error}"))?;
    let digest_2 = &events
        .get(1)
        .ok_or_else(|| "there is no audit row 2".to_owned())?
        .payload_digest;
    // Another lowercase hex digit in front: still a digest in form, no
    // longer the one the row's hash covers.
    let altered = match digest_2.strip_prefix('0') {
        Some(rest) => format!("1{rest}"),
        None => format!("0{}", &digest_2[1..]),
    };
    tampered
        .execute(
            "UPDATE l1_audit_event SET payload_digest = ?1 WHERE seq = 2",
            [&altered],
        )
        .map_err(|error| format!("altering row 2 of the copy: {error}"))?;
    let tampered = LedgerConnection::new(tampered)
        .map_err(|error| format!("the copy as a ledger: {error}"))?;
    let chain = audit::verify_chain(&tampered, &AuditRange::ALL)
        .map_err(|error| format!("verify_chain on the copy: {error}"))?;
    ensure!(
        !chain.ok && chain.first_bad_seq == Some(2),
        "the altered copy verifies as ok {}, first bad seq {:?}, not first bad seq 2",
        chain.ok,
        chain.first_bad_seq
    );
    drop(tampered);

    // append on a second connection to the same file on which nothing is
    // registered, so the case does not depend on what the composition root
    // registers at a later slice: a code that is not L1's own, and any
    // non-human kind, is unknown there.
    let rows = bench.row_counts()?[3];
    let utc = bench.tick()?;
    let user = ActorRef::Human(bench.session()?.user_id());
    let mut bare = LedgerConnection::new(bench.raw()?)
        .map_err(|error| format!("a second ledger connection: {error}"))?;
    let draft = |code: &str| -> Result<AuditEventDraft, String> {
        Ok(AuditEventDraft {
            action: AuditAction::new(code).map_err(|error| format!("{code}: {error}"))?,
            object_ref: "vault:1".to_owned(),
            payload_digest: events[0].payload_digest.clone(),
            utc,
        })
    };
    // Codes of the closed vocabulary that other layers own (D-189).
    for code in [
        "VAULT_CREATED",
        "VAULT_OPENED",
        "BACKUP_MADE",
        "USER_CHANGED",
        "PROPOSAL_CREATED",
        "EGRESS_SENT",
        "SCHEMA_MIGRATED",
    ] {
        let appended = audit::append(&mut bare, &draft(code)?, &user);
        ensure!(
            matches!(appended, Err(LedgerError::UnknownAction)),
            "append with the unregistered code {code} returns {}, not UnknownAction",
            shown(&appended)
        );
    }
    for kind in [
        "system",
        "proposer_rule",
        "proposer_model",
        "proposer_strategy",
    ] {
        let actor = ActorRef::NonHuman(kind.to_owned());
        let appended = audit::append(&mut bare, &draft(AuditAction::DOCUMENT_POSTED)?, &actor);
        ensure!(
            matches!(appended, Err(LedgerError::UnknownAction)),
            "append as the unregistered kind {kind} returns {}, not UnknownAction",
            shown(&appended)
        );
    }
    drop(bare);
    let after = bench.row_counts()?[3];
    ensure!(
        after == rows,
        "the refused appends wrote {} audit rows",
        after - rows
    );
    Ok(())
}

/// INV-L13 only_human_actor_can_commit, the case selfcheck runs: a balanced
/// draft posted as the session's `HumanActor` is approved by user 1 and
/// its audit row names that human. The compile-fail cases are doc tests of
/// the kernel; the construction-site case is the `xtask` report entry that
/// the runner also requires for this row.
pub fn inv_l13(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let (_, receipt) = bench.post(&J1, "inv-l13")?;
    let built_in: UserId = "1".parse().map_err(|error| format!("user 1: {error}"))?;
    let session_user = bench.session()?.user_id();
    ensure!(
        session_user == built_in,
        "the session's user is {session_user}, not the built-in user 1"
    );
    let view = bench.document(receipt.document_id)?;
    ensure!(
        view.provenance.approved_by == built_in,
        "the document is approved by user {}, not 1",
        view.provenance.approved_by
    );
    let event = bench
        .events()?
        .into_iter()
        .find(|event| event.seq == receipt.audit_seq)
        .ok_or_else(|| format!("there is no audit row {}", receipt.audit_seq))?;
    ensure!(
        event.actor == ActorRef::Human(built_in)
            && event.action.as_str() == AuditAction::DOCUMENT_POSTED,
        "audit row {} is {} by {:?}, not DOCUMENT_POSTED by human user 1",
        event.seq,
        event.action.as_str(),
        event.actor
    );
    // From S36: a command in the name of a proposer is refused and nothing is written.
    crate::s36_checks::l13_extension()
}

/// INV-L14 commit_is_idempotent: committing J2 twice with K1 posts one
/// document, one number, one posting set and one audit row; the second
/// call returns the first receipt with `replayed` set.
pub fn inv_l14(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    let input = bench.journal(&J2)?;
    bench.save_draft(&input)?;
    let before = bench.row_counts()?;
    let k1 = key("K1")?;
    let mut receipts = Vec::new();
    for _ in 0..2 {
        let intent = journal::build_manual_journal(bench.ledger()?, &input)
            .map_err(|error| format!("build_manual_journal of J2: {error}"))?;
        let validated = posting::validate(bench.ledger()?, intent, current()?)
            .map_err(|error| format!("validate of J2: {error}"))?;
        let utc = bench.tick()?;
        let (ledger, actor) = bench.session()?.parts();
        let request = CommitRequest {
            intent: validated,
            provenance: ProvenanceFacts::authored(actor, utc),
        };
        let receipt = posting::commit(ledger, request, actor, &k1, utc)
            .map_err(|error| format!("commit of J2 with K1: {error}"))?;
        bench.total_is_zero()?;
        receipts.push(receipt);
    }
    let (first, second) = (&receipts[0], &receipts[1]);
    ensure!(!first.replayed, "the first commit reads replayed");
    let replay = CommitReceipt {
        replayed: true,
        ..first.clone()
    };
    ensure!(
        *second == replay,
        "the second commit with K1 returns {second:?}, not the first receipt {first:?} replayed"
    );
    let after = bench.row_counts()?;
    let written: Vec<i64> = after.iter().zip(before).map(|(a, b)| a - b).collect();
    ensure!(
        written == [1, 2, 2, 1],
        "two commits with K1 wrote documents, lines, postings, audit rows {written:?}, not [1, 2, 2, 1]"
    );
    let documents = bench.documents()?;
    let numbers: Vec<(String, i64)> = documents
        .iter()
        .map(|view| (view.journal_code.clone(), view.number))
        .collect();
    ensure!(
        numbers == [("GJ".to_owned(), 1)],
        "the documents are numbered {numbers:?}, not GJ 1 alone"
    );
    let posted = bench
        .events()?
        .iter()
        .filter(|event| event.action.as_str() == AuditAction::DOCUMENT_POSTED)
        .count();
    ensure!(posted == 1, "{posted} DOCUMENT_POSTED rows, not 1");
    Ok(())
}

/// INV-L16 master_data_change_writes_version_and_audit, for accounts:
/// renaming 6000 adds version 2 beside the unchanged version 1 and one
/// `MASTER_DATA_CHANGED` row whose before digest is version 1's after
/// digest; raw UPDATE and DELETE on both version rows and raw DELETE of
/// the account abort; no command deletes an account; D is unchanged.
pub fn inv_l16(slice: Slice) -> Result<(), String> {
    crate::uk_checks::credit_note_gate_from_s10(slice)?;
    crate::s12_checks::l16_tracking(slice)?;
    let mut bench = Bench::with_ch()?;
    bench.post(&J2, "inv-l16-j2")?;
    let digest = bench.digest()?;
    let events = bench.events()?;
    let rent = bench.account("6000")?;
    let account = raw_id(rent)?;
    let version_1_sql =
        format!("SELECT * FROM l1_account_version WHERE account_id = {account} AND version = 1");
    let version_1 = dump(&bench.raw()?, &version_1_sql)?;
    ensure!(!version_1.is_empty(), "6000 has no version 1 row");
    let created = bench
        .created
        .get("6000")
        .cloned()
        .ok_or_else(|| "6000 has no creation receipt".to_owned())?;

    let entry = test_data::ch_entry("6000").ok_or_else(|| "6000 is not in CH".to_owned())?;
    let mut input = entry.input(Some(rent));
    input.name = "Rent and rates".to_owned();
    let utc = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let renamed = chart::save_account(ledger, &input, actor, utc)
        .map_err(|error| format!("renaming 6000: {error}"))?;
    ensure!(
        renamed.version == 2 && renamed.object_ref == format!("account:{rent}"),
        "the rename returns version {} of {}, not version 2 of account:{rent}",
        renamed.version,
        renamed.object_ref
    );
    ensure!(
        renamed.before_digest.as_deref() == Some(created.after_digest.as_str()),
        "the rename's before digest is not the after digest of the creation receipt"
    );
    ensure!(
        renamed.after_digest != created.after_digest,
        "the rename's after digest is version 1's"
    );

    let after = bench.events()?;
    ensure!(
        after.len() == events.len() + 1 && after[..events.len()] == events[..],
        "the rename wrote {} audit rows or changed an earlier one, not exactly one new row",
        after.len() - events.len()
    );
    let row = &after[events.len()];
    ensure!(
        row.action.as_str() == AuditAction::MASTER_DATA_CHANGED
            && row.object_ref == format!("account:{rent}")
            && row.seq == renamed.audit_seq,
        "the rename's audit row is {} on {} (seq {}), not MASTER_DATA_CHANGED on account:{rent} (seq {})",
        row.action.as_str(),
        row.object_ref,
        row.seq,
        renamed.audit_seq
    );

    let raw = bench.raw()?;
    ensure!(
        dump(&raw, &version_1_sql)? == version_1,
        "the rename changed 6000's version 1 row"
    );
    for version in [1, 2] {
        let row = format!("account_id = {account} AND version = {version}");
        let exists = raw
            .query_row(
                &format!("SELECT COUNT(*) FROM l1_account_version WHERE {row}"),
                [],
                |found| found.get::<_, i64>(0),
            )
            .map_err(|error| format!("6000 version {version}: {error}"))?;
        ensure!(
            exists == 1,
            "6000 has {exists} version {version} rows, not 1"
        );
        must_abort(
            &raw,
            &format!("UPDATE l1_account_version SET name = 'changed' WHERE {row}"),
            INSERT_ONLY,
        )?;
        must_abort(
            &raw,
            &format!("DELETE FROM l1_account_version WHERE {row}"),
            INSERT_ONLY,
        )?;
    }
    // REPLACE deletes the row it conflicts with without firing the DELETE
    // trigger, so the version rows refuse it as well.
    must_abort(
        &raw,
        &format!(
            "INSERT OR REPLACE INTO l1_account_version \
             (account_id, version, code, name, alt_name, account_type, control_kind, suspense, \
             retained_earnings, restricted_equity, analysis_class, active) \
             SELECT account_id, version, code, 'changed', alt_name, account_type, control_kind, \
             suspense, retained_earnings, restricted_equity, analysis_class, active \
             FROM l1_account_version WHERE account_id = {account} AND version = 1"
        ),
        INSERT_ONLY,
    )?;
    must_abort(
        &raw,
        &format!("DELETE FROM l1_account WHERE account_id = {account}"),
        INSERT_ONLY,
    )?;
    ensure!(
        dump(&raw, &version_1_sql)? == version_1,
        "raw SQL changed 6000's version 1 row"
    );
    drop(raw);
    ensure!(
        bench.events()? == after,
        "the audit rows changed under raw SQL"
    );

    // The closed command list is the only way to change the chart; no
    // name in it deletes or removes anything.
    let deleting: Vec<&str> = CommandName::ALL
        .iter()
        .map(|name| name.as_str())
        .filter(|name| name.contains("delete") || name.contains("remove"))
        .filter(|name| *name != "remove_key_slot")
        .collect();
    ensure!(
        deleting.is_empty(),
        "commands that delete an account: {deleting:?}"
    );

    ensure!(bench.digest()? == digest, "D changed");
    let accounts = chart::list_accounts(bench.ledger()?, &ChartFilter::default())
        .map_err(|error| format!("list_accounts: {error}"))?;
    let rent_now = accounts
        .iter()
        .find(|account| account.account_id == rent)
        .ok_or_else(|| "6000 is not listed".to_owned())?;
    ensure!(
        accounts.len() == CH.len() && rent_now.name == "Rent and rates",
        "{} accounts listed, 6000 named {:?}",
        accounts.len(),
        rent_now.name
    );

    // From S03: the setup answers and the vault settings.
    if Slice::parse("S03").is_some_and(|s03| slice >= s03) {
        vault_setting_cases(&mut bench)?;
    }
    // From S04: contacts and tax codes.
    if Slice::parse("S04").is_some_and(|s04| slice >= s04) {
        crate::sales_checks::master_data_cases()?;
    }
    // From S06: the vault setting aged_buckets.
    if Slice::parse("S06").is_some_and(|s06| slice >= s06) {
        crate::sales_checks::aged_buckets_cases()?;
    }
    // From S08: users, policy versions and the key slots.
    if Slice::parse("S08").is_some_and(|s08| slice >= s08) {
        crate::period_checks::users_and_policy_cases()?;
        crate::period_checks::key_slot_cases()?;
        crate::period_checks::role_cases()?;
    }
    Ok(())
}

impl Bench {
    /// The profit and loss from `start` to `end`, through `dispatch`.
    fn profit_and_loss(&mut self, start: &str, end: &str) -> Result<Statement, String> {
        let selector = PeriodSelector::Range(DateRange {
            start: date(start)?,
            end: date(end)?,
        });
        self.fresh
            .dispatch(CommandName::ProfitAndLoss, &ProfitAndLossArgs { selector })
            .map_err(|error| format!("profit_and_loss {start} to {end}: {error}"))
    }

    /// The balance sheet as at `as_at`, through `dispatch`.
    fn balance_sheet(&mut self, as_at: &str) -> Result<Statement, String> {
        let as_at = date(as_at)?;
        self.fresh
            .dispatch(CommandName::BalanceSheet, &BalanceSheetArgs { as_at })
            .map_err(|error| format!("balance_sheet at {as_at}: {error}"))
    }

    /// A drill, through `dispatch`.
    fn drill(&mut self, target: DrillTarget) -> Result<DrillResult, String> {
        self.fresh
            .dispatch(
                CommandName::DrillDown,
                &DrillDownArgs {
                    target: target.clone(),
                },
            )
            .map_err(|error| format!("drill_down {target:?}: {error}"))
    }
}

/// The cell of `row_key` in a statement.
fn cell<'a>(statement: &'a Statement, row_key: &str) -> Result<&'a posting::StatementLine, String> {
    statement
        .lines
        .iter()
        .find(|line| line.cell.row_key.as_str() == row_key)
        .ok_or_else(|| format!("{:?} has no line {row_key}", statement.kind))
}

/// INV-L06 assets_equal_liabilities_plus_equity_including_current_earnings:
/// with JS posted and no close, the balance sheet at 2030-01-31 and the
/// profit and loss for 2030-01-01 to 2030-01-31 give `total.asset` +680000;
/// `total.liability` 0; equity 3000 -500000; `current_earnings` -180000;
/// `total.equity` -680000; `total.asset` plus `total.liabilities_and_equity`
/// 0. `display`: 6800.00 `AsIs` for `total.asset`; 0.00, 5000.00, 1800.00
/// and 6800.00 `Negated` for `total.liability`, 3000, `current_earnings`
/// and `total.equity`. The `current_earnings` cell equals the `result` cell,
/// and no posting is written.
pub fn inv_l06(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    for (journal, posting_key) in [(J1, "inv-l06-j1"), (J2, "inv-l06-j2"), (J3, "inv-l06-j3")] {
        bench.post(&journal, posting_key)?;
    }
    let digest = bench.digest()?;
    let counts = bench.row_counts()?;
    let sheet = bench.balance_sheet("2030-01-31")?;
    let result = bench.profit_and_loss("2030-01-01", "2030-01-31")?;

    for (key, minor, sign, display) in [
        ("total.asset", 680_000, PresentationSign::AsIs, "6800.00"),
        ("total.liability", 0, PresentationSign::Negated, "0.00"),
        ("3000", -500_000, PresentationSign::Negated, "5000.00"),
        (
            "current_earnings",
            -180_000,
            PresentationSign::Negated,
            "1800.00",
        ),
        (
            "total.equity",
            -680_000,
            PresentationSign::Negated,
            "6800.00",
        ),
        (
            "total.liabilities_and_equity",
            -680_000,
            PresentationSign::Negated,
            "6800.00",
        ),
    ] {
        let line = cell(&sheet, key)?;
        ensure!(
            line.amount.minor == minor
                && line.presentation_sign == sign
                && line.display.text == display,
            "balance sheet {key}: {} {:?} {:?}, not {minor} {sign:?} {display:?}",
            line.amount.minor,
            line.presentation_sign,
            line.display.text
        );
    }
    let assets = cell(&sheet, "total.asset")?.amount.minor;
    let against = cell(&sheet, "total.liabilities_and_equity")?.amount.minor;
    ensure!(
        assets + against == 0,
        "total.asset {assets} and total.liabilities_and_equity {against} do not cancel"
    );
    let earnings = cell(&sheet, "current_earnings")?.amount.minor;
    let outcome = cell(&result, "result")?.amount.minor;
    ensure!(
        earnings == outcome && outcome == -180_000,
        "current_earnings {earnings} is not the profit and loss result {outcome}"
    );
    ensure!(
        sheet.current_earnings.map(|money| money.minor) == Some(-180_000),
        "current_earnings? is {:?}, not -180000",
        sheet.current_earnings
    );
    ensure!(
        bench.row_counts()? == counts && bench.digest()? == digest,
        "a statement query wrote a row"
    );
    Ok(())
}

/// INV-L08 report_totals_equal_trial_balance: with JS posted, the trial
/// balance and the profit and loss over 0001-01-01 to 2030-01-31 and the
/// balance sheet at 2030-01-31, drilled cell by cell: every report line
/// equals the sum of the signed trial-balance balances of its accounts, and
/// each drill returns postings that sum exactly to the cell, with no
/// negation.
pub fn inv_l08(_slice: Slice) -> Result<(), String> {
    let mut bench = Bench::with_ch()?;
    for (journal, posting_key) in [(J1, "inv-l08-j1"), (J2, "inv-l08-j2"), (J3, "inv-l08-j3")] {
        bench.post(&journal, posting_key)?;
    }
    let (balances, total) = bench.trial_balance("0001-01-01", "2030-01-31")?;
    ensure!(total == 0, "the trial balance totals {total}, not 0");
    let signed = |code: &str| {
        balances
            .iter()
            .find(|(row, _)| row == code)
            .map_or(0, |(_, balance)| *balance)
    };
    let types: BTreeMap<String, chart::AccountType> =
        chart::list_accounts(bench.ledger()?, &ChartFilter::default())
            .map_err(|error| format!("list_accounts: {error}"))?
            .into_iter()
            .map(|account| (account.code, account.account_type))
            .collect();
    let of_types = |wanted: &[chart::AccountType]| -> i64 {
        types
            .iter()
            .filter(|(_, account_type)| wanted.contains(account_type))
            .map(|(code, _)| signed(code))
            .sum()
    };
    use chart::AccountType::{Asset, Equity, Expense, Income, Liability};

    let selector = PeriodSelector::Range(DateRange {
        start: date("0001-01-01")?,
        end: date("2030-01-31")?,
    });
    // The trial balance: each cell drills through its account.
    let book_id = bench.fresh.session.book_id;
    let balance = posting::trial_balance(bench.ledger()?, book_id, &selector)
        .map_err(|error| format!("the trial balance: {error}"))?;
    for row in &balance.rows {
        let drilled = bench.drill(DrillTarget::Account(row.account_id, selector))?;
        let sum: i64 = drilled
            .postings
            .iter()
            .map(|drilled| drilled.line.amount_minor)
            .sum();
        ensure!(
            sum == row.balance.minor,
            "trial balance cell {}: its drill sums to {sum}, not {}",
            bench.code_of(row.account_id),
            row.balance.minor
        );
    }

    let sheet = bench.balance_sheet("2030-01-31")?;
    let result = bench.profit_and_loss("0001-01-01", "2030-01-31")?;
    for statement in [&sheet, &result] {
        for line in &statement.lines {
            let key = line.cell.row_key.as_str();
            let wanted = match (statement.kind, key) {
                (_, code) if types.contains_key(code) => signed(code),
                (posting::StatementKind::ProfitAndLoss, "total.income") => of_types(&[Income]),
                (posting::StatementKind::ProfitAndLoss, "total.expense") => of_types(&[Expense]),
                (posting::StatementKind::ProfitAndLoss, "result") => of_types(&[Income, Expense]),
                (posting::StatementKind::BalanceSheet, "total.asset") => of_types(&[Asset]),
                (posting::StatementKind::BalanceSheet, "total.liability") => of_types(&[Liability]),
                (posting::StatementKind::BalanceSheet, "current_earnings") => {
                    of_types(&[Income, Expense])
                }
                (posting::StatementKind::BalanceSheet, "total.equity") => {
                    of_types(&[Equity, Income, Expense])
                }
                (posting::StatementKind::BalanceSheet, "total.liabilities_and_equity") => {
                    of_types(&[Liability, Equity, Income, Expense])
                }
                (kind, other) => return Err(format!("{kind:?} has an unexpected line {other}")),
            };
            ensure!(
                line.amount.minor == wanted,
                "{:?} {key}: {}, but the trial balance gives {wanted}",
                statement.kind,
                line.amount.minor
            );
            let drilled = bench.drill(DrillTarget::Cell(line.cell.clone()))?;
            let sum: i64 = drilled
                .postings
                .iter()
                .map(|drilled| drilled.line.amount_minor)
                .sum();
            ensure!(
                sum == line.amount.minor,
                "{:?} {key}: its drill sums to {sum}, not {}",
                statement.kind,
                line.amount.minor
            );
        }
    }
    Ok(())
}

/// The S03 cases of INV-L16: O saves the setup answers through
/// `l4.permissions.save_vault_setting`, and a vault setting whose key is
/// outside the closed key list.
fn vault_setting_cases(bench: &mut Bench) -> Result<(), String> {
    let rows_before = bench.events()?.len();
    bench.tick()?;
    let saved: MasterDataReceipt = bench
        .fresh
        .dispatch(
            CommandName::SaveVaultSetting,
            &serde_json::json!({"change": {"kind": "setup_answers",
                "answers": {"multi_country": true, "multi_currency": false}}}),
        )
        .map_err(|error| format!("saving the setup answers: {error}"))?;
    // The first version belongs to the creation act, so this one is version 2.
    ensure!(
        saved.version == 2 && saved.object_ref == "setting:setup_answers",
        "the setup answers are saved as {} version {}",
        saved.object_ref,
        saved.version
    );
    let events = bench.events()?;
    ensure!(
        events.len() == rows_before + 1,
        "{} audit rows, not {}",
        events.len(),
        rows_before + 1
    );
    let row = events.last().ok_or_else(|| "no audit row".to_owned())?;
    ensure!(
        row.action.as_str() == "POLICY_CHANGED" && row.seq == saved.audit_seq,
        "the save wrote {} at seq {}, not POLICY_CHANGED at seq {}",
        row.action.as_str(),
        row.seq,
        saved.audit_seq
    );
    ensure!(
        saved.before_digest.is_some(),
        "the receipt has no before digest"
    );

    // Version rows are insert-only at storage level.
    let raw = bench.raw()?;
    for sql in [
        "UPDATE l4_vault_setting_version SET value = 'x' WHERE version = 1",
        "DELETE FROM l4_vault_setting_version WHERE version = 1",
        "UPDATE l4_vault_setting_version SET value = 'x' WHERE version = 2",
        "DELETE FROM l4_vault_setting_version WHERE version = 2",
    ] {
        ensure!(raw.execute(sql, []).is_err(), "{sql} did not abort");
    }

    // A key outside the closed key list: SettingUnknown, nothing written.
    let rows = bench.events()?.len();
    bench.tick()?;
    let unknown = bench.fresh.dispatch::<_, MasterDataReceipt>(
        CommandName::SaveVaultSetting,
        &serde_json::json!({"change": {"kind": "setting", "key": "favourite_colour", "value": "blue"}}),
    );
    ensure!(
        unknown.as_ref().err().map(CommandError::code) == Some("SettingUnknown"),
        "an unknown key gives {unknown:?}, not SettingUnknown"
    );
    ensure!(
        bench.events()?.len() == rows,
        "the refused key wrote an audit row"
    );
    let versions = bench.count("SELECT COUNT(*) FROM l4_vault_setting_version")?;
    ensure!(versions == 2, "{versions} setting version rows, not 2");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s01() -> Slice {
        Slice::parse("S01").expect("a slice")
    }

    fn s02() -> Slice {
        Slice::parse("S02").expect("a slice")
    }

    #[test]
    fn inv_l06_assets_equal_liabilities_plus_equity_including_current_earnings() {
        assert_eq!(inv_l06(s02()), Ok(()));
    }

    #[test]
    fn inv_l08_report_totals_equal_trial_balance() {
        assert_eq!(inv_l08(s02()), Ok(()));
    }

    #[test]
    fn inv_l01_debits_equal_credits_on_every_commit() {
        assert_eq!(inv_l01(s01()), Ok(()));
    }

    #[test]
    fn inv_l02_trial_balance_is_zero() {
        assert_eq!(inv_l02(s01()), Ok(()));
    }

    #[test]
    fn inv_l03_posted_document_cannot_be_updated_or_deleted() {
        assert_eq!(inv_l03(s01()), Ok(()));
    }

    #[test]
    fn inv_l04_reversal_restores_position() {
        assert_eq!(inv_l04(s01()), Ok(()));
    }

    #[test]
    fn inv_l05_audit_chain_is_unbroken_and_every_commit_writes_a_row() {
        assert_eq!(inv_l05(s01()), Ok(()));
    }

    #[test]
    fn inv_l13_only_human_actor_can_commit() {
        assert_eq!(inv_l13(s01()), Ok(()));
    }

    #[test]
    fn inv_l14_commit_is_idempotent() {
        assert_eq!(inv_l14(s01()), Ok(()));
    }

    #[test]
    fn inv_l16_master_data_change_writes_version_and_audit() {
        assert_eq!(inv_l16(s01()), Ok(()));
    }

    #[test]
    fn inv_l16_also_covers_the_vault_settings_from_s03() {
        let s03 = Slice::parse("S03").expect("a slice");
        assert_eq!(inv_l16(s03), Ok(()));
    }

    #[test]
    fn raw_sql_that_is_not_refused_is_a_cause() {
        let raw = Connection::open_in_memory().expect("opens");
        raw.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
            .expect("a table");
        let cause = must_abort(&raw, "DELETE FROM t", INSERT_ONLY).expect_err("not refused");
        assert!(cause.contains("1 rows changed"), "{cause}");
        let cause =
            must_abort(&raw, "DELETE FROM missing", INSERT_ONLY).expect_err("another failure");
        assert!(cause.contains("not refused by its trigger"), "{cause}");

        // A foreign-key refusal stops the statement, but it is not the
        // trigger's: a cause.
        raw.execute_batch(
            "PRAGMA foreign_keys = ON; \
             CREATE TABLE parent (id INTEGER PRIMARY KEY); INSERT INTO parent VALUES (1); \
             CREATE TABLE child (parent_id INTEGER REFERENCES parent (id)); \
             INSERT INTO child VALUES (1);",
        )
        .expect("two tables");
        let cause = must_abort(&raw, "DELETE FROM parent", INSERT_ONLY).expect_err("a key");
        assert!(cause.contains("not refused by its trigger"), "{cause}");

        // A trigger with another text is not the refusal asked for.
        raw.execute_batch(
            "INSERT INTO t VALUES (2); \
             CREATE TRIGGER t_no_delete BEFORE DELETE ON t \
             BEGIN SELECT RAISE(ABORT, 't is insert-only'); END; \
             CREATE TRIGGER t_no_update BEFORE UPDATE ON t \
             BEGIN SELECT RAISE(ABORT, 'something else'); END;",
        )
        .expect("two triggers");
        assert_eq!(must_abort(&raw, "DELETE FROM t", INSERT_ONLY), Ok(()));
        let cause = must_abort(&raw, "UPDATE t SET x = 3", INSERT_ONLY).expect_err("another text");
        assert!(cause.contains("not refused by its trigger"), "{cause}");
    }
}
