//! The scenarios of S08: `s08-toy-year` takes the toy year of S01 through a fiscal year,
//! a management slice, a statutory period, the lock date, the year-end close, the balance
//! sheet after the close, the reopening by reversal and a second close; `s08-strict-policy`
//! drives the strict policy fixture of INV-L15. Everything goes through
//! `l4.commands.dispatch`. The golden files are worked by hand.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::{MasterDataReceipt, Reason};
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::journal::{LineInput, ManualJournalDraftId};
use aurion_l1_ledger::period::{
    FiscalYearId, FiscalYearList, LedgerPolicy, ManagementSliceId, StatutoryPeriodId,
    StatutoryPeriodState, YearEndClosePreview,
};
use aurion_l1_ledger::posting::{CommitReceipt, DateRange, PeriodSelector, Statement, TrialBalance};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{
    ApplyLedgerPolicyArgs, BalanceSheetArgs, BuildYearEndCloseArgs, CloseYearArgs,
    CreateFiscalYearArgs, DefineManagementSliceArgs, DefineStatutoryPeriodArgs, LedgerPolicyArgs,
    ListFiscalYearsArgs, PostManualJournalArgs, ProfitAndLossArgs, ReopenYearArgs, SaveAccountArgs,
    SaveManualJournalDraftArgs, SetLockDateArgs, TransitionStatutoryPeriodArgs, TrialBalanceArgs,
};
use aurion_money::MoneyText;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::{date, key, utc};
use crate::compose::FreshLedger;
use crate::test_data::{self, CH};

struct Run {
    fresh: FreshLedger,
    accounts: BTreeMap<String, AccountId>,
    keys: u32,
}

fn money(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: test_data::CURRENCY.to_owned(),
    }
}

impl Run {
    fn new(fresh: FreshLedger) -> Result<Run, String> {
        let mut run = Run {
            fresh,
            accounts: BTreeMap::new(),
            keys: 0,
        };
        for entry in CH {
            let receipt: MasterDataReceipt = run.send(
                CommandName::SaveAccount,
                &SaveAccountArgs {
                    account: entry.input(None),
                },
            )?;
            let id = receipt
                .object_ref
                .strip_prefix("account:")
                .and_then(|id| id.parse().ok())
                .ok_or_else(|| format!("{} was saved as {}", entry.code, receipt.object_ref))?;
            run.accounts.insert(entry.code.to_owned(), id);
        }
        Ok(run)
    }

    fn send<A: Serialize, R: DeserializeOwned>(
        &mut self,
        command: CommandName,
        arguments: &A,
    ) -> Result<R, String> {
        self.fresh
            .dispatch(command, arguments)
            .map_err(|error| format!("{command}: {error}"))
    }

    /// `ok`, or the code a command is refused with.
    fn outcome<A: Serialize>(&mut self, command: CommandName, arguments: &A) -> String {
        match self.fresh.dispatch::<A, Value>(command, arguments) {
            Ok(_) => "ok".to_owned(),
            Err(error) => error.code().to_owned(),
        }
    }

    fn at(&mut self, instant: &str) -> Result<(), String> {
        self.fresh.clock.set(utc(instant)?);
        Ok(())
    }

    fn account(&self, code: &str) -> Result<AccountId, String> {
        self.accounts
            .get(code)
            .copied()
            .ok_or_else(|| format!("account {code} was not saved"))
    }

    fn next_key(&mut self, label: &str) -> Result<aurion_l1_ledger::posting::IdempotencyKey, String> {
        self.keys += 1;
        key(&format!("{label}-{}", self.keys))
    }

    fn count(&mut self, sql: &str) -> Result<i64, String> {
        self.fresh
            .raw()?
            .query_row(sql, [], |row| row.get(0))
            .map_err(|error| format!("{sql}: {error}"))
    }

