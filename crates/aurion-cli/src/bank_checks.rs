//! The checks of S07: INV-S07, INV-S08 and INV-S09, the Bank case of INV-S10 and the
//! statement-line case of INV-L17, written from the rows of 07_INVARIANTS.md.
//!
//! Each check works on a fresh temporary ledger with CH saved, as the built-in
//! Owner, with the current date 2030-12-31 (07 section 3). The data are the
//! manual tax codes T0 and T20, the bank documents BR-1 (2030-02-02, 300000, T0),
//! BS-1 (2030-02-10, 45000, T0) and BS-2 (2030-02-27, 20000, T0) of INV-S08, and
//! the fixture files of `fixtures/`, which are built in this repository and
//! copied from no bank. The "From S08" cases of INV-S08 and INV-S09 run from S08.

use aurion_l1_ledger::audit::AuditAction;
use aurion_l1_ledger::fixtures::FaultPoint;
use aurion_l1_ledger::posting::{
    CommitReceipt, DocumentDates, DocumentType, PostingRef, ProvenanceFacts,
};
use aurion_l1_ledger::{LedgerError, UtcTimestamp};
use aurion_l2_subledger::documents::{
    self, DocumentDraftInput, DraftLine, LineCoding, ManualTaxDeterminer, PriceMode, RoundingLevel,
    RoundingModeName, TaxCodeInput, TaxCodeState,
};
use aurion_l2_subledger::ids::{MatchId, ReconciliationId, StatementLineId, TaxCodeId};
use aurion_l2_subledger::matching::{
    self, ImportBatchResult, MatchInput, MatchState, MatchWindow, ReconciliationInput,
    ReconciliationState, ReconciliationStatus, StatementLineFilter, StatementLineView,
};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::import::{
    AmountColumns, BankCsvImport, CsvMapping, DateFormat, DecimalSeparator, ImportMode,
    SignConvention, import_bank_csv,
};
use aurion_money::MoneyText;

use crate::harness::Slice;
use crate::ledger_checks::{Bench, INSERT_ONLY, current, date, key, must_abort};
use crate::test_data;

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

const MANUAL: ManualTaxDeterminer = ManualTaxDeterminer;

/// The folder of the fixture CSV files.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/");

fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: test_data::CURRENCY.to_owned(),
    }
}

/// The data of S07 on a fresh ledger with CH.
struct Banking {
    bench: Bench,
    t0: TaxCodeId,
    t20: TaxCodeId,
    keys: u32,
}

impl Banking {
    fn new() -> Result<Banking, String> {
        let mut bench = Bench::with_ch()?;
        let t0 = Self::tax_code(&mut bench, "T0", "0")?;
        let t20 = Self::tax_code(&mut bench, "T20", "0.20")?;
        Ok(Banking {
            bench,
            t0,
            t20,
            keys: 0,
        })
    }

