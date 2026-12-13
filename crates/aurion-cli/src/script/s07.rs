//! The scenario of `s07-bank`: a bank receipt, two bank spends and a transfer,
//! a manual journal to a bank account refused, a fixture imported twice, two
//! lines matched by their candidates, one line coded into a tax-inclusive bank
//! spend with its match in one unit, and a reconciliation refused at a non-zero
//! difference and finalised at zero, all through `l4.commands.dispatch`. The
//! golden file is worked by hand.

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::{AccountFlag, AccountId, AccountInput, AccountType};
use aurion_l1_ledger::journal::{LineInput, ManualJournalDraftId};
use aurion_l1_ledger::posting::{
    CommitReceipt, DateRange, DocumentDates, DocumentType, PeriodSelector, TrialBalance,
};
use aurion_l2_subledger::documents::{
    CodingReceipt, DocumentDraftInput, DraftLine, LineCoding, PriceMode,
    RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, TaxCodeView,
};
use aurion_l2_subledger::ids::{DraftId, MatchId, TaxCodeId};
use aurion_l2_subledger::matching::{
    ImportBatchResult, MatchCandidate, MatchInput, MatchState, ReconciliationInput,
    ReconciliationState, ReconciliationStatus, StatementLineFilter, StatementLineView,
};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{
    CodeStatementLineArgs, ConfirmMatchArgs, FinaliseReconciliationArgs, FindCandidatesArgs,
    ImportBankCsvArgs, ListStatementLinesArgs, PostDocumentArgs, PostManualJournalArgs,
    SaveAccountArgs, SaveDocumentDraftArgs, SaveManualJournalDraftArgs, SaveReconciliationArgs,
    SaveTaxCodeArgs, TrialBalanceArgs,
};
use aurion_l4_practice::import::{
    AmountColumns, BankCsvImport, CsvMapping, DateFormat, DecimalSeparator, ImportMode,
    SignConvention,
};
use aurion_money::MoneyText;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::{date, key, utc};
use crate::compose::FreshLedger;
use crate::test_data::{self, CH};

/// The fixture file of the script, built in this repository.
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/bank-s07.csv");

struct Run {
    fresh: FreshLedger,
    accounts: BTreeMap<String, AccountId>,
}

fn money(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: test_data::CURRENCY.to_owned(),
    }
}

impl Run {
    fn send<A: Serialize, R: DeserializeOwned>(
        &mut self,
        command: CommandName,
        arguments: &A,
    ) -> Result<R, String> {
        self.fresh
            .dispatch(command, arguments)
            .map_err(|error| format!("{command}: {error}"))
    }

