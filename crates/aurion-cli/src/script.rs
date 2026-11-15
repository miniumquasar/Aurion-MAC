//! Scripts: named scenarios compiled into `aurion-cli` (08, Terms). A
//! script sends commands through `l4.commands.dispatch`, never the kernel
//! functions directly, against a fresh temporary ledger composed with a
//! fixture clock, and compares what it gets with a golden file of this
//! crate. Run as `aurion-cli script <name>`.
//!
//! A script builds a JSON value of the golden file's shape from the
//! results and reports every place where the two differ, one line each.
//! Hashes and digests cannot be worked by hand, so the golden file holds
//! none: the script checks them by their structure instead (the chain
//! verifies; a version's before digest is the previous after digest).

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::{self, AuditFilter, AuditRange, MasterDataReceipt};
use aurion_l1_ledger::chart::{Account, AccountId};
use aurion_l1_ledger::journal::{LineInput, ManualJournalDraftId, ManualJournalDraftView};
use aurion_l1_ledger::posting::{
    CommitReceipt, DateRange, DocumentId, DocumentView, DrillResult, DrillTarget, IdempotencyKey,
    PeriodSelector, PresentationSign, Statement, TrialBalance,
};
use aurion_l1_ledger::{Date, UtcTimestamp};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{
    BalanceSheetArgs, DrillDownArgs, ListAccountsArgs, ListDocumentsArgs,
    ListManualJournalDraftsArgs, PostManualJournalArgs, ProfitAndLossArgs,
    ReverseManualJournalArgs, SaveAccountArgs, SaveManualJournalDraftArgs, TrialBalanceArgs,
};
use aurion_money::MoneyText;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::compose::FreshLedger;
use crate::test_data::{self, CH, J1, J2, J3, JournalEntry};

/// The names of the compiled scripts.
pub const SCRIPTS: &[&str] = &["s01-golden-tb", "s02-drill"];

/// Runs the script `name`: `None` when there is no such script, else one
/// line per difference from its golden file (none when it matches).
pub fn run(name: &str) -> Option<Vec<String>> {
    match name {
        "s01-golden-tb" => Some(compare(GOLDEN_S01, s01_golden_tb)),
        "s02-drill" => Some(compare(GOLDEN_S02, s02_drill)),
        _ => None,
    }
}

/// The golden file of `s01-golden-tb`, written by hand from the figures of
/// the scenario (never from the program's output).
const GOLDEN_S01: &str = include_str!("../golden/s01-golden-tb.json");

/// The golden file of `s02-drill`, worked by hand from the S01 golden data
/// under the statement layout of 08 S02 (never from the program's output).
const GOLDEN_S02: &str = include_str!("../golden/s02-drill.json");

/// Runs `scenario` and compares what it built with `golden`. A scenario
/// that stops early is reported with its cause, and only the parts it
/// built are compared.
fn compare(
    golden: &str,
    scenario: fn(&mut Map<String, Value>) -> Result<(), String>,
) -> Vec<String> {
    let expected: Value = match serde_json::from_str(golden) {
        Ok(expected) => expected,
        Err(error) => return vec![format!("the golden file does not parse: {error}")],
    };
    let mut actual = Map::new();
    let stopped = scenario(&mut actual);
    let mut lines = Vec::new();
    match stopped {
        Ok(()) => differences("", &expected, &Value::Object(actual), &mut lines),
        Err(cause) => {
            lines.push(format!("the scenario stopped: {cause}"));
            for (key, value) in &actual {
                let golden = expected.get(key).unwrap_or(&Value::Null);
                differences(key, golden, value, &mut lines);
            }
        }
    }
    lines
}

/// Every place where `actual` differs from `expected`, as
/// `<path>: expected <x>, got <y>`.
pub fn differences(path: &str, expected: &Value, actual: &Value, lines: &mut Vec<String>) {
    let child = |key: &str| {
        if path.is_empty() {
            key.to_owned()
        } else {
            format!("{path}.{key}")
        }
    };
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => {
            let mut keys: Vec<&String> = expected.keys().chain(actual.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                missing_or_differs(&child(key), expected.get(key), actual.get(key), lines);
            }
        }
        (Value::Array(expected), Value::Array(actual)) => {
            for index in 0..expected.len().max(actual.len()) {
                missing_or_differs(
                    &format!("{path}[{index}]"),
                    expected.get(index),
                    actual.get(index),
                    lines,
                );
            }
        }
        (expected, actual) if expected != actual => {
            lines.push(format!("{path}: expected {expected}, got {actual}"));
        }
        _ => {}
    }
}

