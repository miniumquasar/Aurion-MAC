//! Tests of the S12 commands through `dispatch`: tracking categories and values, and the
//! opening trial balance import (Preview, Commit, and every refusal).

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::TrackingCategory;
use aurion_l1_ledger::posting::{CommitReceipt, DocumentView, TrialBalance};
use serde_json::{Value, json};

use super::*;
use crate::import_opening::OpeningImportResult;
use crate::testing::{TestFile, composed, composed_with_subledger};

fn request(command: CommandName, session_id: &str, payload: Value) -> CommandRequest {
    CommandRequest {
        command,
        session_id: Some(session_id.to_owned()),
        payload: CommandPayload(payload),
    }
}

fn run<T: for<'de> serde::Deserialize<'de>>(
    commands: &mut Commands,
    view: &SessionView,
    command: CommandName,
    payload: Value,
) -> Result<T, String> {
    match commands
        .dispatch(request(command, &view.session_id, payload))
        .result
    {
        Ok(outcome) => Ok(outcome.read().expect("the result type")),
        Err(error) => Err(error.code().to_owned()),
    }
}

fn save_account(commands: &mut Commands, view: &SessionView, code: &str, kind: &str, flags: &[&str]) {
    let _: MasterDataReceipt = run(
        commands,
        view,
        CommandName::SaveAccount,
        json!({"account": {"code": code, "name": code, "type": kind, "flags": flags, "active": true}}),
    )
    .expect("saves the account");
}

fn save_contact(commands: &mut Commands, view: &SessionView, name: &str, state: &str) {
    let _: MasterDataReceipt = run(
        commands,
        view,
        CommandName::SaveContact,
        json!({"contact": {"name": name, "state": state}}),
    )
    .expect("saves the contact");
}

/// Accounts 1 to 5: Bank 1010, Debtors 1100, Creditors 2100, Capital 3000, Stock 1200; and
/// contacts 1 and 2 Active, 3 Archived.
fn bench(file: &TestFile) -> (Commands, SessionView) {
    let (mut commands, view) = composed_with_subledger(file, "2030-01-10T09:00:00Z");
    save_account(&mut commands, &view, "1010", "asset", &["control_bank"]);
    save_account(&mut commands, &view, "1100", "asset", &["control_ar"]);
    save_account(&mut commands, &view, "2100", "liability", &["control_ap"]);
    save_account(&mut commands, &view, "3000", "equity", &[]);
    save_account(&mut commands, &view, "1200", "asset", &[]);
    save_contact(&mut commands, &view, "Acme Ltd", "active");
    save_contact(&mut commands, &view, "Beta Ltd", "active");
    save_contact(&mut commands, &view, "Old Ltd", "archived");
    (commands, view)
}

fn mapping() -> Value {
    json!({
        "has_header": true,
        "account_column": 0,
        "amount": {"kind": "debit_credit", "debit": 2, "credit": 3},
        "description_column": 1,
        "contact_column": 4,
        "reference_column": 5,
        "due_date_column": 6,
        "date_format": "iso",
        "decimal_separator": "point",
    })
}

fn args(path: &std::path::Path, mode: &str, key: &str) -> Value {
    json!({
        "import": {
            "file_path": path.to_string_lossy(),
            "mapping": mapping(),
            "date": "2030-01-01",
            "mode": mode,
        },
        "idempotency_key": key,
    })
}

const HEADER: &str = "Code,Name,Debit,Credit,Contact,Reference,Due\n";

fn file_of(directory: &tempfile::TempDir, body: &str) -> std::path::PathBuf {
    let path = directory.path().join("tb.csv");
    std::fs::write(&path, format!("{HEADER}{body}")).expect("writes the file");
    path
}

const BALANCED: &str = "1010,Bank,\"4,000.00\",,,,\n\
     1100,Debtors,1500.00,,Acme Ltd,INV-7,2030-02-15\n\
     1100,Debtors,300.50,,Beta Ltd,INV-9,\n\
     1200,Stock,0.00,0.00,,,\n\
     2100,Creditors,,800.00,Acme Ltd,BILL-1,2030-03-01\n\
     3000,Capital,,5000.50,,,\n";

fn documents(commands: &mut Commands, view: &SessionView) -> Vec<DocumentView> {
    run(commands, view, CommandName::ListDocuments, json!({})).expect("lists")
}