    fn tax_code(bench: &mut Bench, name: &str, rate: &str) -> Result<TaxCodeId, String> {
        let utc = bench.tick()?;
        let tax = bench.account("2200")?;
        let (ledger, actor) = bench.session()?.parts();
        let input = TaxCodeInput {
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
        documents::save_tax_code(ledger, &input, actor, utc)
            .map_err(|error| format!("saving tax code {name}: {error}"))?;
        documents::list_tax_codes(ledger)
            .map_err(|error| format!("listing tax codes: {error}"))?
            .last()
            .map(|view| view.tax_code_id)
            .ok_or_else(|| "no tax code was saved".to_owned())
    }

    fn next_key(&mut self, label: &str) -> String {
        self.keys += 1;
        format!("{label}-{}", self.keys)
    }

    /// Posts a BankSpend or BankReceive of one line on 1000.
    fn post_bank(
        &mut self,
        kind: DocumentType,
        on: &str,
        account: &str,
        amount: &str,
        code: TaxCodeId,
    ) -> Result<CommitReceipt, String> {
        let (counter, bank) = (self.bench.account(account)?, self.bench.account("1000")?);
        let input = DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: None,
            bank_account: Some(bank),
            to_bank_account: None,
            dates: DocumentDates::on(date(on)?),
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: counter,
                description: String::new(),
                amount: gbp(amount),
                tax_code_id: Some(code),
                quantity: None,
            }],
        };
        let post_key = key(&self.next_key("bank"))?;
        let utc = self.bench.tick()?;
        let today = current()?;
        let (ledger, actor) = self.bench.session()?.parts();
        let draft = documents::save_draft(ledger, &input, actor)
            .map_err(|error| format!("saving a bank draft: {error}"))?;
        let provenance = ProvenanceFacts::authored(actor, utc);
        let receipt = documents::post(
            ledger,
            draft,
            &provenance,
            actor,
            &post_key,
            utc,
            today,
            &MANUAL,
        )
        .map_err(|error| format!("posting a bank document: {error}"))?;
        self.bench.total_is_zero()?;
        Ok(receipt)
    }

    /// BR-1, BS-1 and BS-2 of INV-S08, in that order.
    fn br_bs(&mut self) -> Result<(CommitReceipt, CommitReceipt, CommitReceipt), String> {
        let t0 = self.t0;
        Ok((
            self.post_bank(
                DocumentType::BankReceive,
                "2030-02-02",
                "4000",
                "3000.00",
                t0,
            )?,
            self.post_bank(DocumentType::BankSpend, "2030-02-10", "6000", "450.00", t0)?,
            self.post_bank(DocumentType::BankSpend, "2030-02-27", "6000", "200.00", t0)?,
        ))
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

    /// `l4.import.import_bank_csv` on a fixture file of account 1000.
    fn import(&mut self, file: &str, mode: ImportMode) -> Result<ImportBatchResult, String> {
        let request = BankCsvImport {
            preview_digest: None,
            file_path: format!("{FIXTURES}{file}"),
            mapping: Self::mapping(),
            bank_account: self.bench.account("1000")?,
            mode,
            format: aurion_l4_practice::import::FileFormat::Csv,
            declared: None,
        };
        let utc = self.bench.tick()?;
        import_bank_csv(self.bench.session()?, &request, utc)
            .map_err(|error| format!("importing {file}: {error}"))
    }

    fn lines(&mut self) -> Result<Vec<StatementLineView>, String> {
        let bank = self.bench.account("1000")?;
        matching::list_statement_lines(
            self.bench.ledger()?,
            &StatementLineFilter {
                bank_account: bank,
                state: MatchState::All,
            },
        )
        .map_err(|error| format!("listing statement lines: {error}"))
    }

    /// The posting of a document on 1000.
    fn bank_posting(&mut self, receipt: &CommitReceipt) -> Result<PostingRef, String> {
        let bank = self.bench.account("1000")?;
        let view = self.bench.document(receipt.document_id)?;
        let index = view
            .intent
            .postings
            .iter()
            .position(|posting| posting.account_id == bank)
            .ok_or_else(|| "the document has no posting on 1000".to_owned())?;
        Ok(PostingRef {
            document_id: receipt.document_id,
            posting_index: u32::try_from(index).map_err(|_| "too many postings".to_owned())?,
        })
    }

    fn confirm(
        &mut self,
        line: StatementLineId,
        document: &CommitReceipt,
    ) -> Result<Result<MatchId, aurion_l2_subledger::DocumentError>, String> {
        let posting = self.bank_posting(document)?;
        let utc = self.bench.tick()?;
        let (ledger, actor) = self.bench.session()?.parts();
        Ok(matching::confirm_match(
            ledger,
            &MatchInput {
                lines: vec![line],
                postings: vec![posting],
            },
            actor,
            utc,
        ))
    }

    fn reconcile(&mut self, balance: &str) -> Result<ReconciliationStatus, String> {
        let bank = self.bench.account("1000")?;
        let (ledger, actor) = self.bench.session()?.parts();
        matching::save_reconciliation(
            ledger,
            &ReconciliationInput {
                reconciliation_id: None,
                bank_account: bank,
                statement_date: date("2030-02-28")?,
                statement_balance: gbp(balance),
            },
            actor,
        )
        .map_err(|error| format!("saving a reconciliation: {error}"))
    }

    fn finalise(
        &mut self,
        id: ReconciliationId,
    ) -> Result<Result<ReconciliationStatus, aurion_l2_subledger::DocumentError>, String> {
        let utc = self.bench.tick()?;
        let (ledger, actor) = self.bench.session()?.parts();
        Ok(matching::finalise_reconciliation(ledger, id, actor, utc))
    }

    fn audit_count(&mut self, code: &str) -> Result<usize, String> {
        Ok(self
            .bench
            .events()?
            .iter()
            .filter(|event| event.action.as_str() == code)
            .count())
    }

    fn rows(&self, table: &str) -> Result<i64, String> {
        self.bench.count(&format!("SELECT COUNT(*) FROM {table}"))
    }
}