fn missing_or_differs(
    path: &str,
    expected: Option<&Value>,
    actual: Option<&Value>,
    lines: &mut Vec<String>,
) {
    match (expected, actual) {
        (Some(expected), Some(actual)) => differences(path, expected, actual, lines),
        (Some(expected), None) => lines.push(format!("{path}: expected {expected}, got nothing")),
        (None, Some(actual)) => lines.push(format!("{path}: not expected, got {actual}")),
        (None, None) => {}
    }
}

/// The scenario of `s01-golden-tb`: CH saved, J1 to J3 posted, J2 posted
/// again with its key, J2 reversed, 6000 renamed, then every read.
struct S01 {
    fresh: FreshLedger,
    /// The id of each account by code, from its save receipt.
    accounts: BTreeMap<String, AccountId>,
    /// The newest save receipt of each account, by code.
    receipts: BTreeMap<String, MasterDataReceipt>,
}

fn utc(text: &str) -> Result<UtcTimestamp, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a UTC time: {error}"))
}

fn date(text: &str) -> Result<Date, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a date: {error}"))
}

fn key(text: &str) -> Result<IdempotencyKey, String> {
    IdempotencyKey::new(text).map_err(|error| format!("{text} is not a key: {error}"))
}

fn value<T: Serialize>(item: &T) -> Result<Value, String> {
    serde_json::to_value(item).map_err(|error| format!("a result does not serialise: {error}"))
}

impl S01 {
    /// Sets the clock to `at` and dispatches.
    fn dispatch<A: Serialize, R: DeserializeOwned>(
        &mut self,
        at: &str,
        command: CommandName,
        arguments: &A,
    ) -> Result<R, String> {
        self.fresh.clock.set(utc(at)?);
        self.fresh
            .dispatch(command, arguments)
            .map_err(|error| format!("{command} at {at}: {error}"))
    }

    fn account_id(&self, code: &str) -> Result<AccountId, String> {
        self.accounts
            .get(code)
            .copied()
            .ok_or_else(|| format!("account {code} was not saved"))
    }

    fn code_of(&self, account_id: AccountId) -> String {
        self.accounts
            .iter()
            .find(|(_, id)| **id == account_id)
            .map_or_else(|| format!("account {account_id}"), |(code, _)| code.clone())
    }

    /// Saves an account and returns its entry of `account_saves`.
    fn save_account(
        &mut self,
        at: &str,
        code: &str,
        account_id: Option<AccountId>,
        name: &str,
    ) -> Result<Value, String> {
        let entry = test_data::ch_entry(code).ok_or_else(|| format!("{code} is not in CH"))?;
        let mut account = entry.input(account_id);
        account.name = name.to_owned();
        let receipt: MasterDataReceipt =
            self.dispatch(at, CommandName::SaveAccount, &SaveAccountArgs { account })?;
        // The before digest is checked by structure: absent for a first
        // version, else the after digest of the version before.
        let before = match (&receipt.before_digest, self.receipts.get(code)) {
            (None, _) => "none".to_owned(),
            (Some(before), Some(previous)) if *before == previous.after_digest => {
                "previous_after".to_owned()
            }
            (Some(before), _) => format!("{before}, which is not the previous after digest"),
        };
        if account_id.is_none() {
            let id = receipt
                .object_ref
                .strip_prefix("account:")
                .and_then(|id| id.parse().ok())
                .ok_or_else(|| format!("{code} was saved as {}", receipt.object_ref))?;
            self.accounts.insert(code.to_owned(), id);
        }
        let saved = json!({
            "utc": at,
            "code": code,
            "object_ref": receipt.object_ref,
            "version": receipt.version,
            "before": before,
            "audit_seq": receipt.audit_seq,
        });
        self.receipts.insert(code.to_owned(), receipt);
        Ok(saved)
    }

    fn draft_args(&self, journal: &JournalEntry) -> Result<SaveManualJournalDraftArgs, String> {
        let mut lines = Vec::new();
        for (code, amount) in journal.lines {
            lines.push(LineInput {
                account_id: self.account_id(code)?,
                amount: MoneyText {
                    text: (*amount).to_owned(),
                    currency: test_data::CURRENCY.to_owned(),
                },
                narrative: None,
            });
        }
        Ok(SaveManualJournalDraftArgs {
            draft_id: None,
            date: date(journal.date)?,
            adjustment: false,
            lines,
            narrative: journal.name.to_owned(),
        })
    }