    fn audit(&mut self, code: &str) -> Result<i64, String> {
        self.fresh
            .raw()?
            .query_row(
                "SELECT COUNT(*) FROM l1_audit_event WHERE action = ?1",
                [code],
                |row| row.get(0),
            )
            .map_err(|error| format!("the audit rows of {code}: {error}"))
    }

    /// A manual journal Dr `debit`, Cr `credit` of `amount`, posted: the receipt, or the
    /// code that refuses it.
    fn journal(
        &mut self,
        on: &str,
        debit: &str,
        credit: &str,
        amount: &str,
        adjustment: bool,
    ) -> Result<Result<CommitReceipt, String>, String> {
        let draft: ManualJournalDraftId = self.send(
            CommandName::SaveManualJournalDraft,
            &SaveManualJournalDraftArgs {
                draft_id: None,
                date: date(on)?,
                adjustment,
                narrative: "journal".to_owned(),
                lines: vec![
                    LineInput {
                        account_id: self.account(debit)?,
                        amount: money(amount),
                        narrative: None,
                    },
                    LineInput {
                        account_id: self.account(credit)?,
                        amount: money(&format!("-{amount}")),
                        narrative: None,
                    },
                ],
            },
        )?;
        let idempotency_key = self.next_key("journal")?;
        Ok(self
            .fresh
            .dispatch::<_, CommitReceipt>(
                CommandName::PostManualJournal,
                &PostManualJournalArgs {
                    draft_id: draft,
                    idempotency_key,
                },
            )
            .map_err(|error| error.code().to_owned()))
    }

    /// The postings of a document as (account code, minor units), ordered by code.
    fn postings(&mut self, receipt: &CommitReceipt) -> Result<Value, String> {
        let document: i64 = receipt
            .document_id
            .to_string()
            .parse()
            .map_err(|_| "a document id".to_owned())?;
        let raw = self.fresh.raw()?;
        let mut statement = raw
            .prepare(
                "SELECT version.code, SUM(posting.amount_minor) FROM l1_posting AS posting \
                 JOIN l1_account_version AS version ON version.account_id = posting.account_id \
                 WHERE posting.document_id = ?1 GROUP BY version.code ORDER BY version.code",
            )
            .map_err(|error| format!("the postings: {error}"))?;
        let rows = statement
            .query_map([document], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|error| format!("the postings: {error}"))?;
        let mut shown = Vec::new();
        for row in rows {
            let (code, minor) = row.map_err(|error| format!("a posting: {error}"))?;
            shown.push(json!([code, minor.to_string()]));
        }
        Ok(Value::Array(shown))
    }

    fn document(&mut self, step: &str, receipt: &CommitReceipt) -> Result<Value, String> {
        Ok(json!({
            "step": step,
            "journal_code": receipt.journal_code,
            "number": receipt.number,
            "postings": self.postings(receipt)?,
        }))
    }

    fn lock_date(&mut self) -> Result<Value, String> {
        let list: FiscalYearList = self.send(CommandName::ListFiscalYears, &ListFiscalYearsArgs {})?;
        Ok(match list.lock_date {
            Some(lock) => json!(lock.to_string()),
            None => Value::Null,
        })
    }

    fn lock(&mut self, on: &str, reason: Option<&str>) -> Result<String, String> {
        let reason = reason
            .map(|text| Reason::new(text).map_err(|error| error.to_string()))
            .transpose()?;
        Ok(self.outcome(
            CommandName::SetLockDate,
            &SetLockDateArgs {
                date: date(on)?,
                // A move back takes the person's own passphrase, re-entered (owner decision of
                // 13 December 2026); the vault's test passphrase stands for it.
                passphrase: reason.as_ref().map(|_| crate::compose::TEST_PASSPHRASE.to_owned()),
                reason,
            },
        ))
    }

    fn create_year(&mut self, start: &str, end: &str, adjustment: bool) -> Result<String, String> {
        Ok(self.outcome(
            CommandName::CreateFiscalYear,
            &CreateFiscalYearArgs {
                start: date(start)?,
                end: date(end)?,
                adjustment_period: adjustment,
                long_year: None,
            },
        ))
    }