/// INV-S07 bank_import_is_idempotent: F1 gives five lines, the identical pair
/// holding occurrence index 0 and 1; F1 again gives 0 new; F2 (F1 and one new
/// line) gives 1 new and 6 in all. An import writes no posting; each committed
/// batch writes `IMPORT_COMMITTED`; a Preview writes nothing.
pub fn inv_s07(_slice: Slice) -> Result<(), String> {
    let mut bank = Banking::new()?;
    let before = bank.bench.row_counts()?;
    let preview = bank.import("bank-f1.csv", ImportMode::Preview)?;
    ensure!(
        (preview.new, preview.duplicates) == (5, 0),
        "Preview of F1 counts {} new and {} duplicates, not 5 and 0",
        preview.new,
        preview.duplicates
    );
    ensure!(
        bank.rows("l2_statement_line")? == 0 && bank.bench.row_counts()? == before,
        "a Preview wrote rows"
    );
    let first = bank.import("bank-f1.csv", ImportMode::Commit)?;
    ensure!(
        (first.new, first.duplicates) == (5, 0),
        "F1 gives {} new and {} duplicates, not 5 and 0",
        first.new,
        first.duplicates
    );
    ensure!(bank.rows("l2_statement_line")? == 5, "F1 is not five lines");
    let pair: Vec<u32> = bank
        .lines()?
        .iter()
        .filter(|line| line.description == "CARD COFFEE")
        .map(|line| line.occurrence)
        .collect();
    ensure!(pair == [0, 1], "the identical pair has indexes {pair:?}");
    ensure!(
        bank.lines()?
            .iter()
            .any(|line| line.amount.text == "-25.00" && line.date.to_string() == "2030-02-07"),
        "the pair is not 2030-02-07, -2500"
    );
    let audit = bank.audit_count("IMPORT_COMMITTED")?;
    ensure!(audit == 1, "one batch wrote {audit} IMPORT_COMMITTED rows");
    let again = bank.import("bank-f1.csv", ImportMode::Commit)?;
    ensure!(
        (again.new, again.duplicates) == (0, 5) && again.batch_id.is_none(),
        "F1 again gives {} new and {} duplicates",
        again.new,
        again.duplicates
    );
    ensure!(
        bank.rows("l2_statement_line")? == 5 && bank.audit_count("IMPORT_COMMITTED")? == 1,
        "the repeated import changed something"
    );
    let larger = bank.import("bank-f2.csv", ImportMode::Commit)?;
    ensure!(
        (larger.new, larger.duplicates) == (1, 5),
        "F2 gives {} new and {} duplicates, not 1 and 5",
        larger.new,
        larger.duplicates
    );
    ensure!(
        bank.rows("l2_statement_line")? == 6 && bank.audit_count("IMPORT_COMMITTED")? == 2,
        "F2 does not make six lines and two batches"
    );
    ensure!(
        bank.bench.count("SELECT COUNT(*) FROM l1_document")? == 0,
        "an import wrote a posting"
    );
    Ok(())
}