    /// The code a command is refused with.
    fn refused<A: Serialize>(
        &mut self,
        command: CommandName,
        arguments: &A,
    ) -> Result<String, String> {
        match self.fresh.dispatch::<A, Value>(command, arguments) {
            Ok(value) => Err(format!("{command} succeeded with {value}")),
            Err(error) => Ok(error.code().to_owned()),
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

    /// The postings of a document as (account code, minor units) in stored order.
    fn postings(&mut self, receipt: &CommitReceipt) -> Result<Value, String> {
        let document: i64 = receipt
            .document_id
            .to_string()
            .parse()
            .map_err(|_| "a document id".to_owned())?;
        let raw = self.fresh.raw()?;
        let mut statement = raw
            .prepare(
                "SELECT version.code, posting.amount_minor FROM l1_posting AS posting \
                 JOIN l1_account_version AS version ON version.account_id = posting.account_id \
                 WHERE posting.document_id = ?1 ORDER BY posting.posting_index",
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

    fn document(
        &mut self,
        step: &str,
        receipt: &CommitReceipt,
    ) -> Result<Value, String> {
        Ok(json!({
            "step": step,
            "journal_code": receipt.journal_code,
            "number": receipt.number,
            "postings": self.postings(receipt)?,
        }))
    }

    fn draft(
        &mut self,
        kind: DocumentType,
        on: &str,
        counter: &str,
        amount: &str,
        code: Option<TaxCodeId>,
        to_bank: Option<&str>,
    ) -> Result<SaveDocumentDraftArgs, String> {
        Ok(SaveDocumentDraftArgs {
            draft: DocumentDraftInput {
                supplier_reference: None,
                draft_id: None,
                document_type: kind,
                contact_id: None,
                bank_account: Some(self.account("1000")?),
                to_bank_account: to_bank.map(|account| self.account(account)).transpose()?,
                dates: DocumentDates::on(date(on)?),
                price_mode: PriceMode::Exclusive,
                narrative: String::new(),
                lines: vec![DraftLine {
                    reference_date_override: None,
                    original_line: None,
                    tracking: Vec::new(),
                    account_id: self.account(counter)?,
                    description: String::new(),
                    amount: money(amount),
                    tax_code_id: code,
                    quantity: None,
                }],
            },
        })
    }

    fn post(&mut self, args: &SaveDocumentDraftArgs, key_text: &str) -> Result<CommitReceipt, String> {
        let draft: DraftId = self.send(CommandName::SaveDocumentDraft, args)?;
        self.send(
            CommandName::PostDocument,
            &PostDocumentArgs {
                draft_id: draft,
                idempotency_key: key(key_text)?,
            },
        )
    }

    fn mapping() -> CsvMapping {
        CsvMapping {
            balance_column: None,
            has_header: true,
            date_column: 0,
            date_format: DateFormat::Iso,
            amount: AmountColumns::Signed {
                column: 2,
                sign: SignConvention::PositiveIsMoneyIn,
            },
            description_column: 1,
            reference_column: Some(3),
            decimal_separator: DecimalSeparator::Point,
        }
    }

    fn import(&mut self, step: &str, mode: ImportMode) -> Result<Value, String> {
        let bank = self.account("1000")?;
        let result: ImportBatchResult = self.send(
            CommandName::ImportBankCsv,
            &ImportBankCsvArgs {
                import: BankCsvImport {
                    preview_digest: None,
                    file_path: FILE.to_owned(),
                    mapping: Self::mapping(),
                    bank_account: bank,
                    mode,
                    format: aurion_l4_practice::import::FileFormat::Csv,
                    declared: None,
                },
            },
        )?;
        let stored = self.count("SELECT COUNT(*) FROM l2_statement_line")?;
        Ok(json!({
            "step": step,
            "new": result.new,
            "duplicates": result.duplicates,
            "stored_lines": stored,
        }))
    }

    fn lines(&mut self) -> Result<Vec<StatementLineView>, String> {
        let bank = self.account("1000")?;
        self.send(
            CommandName::ListStatementLines,
            &ListStatementLinesArgs {
                filter: StatementLineFilter {
                    bank_account: bank,
                    state: MatchState::All,
                },
            },
        )
    }

    fn line_of(&mut self, amount: &str) -> Result<StatementLineView, String> {
        self.lines()?
            .into_iter()
            .find(|line| line.amount.text == amount)
            .ok_or_else(|| format!("no statement line of {amount}"))
    }

    fn candidates(&mut self, line: &StatementLineView) -> Result<Vec<MatchCandidate>, String> {
        self.send(
            CommandName::FindCandidates,
            &FindCandidatesArgs {
                line_id: line.line_id,
            },
        )
    }

    fn reconcile(&mut self, step: &str, typed: &str) -> Result<(Value, ReconciliationStatus), String> {
        let bank = self.account("1000")?;
        let status: ReconciliationStatus = self.send(
            CommandName::SaveReconciliation,
            &SaveReconciliationArgs {
                reconciliation: ReconciliationInput {
                    reconciliation_id: None,
                    bank_account: bank,
                    statement_date: date("2030-02-28")?,
                    statement_balance: money(typed),
                },
            },
        )?;
        let shown = json!({
            "step": step,
            "state": state_name(status.state),
            "ledger_balance": status.ledger_balance.text,
            "unreconciled_total": status.unreconciled_total.text,
            "statement_balance": status.statement_balance.text,
            "difference": status.difference.text,
        });
        Ok((shown, status))
    }
}

fn state_name(state: ReconciliationState) -> &'static str {
    match state {
        ReconciliationState::Draft => "draft",
        ReconciliationState::Finalised => "finalised",
    }
}

pub(super) fn s07_bank(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s07-bank"));
    let mut run = Run {
        fresh: FreshLedger::new(utc("2030-01-01T09:00:00Z")?)?,
        accounts: BTreeMap::new(),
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
    // A second bank account, the destination of the transfer.
    let savings: MasterDataReceipt = run.send(
        CommandName::SaveAccount,
        &SaveAccountArgs {
            account: AccountInput {
                account_id: None,
                code: "1001".to_owned(),
                name: "Savings".to_owned(),
                alt_name: None,
                account_type: AccountType::Asset,
                flags: BTreeSet::from([AccountFlag::ControlBank]),
                analysis_class: None,
                active: true,
            },
        },
    )?;
    let savings_id = savings
        .object_ref
        .strip_prefix("account:")
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| format!("1001 was saved as {}", savings.object_ref))?;
    run.accounts.insert("1001".to_owned(), savings_id);

    run.at("2030-02-01T09:00:00Z")?;
    let tax = run.account("2200")?;
    for (name, rate) in [("T0", "0"), ("T20", "0.20")] {
        let tax_code = TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: name.to_owned(),
            rate: rate.to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: RoundingLevel::Line,
            state: TaxCodeState::Active,
        };
        let _: MasterDataReceipt =
            run.send(CommandName::SaveTaxCode, &SaveTaxCodeArgs { tax_code })?;
    }
    let codes: Vec<TaxCodeView> =
        run.send(CommandName::ListTaxCodes, &aurion_l4_practice::commands::args::ListTaxCodesArgs {})?;
    let (t0, t20) = (codes[0].tax_code_id, codes[1].tax_code_id);

    // The four bank documents.
    let mut documents = Vec::new();
    run.at("2030-02-02T09:00:00Z")?;
    let args = run.draft(DocumentType::BankReceive, "2030-02-02", "4000", "3000.00", Some(t0), None)?;
    let br1 = run.post(&args, "br-1")?;
    documents.push(run.document("bank receive BR-1, 2030-02-02, 3000.00 at T0", &br1)?);
    run.at("2030-02-10T09:00:00Z")?;
    let args = run.draft(DocumentType::BankSpend, "2030-02-10", "6000", "450.00", Some(t0), None)?;
    let bs1 = run.post(&args, "bs-1")?;
    documents.push(run.document("bank spend BS-1, 2030-02-10, 450.00 at T0", &bs1)?);
    run.at("2030-02-20T09:00:00Z")?;
    let args = run.draft(DocumentType::BankTransfer, "2030-02-20", "1001", "100.00", None, Some("1001"))?;
    let transfer = run.post(&args, "bt-1")?;
    run.at("2030-02-27T09:00:00Z")?;
    let args = run.draft(DocumentType::BankSpend, "2030-02-27", "6000", "200.00", Some(t0), None)?;
    let bs2 = run.post(&args, "bs-2")?;
    // The golden lists them in the order of their numbers: the transfer was posted first.
    documents.push(run.document("bank transfer 1000 to 1001, 2030-02-20, 100.00", &transfer)?);
    documents.push(run.document("bank spend BS-2, 2030-02-27, 200.00 at T0", &bs2)?);
    actual.insert("documents".to_owned(), Value::Array(documents));

    let mut steps = Vec::new();
    // A manual journal to a bank account is rejected.
    run.at("2030-02-28T09:00:00Z")?;
    let cash = run.account("1010")?;
    let bank = run.account("1000")?;
    let draft: ManualJournalDraftId = run.send(
        CommandName::SaveManualJournalDraft,
        &SaveManualJournalDraftArgs {
            draft_id: None,
            date: date("2030-02-28")?,
            adjustment: false,
            narrative: "To the bank".to_owned(),
            lines: vec![
                LineInput {
                    account_id: bank,
                    amount: money("100.00"),
                    narrative: None,
                },
                LineInput {
                    account_id: cash,
                    amount: money("-100.00"),
                    narrative: None,
                },
            ],
        },
    )?;
    let code = run.refused(
        CommandName::PostManualJournal,
        &PostManualJournalArgs {
            draft_id: draft,
            idempotency_key: key("mj-bank")?,
        },
    )?;
    steps.push(json!({"step": "manual journal Dr 1000 100.00, Cr 1010 100.00", "result": code}));
    // A transfer to its own source is refused.
    let args = run.draft(DocumentType::BankTransfer, "2030-02-28", "1000", "10.00", None, Some("1000"))?;
    let draft: DraftId = run.send(CommandName::SaveDocumentDraft, &args)?;
    let code = run.refused(
        CommandName::PostDocument,
        &PostDocumentArgs {
            draft_id: draft,
            idempotency_key: key("bt-self")?,
        },
    )?;
    steps.push(json!({"step": "transfer from 1000 to 1000", "result": code}));

    // The import: Preview stores nothing; Commit stores three lines; again stores none.
    steps.push(run.import("preview bank-s07.csv", ImportMode::Preview)?);
    steps.push(run.import("commit bank-s07.csv", ImportMode::Commit)?);
    steps.push(run.import("commit bank-s07.csv again", ImportMode::Commit)?);

    // Candidates and matches.
    let plus = run.line_of("3000.00")?;
    let rent = run.line_of("-450.00")?;
    let fee = run.line_of("-12.00")?;
    let candidate_of = |run: &mut Run, line: &StatementLineView, step: &str| -> Result<(Value, Option<MatchCandidate>), String> {
        let found = run.candidates(line)?;
        let first = found.first().cloned();
        let mut shown = Map::new();
        shown.insert("step".to_owned(), json!(step));
        shown.insert("count".to_owned(), json!(found.len()));
        if let Some(candidate) = &first {
            shown.insert("journal_code".to_owned(), json!(candidate.journal_code));
            shown.insert("number".to_owned(), json!(candidate.number));
        }
        Ok((Value::Object(shown), first))
    };
    let (shown, plus_candidate) = candidate_of(&mut run, &plus, "candidates for the +3000.00 line")?;
    steps.push(shown);
    let (shown, rent_candidate) = candidate_of(&mut run, &rent, "candidates for the -450.00 line")?;
    steps.push(shown);
    let (shown, _) = candidate_of(&mut run, &fee, "candidates for the -12.00 line")?;
    steps.push(shown);
    for (line, candidate, step) in [
        (&plus, plus_candidate, "confirm the +3000.00 line with BR-1"),
        (&rent, rent_candidate, "confirm the -450.00 line with BS-1"),
    ] {
        let candidate = candidate.ok_or_else(|| format!("{step}: no candidate"))?;
        run.at("2030-03-01T09:00:00Z")?;
        let _: MatchId = run.send(
            CommandName::ConfirmMatch,
            &ConfirmMatchArgs {
                input: MatchInput {
                    lines: vec![line.line_id],
                    postings: vec![candidate.posting],
                },
            },
        )?;
        let rows = run.count("SELECT COUNT(*) FROM l2_match")?;
        steps.push(json!({"step": step, "result": "ok", "match_rows": rows}));
    }

    // One line coded with its match in one unit.
    run.at("2030-03-02T09:00:00Z")?;
    let coded: CodingReceipt = run.send(
        CommandName::CodeStatementLine,
        &CodeStatementLineArgs {
            coding: LineCoding {
                line: fee.line_id,
                account_id: run.account("6000")?,
                tax_code_id: Some(t20),
                contact_id: None,
                narrative: "Bank fee".to_owned(),
                tracking: Vec::new(),
            },
            idempotency_key: key("code-fee")?,
        },
    )?;
    let rows = run.count("SELECT COUNT(*) FROM l2_match")?;
    let unmatched = run
        .lines()?
        .iter()
        .filter(|line| !line.matched)
        .count();
    steps.push(json!({
        "step": "code the -12.00 line to 6000 at T20, tax-inclusive",
        "result": "ok",
        "journal_code": coded.commit.journal_code,
        "number": coded.commit.number,
        "postings": run.postings(&coded.commit)?,
        "match_rows": rows,
        "unmatched_lines": unmatched,
    }));

    // The reconciliation: refused at a non-zero difference, finalised at zero.
    run.at("2030-03-03T09:00:00Z")?;
    let (shown, wrong) = run.reconcile("save the reconciliation of 2030-02-28 typed 2500.00", "2500.00")?;
    steps.push(shown);
    let code = run.refused(
        CommandName::FinaliseReconciliation,
        &FinaliseReconciliationArgs {
            reconciliation_id: wrong.reconciliation_id,
        },
    )?;
    let finalised = run.count("SELECT COUNT(*) FROM l2_reconciliation WHERE state = 'finalised'")?;
    steps.push(json!({"step": "finalise typed 2500.00", "result": code, "finalised": finalised}));
    let (shown, right) = run.reconcile("save the reconciliation of 2030-02-28 typed 2538.00", "2538.00")?;
    steps.push(shown);
    let done: ReconciliationStatus = run.send(
        CommandName::FinaliseReconciliation,
        &FinaliseReconciliationArgs {
            reconciliation_id: right.reconciliation_id,
        },
    )?;
    let finalised = run.count("SELECT COUNT(*) FROM l2_reconciliation WHERE state = 'finalised'")?;
    steps.push(json!({
        "step": "finalise typed 2538.00",
        "result": "ok",
        "state": state_name(done.state),
        "finalised": finalised,
    }));
    actual.insert("steps".to_owned(), Value::Array(steps));

    actual.insert(
        "audit".to_owned(),
        json!({
            "IMPORT_COMMITTED": run.audit("IMPORT_COMMITTED")?,
            "MATCH_MADE": run.audit("MATCH_MADE")?,
            "RECONCILIATION_FINALISED": run.audit("RECONCILIATION_FINALISED")?,
        }),
    );
    let selector = PeriodSelector::Range(DateRange {
        start: date("0001-01-01")?,
        end: date("9999-12-31")?,
    });
    let balance: TrialBalance =
        run.send(CommandName::TrialBalance, &TrialBalanceArgs { selector })?;
    actual.insert(
        "trial_balance_total".to_owned(),
        json!(balance.total.minor.to_string()),
    );
    Ok(())
}