#[test]
fn tracking_is_saved_and_listed_through_dispatch() {
    let file = TestFile::new();
    let (mut commands, view) = composed(&file, "2030-01-10T09:00:00Z");
    let category: MasterDataReceipt = run(
        &mut commands,
        &view,
        CommandName::SaveTracking,
        json!({"tracking": {"kind": "category", "name": "Region", "active": true}}),
    )
    .expect("saves");
    assert_eq!(category.version, 1);
    let value: MasterDataReceipt = run(
        &mut commands,
        &view,
        CommandName::SaveTracking,
        json!({"tracking": {"kind": "value", "category_id": "1", "name": "North", "active": true}}),
    )
    .expect("saves");
    assert_eq!(value.version, 1);
    let taken: Result<MasterDataReceipt, String> = run(
        &mut commands,
        &view,
        CommandName::SaveTracking,
        json!({"tracking": {"kind": "category", "name": "Region", "active": true}}),
    );
    assert_eq!(taken, Err("NameTaken".to_owned()));
    let listed: Vec<TrackingCategory> =
        run(&mut commands, &view, CommandName::ListTracking, json!({})).expect("lists");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Region");
    assert_eq!(listed[0].values.len(), 1);
    assert_eq!(listed[0].values[0].name, "North");
}

#[test]
fn a_balanced_file_previews_then_commits_and_the_balances_equal_the_file() {
    let file = TestFile::new();
    let (mut commands, view) = bench(&file);
    let directory = tempfile::tempdir().expect("a directory");
    let path = file_of(&directory, BALANCED);

    let preview: OpeningImportResult = run(
        &mut commands,
        &view,
        CommandName::ImportOpeningBalances,
        args(&path, "preview", "ob-1"),
    )
    .expect("previews");
    assert_eq!(preview.errors, Vec::new());
    assert_eq!(preview.lines, 5, "the zero row is not a line");
    assert_eq!(preview.skipped_zero, 1);
    assert!(preview.balanced);
    assert_eq!(preview.debit_total.expect("a total").text, "5800.50");
    assert_eq!(preview.credit_total.expect("a total").text, "5800.50");
    assert_eq!(preview.document, None);
    assert_eq!(documents(&mut commands, &view), Vec::new(), "a preview stores nothing");

    let committed: OpeningImportResult = run(
        &mut commands,
        &view,
        CommandName::ImportOpeningBalances,
        args(&path, "commit", "ob-1"),
    )
    .expect("commits");
    let receipt: CommitReceipt = committed.document.expect("a document");
    assert_eq!(receipt.journal_code, "OB");
    assert!(!receipt.replayed);

    let balance: TrialBalance = run(
        &mut commands,
        &view,
        CommandName::TrialBalance,
        json!({"selector": {"range": {"start": "2030-01-01", "end": "2030-01-01"}}}),
    )
    .expect("a trial balance");
    let minors: Vec<i64> = balance.rows.iter().map(|row| row.balance.minor).collect();
    // Account codes in order: 1010, 1100, 2100, 3000 (the 1200 row was zero).
    assert_eq!(minors, vec![400_000, 180_050, -80_000, -500_050]);
    assert_eq!(balance.total.minor, 0);

    let again: OpeningImportResult = run(
        &mut commands,
        &view,
        CommandName::ImportOpeningBalances,
        args(&path, "commit", "ob-1"),
    )
    .expect("replays");
    assert!(again.document.expect("a document").replayed);
    assert_eq!(documents(&mut commands, &view).len(), 1);
}

#[test]
fn a_file_with_a_row_error_stores_nothing_and_lists_every_error() {
    let file = TestFile::new();
    let (mut commands, view) = bench(&file);
    let directory = tempfile::tempdir().expect("a directory");
    let path = file_of(
        &directory,
        "9999,Nowhere,10.00,,,,\n\
         1100,Debtors,10.00,,,,\n\
         1100,Debtors,10.00,,Nobody Ltd,,\n\
         1100,Debtors,10.00,,Old Ltd,,\n\
         1100,Debtors,10.00,,Acme Ltd,,15/02/2030\n\
         1010,Bank,x,,,,\n\
         1010,Bank,10.00,,Acme Ltd,,\n\
         3000,Capital\n",
    );
    for mode in ["preview", "commit"] {
        let result: OpeningImportResult = run(
            &mut commands,
            &view,
            CommandName::ImportOpeningBalances,
            args(&path, mode, "ob-2"),
        )
        .expect("answers");
        let found: Vec<(u64, &str)> = result
            .errors
            .iter()
            .map(|error| (error.row, error.error.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                (1, "UnknownAccount"),
                (2, "ContactMissing"),
                (3, "ContactUnknown"),
                (4, "ContactUnknown"),
                (5, "DateUnparseable"),
                (6, "AmountUnparseable"),
                (7, "NotAnOpenItemAccount"),
                (8, "ColumnMissing"),
            ],
            "{mode}"
        );
        assert_eq!(result.document, None);
        assert_eq!(result.debit_total, None);
    }
    assert_eq!(documents(&mut commands, &view), Vec::new());
}

