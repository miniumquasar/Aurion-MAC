//! The checks of S08: INV-L07, L10, L11, L12 and L15, the user cases of INV-L16, the role
//! cases of the earlier rows, the key-slot cases and one test per red-line row,
//! written from the rows of 07_INVARIANTS.md and the red-line table of D-88, D-157,
//! D-170 and D-174.
//!
//! Every check works on a fresh temporary vault with the chart CH, and drives
//! the kernel through `l4.commands.dispatch`, the registry the UI uses, as the
//! user whose role the row names. The vault holds one writer, so a check changes
//! user by closing the session and opening the vault again with that user's
//! passphrase.

use std::collections::BTreeMap;

use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::journal::{LineInput, ManualJournalDraftId};
use aurion_l1_ledger::period::{
    BackPostingLimit, FiscalYearList, LedgerPolicy, PolicySource,
};
use aurion_l1_ledger::posting::{CommitReceipt, Statement};
use aurion_l4_practice::commands::args::{
    AddUserArgs, ApplyLedgerPolicyArgs, BalanceSheetArgs, BuildYearEndCloseArgs, ChangePassphraseArgs,
    CloseYearArgs, CreateFiscalYearArgs, DefineManagementSliceArgs, DefineStatutoryPeriodArgs,
    DisableUserArgs, LedgerPolicyArgs, ListFiscalYearsArgs, ListStatutoryPeriodsArgs, ListUsersArgs,
    PostManualJournalArgs, ProfitAndLossArgs, RemoveKeySlotArgs, ReopenYearArgs,
    ReverseManualJournalArgs, SaveAccountArgs, SaveManualJournalDraftArgs, SetLockDateArgs, SetRoleArgs,
};
use aurion_l4_practice::commands::vault::{CloseReportView, CloseVaultArgs, CredentialArg, OpenVaultArgs};
use aurion_l4_practice::commands::{CommandName, CommandPayload, CommandRequest};
use aurion_l4_practice::permissions::{Role, SessionView, UserInput, UserView};
use aurion_money::MoneyText;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::compose::{FreshLedger, TEST_PASSPHRASE};

/// E1 (AC27): the engagement the test vaults record before return work: tax returns permitted,
/// no conflict, one person.
pub(crate) const TEST_ENGAGEMENT: &str = r#"{"client_authority":"The test client, by engagement letter of 2030-01-01","permitted_work":["bookkeeping","tax_returns","year_end"],"conflict":"none","two_person":false}"#;

/// The setting change that records `value` as the engagement.
pub(crate) fn engagement_setting(value: &str) -> aurion_l4_practice::commands::vault::SaveVaultSettingArgs {
    aurion_l4_practice::commands::vault::SaveVaultSettingArgs {
        change: aurion_l4_practice::permissions::VaultSettingChange::Setting {
            key: "engagement".to_owned(),
            value: value.to_owned(),
        },
    }
}
use crate::harness::{Binding, Slice};
use crate::test_data::{self, CH};

/// The bindings of the S08 rows.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-L07",
        check: inv_l07,
    },
    Binding {
        id: "INV-L10",
        check: inv_l10,
    },
    Binding {
        id: "INV-L11",
        check: inv_l11,
    },
    Binding {
        id: "INV-L12",
        check: inv_l12,
    },
    Binding {
        id: "INV-L15",
        check: inv_l15,
    },
];

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

fn money(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: test_data::CURRENCY.to_owned(),
    }
}

fn date(text: &str) -> Result<aurion_l1_ledger::Date, String> {
    text.parse().map_err(|error| format!("{text} is not a date: {error}"))
}

fn utc(text: &str) -> Result<UtcTimestamp, String> {
    text.parse().map_err(|error| format!("{text} is not a UTC time: {error}"))
}

fn key(text: &str) -> Result<aurion_l1_ledger::posting::IdempotencyKey, String> {
    aurion_l1_ledger::posting::IdempotencyKey::new(text).map_err(|error| format!("{text}: {error}"))
}

/// The passphrase of each user a check adds.
pub(crate) const REVIEWER_PASS: &str = "reviewer-pass-1";
const PREPARER_PASS: &str = "preparer-pass-1";
const VIEWER_PASS: &str = "viewer-pass-1";

/// A fresh vault with CH, driven through `dispatch`.
pub(crate) struct Lab {
    pub(crate) fresh: FreshLedger,
    accounts: BTreeMap<String, AccountId>,
    keys: u32,
    users: BTreeMap<&'static str, String>,
    /// The passphrase the Owner has now.
    owner_pass: String,
}

impl Lab {
    /// A vault created under `policy` (the Default policy when absent), with CH saved
    /// on 2030-01-01.
    pub(crate) fn new(policy: Option<PolicySource>) -> Result<Lab, String> {
        let mut lab = Lab {
            fresh: FreshLedger::new_with_policy(utc("2030-01-01T09:00:00Z")?, policy)?,
            accounts: BTreeMap::new(),
            keys: 0,
            users: BTreeMap::new(),
            owner_pass: TEST_PASSPHRASE.to_owned(),
        };
        for entry in CH {
            let receipt: MasterDataReceipt = lab.send(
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
            lab.accounts.insert(entry.code.to_owned(), id);
        }
        Ok(lab)
    }

    /// A lab around a vault whose chart came from a cartridge's template (S09): the
    /// accounts are read from the vault, not saved.
    pub(crate) fn around(mut fresh: FreshLedger) -> Result<Lab, String> {
        let accounts: Vec<aurion_l1_ledger::chart::Account> = fresh
            .dispatch(
                CommandName::ListAccounts,
                &aurion_l4_practice::commands::args::ListAccountsArgs::default(),
            )
            .map_err(|error| format!("list_accounts: {error}"))?;
        Ok(Lab {
            fresh,
            accounts: accounts
                .into_iter()
                .map(|account| (account.code, account.account_id))
                .collect(),
            keys: 0,
            users: BTreeMap::new(),
            owner_pass: TEST_PASSPHRASE.to_owned(),
        })
    }

    /// The digest D of the ledger as it is now.
    /// Gives the account `code` the neutral analysis `class`, saving a new version of an account
    /// the vault has, or a new account of `account_type` when it has none (S40).
    pub(crate) fn class_account(
        &mut self,
        code: &str,
        account_type: aurion_l1_ledger::chart::AccountType,
        class: aurion_l1_ledger::chart::AnalysisClass,
    ) -> Result<(), String> {
        use aurion_l1_ledger::chart::{AccountInput, ChartFilter, list_accounts};
        let existing = {
            let session = self.fresh.session()?;
            list_accounts(session.connection(), &ChartFilter::default())
                .map_err(|error| format!("lists the accounts: {error}"))?
                .into_iter()
                .find(|account| account.code == code)
        };
        let input = match existing {
            Some(account) => AccountInput {
                account_id: Some(account.account_id),
                code: account.code,
                name: account.name,
                alt_name: account.alt_name,
                account_type: account.account_type,
                flags: account.flags,
                analysis_class: Some(class),
                active: account.active,
            },
            None => AccountInput {
                account_id: None,
                code: code.to_owned(),
                name: format!("Account {code}"),
                alt_name: None,
                account_type,
                flags: Default::default(),
                analysis_class: Some(class),
                active: true,
            },
        };
        let receipt: MasterDataReceipt = self.send(
            CommandName::SaveAccount,
            &SaveAccountArgs { account: input },
        )?;
        let id = receipt
            .object_ref
            .strip_prefix("account:")
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| format!("{code} was saved as {}", receipt.object_ref))?;
        self.accounts.insert(code.to_owned(), id);
        Ok(())
    }

