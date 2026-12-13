//! The scenarios of S14: `s14-toy-month-close` (a toy month for a United Kingdom client finished by
//! scripted human commands: import, code, reconcile, prepare the return, checklist, close, export),
//! `s14-trail-verify` (the exported trail verifies with no vault; one altered byte in any line, or
//! a removed line, fails) and `conformance-uk` (every UK golden case on every released module
//! version). All go through `l4.commands.dispatch`; the golden files are worked by hand (never
//! from the program's output).

use std::path::Path;

use aurion_l1_ledger::posting::DocumentType;
use aurion_l2_subledger::documents::{CodingReceipt, LineCoding};
use aurion_l2_subledger::ids::ReconciliationId;
use aurion_l2_subledger::matching::{
    ImportBatchResult, MatchState, ReconciliationInput, ReconciliationStatus, StatementLineFilter,
    StatementLineView,
};
use aurion_l4_practice::commands::args::{
    CodeStatementLineArgs, FinaliseReconciliationArgs, ImportBankCsvArgs, ListFiscalYearsArgs,
    ListStatementLinesArgs, SaveReconciliationArgs,
};
use aurion_l4_practice::commands::vault::BackupReceiptView;
use aurion_l4_practice::commands::{
    AuditTrailExportView, CommandName, ReturnArgs, ReturnDraftView,
};
use aurion_l4_practice::import::{
    AmountColumns, BankCsvImport, CsvMapping, DateFormat, DecimalSeparator, ImportMode,
    SignConvention,
};
use aurion_l5_review::close::{Checklist, MonthClosedView};
use aurion_money::MoneyText;
use serde_json::{Value, json};

use crate::s11_checks::{box_of, document, module_two_lab, period_of, sale};
use crate::trail_tool::{TrailOutcome, verify_file};
use crate::uk_checks::UkLab;

fn money(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: crate::test_data::CURRENCY.to_owned(),
    }
}

fn key(text: &str) -> Result<aurion_l1_ledger::posting::IdempotencyKey, String> {
    aurion_l1_ledger::posting::IdempotencyKey::new(text).map_err(|e| format!("a bad key: {e}"))
}

fn date_of(text: &str) -> Result<aurion_l1_ledger::Date, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a date: {error}"))
}