/// The state INV-S08 and INV-S09 start from: BR-1, BS-1, BS-2, the lines +300000
/// and -45000, both matched, and the Draft of the right statement balance.
struct Matched {
    bank: Banking,
    br: CommitReceipt,
    bs1: CommitReceipt,
    draft: ReconciliationStatus,
}

fn matched() -> Result<Matched, String> {
    let mut bank = Banking::new()?;
    let (br, bs1, _bs2) = bank.br_bs()?;
    let postings: Vec<i64> = [&br, &bs1]
        .iter()
        .map(|receipt| bank.bench.document(receipt.document_id))
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .map(|view| bank.bench.postings_of(view))
        .map(|list| {
            list.iter()
                .find(|(code, _)| code == "1000")
                .map_or(0, |(_, amount)| *amount)
        })
        .collect();
    ensure!(
        postings == [300_000, -45_000],
        "the bank postings of BR-1 and BS-1 are {postings:?}"
    );
    let imported = bank.import("bank-feb.csv", ImportMode::Commit)?;
    ensure!(imported.new == 2, "bank-feb.csv gives {} lines", imported.new);
    let lines = bank.lines()?;
    let (plus, minus) = (lines[0].line_id, lines[1].line_id);
    // Line +300000 lists BR-1 as its candidate.
    let candidates = matching::find_candidates(bank.bench.ledger()?, plus, MatchWindow::default())
        .map_err(|error| format!("candidates: {error}"))?;
    ensure!(
        candidates.len() == 1 && candidates[0].posting.document_id == br.document_id,
        "line +300000 lists {} candidates, not BR-1",
        candidates.len()
    );
    bank.confirm(plus, &br)?
        .map_err(|error| format!("matching BR-1: {error}"))?;
    bank.confirm(minus, &bs1)?
        .map_err(|error| format!("matching BS-1: {error}"))?;
    ensure!(
        bank.audit_count("MATCH_MADE")? == 2 && bank.rows("l2_match")? == 2,
        "matching did not insert two match rows with MATCH_MADE"
    );
    let draft = bank.reconcile("2550.00")?;
    Ok(Matched {
        bank,
        br,
        bs1,
        draft,
    })
}