#[test]
fn an_unbalanced_file_previews_its_totals_and_is_refused_on_commit() {
    let file = TestFile::new();
    let (mut commands, view) = bench(&file);
    let directory = tempfile::tempdir().expect("a directory");
    let path = file_of(&directory, "1010,Bank,100.00,,,,\n3000,Capital,,99.99,,,\n");

    let preview: OpeningImportResult = run(
        &mut commands,
        &view,
        CommandName::ImportOpeningBalances,
        args(&path, "preview", "ob-3"),
    )
    .expect("previews");
    assert!(!preview.balanced);
    assert_eq!(preview.debit_total.expect("a total").text, "100.00");
    assert_eq!(preview.credit_total.expect("a total").text, "99.99");

    let refused: Result<OpeningImportResult, String> = run(
        &mut commands,
        &view,
        CommandName::ImportOpeningBalances,
        args(&path, "commit", "ob-3"),
    );
    assert_eq!(refused, Err("Unbalanced".to_owned()));
    assert_eq!(documents(&mut commands, &view), Vec::new());
}

#[test]
fn an_unreadable_file_and_a_bad_mapping_are_refused() {
    let file = TestFile::new();
    let (mut commands, view) = bench(&file);
    let directory = tempfile::tempdir().expect("a directory");
    let missing = directory.path().join("absent.csv");
    let refused: Result<OpeningImportResult, String> = run(
        &mut commands,
        &view,
        CommandName::ImportOpeningBalances,
        args(&missing, "preview", "ob-4"),
    );
    assert_eq!(refused, Err("CsvUnreadable".to_owned()));

    let path = file_of(&directory, "");
    std::fs::write(&path, "1010,\"unclosed\n").expect("writes");
    let unclosed: Result<OpeningImportResult, String> = run(
        &mut commands,
        &view,
        CommandName::ImportOpeningBalances,
        args(&path, "preview", "ob-4"),
    );
    assert_eq!(unclosed, Err("CsvUnreadable".to_owned()));

    let mut clash = args(&path, "preview", "ob-4");
    clash["import"]["mapping"]["reference_column"] = json!(1);
    let refused: Result<OpeningImportResult, String> = run(
        &mut commands,
        &view,
        CommandName::ImportOpeningBalances,
        clash,
    );
    assert_eq!(refused, Err("MappingInvalid".to_owned()));
}

/// One `aurion.v1` file: the manifest line, then one record per line; returns its path and hash.
fn exchange_file(
    directory: &tempfile::TempDir,
    sequence: u32,
    previous: Option<&str>,
    records: &[Value],
) -> (std::path::PathBuf, String) {
    use sha2::Digest;
    let hex = |bytes: &[u8]| -> String { sha2::Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect() };
    let body: String = records.iter().map(|record| format!("{record}\n")).collect();
    let manifest = json!({
        "schema": "aurion.v1", "source": "omnifinance", "organisation_id": "org-1", "batch_id": format!("b{sequence}"),
        "sequence": sequence, "count": records.len(), "records_hash": hex(body.as_bytes()), "previous_hash": previous,
    });
    let text = format!("{manifest}\n{body}");
    let path = directory.path().join(format!("batch-{sequence}-{}.jsonl", records.len()));
    std::fs::write(&path, &text).expect("writes the batch");
    (path, hex(text.as_bytes()))
}

fn bank_record(id: &str, version: u32, date: &str, amount: &str, status: &str) -> Value {
    json!({
        "organisation_id": "org-1", "external_ref": {"source": "omnifinance", "id": id}, "version": version,
        "bank_account_id": "acc-9", "date": date, "amount": {"amount": amount, "currency": "GBP"},
        "bank_description": format!("CARD {id}"), "description": "cleaned", "status": status,
        "proposed_coding": {"account_id": "x"}, "evidence": {"conf": 0.93}, "category_source": "ai", "flags": ["REFUND"],
    })
}

