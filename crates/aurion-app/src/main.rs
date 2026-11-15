//! The AURION desktop shell: a Tauri 2 binary and the composition root.
//!
//! At start-up it composes the kernel on the development ledger file with
//! the system clock and keeps the composition in Tauri's managed state. The
//! one Tauri command, `dispatch`, converts the wire enum `CommandArgs` into
//! a `CommandRequest`, attaches the composition's session (D-184) and
//! converts the outcome into `CommandResult` (D-149).
#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod wire;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use aurion_cli::compose::{self, Composition};
use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::posting::CurrentDate;
use aurion_l4_practice::commands::Clock;

use crate::wire::{CommandArgs, CommandFailure, CommandResult};

/// `app/`, located from this crate's manifest directory at compile time.
/// `app/SLICE` and the check report are read from it at run time.
fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// The plain SQLite development file of S01 and S02, under the build
/// output folder so that it is never committed.
fn ledger_file(app_dir: &Path) -> PathBuf {
    app_dir.join("target").join("dev-ledger.db")
}

/// The UTC time of a system time, to the second. A time before 1970 or
/// past the year 9999 reads as the epoch rather than stopping the app: the
/// audit row still gets a valid time.
fn utc_of(time: SystemTime) -> UtcTimestamp {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0);
    UtcTimestamp::from_unix_seconds(seconds)
        .or_else(|| UtcTimestamp::from_unix_seconds(0))
        .expect("the epoch is a UTC time")
}

/// The system clock (D-182): today is the UTC date of the current instant.
/// It is the one place in the application that reads a clock.
struct SystemClock;

impl Clock for SystemClock {
    fn today(&self) -> CurrentDate {
        CurrentDate(self.now().date())
    }

    fn now(&self) -> UtcTimestamp {
        utc_of(SystemTime::now())
    }
}

/// The composed kernel, or the cause why composition failed. The app
/// starts either way, and every `dispatch` then answers `StorageFailed`.
type Kernel = Result<Composition, String>;

/// Tauri's managed state: one kernel, one caller at a time.
struct Shell(Mutex<Kernel>);

/// Composes the kernel on the development file.
fn compose_kernel(app_dir: &Path) -> Kernel {
    let file = ledger_file(app_dir);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    compose::compose(&file, Box::new(SystemClock), app_dir)
}

/// One call on the channel, with the composition's session attached.
fn dispatch_on(kernel: &mut Kernel, request: CommandArgs) -> Result<CommandResult, CommandFailure> {
    let Ok(composition) = kernel else {
        return Err(CommandFailure::new("StorageFailed"));
    };
    let command = request.name();
    let request = request.into_request(Some(composition.session.session_id.clone()))?;
    let outcome = composition
        .commands
        .dispatch(request)
        .result
        .map_err(|error| CommandFailure::new(error.code()))?;
    CommandResult::of_outcome(command, &outcome)
}

/// The single entry point of the command channel (D-149). The UI calls it
/// as `invoke("dispatch", { request })` with a `CommandArgs`.
#[tauri::command]
fn dispatch(
    shell: tauri::State<'_, Shell>,
    request: CommandArgs,
) -> Result<CommandResult, CommandFailure> {
    // A panic while the lock was held leaves no half-written ledger state
    // here (every kernel write is one transaction), so the lock is reused.
    let mut kernel = shell
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    dispatch_on(&mut kernel, request)
}