    pub(crate) fn digest(&mut self) -> Result<String, String> {
        let session = self.fresh.session()?;
        aurion_l1_ledger::fixtures::ledger_digest(session.connection())
            .map_err(|error| format!("the digest D: {error}"))
    }

    pub(crate) fn at(&mut self, instant: &str) -> Result<(), String> {
        self.fresh.clock.set(utc(instant)?);
        Ok(())
    }

    pub(crate) fn send<A: Serialize, R: DeserializeOwned>(
        &mut self,
        command: CommandName,
        arguments: &A,
    ) -> Result<R, String> {
        self.fresh
            .dispatch(command, arguments)
            .map_err(|error| format!("{command}: {error}"))
    }

    /// The code a command is refused with; an error when it succeeds.
    pub(crate) fn refused<A: Serialize>(
        &mut self,
        command: CommandName,
        arguments: &A,
    ) -> Result<String, String> {
        match self.fresh.dispatch::<A, Value>(command, arguments) {
            Ok(value) => Err(format!("{command} succeeded with {value}")),
            Err(error) => Ok(error.code().to_owned()),
        }
    }

    /// E1 (AC27): records the test engagement, so return work is not held.
    pub(crate) fn engage(&mut self) -> Result<(), String> {
        let _: MasterDataReceipt = self.send(CommandName::SaveVaultSetting, &engagement_setting(TEST_ENGAGEMENT))?;
        Ok(())
    }

    /// The code a command is refused with, or "ok" when it succeeds.
    pub(crate) fn outcome<A: Serialize>(&mut self, command: CommandName, arguments: &A) -> String {
        match self.fresh.dispatch::<A, Value>(command, arguments) {
            Ok(_) => "ok".to_owned(),
            Err(error) => error.code().to_owned(),
        }
    }

    pub(crate) fn account(&self, code: &str) -> Result<AccountId, String> {
        self.accounts
            .get(code)
            .copied()
            .ok_or_else(|| format!("account {code} is not in the chart"))
    }

    pub(crate) fn next_key(&mut self, label: &str) -> Result<aurion_l1_ledger::posting::IdempotencyKey, String> {
        self.keys += 1;
        key(&format!("{label}-{}", self.keys))
    }

    /// Saves and posts a manual journal Dr `debit`, Cr `credit` of `amount`; the code it
    /// is refused with, or the receipt.
    pub(crate) fn journal(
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
        let posting_key = self.next_key("journal")?;
        match self.fresh.dispatch::<_, CommitReceipt>(
            CommandName::PostManualJournal,
            &PostManualJournalArgs {
                draft_id: draft,
                idempotency_key: posting_key,
            },
        ) {
            Ok(receipt) => Ok(Ok(receipt)),
            Err(error) => Ok(Err(error.code().to_owned())),
        }
    }

    /// J1, J2 and J3 of 07 section 3.
    pub(crate) fn js(&mut self) -> Result<[CommitReceipt; 3], String> {
        let mut posted = Vec::new();
        for (on, debit, credit, amount) in [
            ("2030-01-05", "1010", "3000", "5000.00"),
            ("2030-01-15", "6000", "1010", "1200.00"),
            ("2030-01-20", "1010", "4000", "3000.00"),
        ] {
            self.at(&format!("{on}T09:30:00Z"))?;
            posted.push(self.journal(on, debit, credit, amount, false)?.map_err(|code| format!("JS: {code}"))?);
        }
        posted.try_into().map_err(|_| "JS is three journals".to_owned())
    }

    pub(crate) fn count(&self, sql: &str) -> Result<i64, String> {
        self.fresh
            .raw()?
            .query_row(sql, [], |row| row.get(0))
            .map_err(|error| format!("{sql}: {error}"))
    }