    fn audit_rows(&mut self) -> Result<Vec<audit::AuditEvent>, String> {
        let session = self.fresh.session()?;
        audit::list_events(session.connection(), &AuditFilter::default())
            .map_err(|error| format!("the audit rows cannot be read: {error}"))
    }

    fn documents(&mut self, at: &str) -> Result<Vec<DocumentView>, String> {
        self.dispatch(
            at,
            CommandName::ListDocuments,
            &ListDocumentsArgs::default(),
        )
    }

    /// The entry of `commits` for a receipt, with the counts after it.
    fn commit_entry(
        &mut self,
        at: &str,
        step: &str,
        receipt: &CommitReceipt,
    ) -> Result<Value, String> {
        let documents = self.documents(at)?.len();
        let audit_rows = self.audit_rows()?.len();
        Ok(json!({
            "utc": at,
            "step": step,
            "document_id": receipt.document_id,
            "journal_code": receipt.journal_code,
            "number": receipt.number,
            "audit_seq": receipt.audit_seq,
            "replayed": receipt.replayed,
            "documents_after": documents,
            "audit_rows_after": audit_rows,
        }))
    }

    fn document_entry(&self, document: &DocumentView) -> Result<Value, String> {
        let header = &document.intent.header;
        let postings: Vec<Value> = document
            .intent
            .postings
            .iter()
            .map(|posting| {
                json!({
                    "code": self.code_of(posting.account_id),
                    "amount_minor": posting.amount_minor.to_string(),
                })
            })
            .collect();
        Ok(json!({
            "document_id": document.document_id,
            "journal_code": document.journal_code,
            "number": document.number,
            "document_type": header.document_type,
            "date": header.dates.date,
            "adjustment": header.adjustment,
            "reversal": header.reversal,
            "reverses_document_id": header.reverses_document_id,
            "reversed_by": document.reversed_by,
            "origin": value(&document.provenance.origin)?,
            "decision": value(&document.provenance.decision)?,
            "approved_by": document.provenance.approved_by,
            "approved_at": document.provenance.approved_at,
            "postings": postings,
        }))
    }
}