fn bank_mapping() -> CsvMapping {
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

fn audit_rows(uk: &mut UkLab) -> Result<i64, String> {
    uk.lab
        .fresh
        .raw()?
        .query_row("SELECT COUNT(*) FROM l1_audit_event", [], |row| row.get(0))
        .map_err(|e| format!("counting the audit rows: {e}"))
}

fn lock_of(uk: &mut UkLab) -> Result<Value, String> {
    let years: Value = uk.lab.send(
        CommandName::ListFiscalYears,
        &ListFiscalYearsArgs::default(),
    )?;
    Ok(years["lock_date"].clone())
}

fn checklist(uk: &mut UkLab) -> Result<Checklist, String> {
    uk.lab
        .send(CommandName::BuildChecklist, &json!({"month": "2030-03"}))
}

fn close(uk: &mut UkLab, digest: &str) -> String {
    uk.lab.outcome(
        CommandName::CloseMonth,
        &json!({"month": "2030-03", "digest": digest}),
    )
}

/// `s14-toy-month-close`.
pub fn toy_month_close() -> Result<Value, String> {
    toy_month_close_with(&mut |_, _| Ok(()))
}

/// What the toy month calls after the import.
pub(crate) type AfterImport<'a> =
    dyn FnMut(&mut UkLab, &[aurion_l2_subledger::ids::StatementLineId]) -> Result<(), String> + 'a;

/// The toy month with `after_import` called once the two bank lines are imported and before they
/// are coded (S39 uses it to ask the local model about them).
pub(crate) fn toy_month_close_with(
    after_import: &mut AfterImport<'_>,
) -> Result<Value, String> {
    let mut uk = module_two_lab()?;
    uk.lab.engage()?;
    uk.lab.at("2030-04-02T09:00:00Z")?;

    // March 2030: a sale on credit (net 1,000.00), and two bank lines imported and coded.
    sale(&mut uk, "2030-03-05", "1000.00")?;
    let folder = uk.lab.fresh.directory().to_path_buf();
    let csv = folder.join("march.csv");
    std::fs::write(
        &csv,
        "date,description,amount,reference\n\
         2030-03-04,CLIENT SALE,120.00,R1\n\
         2030-03-11,OFFICE RENT,-60.00,R2\n",
    )
    .map_err(|e| format!("{}: {e}", csv.display()))?;
    let bank = uk.lab.account("1000")?;
    let imported: ImportBatchResult = uk.lab.send(
        CommandName::ImportBankCsv,
        &ImportBankCsvArgs {
            import: BankCsvImport {
                preview_digest: None,
                file_path: csv.display().to_string(),
                mapping: bank_mapping(),
                bank_account: bank,
                mode: ImportMode::Commit,
                format: aurion_l4_practice::import::FileFormat::Csv,
                declared: None,
            },
        },
    )?;
    let lines: Vec<StatementLineView> = uk.lab.send(
        CommandName::ListStatementLines,
        &ListStatementLinesArgs {
            filter: StatementLineFilter {
                bank_account: bank,
                state: MatchState::All,
            },
        },
    )?;
    let line = |description: &str| -> Result<_, String> {
        lines
            .iter()
            .find(|l| l.description == description)
            .map(|l| l.line_id)
            .ok_or_else(|| format!("no statement line {description}"))
    };
    let imported_ids: Vec<_> = lines.iter().map(|l| l.line_id).collect();
    after_import(&mut uk, &imported_ids)?;
    let sales_code = uk.code("uk.s.std")?;
    let purchase_code = uk.code("uk.p.std")?;
    let (customer, supplier) = (uk.customer, uk.supplier);
    for (description, account, code, contact, key_text) in [
        ("CLIENT SALE", "4000", sales_code, customer, "toy-1"),
        ("OFFICE RENT", "6000", purchase_code, supplier, "toy-2"),
    ] {
        let account_id = uk.lab.account(account)?;
        let _: CodingReceipt = uk.lab.send(
            CommandName::CodeStatementLine,
            &CodeStatementLineArgs {
                coding: LineCoding {
                    line: line(description)?,
                    account_id,
                    tax_code_id: Some(code),
                    contact_id: Some(contact),
                    narrative: description.to_owned(),
                    tracking: Vec::new(),
                },
                idempotency_key: key(key_text)?,
            },
        )?;
    }

    // The checklist before the reviewer has done their part.
    let before = checklist(&mut uk)?;
    let failing_before: Vec<String> = before.failing().iter().map(|s| (*s).to_owned()).collect();
    let refused_while_failing = close(&mut uk, &before.digest);
    let lock_after_refusal = lock_of(&mut uk)?;

    // Reconcile the bank to the month end, prepare the VAT return, make a backup.
    let status: ReconciliationStatus = uk.lab.send(
        CommandName::SaveReconciliation,
        &SaveReconciliationArgs {
            reconciliation: ReconciliationInput {
                reconciliation_id: None,
                bank_account: bank,
                statement_date: date_of("2030-03-31")?,
                statement_balance: money("60.00"),
            },
        },
    )?;
    let reconciliation_id: ReconciliationId = status.reconciliation_id;
    let _: ReconciliationStatus = uk.lab.send(
        CommandName::FinaliseReconciliation,
        &FinaliseReconciliationArgs { reconciliation_id },
    )?;
    let period = period_of(&mut uk, "2030-03-15")?;
    let draft: ReturnDraftView = uk.lab.send(
        CommandName::PrepareReturn,
        &ReturnArgs {
            statutory_period_id: period.statutory_period_id.to_string(),
        },
    )?;
    let backups = folder.join("backups");
    std::fs::create_dir_all(&backups).map_err(|e| e.to_string())?;
    let _: BackupReceiptView = uk.lab.send(
        CommandName::BackupVault,
        &json!({"target": backups.display().to_string()}),
    )?;

    // The checklist now; the digest shown before is stale.
    let after = checklist(&mut uk)?;
    let stale = close(&mut uk, &before.digest);
    let lock_after_stale = lock_of(&mut uk)?;
    let closed: MonthClosedView = uk.lab.send(
        CommandName::CloseMonth,
        &json!({"month": "2030-03", "digest": after.digest}),
    )?;
    let lock_after_close = lock_of(&mut uk)?;
    let again: MonthClosedView = uk.lab.send(
        CommandName::CloseMonth,
        &json!({"month": "2030-03", "digest": after.digest}),
    )?;
    // The month is locked: a document dated in it is refused.
    let late = document(
        &mut uk,
        DocumentType::SalesInvoice,
        "2030-03-20",
        ("4000", "10.00", "uk.s.std"),
    )
    .is_err();

    // The audit trail of the month, exported and verified by the offline check.
    let rows_before = audit_rows(&mut uk)?;
    let out = folder.join("march-trail.jsonl");
    let exported: AuditTrailExportView = uk.lab.send(
        CommandName::ExportAuditTrail,
        &json!({"save_to": out.display().to_string()}),
    )?;
    let verified = match verify_file(Path::new(&out)) {
        TrailOutcome::Sound { rows, .. } => {
            json!({"sound": true, "rows_match_the_header": rows == i64::from(exported.row_count)})
        }
        other => json!({"sound": false, "detail": format!("{other:?}")}),
    };
    let exported_rows = audit_rows(&mut uk)? - rows_before;

    Ok(json!({
        "script": "s14-toy-month-close",
        "note": "UK vault, module 2, March 2030. A sale on credit of net 1,000.00 (VAT 200.00); two bank lines imported and coded: money in 120.00 at the standard rate (net 100.00, VAT 20.00) and money out 60.00 at the standard rate (net 50.00, VAT 10.00). Output VAT 220.00, input VAT 10.00, net 210.00. Bank ledger balance 60.00.",
        "imported": {"new": imported.new, "duplicates": imported.duplicates},
        "failing_before": failing_before,
        "close_refused_while_failing": refused_while_failing,
        "lock_after_refusal": lock_after_refusal,
        "return_boxes": {
            "1": box_of(&draft, "1")?,
            "4": box_of(&draft, "4")?,
            "5": box_of(&draft, "5")?,
        },
        "checklist_after": {"clear": after.is_clear(), "items": after.items.len()},
        "digest_changed": before.digest != after.digest,
        "close_with_the_stale_digest": stale,
        "lock_after_stale": lock_after_stale,
        "closed": {"lock_date": closed.lock_date.to_string(), "moved": closed.moved},
        "lock_after_close": lock_after_close,
        "closed_again": {"lock_date": again.lock_date.to_string(), "moved": again.moved},
        "late_document_refused": late,
        "trail": {
            "verifies": verified,
            "rows_equal_the_audit_rows_before_the_export": exported.row_count as i64 == rows_before,
            "audit_exported_rows_written": exported_rows,
        },
    }))
}

/// `s14-trail-verify`.
pub fn trail_verify() -> Result<Value, String> {
    let mut uk = module_two_lab()?;
    uk.lab.at("2030-04-02T09:00:00Z")?;
    sale(&mut uk, "2030-03-05", "1000.00")?;
    sale(&mut uk, "2030-03-06", "500.00")?;
    let folder = uk.lab.fresh.directory().to_path_buf();
    let out = folder.join("trail.jsonl");
    let exported: AuditTrailExportView = uk.lab.send(
        CommandName::ExportAuditTrail,
        &json!({"save_to": out.display().to_string()}),
    )?;
    let sha_path = folder.join("trail.jsonl.sha256");
    let text = std::fs::read_to_string(&out).map_err(|e| e.to_string())?;
    let sound = |file: &Path| matches!(verify_file(file), TrailOutcome::Sound { .. });
    let unsound = |file: &Path| matches!(verify_file(file), TrailOutcome::Unsound(_));

    // One altered byte in any line fails.
    let lines: Vec<&str> = text.lines().collect();
    let mut altered_lines_failing = 0;
    for index in 0..lines.len() {
        let mut copy: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
        let at = copy[index].len() / 2;
        let was = copy[index].as_bytes()[at];
        let now = if was == b'a' { "b" } else { "a" };
        copy[index].replace_range(at..=at, now);
        let file = folder.join(format!("altered-{index}.jsonl"));
        std::fs::write(&file, format!("{}\n", copy.join("\n"))).map_err(|e| e.to_string())?;
        std::fs::copy(
            &sha_path,
            folder.join(format!("altered-{index}.jsonl.sha256")),
        )
        .map_err(|e| e.to_string())?;
        if unsound(&file) {
            altered_lines_failing += 1;
        }
    }

    // A removed line fails the row count and the chain, even when its digest file is remade.
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 2)
        .map(|(_, l)| *l)
        .collect();
    let shortened = format!("{}\n", kept.join("\n"));
    let short_file = folder.join("short.jsonl");
    std::fs::write(&short_file, &shortened).map_err(|e| e.to_string())?;
    std::fs::write(
        folder.join("short.jsonl.sha256"),
        aurion_l1_ledger::audit::detached_sha256(&shortened, "short.jsonl"),
    )
    .map_err(|e| e.to_string())?;
    let removed = match verify_file(&short_file) {
        TrailOutcome::Unsound(causes) => json!({
            "fails": true,
            "names_the_row_count": causes.iter().any(|c| c.contains("rows")),
            "names_the_chain": causes.iter().any(|c| c.contains("chain")),
        }),
        other => json!({"fails": false, "detail": format!("{other:?}")}),
    };

    // No vault present: the vault is closed and its folder deleted, and the trail still verifies.
    let _: Value = uk.lab.send(CommandName::CloseVault, &json!({}))?;
    std::fs::remove_dir_all(uk.lab.fresh.vault_path()).map_err(|e| e.to_string())?;
    let vault_gone = !uk.lab.fresh.vault_path().exists();

    Ok(json!({
        "script": "s14-trail-verify",
        "note": "The trail of a UK vault with two posted sales. The header counts the audit rows; each of the lines (header included) is altered by one byte in turn.",
        "header_row_count_plus_one_is_the_line_count": exported.row_count as usize + 1 == lines.len(),
        "every_line_altered_by_one_byte_fails": altered_lines_failing == lines.len(),
        "a_removed_line": removed,
        "vault_gone": vault_gone,
        "verifies_with_no_vault": sound(&out),
    }))
}

/// `conformance-uk`.
pub fn conformance_uk() -> Result<Value, String> {
    use aurion_cart_uk::golden::{cases, run_all, source_is_cited};
    let results = run_all();
    let failed: Vec<String> = results
        .iter()
        .filter(|r| !r.passed)
        .map(|r| format!("{} on module {}: {}", r.id, r.module_version, r.detail))
        .collect();
    let latest = results.iter().map(|r| r.module_version).max().unwrap_or(0);
    let latest_ids: Vec<&str> = results
        .iter()
        .filter(|r| r.module_version == latest)
        .map(|r| r.id)
        .collect();
    let all_ids: Vec<&str> = cases().iter().map(|c| c.id).collect();
    Ok(json!({
        "script": "conformance-uk",
        "note": "Eleven golden cases (UK-G01 to G06, G14 to G18) on the three released module versions: 33 runs.",
        "cases": all_ids.len(),
        "runs": results.len(),
        "failed": failed,
        "latest_module_version": latest,
        "latest_runs_every_case": latest_ids == all_ids,
        "every_case_cites_a_source": cases().iter().all(|c| source_is_cited(c.source)),
    }))
}