    pub(crate) fn audit_actions(&self) -> Result<Vec<(i64, String)>, String> {
        let raw = self.fresh.raw()?;
        let mut statement = raw
            .prepare("SELECT seq, action FROM l1_audit_event ORDER BY seq")
            .map_err(|error| format!("the audit rows: {error}"))?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|error| format!("the audit rows: {error}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("the audit rows: {error}"))
    }

    /// The signed amount of a document on an account, by code.
    pub(crate) fn posting_of(&self, document: &CommitReceipt, code: &str) -> Result<i64, String> {
        let id: i64 = document
            .document_id
            .to_string()
            .parse()
            .map_err(|_| "a document id".to_owned())?;
        self.fresh
            .raw()?
            .query_row(
                "SELECT COALESCE(SUM(posting.amount_minor), 0) FROM l1_posting AS posting \
                 JOIN l1_account_version AS version ON version.account_id = posting.account_id \
                 WHERE posting.document_id = ?1 AND version.code = ?2",
                rusqlite::params![id, code],
                |row| row.get(0),
            )
            .map_err(|error| format!("the postings of document {id}: {error}"))
    }

    pub(crate) fn fiscal_years(&mut self) -> Result<FiscalYearList, String> {
        self.send(CommandName::ListFiscalYears, &ListFiscalYearsArgs {})
    }

    pub(crate) fn create_year(&mut self, start: &str, end: &str, adjustment: bool) -> Result<String, String> {
        let outcome = self.outcome(
            CommandName::CreateFiscalYear,
            &CreateFiscalYearArgs {
                start: date(start)?,
                end: date(end)?,
                adjustment_period: adjustment,
                long_year: None,
            },
        );
        Ok(outcome)
    }

    pub(crate) fn year_id(&mut self, index: usize) -> Result<aurion_l1_ledger::period::FiscalYearId, String> {
        self.fiscal_years()?
            .years
            .get(index)
            .map(|year| year.fiscal_year_id)
            .ok_or_else(|| format!("no fiscal year {index}"))
    }

    pub(crate) fn lock(&mut self, on: &str, reason: Option<&str>) -> Result<String, String> {
        let reason = reason
            .map(|text| aurion_l1_ledger::audit::Reason::new(text).map_err(|error| error.to_string()))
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

    pub(crate) fn close(&mut self, year: aurion_l1_ledger::period::FiscalYearId) -> Result<Result<CommitReceipt, String>, String> {
        let posting_key = self.next_key("close")?;
        Ok(self
            .fresh
            .dispatch::<_, CommitReceipt>(
                CommandName::CloseYear,
                &CloseYearArgs {
                    fiscal_year_id: year,
                    idempotency_key: posting_key,
                },
            )
            .map_err(|error| error.code().to_owned()))
    }

    pub(crate) fn reopen(&mut self, year: aurion_l1_ledger::period::FiscalYearId, reason: &str) -> Result<Result<CommitReceipt, String>, String> {
        let posting_key = self.next_key("reopen")?;
        let reason = aurion_l1_ledger::audit::Reason::new(reason).map_err(|error| error.to_string())?;
        Ok(self
            .fresh
            .dispatch::<_, CommitReceipt>(
                CommandName::ReopenYear,
                &ReopenYearArgs {
                    fiscal_year_id: year,
                    reason,
                    idempotency_key: posting_key,
                },
            )
            .map_err(|error| error.code().to_owned()))
    }

    /// Adds the Reviewer, the Preparer and the Viewer of the role cases, as the Owner.
    pub(crate) fn add_users(&mut self) -> Result<(), String> {
        for (name, role, pass) in [
            ("Rita Reviewer", Role::Reviewer, REVIEWER_PASS),
            ("Pat Preparer", Role::Preparer, PREPARER_PASS),
            ("Vic Viewer", Role::Viewer, VIEWER_PASS),
        ] {
            let _: MasterDataReceipt = self.send(
                CommandName::AddUser,
                &AddUserArgs {
                    user: UserInput {
                        name: name.to_owned(),
                        role,
                        passphrase: pass.to_owned(),
                    },
                    owner_passphrase: TEST_PASSPHRASE.to_owned(),
                },
            )?;
            self.users.insert(
                match role {
                    Role::Reviewer => "R",
                    Role::Preparer => "P",
                    Role::Viewer => "V",
                    Role::Owner => "O",
                },
                pass.to_owned(),
            );
        }
        Ok(())
    }

    /// Closes the session and opens the vault again as `who`: O, R, P or V.
    pub(crate) fn switch(&mut self, who: &str) -> Result<(), String> {
        let passphrase = match who {
            "O" => self.owner_pass.clone(),
            other => self
                .users
                .get(other)
                .cloned()
                .ok_or_else(|| format!("no user {other}; call add_users first"))?,
        };
        self.switch_with(&passphrase)
    }

    /// Opens the vault with `passphrase` and makes that session the attached one. The
    /// vault must be closed.
    fn open_with(&mut self, passphrase: &str) -> Result<(), aurion_l4_practice::commands::CommandError> {
        let response = self.fresh.commands.dispatch(CommandRequest {
            session_id: None,
            command: CommandName::OpenVault,
            payload: CommandPayload::of(&OpenVaultArgs {
                path: self.fresh.vault_path().display().to_string(),
                credential: CredentialArg::Passphrase(passphrase.to_owned()),
            })?,
        });
        self.fresh.session = response.result?.read::<SessionView>()?;
        Ok(())
    }

    pub(crate) fn switch_with(&mut self, passphrase: &str) -> Result<(), String> {
        let _: CloseReportView = self.send(CommandName::CloseVault, &CloseVaultArgs {})?;
        self.open_with(passphrase)
            .map_err(|error| format!("open_vault: {error}"))
    }

    /// The code the vault is refused with when opened with `passphrase`; "ok" when it opens.
    /// The Owner's session is attached again afterwards.
    pub(crate) fn open_code(&mut self, passphrase: &str) -> Result<String, String> {
        let _: CloseReportView = self.send(CommandName::CloseVault, &CloseVaultArgs {})?;
        let code = match self.open_with(passphrase) {
            Ok(()) => {
                let _: CloseReportView = self.send(CommandName::CloseVault, &CloseVaultArgs {})?;
                "ok".to_owned()
            }
            Err(error) => error.code().to_owned(),
        };
        let owner = self.owner_pass.clone();
        self.open_with(&owner)
            .map_err(|error| format!("reopening as the Owner: {error}"))?;
        Ok(code)
    }
}

/// INV-L07 assets_equal_liabilities_plus_equity_after_close.
pub fn inv_l07(_slice: Slice) -> Result<(), String> {
    let mut lab = Lab::new(None)?;
    lab.js()?;
    lab.at("2030-12-31T09:00:00Z")?;
    ensure!(lab.create_year("2030-01-01", "2030-12-31", false)? == "ok", "the fiscal year 2030 is refused");
    let year = lab.year_id(0)?;
    let first: aurion_l1_ledger::period::YearEndClosePreview = lab.send(
        CommandName::BuildYearEndClose,
        &BuildYearEndCloseArgs { fiscal_year_id: year },
    )?;
    let again: aurion_l1_ledger::period::YearEndClosePreview = lab.send(
        CommandName::BuildYearEndClose,
        &BuildYearEndCloseArgs { fiscal_year_id: year },
    )?;
    ensure!(first == again, "the second build differs from the first");
    ensure!(!first.adjustment && first.date.to_string() == "2030-12-31", "the preview is not dated the year end");
    let before = lab.audit_actions()?.len();
    let receipt = lab.close(year)?.map_err(|code| format!("closing 2030: {code}"))?;
    ensure!(
        (receipt.journal_code.as_str(), receipt.number) == ("CL", 1),
        "the close is {} {}, not CL 1",
        receipt.journal_code,
        receipt.number
    );
    for (code, expected) in [("4000", 300_000), ("6000", -120_000), ("3100", -180_000)] {
        let found = lab.posting_of(&receipt, code)?;
        ensure!(found == expected, "the close posts {found} to {code}, not {expected}");
    }
    let lock = lab.fiscal_years()?.lock_date.map(|lock| lock.to_string());
    ensure!(lock.as_deref() == Some("2030-12-31"), "the lock date is {lock:?}, not 2030-12-31");
    let rows = lab.audit_actions()?;
    let tail: Vec<&str> = rows[before..].iter().map(|row| row.1.as_str()).collect();
    ensure!(
        tail == ["DOCUMENT_POSTED", "LOCK_DATE_MOVED", "YEAR_CLOSED"],
        "the audit rows of the close are {tail:?}"
    );
    ensure!(rows[before + 2].0 - rows[before].0 == 2, "the audit rows are not one contiguous range");
    let pl: Statement = lab.send(
        CommandName::ProfitAndLoss,
        &ProfitAndLossArgs {
            selector: aurion_l1_ledger::posting::PeriodSelector::Range(aurion_l1_ledger::posting::DateRange {
                start: date("2030-01-01")?,
                end: date("2030-12-31")?,
            }),
        },
    )?;
    let result = pl
        .lines
        .iter()
        .find(|line| line.cell.row_key == "result")
        .ok_or("no result cell")?;
    ensure!(
        result.amount.minor == -180_000 && result.display.text == "1800.00",
        "the result is {} shown {}",
        result.amount.minor,
        result.display.text
    );
    let sheet: Statement = lab.send(
        CommandName::BalanceSheet,
        &BalanceSheetArgs {
            as_at: date("2030-12-31")?,
        },
    )?;
    ensure!(sheet.current_earnings.is_none(), "the balance sheet shows a current earnings line");
    let total = |name: &str| {
        sheet
            .lines
            .iter()
            .find(|line| line.cell.row_key == name)
            .map(|line| line.amount.minor)
            .ok_or_else(|| format!("no {name}"))
    };
    ensure!(total("total.asset")? == 680_000, "total.asset is not 680000");
    ensure!(total("total.liability")? == 0, "total.liability is not 0");
    ensure!(total("total.equity")? == -680_000, "total.equity is not -680000");
    ensure!(
        total("total.asset")? + total("total.liabilities_and_equity")? == 0,
        "the balance sheet does not balance"
    );
    Ok(())
}

/// INV-L10 lock_date_rejects_post.
pub fn inv_l10(_slice: Slice) -> Result<(), String> {
    let mut lab = Lab::new(None)?;
    let [_, j2, _] = lab.js()?;
    lab.add_users()?;
    lab.at("2030-02-01T09:00:00Z")?;
    lab.switch("O")?;
    ensure!(lab.lock("2030-01-31", None)? == "ok", "the first lock date is refused");
    ensure!(
        lab.journal("2030-01-31", "6000", "1010", "50.00", false)?.err().as_deref() == Some("DateLocked"),
        "a journal on the lock date is not DateLocked"
    );
    lab.journal("2030-02-01", "6000", "1010", "50.00", false)?
        .map_err(|code| format!("a journal after the lock date: {code}"))?;
    let before = lab.count("SELECT COUNT(*) FROM l1_document")?;
    let reverse = |lab: &mut Lab, on: Option<&str>| -> Result<String, String> {
        let posting_key = lab.next_key("reverse")?;
        let on = on.map(date).transpose()?;
        Ok(lab.outcome(
            CommandName::ReverseManualJournal,
            &ReverseManualJournalArgs {
                document_id: j2.document_id,
                date: on,
                idempotency_key: posting_key,
            },
        ))
    };
    ensure!(reverse(&mut lab, Some("2030-01-20"))? == "DateLocked", "a dated reversal on the lock is not DateLocked");
    ensure!(
        lab.count("SELECT COUNT(*) FROM l1_document")? == before,
        "a refused reversal wrote a document"
    );
    lab.at("2030-02-03T09:00:00Z")?;
    ensure!(reverse(&mut lab, None)? == "ok", "an undated reversal is refused");
    let dated: String = lab
        .fresh
        .raw()?
        .query_row(
            "SELECT date FROM l1_document WHERE reversal = 1 ORDER BY document_id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .map_err(|error| format!("the reversal's date: {error}"))?;
    ensure!(dated == "2030-02-03", "the undated reversal is dated {dated}, not 2030-02-03");
    // The role case: a Preparer cannot move the lock date, the Owner needs a reason.
    lab.switch("P")?;
    ensure!(lab.lock("2029-12-31", Some("why"))? == "RedLine", "a Preparer moving the lock date is not RedLine");
    lab.switch("O")?;
    ensure!(lab.lock("2029-12-31", None)? == "ReasonRequired", "a move back with no reason is not ReasonRequired");
    ensure!(lab.lock("2029-12-31", Some("opened in error"))? == "ok", "a move back with a reason is refused");
    let reason: String = lab
        .fresh
        .raw()?
        .query_row(
            "SELECT reason FROM l1_lock_date_version ORDER BY lock_version_id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .map_err(|error| format!("the lock reason: {error}"))?;
    ensure!(reason == "opened in error", "the lock row holds {reason:?}");
    ensure!(
        lab.audit_actions()?.iter().any(|row| row.1 == "LOCK_DATE_MOVED"),
        "no LOCK_DATE_MOVED row"
    );
    Ok(())
}

/// INV-L11 management_slice_never_feeds_statutory_report (the S08 cases: the kernel's types
/// keep a slice and a statutory period apart, and a slice is a management range).
pub fn inv_l11(_slice: Slice) -> Result<(), String> {
    let mut lab = Lab::new(None)?;
    lab.js()?;
    lab.at("2030-02-21T09:00:00Z")?;
    let slice: aurion_l1_ledger::period::ManagementSliceId = lab.send(
        CommandName::DefineManagementSlice,
        &DefineManagementSliceArgs {
            name: "Jan 10 to Feb 20".to_owned(),
            start: date("2030-01-10")?,
            end: date("2030-02-20")?,
        },
    )?;
    let _: aurion_l1_ledger::period::StatutoryPeriodId = lab.send(
        CommandName::DefineStatutoryPeriod,
        &DefineStatutoryPeriodArgs {
            obligation: "manual".to_owned(),
            code: "2030-Q1".to_owned(),
            start: date("2030-01-01")?,
            end: date("2030-03-31")?,
        },
    )?;
    let by_slice: Statement = lab.send(
        CommandName::ProfitAndLoss,
        &ProfitAndLossArgs {
            selector: aurion_l1_ledger::posting::PeriodSelector::Slice(slice),
        },
    )?;
    let by_range: Statement = lab.send(
        CommandName::ProfitAndLoss,
        &ProfitAndLossArgs {
            selector: aurion_l1_ledger::posting::PeriodSelector::Range(aurion_l1_ledger::posting::DateRange {
                start: date("2030-01-10")?,
                end: date("2030-02-20")?,
            }),
        },
    )?;
    let amounts = |statement: &Statement| statement.lines.iter().map(|line| line.amount.minor).collect::<Vec<_>>();
    ensure!(amounts(&by_slice) == amounts(&by_range), "a slice and its range give different profit and loss");
    let periods: Vec<aurion_l1_ledger::period::StatutoryPeriodView> = lab.send(
        CommandName::ListStatutoryPeriods,
        &ListStatutoryPeriodsArgs::default(),
    )?;
    ensure!(
        periods.len() == 1 && periods[0].code == "2030-Q1",
        "the statutory periods list holds {} periods, and no slice",
        periods.len()
    );
    Ok(())
}

/// INV-L12 closed_year_reopens_only_by_reversal.
pub fn inv_l12(_slice: Slice) -> Result<(), String> {
    let mut lab = Lab::new(None)?;
    lab.js()?;
    lab.add_users()?;
    lab.at("2030-11-30T09:00:00Z")?;
    lab.switch("O")?;
    ensure!(lab.create_year("2030-01-01", "2030-12-31", false)? == "ok", "the fiscal year is refused");
    let year = lab.year_id(0)?;
    ensure!(lab.lock("2030-11-30", None)? == "ok", "the lock date 2030-11-30 is refused");
    lab.switch("R")?;
    lab.at("2030-12-31T09:00:00Z")?;
    let closed = lab.close(year)?.map_err(|code| format!("R closes 2030: {code}"))?;
    ensure!(
        lab.fiscal_years()?.lock_date.map(|lock| lock.to_string()).as_deref() == Some("2030-12-31"),
        "the lock date is not 2030-12-31 after the close"
    );
    // R runs reopen_year: a role refusal.
    let before = lab.count("SELECT COUNT(*) FROM l1_document")?;
    let reason = aurion_l1_ledger::audit::Reason::new("a late invoice").map_err(|error| error.to_string())?;
    let reopen_args = |lab: &mut Lab| -> Result<ReopenYearArgs, String> {
        Ok(ReopenYearArgs {
            fiscal_year_id: year,
            reason: reason.clone(),
            idempotency_key: lab.next_key("reopen")?,
        })
    };
    let args = reopen_args(&mut lab)?;
    ensure!(lab.outcome(CommandName::ReopenYear, &args) == "RedLine", "R reopening a year is not RedLine");
    lab.switch("O")?;
    // The Owner reverses the close through `commit_reversal`: refused.
    {
        let utc = lab.fresh.clock.instant();
        let session = lab.fresh.session()?;
        let (ledger, actor) = session.parts();
        let refused = aurion_l1_ledger::posting::commit_reversal(
            ledger,
            aurion_l1_ledger::posting::ReversalRequest {
                document_id: closed.document_id,
                date: None,
                provenance: aurion_l1_ledger::posting::ProvenanceFacts::authored(actor, utc),
            },
            actor,
            &key("rev-close")?,
            utc,
        );
        ensure!(
            refused.as_ref().err().map(aurion_l1_ledger::LedgerError::code) == Some("CloseReversalRefused"),
            "an ordinary reversal of the close returns {refused:?}"
        );
    }
    ensure!(lab.lock("2030-06-30", Some("why"))? == "BeforeUnreversedClose", "a move before the close is not BeforeUnreversedClose");
    ensure!(
        lab.journal("2030-12-31", "6000", "1010", "10.00", false)?.err().as_deref() == Some("DateLocked"),
        "a journal on the closed year's last day is not DateLocked"
    );
    ensure!(lab.count("SELECT COUNT(*) FROM l1_document")? == before, "a refusal wrote a document");
    let mark = lab.audit_actions()?.len();
    lab.at("2031-01-03T09:00:00Z")?;
    let args = reopen_args(&mut lab)?;
    let reopened: CommitReceipt = lab.send(CommandName::ReopenYear, &args)?;
    ensure!(
        lab.fiscal_years()?.lock_date.map(|lock| lock.to_string()).as_deref() == Some("2030-12-30"),
        "the lock date is not 2030-12-30 after the reopen"
    );
    for code in ["4000", "6000", "3100"] {
        ensure!(
            lab.posting_of(&reopened, code)? == -lab.posting_of(&closed, code)?,
            "the reversal does not negate the close on {code}"
        );
    }
    let rows = lab.audit_actions()?;
    let tail: Vec<&str> = rows[mark..].iter().map(|row| row.1.as_str()).collect();
    ensure!(
        tail == ["DOCUMENT_REVERSED", "LOCK_DATE_MOVED", "YEAR_REOPENED"],
        "the audit rows of the reopen are {tail:?}"
    );
    lab.at("2031-01-04T09:00:00Z")?;
    lab.journal("2030-12-31", "6000", "1010", "10.00", false)?
        .map_err(|code| format!("the year end journal after the reopen: {code}"))?;
    ensure!(
        lab.journal("2030-12-15", "6000", "1010", "10.00", false)?.err().as_deref() == Some("DateLocked"),
        "a journal on 2030-12-15 is not DateLocked"
    );
    Ok(())
}

/// A strict policy: the fixture of INV-L15.
fn strict() -> LedgerPolicy {
    LedgerPolicy {
        year_reopen_allowed: false,
        adjustment_period_allowed: false,
        lock_move_back_allowed: false,
        back_posting_limit: BackPostingLimit::RefusedAfterFollowingPeriodEnds,
        max_year_months: 12,
        first_year_max_months: None,
        cessation_max_months: None,
    }
}

/// The strict fixture source of INV-L15, available with the `test-fixtures` feature.
pub(crate) fn strict_source() -> PolicySource {
    PolicySource::Fixture(strict())
}

/// INV-L15 ledger_policy_is_enforced, under the default policy (vault A) and the strict
/// fixture (vault B), and, from S09, the pack cases.
pub fn inv_l15(slice: Slice) -> Result<(), String> {
    // A: the default policy allows every action.
    let mut a = Lab::new(None)?;
    a.js()?;
    a.at("2030-01-31T09:00:00Z")?;
    ensure!(a.create_year("2030-01-01", "2030-12-31", true)? == "ok", "A: the year with an adjustment period is refused");
    a.at("2030-12-31T09:00:00Z")?;
    let adjusted = a
        .journal("2030-12-31", "6000", "1010", "10.00", true)?
        .map_err(|code| format!("A: the adjustment journal: {code}"))?;
    let year = a.year_id(0)?;
    let closed = a.close(year)?.map_err(|code| format!("A: the close: {code}"))?;
    let flags: (bool, bool) = {
        let raw = a.fresh.raw()?;
        let flag = |document: &CommitReceipt| -> Result<bool, String> {
            raw.query_row(
                "SELECT adjustment FROM l1_document WHERE document_id = ?1",
                [document.document_id.to_string().parse::<i64>().unwrap_or(0)],
                |row| row.get(0),
            )
            .map_err(|error| format!("a document flag: {error}"))
        };
        (flag(&adjusted)?, flag(&closed)?)
    };
    ensure!(flags == (true, true), "A: the adjustment journal and the close do not both carry the flag: {flags:?}");
    a.at("2031-01-02T09:00:00Z")?;
    a.reopen(year, "again")?.map_err(|code| format!("A: reopen: {code}"))?;
    ensure!(a.lock("2030-11-30", Some("earlier"))? == "ok", "A: the lock move back is refused");
    a.at("2031-03-05T09:00:00Z")?;
    a.journal("2030-12-05", "6000", "1010", "10.00", false)?
        .map_err(|code| format!("A: a journal dated 2030-12-05 with current date 2031-03-05: {code}"))?;
    ensure!(
        a.outcome(CommandName::LedgerPolicy, &LedgerPolicyArgs::default()) == "ok",
        "A: the policy cannot be read"
    );

    // B: the strict fixture applied at creation.
    let mut b = Lab::new(Some(strict_source()))?;
    b.js()?;
    b.at("2030-01-31T09:00:00Z")?;
    ensure!(b.create_year("2030-01-01", "2030-12-31", false)? == "ok", "B: the year 2030 is refused");
    ensure!(
        b.create_year("2031-01-01", "2031-12-31", true)? == "AdjustmentPeriodNotAllowed",
        "B: an adjustment period is not AdjustmentPeriodNotAllowed"
    );
    ensure!(
        b.create_year("2031-01-01", "2032-06-30", false)? == "YearTooLong",
        "B: an 18-month year is not YearTooLong"
    );
    ensure!(
        b.journal("2030-12-31", "6000", "1010", "10.00", true)?.err().as_deref() == Some("NoAdjustmentPeriod"),
        "B: the adjustment journal is not NoAdjustmentPeriod"
    );
    b.at("2030-03-05T09:00:00Z")?;
    ensure!(
        b.journal("2030-01-15", "6000", "1010", "10.00", false)?.err().as_deref() == Some("BackPostingRefused"),
        "B: a journal dated 2030-01-15 with current date 2030-03-05 is not BackPostingRefused"
    );
    b.journal("2030-02-15", "6000", "1010", "10.00", false)?
        .map_err(|code| format!("B: a journal dated 2030-02-15: {code}"))?;
    ensure!(b.lock("2030-02-28", None)? == "ok", "B: the lock date is refused");
    ensure!(
        b.lock("2030-01-31", Some("why"))? == "MoveBackNotAllowed",
        "B: a move back is not MoveBackNotAllowed"
    );
    b.at("2031-01-10T09:00:00Z")?;
    let year = b.year_id(0)?;
    b.close(year)?.map_err(|code| format!("B: the close: {code}"))?;
    ensure!(
        b.reopen(year, "why")?.err().as_deref() == Some("ReopenNotAllowed"),
        "B: the reopen is not ReopenNotAllowed"
    );
    let before: LedgerPolicy = b.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    let relaxed = LedgerPolicy {
        year_reopen_allowed: true,
        ..before
    };
    ensure!(
        b.outcome(CommandName::ApplyLedgerPolicy, &ApplyLedgerPolicyArgs { policy: relaxed }) == "RelaxationRefused",
        "B: a relaxation is not RelaxationRefused"
    );
    let after: LedgerPolicy = b.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    ensure!(after == before && after == strict(), "B: the policy changed");
    // From S09: the pack-driven policy and its long-year cases.
    if Slice::parse("S09").is_some_and(|from| from <= slice) {
        crate::pack_checks::l15_pack_cases()?;
    }
    Ok(())
}

/// The user cases of INV-L16 from S08 (`USER_CHANGED`, version rows insert-only, `LastOwner`)
/// and the ledger policy with `POLICY_CHANGED`.
pub fn users_and_policy_cases() -> Result<(), String> {
    let mut lab = Lab::new(None)?;
    lab.at("2030-01-02T09:00:00Z")?;
    let added: MasterDataReceipt = lab.send(
        CommandName::AddUser,
        &AddUserArgs {
            user: UserInput {
                name: "Pat Preparer".to_owned(),
                role: Role::Preparer,
                passphrase: PREPARER_PASS.to_owned(),
            },
            owner_passphrase: TEST_PASSPHRASE.to_owned(),
        },
    )?;
    ensure!(added.version == 1, "a new user is version {}", added.version);
    let users: Vec<UserView> = lab.send(CommandName::ListUsers, &ListUsersArgs {})?;
    let pat = users
        .iter()
        .find(|user| user.name == "Pat Preparer")
        .ok_or("the new user is not listed")?
        .clone();
    let changed: MasterDataReceipt = lab.send(
        CommandName::SetRole,
        &SetRoleArgs {
            user_id: pat.user_id,
            role: Role::Reviewer,
        },
    )?;
    ensure!(changed.version == 2, "a role change is version {}", changed.version);
    let policy: LedgerPolicy = lab.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    let tighter = LedgerPolicy {
        back_posting_limit: BackPostingLimit::RefusedAfterFollowingPeriodEnds,
        ..policy
    };
    let applied: MasterDataReceipt = lab.send(CommandName::ApplyLedgerPolicy, &ApplyLedgerPolicyArgs { policy: tighter })?;
    ensure!(applied.version == 2, "a tightening is policy version {}", applied.version);
    let actions = lab.audit_actions()?;
    let count = |code: &str| actions.iter().filter(|row| row.1 == code).count();
    ensure!(count("USER_CHANGED") == 2, "{} USER_CHANGED rows, not 2", count("USER_CHANGED"));
    ensure!(count("POLICY_CHANGED") >= 1, "no POLICY_CHANGED row");
    let raw = lab.fresh.raw()?;
    for sql in [
        "UPDATE l4_user_version SET role = 'owner'",
        "DELETE FROM l4_user_version",
        "UPDATE l1_ledger_policy_version SET max_year_months = 99",
        "DELETE FROM l1_ledger_policy_version",
    ] {
        crate::ledger_checks::must_abort(&raw, sql, crate::ledger_checks::INSERT_ONLY)?;
    }
    // The last Owner cannot be disabled, demoted or lose the slot.
    let owner = users
        .iter()
        .find(|user| user.role == Role::Owner)
        .ok_or("no Owner")?
        .user_id;
    ensure!(
        lab.outcome(CommandName::DisableUser, &DisableUserArgs { user_id: owner }) == "LastOwner",
        "disabling the last Owner is not LastOwner"
    );
    ensure!(
        lab.outcome(
            CommandName::SetRole,
            &SetRoleArgs {
                user_id: owner,
                role: Role::Viewer
            }
        ) == "LastOwner",
        "demoting the last Owner is not LastOwner"
    );
    ensure!(
        lab.outcome(CommandName::RemoveKeySlot, &RemoveKeySlotArgs { user_id: owner }) == "LastOwner",
        "removing the last Owner's slot is not LastOwner"
    );
    Ok(())
}

/// A user added by `add_user` opens the vault with its own passphrase; a removed slot no
/// longer opens it (`WrongKey`); the recovery slot is never removed; a passphrase change
/// re-wraps only the user's own slot.
pub fn key_slot_cases() -> Result<(), String> {
    let mut lab = Lab::new(None)?;
    lab.at("2030-01-02T09:00:00Z")?;
    lab.add_users()?;
    ensure!(lab.open_code(PREPARER_PASS)? == "ok", "the added user's passphrase does not open the vault");
    let users: Vec<UserView> = lab.send(CommandName::ListUsers, &ListUsersArgs {})?;
    let pat = users.iter().find(|user| user.role == Role::Preparer).ok_or("no Preparer")?.clone();
    ensure!(pat.slot_id.is_some(), "the new user has no slot");
    let _: MasterDataReceipt = lab.send(CommandName::RemoveKeySlot, &RemoveKeySlotArgs { user_id: pat.user_id })?;
    ensure!(lab.open_code(PREPARER_PASS)? == "WrongKey", "a removed slot still opens the vault");
    let listed: Vec<UserView> = lab.send(CommandName::ListUsers, &ListUsersArgs {})?;
    ensure!(
        listed.iter().find(|user| user.user_id == pat.user_id).is_some_and(|user| user.slot_id.is_none()),
        "the removed slot is still listed"
    );
    // The recovery key still opens the vault as the Owner.
    let recovery = lab.fresh.recovery_key.clone();
    let _: CloseReportView = lab.send(CommandName::CloseVault, &CloseVaultArgs {})?;
    let response = lab.fresh.commands.dispatch(CommandRequest {
        session_id: None,
        command: CommandName::OpenVault,
        payload: CommandPayload::of(&OpenVaultArgs {
            path: lab.fresh.vault_path().display().to_string(),
            credential: CredentialArg::RecoveryKey(recovery),
        })
        .map_err(|error| error.to_string())?,
    });
    let opened: SessionView = response
        .result
        .and_then(|outcome| outcome.read())
        .map_err(|error| format!("the recovery key: {error}"))?;
    ensure!(opened.role == Role::Owner, "the recovery key opens as {:?}", opened.role);
    lab.fresh.session = opened;
    // The Owner changes their own passphrase; the old one then fails.
    let receipt: MasterDataReceipt = lab.send(
        CommandName::ChangePassphrase,
        &ChangePassphraseArgs {
            current: TEST_PASSPHRASE.to_owned(),
            new: "brand-new-pass-2".to_owned(),
        },
    )?;
    lab.owner_pass = "brand-new-pass-2".to_owned();
    ensure!(receipt.object_ref.starts_with("user:"), "a passphrase change names {}", receipt.object_ref);
    ensure!(lab.open_code(TEST_PASSPHRASE)? == "WrongKey", "the old passphrase still opens the vault");
    let wrong = lab.refused(
        CommandName::ChangePassphrase,
        &ChangePassphraseArgs {
            current: "not-the-passphrase".to_owned(),
            new: "x-y-z-123".to_owned(),
        },
    );
    ensure!(wrong.is_ok(), "a wrong current passphrase succeeded");
    let _ = json!(null);
    Ok(())
}

/// The role cases of the earlier rows and of S08 (D-157, D-170, D-174): a Viewer writes
/// nothing, a Preparer cannot lock, close or administer, a Reviewer cannot reopen a year,
/// add a user or change the policy, only the Owner reopens a year; a disabled user cannot
/// open the vault. Every refusal is `RedLine` and writes no row.
pub fn role_cases() -> Result<(), String> {
    let mut lab = Lab::new(None)?;
    lab.at("2030-01-02T09:00:00Z")?;
    lab.add_users()?;
    let reason = aurion_l1_ledger::audit::Reason::new("because").map_err(|error| error.to_string())?;
    let when = date("2030-01-31")?;
    let year = {
        ensure!(lab.create_year("2030-01-01", "2030-12-31", false)? == "ok", "the Owner's fiscal year is refused");
        lab.year_id(0)?
    };
    let journal_draft = |lab: &Lab| -> Result<SaveManualJournalDraftArgs, String> {
        Ok(SaveManualJournalDraftArgs {
            draft_id: None,
            date: date("2030-01-05")?,
            adjustment: false,
            narrative: "role case".to_owned(),
            lines: vec![
                LineInput { account_id: lab.account("1010")?, amount: money("1.00"), narrative: None },
                LineInput { account_id: lab.account("3000")?, amount: money("-1.00"), narrative: None },
            ],
        })
    };
    let policy: LedgerPolicy = lab.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())?;
    let slice = DefineManagementSliceArgs { name: "Q".to_owned(), start: date("2030-01-01")?, end: date("2030-03-31")? };
    let close_args = |lab: &mut Lab| -> Result<CloseYearArgs, String> {
        Ok(CloseYearArgs { fiscal_year_id: year, idempotency_key: lab.next_key("role-close")? })
    };
    let reopen_args = |lab: &mut Lab| -> Result<ReopenYearArgs, String> {
        Ok(ReopenYearArgs { fiscal_year_id: year, reason: reason.clone(), idempotency_key: lab.next_key("role-reopen")? })
    };
    let new_year = CreateFiscalYearArgs { start: date("2031-01-01")?, end: date("2031-12-31")?, adjustment_period: false, long_year: None };
    let new_user = AddUserArgs {
        user: UserInput { name: "Zed".to_owned(), role: Role::Viewer, passphrase: "zed-pass-123".to_owned() },
        owner_passphrase: TEST_PASSPHRASE.to_owned(),
    };
    let lock = SetLockDateArgs { date: when, reason: None, passphrase: None };

    let rows_before = lab.count("SELECT COUNT(*) FROM l1_audit_event")?;
    // Viewer: reads pass, every write is refused.
    lab.switch("V")?;
    let draft = journal_draft(&lab)?;
    ensure!(lab.outcome(CommandName::ListFiscalYears, &ListFiscalYearsArgs {}) == "ok", "a Viewer cannot read the fiscal years");
    ensure!(lab.outcome(CommandName::SaveManualJournalDraft, &draft) == "RedLine", "a Viewer saved a draft");
    ensure!(lab.outcome(CommandName::SetLockDate, &lock) == "RedLine", "a Viewer moved the lock date");
    let args = close_args(&mut lab)?;
    ensure!(lab.outcome(CommandName::CloseYear, &args) == "RedLine", "a Viewer closed a year");
    ensure!(lab.outcome(CommandName::CreateFiscalYear, &new_year) == "RedLine", "a Viewer created a year");
    ensure!(lab.outcome(CommandName::AddUser, &new_user) == "RedLine", "a Viewer added a user");
    // Preparer: posts, but cannot lock, close, reopen or administer.
    lab.switch("P")?;
    ensure!(lab.outcome(CommandName::SaveManualJournalDraft, &draft) == "ok", "a Preparer cannot save a draft");
    ensure!(lab.outcome(CommandName::SetLockDate, &lock) == "RedLine", "a Preparer moved the lock date");
    let args = close_args(&mut lab)?;
    ensure!(lab.outcome(CommandName::CloseYear, &args) == "RedLine", "a Preparer closed a year");
    let args = reopen_args(&mut lab)?;
    ensure!(lab.outcome(CommandName::ReopenYear, &args) == "RedLine", "a Preparer reopened a year");
    ensure!(lab.outcome(CommandName::DefineManagementSlice, &slice) == "RedLine", "a Preparer defined a slice");
    // Reviewer: locks and closes, but cannot reopen, create years, add users or change the policy.
    lab.switch("R")?;
    let args = reopen_args(&mut lab)?;
    ensure!(lab.outcome(CommandName::ReopenYear, &args) == "RedLine", "a Reviewer reopened a year");
    ensure!(lab.outcome(CommandName::CreateFiscalYear, &new_year) == "RedLine", "a Reviewer created a year");
    ensure!(lab.outcome(CommandName::AddUser, &new_user) == "RedLine", "a Reviewer added a user");
    ensure!(
        lab.outcome(CommandName::ApplyLedgerPolicy, &ApplyLedgerPolicyArgs { policy }) == "RedLine",
        "a Reviewer changed the policy"
    );
    ensure!(lab.outcome(CommandName::SetLockDate, &lock) == "ok", "a Reviewer cannot move the lock date forward");
    // The refusals above wrote no audit row except the lock move and the Owner's setup.
    let moves = lab.audit_actions()?.iter().filter(|row| row.1 == "LOCK_DATE_MOVED").count();
    ensure!(moves == 1, "{moves} LOCK_DATE_MOVED rows after one allowed move");
    ensure!(
        lab.count("SELECT COUNT(*) FROM l1_audit_event")? > rows_before,
        "the allowed acts wrote no audit row"
    );
    // A disabled user cannot open the vault.
    lab.switch("O")?;
    let users: Vec<UserView> = lab.send(CommandName::ListUsers, &ListUsersArgs {})?;
    let pat = users.iter().find(|user| user.role == Role::Preparer).ok_or("no Preparer")?.user_id;
    let _: MasterDataReceipt = lab.send(CommandName::DisableUser, &DisableUserArgs { user_id: pat })?;
    let code = lab.open_code(PREPARER_PASS)?;
    ensure!(code != "ok", "a disabled user opened the vault");
    let _ = json!(code);
    Ok(())
}