    fn close(&mut self, year: FiscalYearId) -> Result<Result<CommitReceipt, String>, String> {
        let idempotency_key = self.next_key("close")?;
        Ok(self
            .fresh
            .dispatch::<_, CommitReceipt>(
                CommandName::CloseYear,
                &CloseYearArgs {
                    fiscal_year_id: year,
                    idempotency_key,
                },
            )
            .map_err(|error| error.code().to_owned()))
    }

    fn reopen(&mut self, year: FiscalYearId, reason: &str) -> Result<Result<CommitReceipt, String>, String> {
        let idempotency_key = self.next_key("reopen")?;
        let reason = Reason::new(reason).map_err(|error| error.to_string())?;
        Ok(self
            .fresh
            .dispatch::<_, CommitReceipt>(
                CommandName::ReopenYear,
                &ReopenYearArgs {
                    fiscal_year_id: year,
                    reason,
                    idempotency_key,
                },
            )
            .map_err(|error| error.code().to_owned()))
    }

    fn first_year(&mut self) -> Result<FiscalYearId, String> {
        let list: FiscalYearList = self.send(CommandName::ListFiscalYears, &ListFiscalYearsArgs {})?;
        list.years
            .first()
            .map(|year| year.fiscal_year_id)
            .ok_or_else(|| "no fiscal year".to_owned())
    }

    fn total(&mut self) -> Result<Value, String> {
        let selector = PeriodSelector::Range(DateRange {
            start: date("0001-01-01")?,
            end: date("9999-12-31")?,
        });
        let balance: TrialBalance =
            self.send(CommandName::TrialBalance, &TrialBalanceArgs { selector })?;
        Ok(json!(balance.total.minor.to_string()))
    }
}

fn cell(statement: &Statement, row_key: &str) -> Result<Value, String> {
    let line = statement
        .lines
        .iter()
        .find(|line| line.cell.row_key == row_key)
        .ok_or_else(|| format!("the statement has no {row_key}"))?;
    Ok(json!([line.amount.minor.to_string(), line.display.text]))
}