fn main() {
    let kernel = compose_kernel(&app_dir());
    // The UI sees only the code StorageFailed; the cause goes to standard
    // error once, where the person running the app can read it.
    if let Err(cause) = &kernel {
        eprintln!("AURION could not open the development ledger: {cause}");
    }
    tauri::Builder::default()
        .manage(Shell(Mutex::new(kernel)))
        .invoke_handler(tauri::generate_handler![dispatch])
        .run(tauri::generate_context!())
        .expect("AURION could not start");
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use aurion_cli::compose::FixtureClock;
    use aurion_l4_practice::commands::SelfcheckRequest;

    use super::*;
    use crate::wire::{
        AccountType, BalanceSheetRequest, DocumentTarget, DrillDownRequest, DrillTargetRecord,
        JournalLine, ListAccountsRequest, PostJournalRequest, PresentationSign,
        ProfitAndLossRequest, ReverseJournalRequest, SaveAccountRequest, SaveDraftRequest,
        TrialBalanceRequest,
    };

    /// A kernel composed on a fresh file in a temporary folder of its own,
    /// which lives as long as the returned guard, with a clock fixed at
    /// 2030-01-05T09:00:00Z. No test reads the system clock.
    fn fresh_kernel() -> (Kernel, tempfile::TempDir) {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let clock = FixtureClock::new("2030-01-05T09:00:00Z".parse().expect("a UTC time"));
        let kernel = compose::compose(
            &folder.path().join("ledger.db"),
            Box::new(clock),
            &app_dir(),
        );
        (kernel, folder)
    }

    #[test]
    fn a_system_time_becomes_its_utc_time_to_the_second() {
        let at = |seconds: u64| utc_of(UNIX_EPOCH + Duration::from_secs(seconds)).to_string();
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(1_893_834_000), "2030-01-05T09:00:00Z");
        // The part of a second is dropped.
        assert_eq!(
            utc_of(UNIX_EPOCH + Duration::from_millis(1_893_834_000_999)).to_string(),
            "2030-01-05T09:00:00Z"
        );
        // A time before the epoch, and one past the year 9999, read as the
        // epoch.
        assert_eq!(
            utc_of(UNIX_EPOCH - Duration::from_secs(1)).to_string(),
            "1970-01-01T00:00:00Z"
        );
        assert_eq!(at(400_000_000_000), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn without_a_composition_every_dispatch_is_storage_failed() {
        let mut kernel: Kernel = Err("the file could not be opened".to_owned());
        for request in [
            CommandArgs::Selfcheck(SelfcheckRequest {}),
            CommandArgs::ListAccounts(ListAccountsRequest {}),
        ] {
            assert_eq!(
                dispatch_on(&mut kernel, request),
                Err(CommandFailure::new("StorageFailed"))
            );
        }
    }

    #[test]
    fn the_dispatch_reply_equals_the_cli_json() {
        let (mut kernel, _folder) = fresh_kernel();
        let reply = dispatch_on(&mut kernel, CommandArgs::Selfcheck(SelfcheckRequest {}));
        let Ok(CommandResult::SelfcheckReport(report)) = reply else {
            panic!("selfcheck answered {reply:?}");
        };
        let reply = serde_json::to_string(&report).expect("the report serialises");

        let arguments = ["selfcheck".to_owned(), "--json".to_owned()];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        aurion_cli::cli::run(&arguments, &mut stdout, &mut stderr);
        let printed = String::from_utf8(stdout).expect("the CLI prints UTF-8");

        assert_eq!(printed, format!("{reply}\n"));
    }

    #[test]
    fn a_journal_goes_from_draft_to_trial_balance_through_dispatch() {
        let (mut kernel, _folder) = fresh_kernel();
        let mut account = |code: &str, account_type: AccountType| {
            let saved = dispatch_on(
                &mut kernel,
                CommandArgs::SaveAccount(SaveAccountRequest {
                    account_id: None,
                    code: code.to_owned(),
                    name: format!("Account {code}"),
                    alt_name: None,
                    account_type,
                    flags: Vec::new(),
                    analysis_class: None,
                    active: true,
                }),
            );
            assert!(
                matches!(saved, Ok(CommandResult::MasterDataReceipt(_))),
                "{saved:?}"
            );
        };
        account("1200", AccountType::Asset);
        account("3000", AccountType::Equity);

        let Ok(CommandResult::AccountList(accounts)) = dispatch_on(
            &mut kernel,
            CommandArgs::ListAccounts(ListAccountsRequest {}),
        ) else {
            panic!("list_accounts failed");
        };
        let ids: Vec<String> = accounts.iter().map(|row| row.account_id.clone()).collect();
        assert_eq!(ids.len(), 2);
        let line = |account_id: &str, debit: &str, credit: &str| JournalLine {
            account_id: account_id.to_owned(),
            debit: debit.to_owned(),
            credit: credit.to_owned(),
            narrative: String::new(),
        };

        let saved = dispatch_on(
            &mut kernel,
            CommandArgs::SaveManualJournalDraft(SaveDraftRequest {
                draft_id: None,
                date: "2030-01-05".to_owned(),
                narrative: "Opening".to_owned(),
                adjustment: false,
                lines: vec![line(&ids[0], "6800.00", ""), line(&ids[1], "", "6800.00")],
            }),
        );
        let Ok(CommandResult::DraftReceipt(draft)) = saved else {
            panic!("save_manual_journal_draft answered {saved:?}");
        };

        let post = || {
            CommandArgs::PostManualJournal(PostJournalRequest {
                draft_id: draft.draft_id.clone(),
                idempotency_key: "form-1".to_owned(),
            })
        };
        let posted = dispatch_on(&mut kernel, post());
        let Ok(CommandResult::CommitReceipt(receipt)) = posted else {
            panic!("post_manual_journal answered {posted:?}");
        };
        assert_eq!(receipt.journal_code, "GJ");
        assert!(!receipt.replayed);
        // The same form sent again replays the first receipt.
        let again = dispatch_on(&mut kernel, post());
        let Ok(CommandResult::CommitReceipt(replay)) = again else {
            panic!("the repeated post answered {again:?}");
        };
        assert!(replay.replayed);
        assert_eq!(replay.document_id, receipt.document_id);

        let balance = dispatch_on(
            &mut kernel,
            CommandArgs::TrialBalance(TrialBalanceRequest {
                from: "0001-01-01".to_owned(),
                to: "2030-12-31".to_owned(),
            }),
        );
        let Ok(CommandResult::TrialBalance(report)) = balance else {
            panic!("trial_balance answered {balance:?}");
        };
        assert_eq!(report.total, "0.00");
        let columns: Vec<(&str, &str)> = report
            .rows
            .iter()
            .map(|row| (row.debit.as_str(), row.credit.as_str()))
            .collect();
        assert_eq!(columns, [("6800.00", ""), ("", "6800.00")]);

        // The balance sheet as at the journal's date: each cell is text the
        // kernel wrote, and drilling a cell opens the postings behind it.
        let sheet = dispatch_on(
            &mut kernel,
            CommandArgs::BalanceSheet(BalanceSheetRequest {
                as_at: "2030-01-05".to_owned(),
            }),
        );
        let Ok(CommandResult::Statement(sheet)) = sheet else {
            panic!("balance_sheet answered {sheet:?}");
        };
        let shown: Vec<(&str, &str, PresentationSign)> = sheet
            .lines
            .iter()
            .map(|line| {
                (
                    line.cell.row_key.as_str(),
                    line.display.as_str(),
                    line.presentation_sign,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("1200", "6800.00", PresentationSign::AsIs),
                ("total.asset", "6800.00", PresentationSign::AsIs),
                ("total.liability", "0.00", PresentationSign::Negated),
                ("3000", "6800.00", PresentationSign::Negated),
                ("total.equity", "6800.00", PresentationSign::Negated),
                (
                    "total.liabilities_and_equity",
                    "6800.00",
                    PresentationSign::Negated
                ),
            ]
        );
        let total_assets = sheet.lines[1].cell.clone();
        let drilled = dispatch_on(
            &mut kernel,
            CommandArgs::DrillDown(DrillDownRequest {
                target: DrillTargetRecord::Cell(total_assets),
            }),
        );
        let Ok(CommandResult::Drill(drilled)) = drilled else {
            panic!("drill_down answered {drilled:?}");
        };
        assert_eq!(drilled.postings.len(), 1);
        assert_eq!(drilled.postings[0].debit, "6800.00");
        assert_eq!(drilled.postings[0].credit, "");
        assert_eq!(drilled.documents.len(), 1);

        // The posting opens its journal document, which is then reversed
        // through the S01 command; the balance sheet follows.
        let document_id = drilled.postings[0].document_id.clone();
        let opened = dispatch_on(
            &mut kernel,
            CommandArgs::DrillDown(DrillDownRequest {
                target: DrillTargetRecord::Document(DocumentTarget {
                    document_id: document_id.clone(),
                }),
            }),
        );
        let Ok(CommandResult::Drill(opened)) = opened else {
            panic!("the document drill answered {opened:?}");
        };
        assert_eq!(opened.postings.len(), 2);
        assert_eq!(opened.documents[0].document_id, document_id);
        let reversed = dispatch_on(
            &mut kernel,
            CommandArgs::ReverseManualJournal(ReverseJournalRequest {
                document_id,
                date: None,
                idempotency_key: "form-2".to_owned(),
            }),
        );
        assert!(
            matches!(reversed, Ok(CommandResult::CommitReceipt(_))),
            "{reversed:?}"
        );
        let after = dispatch_on(
            &mut kernel,
            CommandArgs::BalanceSheet(BalanceSheetRequest {
                as_at: "2030-01-05".to_owned(),
            }),
        );
        let Ok(CommandResult::Statement(after)) = after else {
            panic!("balance_sheet answered {after:?}");
        };
        // The reversal dated the same day cancels the journal: no account
        // line is left and every total is zero.
        assert!(after.lines.iter().all(|line| line.display == "0.00"));

        let pnl = dispatch_on(
            &mut kernel,
            CommandArgs::ProfitAndLoss(ProfitAndLossRequest {
                from: "2030-01-01".to_owned(),
                to: "2030-12-31".to_owned(),
            }),
        );
        let Ok(CommandResult::Statement(pnl)) = pnl else {
            panic!("profit_and_loss answered {pnl:?}");
        };
        let keys: Vec<&str> = pnl
            .lines
            .iter()
            .map(|line| line.cell.row_key.as_str())
            .collect();
        assert_eq!(keys, ["total.income", "total.expense", "result"]);
    }
}