/// INV-S08 reconciliation_equation_holds: ledger balance 235000, unreconciled
/// items -20000, 235000 - (-20000) = 255000. A typed balance of 250000 is
/// refused with `EquationFails` and nothing is finalised; 255000 finalises with
/// `RECONCILIATION_FINALISED`. Reversing BS-1 commits; its bank posting is a new
/// unreconciled item and the match rows are unchanged.
pub fn inv_s08(slice: Slice) -> Result<(), String> {
    let Matched {
        mut bank,
        br: _br,
        bs1,
        draft,
    } = matched()?;
    ensure!(
        draft.ledger_balance.text == "2350.00" && draft.unreconciled_total.text == "-200.00",
        "ledger {} and unreconciled {}, not 2350.00 and -200.00",
        draft.ledger_balance.text,
        draft.unreconciled_total.text
    );
    ensure!(
        draft.difference.text == "0.00" && draft.state == ReconciliationState::Draft,
        "the right balance leaves a difference of {}",
        draft.difference.text
    );
    let wrong = bank.reconcile("2500.00")?;
    ensure!(
        wrong.difference.text == "50.00",
        "the typed 250000 leaves a difference of {}",
        wrong.difference.text
    );
    let refused = bank.finalise(wrong.reconciliation_id)?;
    ensure!(
        refused.as_ref().err().map(|error| error.code().to_owned()).as_deref()
            == Some("EquationFails"),
        "finalising 250000 returns {refused:?}, not EquationFails"
    );
    ensure!(
        bank.audit_count("RECONCILIATION_FINALISED")? == 0
            && bank
                .bench
                .count("SELECT COUNT(*) FROM l2_reconciliation WHERE state = 'finalised'")?
                == 0,
        "a refused finalise left something finalised"
    );
    let done = bank
        .finalise(draft.reconciliation_id)?
        .map_err(|error| format!("finalising 255000: {error}"))?;
    ensure!(
        done.state == ReconciliationState::Finalised
            && bank.audit_count("RECONCILIATION_FINALISED")? == 1,
        "255000 does not finalise with RECONCILIATION_FINALISED"
    );
    // From S08: a Finalised reconciliation is reopened by superseding it (D-188).
    if Slice::parse("S08").is_some_and(|s08| slice >= s08) {
        reopen_cases(&mut bank, &done)?;
    }
    let dump = |bank: &Banking| {
        crate::ledger_checks::dump(
            &bank.bench.raw()?,
            "SELECT 'm', match_id, cancels_match_id FROM l2_match \
             UNION ALL SELECT 'l', match_id, line_id FROM l2_match_line \
             UNION ALL SELECT 'p', match_id, document_id * 100 + posting_index FROM l2_match_posting",
        )
    };
    let matches_before = dump(&bank)?;
    let reverse_key = key(&bank.next_key("reverse"))?;
    let utc = bank.bench.tick()?;
    let (ledger, actor) = bank.bench.session()?.parts();
    let reversal = documents::reverse(
        ledger,
        bs1.document_id,
        Some(date("2030-03-01")?),
        actor,
        &reverse_key,
        utc,
        &MANUAL,
    )
    .map_err(|error| format!("reversing a reconciled BS-1: {error}"))?;
    bank.bench.total_is_zero()?;
    ensure!(
        dump(&bank)? == matches_before,
        "the reversal changed a match row"
    );
    let uses = bank.bench.count(&format!(
        "SELECT COUNT(*) FROM l2_match_posting WHERE document_id = {}",
        crate::ledger_checks::raw_id(reversal.document_id)?
    ))?;
    ensure!(uses == 0, "the reversal's bank posting is already matched");
    Ok(())
}