/// `s08-toy-year`: the toy year of S01 closed and reopened.
pub(super) fn s08_toy_year(actual: &mut Map<String, Value>) -> Result<(), String> {
    let mut run = Run::new(FreshLedger::new(utc("2030-01-01T09:00:00Z")?)?)?;
    let mut steps = Vec::new();
    actual.insert("script".to_owned(), json!("s08-toy-year"));

    // J1, J2 and J3 of 07 section 3.
    let mut documents = Vec::new();
    for (name, on, debit, credit, amount) in [
        ("J1", "2030-01-05", "1010", "3000", "5000.00"),
        ("J2", "2030-01-15", "6000", "1010", "1200.00"),
        ("J3", "2030-01-20", "1010", "4000", "3000.00"),
    ] {
        run.at(&format!("{on}T09:30:00Z"))?;
        let receipt = run
            .journal(on, debit, credit, amount, false)?
            .map_err(|code| format!("{name}: {code}"))?;
        documents.push(run.document(&format!("post {name}"), &receipt)?);
    }

    // The fiscal year, a slice and a statutory period.
    run.at("2030-02-01T09:00:00Z")?;
    let created = run.create_year("2030-01-01", "2030-12-31", false)?;
    let overlap = run.create_year("2030-07-01", "2031-06-30", false)?;
    steps.push(json!({"step": "create the fiscal year 2030", "result": created}));
    steps.push(json!({"step": "create a second year from 2030-07-01", "result": overlap}));
    let year = run.first_year()?;
    let slice: ManagementSliceId = run.send(
        CommandName::DefineManagementSlice,
        &DefineManagementSliceArgs {
            name: "Mid January".to_owned(),
            start: date("2030-01-10")?,
            end: date("2030-01-31")?,
        },
    )?;
    let by_slice: Statement = run.send(
        CommandName::ProfitAndLoss,
        &ProfitAndLossArgs {
            selector: PeriodSelector::Slice(slice),
        },
    )?;
    steps.push(json!({
        "step": "profit and loss of the slice 2030-01-10 to 2030-01-31",
        "income": cell(&by_slice, "total.income")?,
        "expense": cell(&by_slice, "total.expense")?,
        "result": cell(&by_slice, "result")?,
    }));
    let period: StatutoryPeriodId = run.send(
        CommandName::DefineStatutoryPeriod,
        &DefineStatutoryPeriodArgs {
            obligation: "manual".to_owned(),
            code: "2030-Q1".to_owned(),
            start: date("2030-01-01")?,
            end: date("2030-03-31")?,
        },
    )?;
    let _: MasterDataReceipt = run.send(
        CommandName::SaveVaultSetting,
        &crate::period_checks::engagement_setting(crate::period_checks::TEST_ENGAGEMENT),
    )?;
    let state: StatutoryPeriodState = run.send(
        CommandName::TransitionStatutoryPeriod,
        &TransitionStatutoryPeriodArgs {
            statutory_period_id: period,
            to: StatutoryPeriodState::Finalised,
            reason: None,
        },
    )?;
    steps.push(json!({
        "step": "finalise the statutory period 2030-Q1",
        "finalised": state == StatutoryPeriodState::Finalised,
    }));

    // The lock date.
    let moved = run.lock("2030-01-31", None)?;
    steps.push(json!({"step": "lock 2030-01-31", "result": moved, "lock_date": run.lock_date()?}));
    let refused = run.journal("2030-01-31", "6000", "1010", "10.00", false)?;
    steps.push(json!({
        "step": "post a journal dated 2030-01-31",
        "result": refused.err().unwrap_or_else(|| "ok".to_owned()),
    }));
    let back = run.lock("2029-12-31", None)?;
    steps.push(json!({"step": "move the lock back to 2029-12-31 with no reason", "result": back}));
    let back = run.lock("2029-12-31", Some("opened in error"))?;
    steps.push(json!({
        "step": "move the lock back to 2029-12-31 with a reason",
        "result": back,
        "lock_date": run.lock_date()?,
    }));

    // The year-end close.
    run.at("2030-12-31T09:00:00Z")?;
    let preview: YearEndClosePreview = run.send(
        CommandName::BuildYearEndClose,
        &BuildYearEndCloseArgs { fiscal_year_id: year },
    )?;
    let mut lines: Vec<(String, String)> = Vec::new();
    for line in &preview.lines {
        let code: String = run
            .fresh
            .raw()?
            .query_row(
                "SELECT code FROM l1_account_version WHERE account_id = ?1 ORDER BY version DESC LIMIT 1",
                [line.account_id.to_string()],
                |row| row.get(0),
            )
            .map_err(|error| format!("the account of a close line: {error}"))?;
        lines.push((code, line.amount.text.clone()));
    }
    lines.sort();
    steps.push(json!({
        "step": "build the year-end close of 2030",
        "date": preview.date.to_string(),
        "adjustment": preview.adjustment,
        "lines": lines.iter().map(|(code, amount)| json!([code, amount])).collect::<Vec<_>>(),
    }));
    let closed = run.close(year)?.map_err(|code| format!("close_year: {code}"))?;
    documents.push(run.document("close 2030", &closed)?);
    steps.push(json!({"step": "after the close", "lock_date": run.lock_date()?}));
    let refused = run.journal("2030-12-31", "6000", "1010", "10.00", false)?;
    steps.push(json!({
        "step": "post a journal dated 2030-12-31 after the close",
        "result": refused.err().unwrap_or_else(|| "ok".to_owned()),
    }));
    let pl: Statement = run.send(
        CommandName::ProfitAndLoss,
        &ProfitAndLossArgs {
            selector: PeriodSelector::Range(DateRange {
                start: date("2030-01-01")?,
                end: date("2030-12-31")?,
            }),
        },
    )?;
    steps.push(json!({
        "step": "profit and loss of 2030 after the close",
        "result": cell(&pl, "result")?,
    }));
    let sheet: Statement = run.send(
        CommandName::BalanceSheet,
        &BalanceSheetArgs {
            as_at: date("2030-12-31")?,
        },
    )?;
    steps.push(json!({
        "step": "balance sheet as at 2030-12-31",
        "current_earnings_line": sheet.current_earnings.is_some(),
        "assets": cell(&sheet, "total.asset")?,
        "liabilities": cell(&sheet, "total.liability")?,
        "equity": cell(&sheet, "total.equity")?,
    }));

    // The reopening by reversal and the second close.
    run.at("2031-01-03T09:00:00Z")?;
    let reopened = run
        .reopen(year, "a late invoice")?
        .map_err(|code| format!("reopen_year: {code}"))?;
    documents.push(run.document("reopen 2030 by reversal", &reopened)?);
    steps.push(json!({"step": "after the reopen", "lock_date": run.lock_date()?}));
    let again = run.close(year)?.map_err(|code| format!("the second close: {code}"))?;
    documents.push(run.document("close 2030 again", &again)?);
    steps.push(json!({"step": "after the second close", "lock_date": run.lock_date()?}));

    actual.insert("documents".to_owned(), Value::Array(documents));
    actual.insert("steps".to_owned(), Value::Array(steps));
    actual.insert(
        "audit".to_owned(),
        json!({
            "DOCUMENT_POSTED": run.audit("DOCUMENT_POSTED")?,
            "DOCUMENT_REVERSED": run.audit("DOCUMENT_REVERSED")?,
            "LOCK_DATE_MOVED": run.audit("LOCK_DATE_MOVED")?,
            "YEAR_CLOSED": run.audit("YEAR_CLOSED")?,
            "YEAR_REOPENED": run.audit("YEAR_REOPENED")?,
        }),
    );
    let documents_in_cl = run.count(
        "SELECT COUNT(*) FROM l1_document AS document JOIN l1_journal AS journal \
         ON journal.journal_id = document.journal_id WHERE journal.code = 'CL'",
    )?;
    actual.insert("closing_journal_documents".to_owned(), json!(documents_in_cl));
    actual.insert("trial_balance_total".to_owned(), run.total()?);
    Ok(())
}