fn s01_golden_tb(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s01-golden-tb"));
    let mut run = S01 {
        fresh: FreshLedger::new(utc("2030-01-01T09:00:00Z")?)?,
        accounts: BTreeMap::new(),
        receipts: BTreeMap::new(),
    };

    // Step 1: CH, in order.
    let mut saves = Vec::new();
    for entry in CH {
        saves.push(run.save_account("2030-01-01T09:00:00Z", entry.code, None, entry.name)?);
    }
    actual.insert("account_saves".to_owned(), Value::Array(saves.clone()));

    // Steps 2 to 4: each journal saved as a draft and posted with its key.
    let mut drafts = Vec::new();
    let mut commits = Vec::new();
    let mut draft_of_j2 = None;
    let mut document_of_j2 = None;
    for (journal, at, posting_key) in [
        (J1, "2030-01-05T09:00:00Z", "s01-J1"),
        (J2, "2030-01-15T09:00:00Z", "s01-J2"),
        (J3, "2030-01-20T09:00:00Z", "s01-J3"),
    ] {
        let args = run.draft_args(&journal)?;
        let draft_id: ManualJournalDraftId =
            run.dispatch(at, CommandName::SaveManualJournalDraft, &args)?;
        drafts.push(json!({"utc": at, "journal": journal.name, "draft_id": draft_id}));
        actual.insert("drafts".to_owned(), Value::Array(drafts.clone()));
        let post = PostManualJournalArgs {
            draft_id,
            idempotency_key: key(posting_key)?,
        };
        let receipt: CommitReceipt = run.dispatch(at, CommandName::PostManualJournal, &post)?;
        if journal.name == "J2" {
            draft_of_j2 = Some(draft_id);
            document_of_j2 = Some(receipt.document_id);
        }
        let step = format!("post {}, key {posting_key}", journal.name);
        commits.push(run.commit_entry(at, &step, &receipt)?);
        actual.insert("commits".to_owned(), Value::Array(commits.clone()));
    }
    let draft_of_j2 = draft_of_j2.ok_or("J2 was not saved as a draft")?;
    let document_of_j2: DocumentId = document_of_j2.ok_or("J2 was not posted")?;

    // Step 5: J2's draft posted again with its key replays step 3.
    let at = "2030-01-21T09:00:00Z";
    let again = PostManualJournalArgs {
        draft_id: draft_of_j2,
        idempotency_key: key("s01-J2")?,
    };
    let receipt: CommitReceipt = run.dispatch(at, CommandName::PostManualJournal, &again)?;
    commits.push(run.commit_entry(at, "post J2 again, key s01-J2", &receipt)?);
    actual.insert("commits".to_owned(), Value::Array(commits.clone()));

    // Step 6: J2 reversed, dated 2030-01-16.
    let at = "2030-01-25T09:00:00Z";
    let reverse = ReverseManualJournalArgs {
        document_id: document_of_j2,
        date: Some(date("2030-01-16")?),
        idempotency_key: key("s01-R2")?,
    };
    let receipt: CommitReceipt = run.dispatch(at, CommandName::ReverseManualJournal, &reverse)?;
    commits.push(run.commit_entry(
        at,
        &format!("reverse document {document_of_j2} dated 2030-01-16, key s01-R2"),
        &receipt,
    )?);
    actual.insert("commits".to_owned(), Value::Array(commits));

    // Step 7: 6000 renamed, every other field unchanged.
    let rent = run.account_id("6000")?;
    saves.push(run.save_account("2030-01-26T09:00:00Z", "6000", Some(rent), "Rent and rates")?);
    actual.insert("account_saves".to_owned(), Value::Array(saves));

    // Step 8: the reads, at the last instant.
    let at = "2030-01-26T09:00:00Z";
    let accounts: Vec<Account> =
        run.dispatch(at, CommandName::ListAccounts, &ListAccountsArgs::default())?;
    actual.insert("accounts".to_owned(), value(&accounts)?);

    let range = DateRange {
        start: date("2030-01-01")?,
        end: date("2030-01-31")?,
    };
    let balance: TrialBalance = run.dispatch(
        at,
        CommandName::TrialBalance,
        &TrialBalanceArgs {
            selector: PeriodSelector::Range(range),
        },
    )?;
    let PeriodSelector::Range(covered) = balance.selector;
    let rows: Vec<Value> = balance
        .rows
        .iter()
        .map(|row| {
            json!({
                "code": run.code_of(row.account_id),
                "balance": row.balance.minor.to_string(),
            })
        })
        .collect();
    actual.insert(
        "trial_balance".to_owned(),
        json!({
            "start": covered.start,
            "end": covered.end,
            "currency": balance.total.currency.alpha3(),
            "rows": rows,
            "total": balance.total.minor.to_string(),
        }),
    );

    let mut documents = Vec::new();
    for document in run.documents(at)? {
        documents.push(run.document_entry(&document)?);
    }
    actual.insert("documents".to_owned(), Value::Array(documents));

    let left: Vec<ManualJournalDraftView> = run.dispatch(
        at,
        CommandName::ListManualJournalDrafts,
        &ListManualJournalDraftsArgs {},
    )?;
    let left: Vec<Value> = left.iter().map(|draft| json!(draft.draft_id)).collect();
    actual.insert("drafts_left".to_owned(), Value::Array(left));

    // The audit trail, read through the session.
    let rows: Vec<Value> = run
        .audit_rows()?
        .iter()
        .map(|event| {
            json!({
                "seq": event.seq,
                "utc": event.utc,
                "actor": event.actor,
                "action": event.action,
                "object_ref": event.object_ref,
            })
        })
        .collect();
    actual.insert("audit".to_owned(), Value::Array(rows));
    let session = run.fresh.session()?;
    let chain = audit::verify_chain(session.connection(), &AuditRange::ALL)
        .map_err(|error| format!("the chain cannot be verified: {error}"))?;
    actual.insert(
        "audit_chain".to_owned(),
        json!({"ok": chain.ok, "first_bad_seq": chain.first_bad_seq}),
    );
    Ok(())
}

/// The postings behind one cell as the golden file shows them: the
/// postings' signed sum, the documents and each posting by document,
/// index, account code and amount.
fn drill_json(run: &S01, drilled: &DrillResult) -> (i64, Value, Value) {
    let sum = drilled
        .postings
        .iter()
        .map(|posting| posting.line.amount_minor)
        .sum();
    let documents: Vec<Value> = drilled
        .documents
        .iter()
        .map(|document| json!(document.document_id))
        .collect();
    let postings: Vec<Value> = drilled
        .postings
        .iter()
        .map(|posting| {
            json!({
                "document_id": posting.reference.document_id,
                "posting_index": posting.reference.posting_index,
                "code": run.code_of(posting.line.account_id),
                "amount_minor": posting.line.amount_minor.to_string(),
            })
        })
        .collect();
    (sum, Value::Array(documents), Value::Array(postings))
}