/// INV-S09 statement_lines_are_immutable: raw UPDATE and DELETE on a statement
/// line and on the match rows abort; no command edits or deletes a line; the
/// un-match of a line in a finalised reconciliation is refused with
/// `ReconciliationFinalised` and writes nothing.
pub fn inv_s09(slice: Slice) -> Result<(), String> {
    let Matched {
        mut bank, draft, ..
    } = matched()?;
    bank.finalise(draft.reconciliation_id)?
        .map_err(|error| format!("finalising: {error}"))?;
    let raw = bank.bench.raw()?;
    let before = bank.bench.row_counts()?;
    for sql in [
        "UPDATE l2_statement_line SET amount_minor = 1",
        "UPDATE l2_statement_line SET description = 'x'",
        "DELETE FROM l2_statement_line",
        "DELETE FROM l2_import_batch",
        "UPDATE l2_match SET audit_seq = 99",
        "DELETE FROM l2_match",
        "UPDATE l2_match_line SET line_id = 99",
        "DELETE FROM l2_match_line",
        "UPDATE l2_match_posting SET posting_index = 9",
        "DELETE FROM l2_match_posting",
        "DELETE FROM l2_reconciliation_match",
    ] {
        must_abort(&raw, sql, INSERT_ONLY)?;
    }
    must_abort(
        &raw,
        "UPDATE l2_reconciliation SET statement_balance_minor = 1",
        "never changed",
    )?;
    ensure!(
        bank.rows("l2_statement_line")? == 2 && bank.bench.row_counts()? == before,
        "a raw statement changed a line"
    );
    // The commands that take a statement line; none edits or deletes one.
    let taking: Vec<&str> = CommandName::ALL
        .iter()
        .map(|name| name.as_str())
        .filter(|name| ["code_statement_line", "find_candidates", "confirm_match"].contains(name))
        .collect();
    ensure!(
        taking == ["code_statement_line", "find_candidates", "confirm_match"],
        "the commands that take a statement line are {taking:?}"
    );
    ensure!(
        !CommandName::ALL.iter().any(|name| {
            let text = name.as_str();
            text.contains("delete") || text.starts_with("edit") || text.starts_with("update")
        }),
        "a command edits or deletes"
    );
    // Un-matching in a finalised reconciliation is refused and writes nothing.
    let target = bank
        .lines()?
        .iter()
        .find_map(|line| line.match_id)
        .ok_or_else(|| "no line is matched".to_owned())?;
    let counts = (bank.rows("l2_match")?, bank.audit_count("MATCH_REMOVED")?);
    let utc = bank.bench.tick()?;
    let (ledger, actor) = bank.bench.session()?.parts();
    let refused = matching::unmatch(ledger, target, actor, utc);
    ensure!(
        refused.as_ref().err().map(|error| error.code().to_owned()).as_deref()
            == Some("ReconciliationFinalised"),
        "un-matching returns {refused:?}, not ReconciliationFinalised"
    );
    ensure!(
        counts == (bank.rows("l2_match")?, bank.audit_count("MATCH_REMOVED")?),
        "a refused un-match wrote rows"
    );
    // From S08: once the reconciliation is superseded by a reopen, the line can be
    // un-matched, and the original stays Finalised.
    if Slice::parse("S08").is_some_and(|s08| slice >= s08) {
        let bank_account = bank.bench.account("1000")?;
        let listed = matching::list_reconciliations(bank.bench.ledger()?, bank_account)
        .map_err(|error| format!("listing: {error}"))?;
        let original = listed
            .iter()
            .find(|status| status.state == ReconciliationState::Finalised)
            .ok_or_else(|| "no Finalised reconciliation".to_owned())?
            .reconciliation_id;
        let reason = aurion_l1_ledger::audit::Reason::new("a bank line was matched in error")
            .map_err(|error| error.to_string())?;
        let utc = bank.bench.tick()?;
        let (ledger, actor) = bank.bench.session()?.parts();
        matching::reopen_reconciliation(ledger, original, &reason, actor, utc)
            .map_err(|error| format!("reopening: {error}"))?;
        let utc = bank.bench.tick()?;
        let (ledger, actor) = bank.bench.session()?.parts();
        matching::unmatch(ledger, target, actor, utc)
            .map_err(|error| format!("un-matching after the reopen: {error}"))?;
        ensure!(
            bank.audit_count("MATCH_REMOVED")? == counts.1 + 1,
            "the un-match after the reopen wrote no MATCH_REMOVED row"
        );
        ensure!(
            bank.bench
                .count("SELECT COUNT(*) FROM l2_reconciliation WHERE state = 'finalised'")?
                == 1,
            "the original reconciliation is no longer Finalised"
        );
    }
    Ok(())
}