#[test]
fn c4_an_omnifinance_batch_is_checked_whole_and_its_lines_wait_as_drafts() {
    use crate::exchange::{ExchangeDrafts, ExchangeReceipt, TakenReceipt};
    let file = TestFile::new();
    let mut ledger = file.ledger_with_subledger();
    // Test ledgers carry the L1 and L2 schemas only; L4's tables and L2's audit codes arrive
    // with the vault's units and the composition root.
    ledger.sqlite().execute_batch(include_str!("../../migrations/0062_l4_exchange.sql")).expect("the migration applies");
    aurion_l1_ledger::audit::register_actions(&mut ledger, &aurion_l2_subledger::audit_action_specs()).expect("registers L2's codes");
    let mut commands = Commands::new();
    commands.set_clock(Box::new(crate::testing::FixedClock::at("2030-01-10T09:00:00Z")));
    register_ledger_commands(&mut commands).expect("registers");
    let view = commands.attach_session(crate::permissions::authenticate(ledger).expect("authenticates"));
    save_account(&mut commands, &view, "1010", "asset", &["control_bank"]);
    let directory = tempfile::tempdir().expect("a directory");
    let args = |path: &std::path::Path, organisation: Option<&str>, linked: bool| {
        let links = if linked { json!([{"external": "acc-9", "bank_account": "1"}]) } else { json!([]) };
        json!({"file_path": path.to_string_lossy(), "organisation": organisation, "bank_accounts": links})
    };
    let import = |commands: &mut Commands, value: Value| run::<ExchangeReceipt>(commands, &view, CommandName::ImportExchangeBatch, value);
    let (first, first_hash) = exchange_file(
        &directory,
        1,
        None,
        &[bank_record("A", 1, "2030-01-05", "-12.50", "active"), bank_record("B", 1, "2030-01-06", "100.00", "active")],
    );
    assert_eq!(import(&mut commands, args(&first, None, true)).unwrap_err(), "ExchangeOrganisationUnmapped");
    assert_eq!(import(&mut commands, args(&first, Some("org-1"), false)).unwrap_err(), "ExchangeBankUnmapped");
    let receipt = import(&mut commands, args(&first, Some("org-1"), true)).expect("imports batch 1");
    assert_eq!((receipt.new, receipt.already_imported), (2, false));
    let again = import(&mut commands, args(&first, None, false)).expect("a batch sent twice");
    assert_eq!((again.new, again.already_imported), (0, true));
    let (gap, _) = exchange_file(&directory, 3, Some(&first_hash), &[bank_record("C", 1, "2030-01-07", "1.00", "active")]);
    assert_eq!(import(&mut commands, args(&gap, None, false)).unwrap_err(), "ExchangeSequenceGap");
    let (unchained, _) = exchange_file(&directory, 2, Some("00"), &[bank_record("C", 1, "2030-01-07", "1.00", "active")]);
    assert_eq!(import(&mut commands, args(&unchained, None, false)).unwrap_err(), "ExchangePreviousHashDiffers");
    let (second, second_hash) = exchange_file(
        &directory,
        2,
        Some(&first_hash),
        &[
            bank_record("A", 2, "2030-01-05", "-13.00", "active"),
            bank_record("B", 1, "2030-01-06", "100.00", "active"),
            bank_record("A", 1, "2030-01-05", "-12.50", "active"),
            bank_record("C", 1, "2030-13-01", "1.00", "active"),
            bank_record("B", 2, "2030-01-06", "100.00", "voided"),
        ],
    );
    let receipt = import(&mut commands, args(&second, None, false)).expect("imports batch 2");
    assert_eq!((receipt.updated, receipt.duplicates, receipt.stale, receipt.voided), (1, 1, 1, 1));
    assert_eq!(receipt.notes.iter().map(|note| (note.row, note.code.as_str())).collect::<Vec<_>>(), [(4, "DateUnparseable")]);
    let open: ExchangeDrafts = run(&mut commands, &view, CommandName::ExchangeDrafts, json!({})).expect("lists drafts");
    let listed: Vec<(&str, &str, u32)> = open.drafts.iter().map(|d| (d.external_id.as_str(), d.amount.as_str(), d.version)).collect();
    assert_eq!((open.organisation.as_deref(), open.last_sequence, listed), (Some("org-1"), 2, vec![("A", "-13.00", 2)]));
    let taken: TakenReceipt =
        run(&mut commands, &view, CommandName::TakeExchangeDrafts, json!({"draft_ids": [open.drafts[0].draft_id]})).expect("takes A");
    assert_eq!((taken.taken, taken.new_lines), (1, 1));
    let (third, _) = exchange_file(&directory, 3, Some(&second_hash), &[bank_record("A", 3, "2030-01-05", "-13.00", "voided")]);
    let receipt = import(&mut commands, args(&third, None, false)).expect("imports batch 3");
    assert_eq!(receipt.notes.iter().map(|note| note.code.as_str()).collect::<Vec<_>>(), ["ReverseIfPosted"]);
    let review: ExchangeDrafts = run(&mut commands, &view, CommandName::ExchangeDrafts, json!({})).expect("lists drafts");
    assert_eq!(review.drafts.iter().map(|d| (d.state.as_str(), d.review)).collect::<Vec<_>>(), [("taken", true)]);
}