fn sign_name(sign: PresentationSign) -> &'static str {
    match sign {
        PresentationSign::AsIs => "as_is",
        PresentationSign::Negated => "negated",
    }
}

impl S01 {
    /// The S01 scenario's data without its recording: CH saved, J1 to J3
    /// posted, J2 reversed on 2030-01-16 and 6000 renamed.
    fn load_golden_data(&mut self) -> Result<(), String> {
        for entry in CH {
            self.save_account("2030-01-01T09:00:00Z", entry.code, None, entry.name)?;
        }
        let mut document_of_j2 = None;
        for (journal, at, posting_key) in [
            (J1, "2030-01-05T09:00:00Z", "s02-J1"),
            (J2, "2030-01-15T09:00:00Z", "s02-J2"),
            (J3, "2030-01-20T09:00:00Z", "s02-J3"),
        ] {
            let args = self.draft_args(&journal)?;
            let draft_id: ManualJournalDraftId =
                self.dispatch(at, CommandName::SaveManualJournalDraft, &args)?;
            let post = PostManualJournalArgs {
                draft_id,
                idempotency_key: key(posting_key)?,
            };
            let receipt: CommitReceipt =
                self.dispatch(at, CommandName::PostManualJournal, &post)?;
            if journal.name == "J2" {
                document_of_j2 = Some(receipt.document_id);
            }
        }
        let reverse = ReverseManualJournalArgs {
            document_id: document_of_j2.ok_or("J2 was not posted")?,
            date: Some(date("2030-01-16")?),
            idempotency_key: key("s02-R2")?,
        };
        let _: CommitReceipt = self.dispatch(
            "2030-01-25T09:00:00Z",
            CommandName::ReverseManualJournal,
            &reverse,
        )?;
        let rent = self.account_id("6000")?;
        self.save_account("2030-01-26T09:00:00Z", "6000", Some(rent), "Rent and rates")?;
        Ok(())
    }

    fn drill(&mut self, at: &str, target: DrillTarget) -> Result<DrillResult, String> {
        self.dispatch(at, CommandName::DrillDown, &DrillDownArgs { target })
    }

    /// The cells of a statement, each with its drill, as the golden file
    /// shows them.
    fn statement_json(&mut self, at: &str, statement: &Statement) -> Result<Value, String> {
        let PeriodSelector::Range(covered) = statement.selector;
        let mut cells = Vec::new();
        for line in &statement.lines {
            let drilled = self.drill(at, DrillTarget::Cell(line.cell.clone()))?;
            let (sum, documents, postings) = drill_json(self, &drilled);
            cells.push(json!({
                "row_key": line.cell.row_key,
                "label": line.label,
                "amount": line.amount.minor.to_string(),
                "presentation_sign": sign_name(line.presentation_sign),
                "display": line.display.text,
                "sum": sum.to_string(),
                "documents": documents,
                "postings": postings,
            }));
        }
        Ok(json!({
            "start": covered.start,
            "end": covered.end,
            "current_earnings": statement.current_earnings.map(|money| money.minor.to_string()),
            "cells": cells,
        }))
    }
}