/// The S08 cases of INV-S08: reopening a Finalised reconciliation writes a new Draft
/// that supersedes it, with the same typed balance and the same match set, and one
/// `RECONCILIATION_REOPENED` row; the original stays Finalised; a Draft cannot be
/// reopened and a superseded reconciliation cannot be reopened twice.
fn reopen_cases(bank: &mut Banking, done: &ReconciliationStatus) -> Result<(), String> {
    let reason = aurion_l1_ledger::audit::Reason::new("late correction")
        .map_err(|error| error.to_string())?;
    let utc = bank.bench.tick()?;
    let (ledger, actor) = bank.bench.session()?.parts();
    let draft = matching::reopen_reconciliation(ledger, done.reconciliation_id, &reason, actor, utc)
        .map_err(|error| format!("reopening: {error}"))?;
    ensure!(
        draft.state == ReconciliationState::Draft
            && draft.supersedes == Some(done.reconciliation_id)
            && draft.statement_balance.text == done.statement_balance.text
            && draft.difference.text == "0.00",
        "the reopened reconciliation is {draft:?}"
    );
    ensure!(
        bank.audit_count("RECONCILIATION_REOPENED")? == 1,
        "no single RECONCILIATION_REOPENED row"
    );
    let code = |result: Result<ReconciliationStatus, aurion_l2_subledger::DocumentError>| {
        result.err().map(|error| error.code().to_owned())
    };
    let utc = bank.bench.tick()?;
    let (ledger, actor) = bank.bench.session()?.parts();
    ensure!(
        code(matching::reopen_reconciliation(ledger, done.reconciliation_id, &reason, actor, utc))
            .as_deref()
            == Some("AlreadySuperseded"),
        "reopening twice is not AlreadySuperseded"
    );
    let utc = bank.bench.tick()?;
    let (ledger, actor) = bank.bench.session()?.parts();
    ensure!(
        code(matching::reopen_reconciliation(ledger, draft.reconciliation_id, &reason, actor, utc))
            .as_deref()
            == Some("NotFinalised"),
        "reopening a Draft is not NotFinalised"
    );
    ensure!(
        bank.audit_count("RECONCILIATION_REOPENED")? == 1,
        "a refused reopen wrote an audit row"
    );
    Ok(())
}

/// The Bank case of INV-S10: a manual journal Dr 1000 10000, Cr 1010 10000 is
/// refused with `ControlAccountRule` and writes nothing; a BankSpend from 1000
/// posts to 1000.
pub fn s10_bank_case() -> Result<(), String> {
    let mut bank = Banking::new()?;
    let journal = bank.bench.input(
        "2030-02-01",
        &[("1000", "100.00"), ("1010", "-100.00")],
        "Bank journal",
    )?;
    let draft = bank.bench.save_draft(&journal)?;
    let before = bank.bench.row_counts()?;
    let refused = bank.bench.try_post(draft, "s10-bank")?;
    ensure!(
        refused.as_ref().err().map(LedgerError::code) == Some("ControlAccountRule"),
        "a manual journal on 1000 returns {}, not ControlAccountRule",
        refused.map_or_else(|error| error.code().to_owned(), |_| "success".to_owned())
    );
    ensure!(
        bank.bench.row_counts()? == before,
        "the refused manual journal wrote rows"
    );
    let t0 = bank.t0;
    let spend = bank.post_bank(DocumentType::BankSpend, "2030-02-02", "6000", "100.00", t0)?;
    let view = bank.bench.document(spend.document_id)?;
    ensure!(
        bank.bench
            .postings_of(&view)
            .iter()
            .any(|(code, amount)| code == "1000" && *amount == -10_000),
        "a BankSpend does not post to 1000"
    );
    Ok(())
}

/// One run of `code_statement_line` as the L17 case of S07, with a fault armed or
/// not.
fn coding_run(
    bank: &mut Banking,
    line: StatementLineId,
    fault: Option<FaultPoint>,
) -> Result<
    Result<aurion_l2_subledger::documents::CodingReceipt, aurion_l2_subledger::DocumentError>,
    String,
> {
    let (rent, t20) = (bank.bench.account("6000")?, bank.t20);
    let coding = LineCoding {
        line,
        account_id: rent,
        tax_code_id: Some(t20),
        contact_id: None,
        narrative: "Rent".to_owned(),
        tracking: Vec::new(),
    };
    let coding_key = key("l17-coding")?;
    let utc: UtcTimestamp = bank.bench.tick()?;
    let today = current()?;
    let (ledger, actor) = bank.bench.session()?.parts();
    if let Some(point) = fault {
        ledger.arm(point);
    }
    let provenance = ProvenanceFacts::authored(actor, utc);
    Ok(documents::code_statement_line(
        ledger,
        &coding,
        &provenance,
        actor,
        &coding_key,
        utc,
        today,
        &MANUAL,
    ))
}