/// `s08-strict-policy`: the strict policy fixture of INV-L15.
#[cfg(feature = "test-fixtures")]
pub(super) fn s08_strict_policy(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_l1_ledger::period::{BackPostingLimit, PolicySource};

    let strict = LedgerPolicy {
        year_reopen_allowed: false,
        adjustment_period_allowed: false,
        lock_move_back_allowed: false,
        back_posting_limit: BackPostingLimit::RefusedAfterFollowingPeriodEnds,
        max_year_months: 12,
        first_year_max_months: None,
        cessation_max_months: None,
    };
    let fresh = FreshLedger::new_with_policy(
        utc("2030-01-01T09:00:00Z")?,
        Some(PolicySource::Fixture(strict)),
    )?;
    let mut run = Run::new(fresh)?;
    let mut steps = Vec::new();
    actual.insert("script".to_owned(), json!("s08-strict-policy"));

    for (on, debit, credit, amount) in [
        ("2030-01-05", "1010", "3000", "5000.00"),
        ("2030-01-15", "6000", "1010", "1200.00"),
        ("2030-01-20", "1010", "4000", "3000.00"),
    ] {
        run.at(&format!("{on}T09:30:00Z"))?;
        run.journal(on, debit, credit, amount, false)?
            .map_err(|code| format!("the toy year: {code}"))?;
    }
    run.at("2030-01-31T09:00:00Z")?;
    let created = run.create_year("2030-01-01", "2030-12-31", false)?;
    steps.push(json!({"step": "create the fiscal year 2030", "result": created}));
    let adjustment = run.create_year("2031-01-01", "2031-12-31", true)?;
    steps.push(json!({"step": "create 2031 with an adjustment period", "result": adjustment}));
    let long = run.create_year("2031-01-01", "2032-06-30", false)?;
    steps.push(json!({"step": "create an 18-month year from 2031-01-01", "result": long}));
    let adjusting = run.journal("2030-12-31", "6000", "1010", "10.00", true)?;
    steps.push(json!({
        "step": "post an adjustment journal dated 2030-12-31",
        "result": adjusting.err().unwrap_or_else(|| "ok".to_owned()),
    }));

    run.at("2030-03-05T09:00:00Z")?;
    let old = run.journal("2030-01-15", "6000", "1010", "10.00", false)?;
    steps.push(json!({
        "step": "on 2030-03-05 post a journal dated 2030-01-15",
        "result": old.err().unwrap_or_else(|| "ok".to_owned()),
    }));
    let recent = run.journal("2030-02-15", "6000", "1010", "10.00", false)?;
    steps.push(json!({
        "step": "on 2030-03-05 post a journal dated 2030-02-15",
        "result": recent.err().unwrap_or_else(|| "ok".to_owned()),
    }));

    let moved = run.lock("2030-02-28", None)?;
    steps.push(json!({"step": "lock 2030-02-28", "result": moved, "lock_date": run.lock_date()?}));
    let back = run.lock("2030-01-31", Some("why"))?;
    steps.push(json!({
        "step": "move the lock back to 2030-01-31",
        "result": back,
        "lock_date": run.lock_date()?,
    }));

    run.at("2031-01-10T09:00:00Z")?;
    let year = run.first_year()?;
    let closed = run.close(year)?.map_err(|code| format!("the close: {code}"))?;
    steps.push(json!({
        "step": "close 2030",
        "journal_code": closed.journal_code,
        "number": closed.number,
        "lock_date": run.lock_date()?,
    }));
    let reopened = run.reopen(year, "why")?;
    steps.push(json!({
        "step": "reopen 2030",
        "result": reopened.err().unwrap_or_else(|| "ok".to_owned()),
        "lock_date": run.lock_date()?,
    }));

    let mut relaxed = strict;
    relaxed.year_reopen_allowed = true;
    let result = run.outcome(
        CommandName::ApplyLedgerPolicy,
        &ApplyLedgerPolicyArgs { policy: relaxed },
    );
    let after: LedgerPolicy = run.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    steps.push(json!({
        "step": "apply a policy that allows reopening",
        "result": result,
        "policy_unchanged": after == strict,
    }));
    let tighter = LedgerPolicy {
        max_year_months: 6,
        ..strict
    };
    let result = run.outcome(
        CommandName::ApplyLedgerPolicy,
        &ApplyLedgerPolicyArgs { policy: tighter },
    );
    let after: LedgerPolicy = run.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    steps.push(json!({
        "step": "apply a policy with a 6-month limit",
        "result": result,
        "max_year_months": after.max_year_months,
    }));

    actual.insert("steps".to_owned(), Value::Array(steps));
    actual.insert(
        "audit".to_owned(),
        json!({
            "POLICY_CHANGED": run.audit("POLICY_CHANGED")?,
            "YEAR_CLOSED": run.audit("YEAR_CLOSED")?,
            "YEAR_REOPENED": run.audit("YEAR_REOPENED")?,
        }),
    );
    actual.insert("trial_balance_total".to_owned(), run.total()?);
    Ok(())
}

/// Without the test fixtures the strict policy cannot be built.
#[cfg(not(feature = "test-fixtures"))]
pub(super) fn s08_strict_policy(_actual: &mut Map<String, Value>) -> Result<(), String> {
    Err("s08-strict-policy needs a build with the test-fixtures feature".to_owned())
}