/// The scenario of `s02-drill`: the S01 golden data, then the trial
/// balance, the profit and loss and the balance sheet with every cell
/// drilled.
fn s02_drill(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s02-drill"));
    let mut run = S01 {
        fresh: FreshLedger::new(utc("2030-01-01T09:00:00Z")?)?,
        accounts: BTreeMap::new(),
        receipts: BTreeMap::new(),
    };
    run.load_golden_data()?;
    let at = "2030-02-01T09:00:00Z";
    let january = DateRange {
        start: date("2030-01-01")?,
        end: date("2030-01-31")?,
    };

    // The trial balance: a cell per account, drilled through its account.
    let selector = PeriodSelector::Range(january);
    let balance: TrialBalance = run.dispatch(
        at,
        CommandName::TrialBalance,
        &TrialBalanceArgs { selector },
    )?;
    let mut cells = Vec::new();
    for row in &balance.rows {
        let drilled = run.drill(at, DrillTarget::Account(row.account_id, selector))?;
        let (sum, documents, postings) = drill_json(&run, &drilled);
        cells.push(json!({
            "row_key": run.code_of(row.account_id),
            "amount": row.balance.minor.to_string(),
            "sum": sum.to_string(),
            "documents": documents,
            "postings": postings,
        }));
    }
    actual.insert(
        "trial_balance".to_owned(),
        json!({
            "start": january.start,
            "end": january.end,
            "currency": balance.total.currency.alpha3(),
            "total": balance.total.minor.to_string(),
            "cells": cells,
        }),
    );

    let statement: Statement = run.dispatch(
        at,
        CommandName::ProfitAndLoss,
        &ProfitAndLossArgs { selector },
    )?;
    let shown = run.statement_json(at, &statement)?;
    actual.insert("profit_and_loss".to_owned(), shown);

    let statement: Statement = run.dispatch(
        at,
        CommandName::BalanceSheet,
        &BalanceSheetArgs { as_at: january.end },
    )?;
    let shown = run.statement_json(at, &statement)?;
    actual.insert("balance_sheet".to_owned(), shown);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(expected: Value, actual: Value) -> Vec<String> {
        let mut lines = Vec::new();
        differences("", &expected, &actual, &mut lines);
        lines
    }

    #[test]
    fn equal_values_have_no_difference() {
        let value = json!({"a": [1, {"b": "x"}], "c": null});
        assert_eq!(lines_of(value.clone(), value), Vec::<String>::new());
    }

    #[test]
    fn each_difference_is_one_line_with_its_path() {
        let expected = json!({"a": [1, 2], "b": {"c": "x"}, "d": true});
        let actual = json!({"a": [1, 3, 4], "b": {"c": "y"}, "e": false});
        assert_eq!(
            lines_of(expected, actual),
            [
                "a[1]: expected 2, got 3",
                "a[2]: not expected, got 4",
                "b.c: expected \"x\", got \"y\"",
                "d: expected true, got nothing",
                "e: not expected, got false",
            ]
        );
    }

    #[test]
    fn the_golden_file_parses_and_has_every_part() {
        let golden: Value = serde_json::from_str(GOLDEN_S01).expect("the golden file parses");
        for part in [
            "script",
            "account_saves",
            "drafts",
            "commits",
            "accounts",
            "trial_balance",
            "documents",
            "drafts_left",
            "audit",
            "audit_chain",
        ] {
            assert!(golden.get(part).is_some(), "{part}");
        }
        assert_eq!(golden["audit"].as_array().map(Vec::len), Some(16));
        assert_eq!(golden["account_saves"].as_array().map(Vec::len), Some(12));
    }

    #[test]
    fn an_unknown_script_is_none() {
        assert_eq!(run("s99-nothing"), None);
        assert_eq!(SCRIPTS, ["s01-golden-tb", "s02-drill"]);
    }

    #[test]
    fn a_changed_golden_figure_is_one_difference() {
        let changed = GOLDEN_S01.replacen(r#""800000""#, r#""800001""#, 1);
        assert_eq!(
            compare(&changed, s01_golden_tb),
            [r#"trial_balance.rows[0].balance: expected "800001", got "800000""#]
        );
    }

    #[test]
    fn s01_golden_tb_matches_its_golden_file() {
        assert_eq!(run("s01-golden-tb"), Some(Vec::new()));
    }

    #[test]
    fn s02_drill_matches_its_golden_file() {
        assert_eq!(run("s02-drill"), Some(Vec::new()));
    }

    #[test]
    fn the_s02_golden_file_has_every_statement_and_each_cell_sums_to_its_postings() {
        let golden: Value = serde_json::from_str(GOLDEN_S02).expect("the golden file parses");
        for part in [
            "script",
            "trial_balance",
            "profit_and_loss",
            "balance_sheet",
        ] {
            assert!(golden.get(part).is_some(), "{part}");
        }
        for statement in ["trial_balance", "profit_and_loss", "balance_sheet"] {
            for cell in golden[statement]["cells"].as_array().expect("cells") {
                let sum: i64 = cell["postings"]
                    .as_array()
                    .expect("postings")
                    .iter()
                    .map(|posting| {
                        posting["amount_minor"]
                            .as_str()
                            .and_then(|text| text.parse::<i64>().ok())
                            .expect("an amount")
                    })
                    .sum();
                assert_eq!(cell["sum"], json!(sum.to_string()), "{statement} {cell}");
                assert_eq!(cell["amount"], cell["sum"], "{statement} {cell}");
            }
        }
    }
}