/// The case "From S07" of INV-L17: `l2.documents.code_statement_line` with a
/// failure injected at the match-row insert leaves no BankSpend and no match row;
/// the clean run commits the BankSpend, tax-inclusive, and its match row.
pub fn coding_unit_cases() -> Result<(), String> {
    let mut bank = Banking::new()?;
    bank.import("bank-feb.csv", ImportMode::Commit)?;
    let line = bank
        .lines()?
        .iter()
        .find(|line| line.amount.text == "-450.00")
        .map(|line| line.line_id)
        .ok_or_else(|| "the -450.00 line is missing".to_owned())?;
    let digest = bank.bench.digest()?;
    let counts = bank.bench.row_counts()?;
    let matches = bank.rows("l2_match")?;
    for point in [FaultPoint::UnitAfterStep(1), FaultPoint::UnitAfterStep(2)] {
        let outcome = coding_run(&mut bank, line, Some(point))?;
        match &outcome {
            Err(aurion_l2_subledger::DocumentError::Ledger(LedgerError::UnitRefused(blockers)))
                if !blockers.is_empty() => {}
            other => {
                return Err(format!(
                    "{point:?}: coding returns {other:?}, not UnitRefused naming the fault"
                ));
            }
        }
        ensure!(bank.bench.digest()? == digest, "{point:?}: D changed");
        ensure!(
            bank.bench.row_counts()? == counts && bank.rows("l2_match")? == matches,
            "{point:?}: a BankSpend or a match row remains"
        );
    }
    let done = coding_run(&mut bank, line, None)?
        .map_err(|error| format!("the clean run: {error}"))?;
    ensure!(
        (done.commit.journal_code.as_str(), done.commit.number) == ("BK-1000", 1),
        "the coded document is {} {}, not BK-1000 1",
        done.commit.journal_code,
        done.commit.number
    );
    let view = bank.bench.document(done.commit.document_id)?;
    ensure!(
        view.intent.header.document_type == DocumentType::BankSpend,
        "the coded document is not a BankSpend"
    );
    let postings = bank.bench.postings_of(&view);
    // Gross 450.00 at 20 percent: net 375.00, tax 75.00, bank credited 450.00.
    ensure!(
        postings.contains(&("1000".to_owned(), -45_000))
            && postings.contains(&("6000".to_owned(), 37_500))
            && postings.contains(&("2200".to_owned(), 7_500)),
        "the coded postings are {postings:?}"
    );
    ensure!(bank.rows("l2_match")? == matches + 1, "no match row");
    let events = bank.bench.events()?;
    let posted = events
        .iter()
        .find(|event| event.seq == done.commit.audit_seq)
        .map(|event| event.action.as_str().to_owned());
    let made = events
        .iter()
        .find(|event| event.seq == done.commit.audit_seq + 1)
        .map(|event| event.action.as_str().to_owned());
    ensure!(
        posted.as_deref() == Some(AuditAction::DOCUMENT_POSTED)
            && made.as_deref() == Some("MATCH_MADE"),
        "DOCUMENT_POSTED and MATCH_MADE are not contiguous: {posted:?}, {made:?}"
    );
    ensure!(
        bank.lines()?
            .iter()
            .any(|view| view.line_id == line && view.matched),
        "the coded line is not matched"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s07() -> Slice {
        Slice::parse("S07").expect("a slice")
    }

    #[test]
    fn inv_s07_bank_import_is_idempotent() {
        inv_s07(s07()).expect("INV-S07");
    }

    #[test]
    fn inv_s08_reconciliation_equation_holds() {
        inv_s08(s07()).expect("INV-S08");
    }

    #[test]
    fn inv_s09_statement_lines_are_immutable() {
        inv_s09(s07()).expect("INV-S09");
    }

    #[test]
    fn inv_s10_bank_case() {
        s10_bank_case().expect("INV-S10 from S07");
    }

    #[test]
    fn inv_l17_statement_line_coding_unit() {
        coding_unit_cases().expect("INV-L17 from S07");
    }
}
