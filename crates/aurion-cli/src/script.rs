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
pub const SCRIPTS: &[&str] = &[
    "s01-golden-tb",
    "s02-drill",
    "s03-vault-roundtrip",
    "s03-crash",
    "s04-sales",
    "s05-bills",
    "s06-settle",
    "s07-bank",
    "s08-toy-year",
    "s08-strict-policy",
    "s09-tampered-pack",
    "s09-configuration",
    "s10-uk-rounding-examples",
    "s10-uk-credit-notes",
    "s11-tax-release",
    "s11-uk-return-standard",
    "s11-uk-return-cash",
    "s11-late-document",
    "s11-prepare-return",
    "s12-opening-tb-import",
    "s12-batch-coding-200",
    "s13-two-vault-isolation",
    "s13-attachment-verify",
    "s13-missing-blob",
    "s14-toy-month-close",
    "s14-trail-verify",
    "conformance-uk",
    "s15-ae-dated-rules",
    "s16-ae-treatments", "s16-ae-recompute", "s17-ae-vat201", "s17-ae-late-document", "s17-other-vaults-unmoved", "s18-de-dated-rules", "s18-de-fiscal-year", "s19-de-treatments", "s19-de-recompute", "s21-fr-dated-rules", "s21-fr-ledger-policy", "s22-fr-treatments", "s22-fr-recompute", "s24-eu-dated-rules", "s24-eu-pack-refusals", "s24-eu-vat-prefix", "s25-eu-facts", "s25-eu-recompute", "s26-eu-recap", "s26-other-vaults-unmoved", "conformance-eu", "s27-us-dated-rules", "s30-in-dated-rules", "s30-in-hsn-rule", "s31-in-treatments", "s31-in-numbering", "s31-in-recompute", "s32-in-gstr3b", "s32-in-finalised", "s32-other-vaults-unmoved", "conformance-in", "s33-bd-dated-rules", "s33-bd-calendar", "s33-bd-creation-guard", "s34-bd-treatments", "s34-bd-recompute", "s28-us-treatments", "s28-us-recompute", "s29-us-01114", "s29-us-late-document", "s29-other-vaults-unmoved", "conformance-us", "conformance-us-sales-tx", "s20-de-ustva", "s20-de-finalised-refused", "s20-other-vaults-unmoved", "conformance-de", "conformance-ae", "s23-fr-ca3", "s23-fr-finalised", "s23-other-vaults-unmoved", "conformance-fr",
    "s36-queue-colours",
    "s37-blue-guardrail",
    "s37-narrative-key",
    "s37-batch-approve-reverse",
    "s37-match-proposal",
    "s37-index-rebuild",
    "s38-air-gap",
    "s38-redaction",
    "s39-closed-set",
    "s39-switch-off",
    "s39-loopback",
    "s39-model-absent-close",
    "s39-model-killed-close",
    "s40-activity",
    "s40-ratios-all-cartridges",
    "s40-ratio-refusals",
    "s41-chart-equals-statements",
    "uk-01",
    "uk-02",
    "uk-03",
    "uk-04",
    "uk-05",
    "uk-01b",
    "uk-handoff",
    "practice-acceptance",
    "practice-registers",
    "independent-numbers",
    "accountant-checklist",
];

/// Runs the script `name`: `None` when there is no such script, else one
/// line per difference from its golden file (none when it matches).
pub fn run(name: &str) -> Option<Vec<String>> {
    match name {
        "s01-golden-tb" => Some(compare(GOLDEN_S01, s01_golden_tb)),
        "s02-drill" => Some(compare(GOLDEN_S02, s02_drill)),
        "s03-vault-roundtrip" => Some(compare(GOLDEN_S03_ROUNDTRIP, s03_vault_roundtrip)),
        "s03-crash" => Some(compare(GOLDEN_S03_CRASH, s03_crash)),
        "s04-sales" => Some(compare(GOLDEN_S04, s04::s04_sales)),
        "s05-bills" => Some(compare(GOLDEN_S05, s05::s05_bills)),
        "s06-settle" => Some(compare(GOLDEN_S06, s06::s06_settle)),
        "s07-bank" => Some(compare(GOLDEN_S07, s07::s07_bank)),
        "s08-toy-year" => Some(compare(GOLDEN_S08_TOY, s08::s08_toy_year)),
        "s08-strict-policy" => Some(compare(GOLDEN_S08_STRICT, s08::s08_strict_policy)),
        "s09-tampered-pack" => Some(compare(GOLDEN_S09_TAMPERED, s09::s09_tampered_pack)),
        "s09-configuration" => Some(compare(GOLDEN_S09_CONFIGURATION, s09::s09_configuration)),
        "s10-uk-rounding-examples" => Some(compare(GOLDEN_S10_ROUNDING, s10::s10_uk_rounding_examples)),
        "s10-uk-credit-notes" => Some(compare(GOLDEN_S10_CREDIT_NOTES, s10::s10_uk_credit_notes)),
        "s11-tax-release" => Some(compare(GOLDEN_S11_RELEASE, s11::tax_release)),
        "s11-uk-return-standard" => Some(compare(GOLDEN_S11_STANDARD, s11::return_standard)),
        "s11-uk-return-cash" => Some(compare(GOLDEN_S11_CASH, s11::return_cash)),
        "s11-late-document" => Some(compare(GOLDEN_S11_LATE, s11::late_document)),
        "s11-prepare-return" => Some(compare(GOLDEN_S11_PREPARE, s11::prepare_return)),
        "s12-opening-tb-import" => Some(compare(GOLDEN_S12_OPENING, s12::s12_opening_tb_import)),
        "s12-batch-coding-200" => Some(compare(GOLDEN_S12_BATCH, s12::s12_batch_coding_200)),
        "s13-two-vault-isolation" => Some(compare(GOLDEN_S13_ISOLATION, s13::s13_two_vault_isolation)),
        "s13-attachment-verify" => Some(compare(GOLDEN_S13_VERIFY, s13::s13_attachment_verify)),
        "s13-missing-blob" => Some(compare(GOLDEN_S13_MISSING, s13::s13_missing_blob)),
        "s14-toy-month-close" => Some(compare(GOLDEN_S14_TOY, s14::toy_month_close)),
        "s14-trail-verify" => Some(compare(GOLDEN_S14_TRAIL, s14::trail_verify)),
        "conformance-uk" => Some(compare(GOLDEN_CONFORMANCE_UK, s14::conformance_uk)),
        cartridge if s15::NAMES.contains(&cartridge) => s15::run(cartridge),
        "s36-queue-colours" => Some(compare(GOLDEN_S36_QUEUE, s36::queue_colours)),
        "s37-blue-guardrail" => Some(compare(GOLDEN_S37_BLUE, s37::blue_guardrail)),
        "s37-narrative-key" => Some(compare(GOLDEN_S37_KEY, s37::narrative_key)),
        "s37-batch-approve-reverse" => Some(compare(GOLDEN_S37_BATCH, s37::batch_approve_reverse)),
        "s37-match-proposal" => Some(compare(GOLDEN_S37_MATCH, s37::match_proposal)),
        "s37-index-rebuild" => Some(compare(GOLDEN_S37_INDEX, s37::index_rebuild)),
        "s38-air-gap" => Some(compare(GOLDEN_S38_AIR_GAP, s38::air_gap)),
        "s38-redaction" => Some(compare(GOLDEN_S38_REDACTION, s38::redaction)),
        "s39-closed-set" => Some(compare(GOLDEN_S39_CLOSED, s39::closed_set)),
        "s39-switch-off" => Some(compare(GOLDEN_S39_SWITCH, s39::switch_off)),
        "s39-loopback" => Some(compare(GOLDEN_S39_LOOPBACK, s39::loopback)),
        "s39-model-absent-close" => Some(compare(GOLDEN_S39_ABSENT, s39::model_absent_close)),
        "s39-model-killed-close" => Some(compare(GOLDEN_S39_KILLED, s39::model_killed_close)),
        "s40-activity" => Some(compare(GOLDEN_S40_ACTIVITY, s40::activity)),
        "s40-ratios-all-cartridges" => Some(compare(GOLDEN_S40_RATIOS, s40::ratios_all_cartridges)),
        "s40-ratio-refusals" => Some(compare(GOLDEN_S40_REFUSALS, s40::ratio_refusals)),
        "s41-chart-equals-statements" => Some(compare(GOLDEN_S41, s41::chart_equals_statements)),
        "uk-01" => Some(compare(GOLDEN_UK_01, s11::uk_01)),
        "uk-02" => Some(compare(GOLDEN_UK_02, s11::uk_02)),
        "uk-03" => Some(compare(GOLDEN_UK_03, s11::uk_03)),
        "uk-04" => Some(compare(GOLDEN_UK_04, s11::uk_04)),
        "uk-05" => Some(compare(GOLDEN_UK_05, s11::uk_05)),
        "uk-01b" => Some(compare(GOLDEN_UK_01B, s11::uk_01b)),
        "uk-handoff" => Some(compare(GOLDEN_UK_HANDOFF, s11::uk_handoff)),
        "practice-acceptance" => Some(compare(GOLDEN_PRACTICE_ACCEPTANCE, s11::practice_acceptance)),
        "practice-registers" => Some(compare(GOLDEN_PRACTICE_REGISTERS, s11::practice_registers)),
        "independent-numbers" => Some(compare(GOLDEN_INDEPENDENT_NUMBERS, s11::independent_numbers)),
        "accountant-checklist" => Some(compare(GOLDEN_ACCOUNTANT_CHECKLIST, s11::accountant_checklist)),
        _ => None,
    }
}

/// The golden file of `s01-golden-tb`, written by hand from the figures of the scenario (never from
/// the program's output).
const GOLDEN_S01: &str = include_str!("../golden/s01-golden-tb.json");

/// The golden file of `s02-drill`, worked by hand from the S01 golden data under the statement
/// layout of 08 S02 (never from the program's output).
const GOLDEN_S02: &str = include_str!("../golden/s02-drill.json");

/// The golden file of `s03-vault-roundtrip`, worked by hand from the S01 golden data and the
/// sequence of D-180 (never from the program's output).
const GOLDEN_S03_ROUNDTRIP: &str = include_str!("../golden/s03-vault-roundtrip.json");

/// The golden file of `s03-crash`, worked by hand (never from the program's output).
const GOLDEN_S03_CRASH: &str = include_str!("../golden/s03-crash.json");

/// The golden file of `s04-sales`, worked by hand from the tax rules of D-56 and the posting rules
/// of the sales invoice (never from the program's output).
const GOLDEN_S04: &str = include_str!("../golden/s04-sales.json");

mod s04;
mod s05;
mod s06;
mod s07;
mod s08;
mod s09;
mod s10;
mod s11;
mod s12;
mod s13;
mod s14;
mod s15;
mod s36;
mod s37;
mod s38;
mod s39;
mod s40;
mod s41;

/// The golden files of the S12 scripts, worked by hand from the opening file and the pattern of the
/// 200 bank lines (never from the program's output).
const GOLDEN_S12_OPENING: &str = include_str!("../golden/s12-opening-tb-import.json");
const GOLDEN_S12_BATCH: &str = include_str!("../golden/s12-batch-coding-200.json");

/// The golden files of the S13 scripts, worked by hand from the figures of the scenarios (never
/// from the program's output).
const GOLDEN_S13_ISOLATION: &str = include_str!("../golden/s13-two-vault-isolation.json");
const GOLDEN_S13_VERIFY: &str = include_str!("../golden/s13-attachment-verify.json");
const GOLDEN_S13_MISSING: &str = include_str!("../golden/s13-missing-blob.json");
const GOLDEN_S14_TOY: &str = include_str!("../golden/s14-toy-month-close.json");
const GOLDEN_S36_QUEUE: &str = include_str!("../golden/s36-queue-colours.json");
const GOLDEN_S37_BLUE: &str = include_str!("../golden/s37-blue-guardrail.json");
const GOLDEN_S37_KEY: &str = include_str!("../golden/s37-narrative-key.json");
const GOLDEN_S37_BATCH: &str = include_str!("../golden/s37-batch-approve-reverse.json");
const GOLDEN_S37_MATCH: &str = include_str!("../golden/s37-match-proposal.json");
const GOLDEN_S37_INDEX: &str = include_str!("../golden/s37-index-rebuild.json");
const GOLDEN_S38_AIR_GAP: &str = include_str!("../golden/s38-air-gap.json");
const GOLDEN_S38_REDACTION: &str = include_str!("../golden/s38-redaction.json");
const GOLDEN_S39_CLOSED: &str = include_str!("../golden/s39-closed-set.json");
const GOLDEN_S39_SWITCH: &str = include_str!("../golden/s39-switch-off.json");
const GOLDEN_S39_LOOPBACK: &str = include_str!("../golden/s39-loopback.json");
const GOLDEN_S39_ABSENT: &str = include_str!("../golden/s39-model-absent-close.json");
const GOLDEN_S39_KILLED: &str = include_str!("../golden/s39-model-killed-close.json");
const GOLDEN_S40_ACTIVITY: &str = include_str!("../golden/s40-activity.json");
const GOLDEN_S40_RATIOS: &str = include_str!("../golden/s40-ratios-all-cartridges.json");
const GOLDEN_S40_REFUSALS: &str = include_str!("../golden/s40-ratio-refusals.json");
const GOLDEN_S41: &str = include_str!("../golden/s41-chart-equals-statements.json");
const GOLDEN_UK_01: &str = include_str!("../golden/uk-01.json");
const GOLDEN_UK_02: &str = include_str!("../golden/uk-02.json");
const GOLDEN_UK_03: &str = include_str!("../golden/uk-03.json");
const GOLDEN_UK_04: &str = include_str!("../golden/uk-04.json");
const GOLDEN_UK_05: &str = include_str!("../golden/uk-05.json");
const GOLDEN_UK_01B: &str = include_str!("../golden/uk-01b.json");
const GOLDEN_UK_HANDOFF: &str = include_str!("../golden/uk-handoff.json");
const GOLDEN_PRACTICE_ACCEPTANCE: &str = include_str!("../golden/practice-acceptance.json");
const GOLDEN_PRACTICE_REGISTERS: &str = include_str!("../golden/practice-registers.json");
const GOLDEN_INDEPENDENT_NUMBERS: &str = include_str!("../golden/independent-numbers.json");
const GOLDEN_ACCOUNTANT_CHECKLIST: &str = include_str!("../golden/accountant-checklist.json");
const GOLDEN_S14_TRAIL: &str = include_str!("../golden/s14-trail-verify.json");
const GOLDEN_CONFORMANCE_UK: &str = include_str!("../golden/conformance-uk.json");

/// The golden files of the S11 scripts, worked by hand (never from the program's output).
const GOLDEN_S11_RELEASE: &str = include_str!("../golden/s11-tax-release.json");
const GOLDEN_S11_STANDARD: &str = include_str!("../golden/s11-uk-return-standard.json");
const GOLDEN_S11_CASH: &str = include_str!("../golden/s11-uk-return-cash.json");
const GOLDEN_S11_LATE: &str = include_str!("../golden/s11-late-document.json");
const GOLDEN_S11_PREPARE: &str = include_str!("../golden/s11-prepare-return.json");

/// The golden file of `s06-settle`, worked by hand from the allocation rules of D-58 and the aged
/// buckets of D-179 (never from the program's output).
const GOLDEN_S06: &str = include_str!("../golden/s06-settle.json");

/// The golden file of `s07-bank`, worked by hand from the bank document rules of D-178, the
/// statement-line rules of D-155 and the reconciliation equation of D-59 (never from the program's
/// output).
const GOLDEN_S07: &str = include_str!("../golden/s07-bank.json");

/// The golden file of `s08-toy-year`, worked by hand from the toy year of S01, the year-end close
/// of D-171 and the reopening by reversal of D-172 (never from the program's output).
const GOLDEN_S08_TOY: &str = include_str!("../golden/s08-toy-year.json");

/// The golden file of `s08-strict-policy`, worked by hand from the strict policy of INV-L15 and the
/// tightening-only rule of D-187 (never from the program's output).
const GOLDEN_S08_STRICT: &str = include_str!("../golden/s08-strict-policy.json");

/// The golden file of `s09-tampered-pack`, worked by hand from the refusal codes of INV-C02 (never
/// from the program's output).
const GOLDEN_S09_TAMPERED: &str = include_str!("../golden/s09-tampered-pack.json");

/// The golden file of `s09-configuration`, worked by hand from the three cases of the S09 gate
/// (never from the program's output).
const GOLDEN_S09_CONFIGURATION: &str = include_str!("../golden/s09-configuration.json");

/// The golden file of `s10-uk-rounding-examples`, worked by hand from the UK golden tests of
/// 06_CARTRIDGE_CONTRACT.md and the rounding rules of D-56 (never from the program's output).
const GOLDEN_S10_ROUNDING: &str = include_str!("../golden/s10-uk-rounding-examples.json");

/// The golden file of `s10-uk-credit-notes`, worked by hand: an invoice of 100.00 standard rated
/// and a credit note of 40.00 against it (never from the program's output).
const GOLDEN_S10_CREDIT_NOTES: &str = include_str!("../golden/s10-uk-credit-notes.json");

/// The golden file of `s05-bills`, worked by hand from the tax rules of D-56 and D-156 and the
/// posting rules of the supplier bill (never from the program's output).
const GOLDEN_S05: &str = include_str!("../golden/s05-bills.json");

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
    let PeriodSelector::Range(covered) = balance.selector else {
        return Err("a statement of the scripts covers a range".to_owned());
    };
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
        let PeriodSelector::Range(covered) = statement.selector else {
        return Err("a statement of the scripts covers a range".to_owned());
    };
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

// ---- S03: the vault scripts --------------------------------------------------

/// What the vault scripts read of a vault: a call through `dispatch` at an
/// instant, in a session or none, with the kernel's refusal kept as a code.
impl S01 {
    fn call<R: DeserializeOwned>(
        &mut self,
        at: &str,
        session: Option<&str>,
        command: CommandName,
        payload: Value,
    ) -> Result<R, aurion_l4_practice::commands::CommandError> {
        self.fresh
            .clock
            .set(utc(at).map_err(aurion_l4_practice::commands::CommandError::Other)?);
        let response = self
            .fresh
            .commands
            .dispatch(aurion_l4_practice::commands::CommandRequest {
                session_id: session.map(str::to_owned),
                command,
                payload: aurion_l4_practice::commands::CommandPayload(payload),
            });
        response.result?.read()
    }

    /// The code a call must end in.
    fn refused<R: DeserializeOwned + std::fmt::Debug>(
        &mut self,
        at: &str,
        session: Option<&str>,
        command: CommandName,
        payload: Value,
    ) -> Result<String, String> {
        match self.call::<R>(at, session, command, payload) {
            Ok(value) => Err(format!("{command} succeeded with {value:?}")),
            Err(error) => Ok(error.code().to_owned()),
        }
    }

    /// The trial balance over every date, as `[code, minor]` pairs and the total.
    fn whole_trial_balance(&mut self, at: &str, session: &str) -> Result<Value, String> {
        let selector = PeriodSelector::Range(DateRange {
            start: date("0001-01-01")?,
            end: date("9999-12-31")?,
        });
        let balance: TrialBalance = self
            .dispatch_in(
                at,
                session,
                CommandName::TrialBalance,
                &TrialBalanceArgs { selector },
            )
            .map_err(|error| format!("the trial balance: {error}"))?;
        let rows: Vec<Value> = balance
            .rows
            .iter()
            .map(|row| json!([self.code_of(row.account_id), row.balance.minor.to_string()]))
            .collect();
        Ok(json!({"rows": rows, "total": balance.total.minor.to_string()}))
    }

    fn dispatch_in<A: Serialize, R: DeserializeOwned>(
        &mut self,
        at: &str,
        session: &str,
        command: CommandName,
        arguments: &A,
    ) -> Result<R, aurion_l4_practice::commands::CommandError> {
        let payload = serde_json::to_value(arguments)
            .map_err(|_| aurion_l4_practice::commands::CommandError::ShapeInvalid)?;
        self.call(at, Some(session), command, payload)
    }

    fn rows_of(&self, session: &str) -> Result<Vec<audit::AuditEvent>, String> {
        let session = self
            .fresh
            .commands
            .session(session)
            .ok_or("the session is not live")?;
        audit::list_events(session.connection(), &AuditFilter::default())
            .map_err(|error| format!("the audit rows: {error}"))
    }

    fn tail_of(&self, session: &str) -> Result<String, String> {
        let session = self
            .fresh
            .commands
            .session(session)
            .ok_or("the session is not live")?;
        let chain = audit::verify_chain(session.connection(), &AuditRange::ALL)
            .map_err(|error| format!("the audit chain: {error}"))?;
        if !chain.ok {
            return Err(format!(
                "the audit chain is broken at {:?}",
                chain.first_bad_seq
            ));
        }
        Ok(chain.tail_hash)
    }

    fn open_vault(
        &mut self,
        at: &str,
        path: &std::path::Path,
    ) -> Result<aurion_l4_practice::permissions::SessionView, String> {
        self.call(
            at,
            None,
            CommandName::OpenVault,
            json!({"path": path.display().to_string(),
                   "credential": {"kind": "passphrase", "text": crate::compose::TEST_PASSPHRASE}}),
        )
        .map_err(|error| format!("opening {}: {error}", path.display()))
    }

    fn close_vault(&mut self, at: &str, session: &str) -> Result<(), String> {
        let _: Value = self
            .call(at, Some(session), CommandName::CloseVault, json!({}))
            .map_err(|error| format!("closing: {error}"))?;
        Ok(())
    }

    fn restore(
        &mut self,
        at: &str,
        file: &std::path::Path,
        destination: &std::path::Path,
    ) -> Result<
        aurion_l4_practice::commands::vault::RestoreResult,
        aurion_l4_practice::commands::CommandError,
    > {
        self.call(
            at,
            None,
            CommandName::RestoreVault,
            json!({"backup": file.display().to_string(), "destination": destination.display().to_string(),
                   "credential": {"kind": "passphrase", "text": crate::compose::TEST_PASSPHRASE}}),
        )
    }
}

fn directory_names(dir: &std::path::Path) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|error| format!("{}: {error}", dir.display()))?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

fn action_names(rows: &[audit::AuditEvent]) -> Vec<String> {
    rows.iter()
        .map(|row| row.action.as_str().to_owned())
        .collect()
}

/// The scenario of `s03-vault-roundtrip`: the S01 golden data in a vault, a
/// backup, a flipped byte refused, a restore through a staging directory to
/// an equal trial balance, the refusals of accept, the accept that keeps the
/// old vault, a fault between the two renames, and a fresh restore.
fn s03_vault_roundtrip(actual: &mut Map<String, Value>) -> Result<(), String> {
    use aurion_l4_practice::commands::vault::{
        BackupReceiptView, NewVaultSession, ReplaceReceiptView,
    };
    use aurion_l4_practice::permissions::Role;

    actual.insert("script".to_owned(), json!("s03-vault-roundtrip"));
    let mut run = S01 {
        fresh: FreshLedger::new(utc("2030-01-01T09:00:00Z")?)?,
        accounts: BTreeMap::new(),
        receipts: BTreeMap::new(),
    };
    run.load_golden_data()?;
    let root = run.fresh.directory().to_path_buf();
    let test = run.fresh.vault_path();
    let me = run.fresh.session.session_id.clone();
    let owner = run.fresh.session.clone();
    actual.insert(
        "created".to_owned(),
        json!({
            "user_id": owner.user_id.to_string(),
            "owner": owner.role == Role::Owner,
            "audit_rows": run.rows_of(&me)?.len(),
            "documents": run.documents("2030-01-26T09:00:00Z")?.len(),
        }),
    );
    let before = run.whole_trial_balance("2030-01-26T09:00:00Z", &me)?;
    actual.insert("trial_balance_before".to_owned(), before.clone());

    // The backup, then the vault is closed.
    let b1: BackupReceiptView = run
        .call(
            "2030-02-01T09:00:00Z",
            Some(&me),
            CommandName::BackupVault,
            json!({"target": root.display().to_string()}),
        )
        .map_err(|error| format!("backup: {error}"))?;
    let verified = aurion_l0_platform::backup::verify_backup(&aurion_l0_platform::FilePath(
        std::path::PathBuf::from(&b1.path),
    ))
    .map_err(|error| format!("verifying B1: {error}"))?;
    let rows = run.rows_of(&me)?;
    actual.insert(
        "backup".to_owned(),
        json!({
            "file": std::path::Path::new(&b1.path).file_name().map(|n| n.to_string_lossy().into_owned()),
            "utc_stamp": b1.utc_stamp,
            "verified": verified.ok,
            "members": verified.members.iter().map(|m| m.member.clone()).collect::<Vec<_>>(),
            "audit_rows_after": rows.len(),
            "last_action": rows.last().map(|row| row.action.as_str().to_owned()),
        }),
    );
    run.close_vault("2030-02-01T09:00:10Z", &me)?;

    // A copy with one flipped byte is refused; nothing is unpacked.
    let mut bytes = std::fs::read(&b1.path).map_err(|error| format!("reading B1: {error}"))?;
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    let flipped = root.join("Flipped.aurbak");
    std::fs::write(&flipped, bytes)
        .map_err(|error| format!("writing the flipped copy: {error}"))?;
    let names_before = directory_names(&root)?;
    let refusal = run.refused::<Value>(
        "2030-02-01T09:01:00Z",
        None,
        CommandName::RestoreVault,
        json!({"backup": flipped.display().to_string(), "destination": test.display().to_string(),
               "credential": {"kind": "passphrase", "text": crate::compose::TEST_PASSPHRASE}}),
    )?;
    actual.insert(
        "flipped_byte".to_owned(),
        json!({"code": refusal, "directory_unchanged": directory_names(&root)? == names_before}),
    );

    // The intact copy restores through a staging directory to an equal trial balance.
    let b1_path = std::path::PathBuf::from(&b1.path);
    let restored = run
        .restore("2030-02-02T09:00:00Z", &b1_path, &test)
        .map_err(|error| format!("restore: {error}"))?;
    let copy = restored.session.session_id.clone();
    let copy_balance = run.whole_trial_balance("2030-02-02T09:00:00Z", &copy)?;
    actual.insert(
        "restore".to_owned(),
        json!({
            "staging": std::path::Path::new(&restored.staging_path).file_name().map(|n| n.to_string_lossy().into_owned()),
            "verified": restored.verification.ok,
            "passed": restored.checks.iter().filter(|c| c.outcome == "passed").map(|c| c.name.clone()).collect::<Vec<_>>(),
            "skipped": restored.checks.iter().filter(|c| c.outcome == "skipped").map(|c| c.name.clone()).collect::<Vec<_>>(),
            "trial_balance": copy_balance,
            "equal_to_before": copy_balance == before,
            "audit_rows": run.rows_of(&copy)?.len(),
            "owner": restored.session.role == Role::Owner,
        }),
    );

    // Accept is refused without an Owner session on the restored copy.
    let other: NewVaultSession = run
        .call(
            "2030-02-02T09:00:30Z",
            None,
            CommandName::CreateVault,
            json!({"path": root.join("Other.aurion").display().to_string(), "name": "Other", "base_currency": "GBP",
                   "owner_name": "Other Owner", "setup_answers": {"multi_country": false, "multi_currency": false},
                   "passphrase": crate::compose::TEST_PASSPHRASE}),
        )
        .map_err(|error| format!("creating Other.aurion: {error}"))?;
    let no_session = run.refused::<Value>(
        "2030-02-02T09:01:00Z",
        None,
        CommandName::AcceptRestore,
        json!({}),
    )?;
    let not_a_copy = run.refused::<Value>(
        "2030-02-02T09:01:10Z",
        Some(&other.session.session_id),
        CommandName::AcceptRestore,
        json!({}),
    )?;
    run.close_vault("2030-02-02T09:01:20Z", &other.session.session_id)?;

    // Accept keeps the old vault under its replaced name.
    let accepted: ReplaceReceiptView = run
        .call(
            "2030-02-03T09:00:00Z",
            Some(&copy),
            CommandName::AcceptRestore,
            json!({"live_passphrase": crate::compose::TEST_PASSPHRASE}),
        )
        .map_err(|error| format!("accept: {error}"))?;
    let after_accept = run.refused::<Value>(
        "2030-02-03T09:00:05Z",
        Some(&copy),
        CommandName::TrialBalance,
        json!({}),
    )?;
    let reopened = run.open_vault("2030-02-03T09:01:00Z", &test)?;
    let reopened_balance = run.whole_trial_balance("2030-02-03T09:01:00Z", &reopened.session_id)?;
    let reopened_rows = run.rows_of(&reopened.session_id)?;
    actual.insert(
        "accept".to_owned(),
        json!({
            "replaced": accepted.replaced_path.as_deref().map(std::path::Path::new)
                .and_then(std::path::Path::file_name).map(|n| n.to_string_lossy().into_owned()),
            "old_vault_kept": root.join("Test.aurion.replaced-20300203T090000Z").join("ledger.db").is_file(),
            "session_after_accept": after_accept,
            "trial_balance_equal": reopened_balance == before,
            "audit_rows": reopened_rows.len(),
            "last_actions": action_names(&reopened_rows[reopened_rows.len() - 2..]),
        }),
    );
    run.close_vault("2030-02-03T09:02:00Z", &reopened.session_id)?;

    // A fault between the two renames leaves both directories whole.
    let again = run
        .restore("2030-02-04T09:00:00Z", &b1_path, &test)
        .map_err(|error| format!("restore before the fault: {error}"))?;
    aurion_l0_platform::backup::arm_restore_swap_fault();
    let fault = run
        .call::<Value>(
            "2030-02-05T09:00:00Z",
            Some(&again.session.session_id),
            CommandName::AcceptRestore,
            json!({"live_passphrase": crate::compose::TEST_PASSPHRASE}),
        )
        .err()
        .ok_or("the faulted accept succeeded")?;
    let staging_path = std::path::PathBuf::from(&again.staging_path);
    let staged = run.open_vault("2030-02-05T09:01:00Z", &staging_path)?;
    let staged_balance = run.whole_trial_balance("2030-02-05T09:01:00Z", &staged.session_id)?;
    run.close_vault("2030-02-05T09:02:00Z", &staged.session_id)?;
    let named = fault.to_string();
    let names_every_path = [
        staging_path.display().to_string(),
        test.display().to_string(),
        root.join("Test.aurion.replaced-20300205T090000Z")
            .display()
            .to_string(),
    ]
    .iter()
    .all(|path| named.contains(path.as_str()));
    actual.insert(
        "swap_fault".to_owned(),
        json!({
            "code": fault.code(),
            "names_every_path": names_every_path,
            "old_vault_whole": root.join("Test.aurion.replaced-20300205T090000Z").join("ledger.db").is_file(),
            "staging_whole": staging_path.join("ledger.db").is_file(),
            "destination_exists": test.exists(),
            "staging_opens_with_equal_trial_balance": staged_balance == before,
        }),
    );

    // A fresh restore recovers.
    let fresh = run
        .restore("2030-02-06T09:00:00Z", &b1_path, &test)
        .map_err(|error| format!("the fresh restore: {error}"))?;
    let recovered: ReplaceReceiptView = run
        .call(
            "2030-02-07T09:00:00Z",
            Some(&fresh.session.session_id),
            CommandName::AcceptRestore,
            json!({"live_passphrase": crate::compose::TEST_PASSPHRASE}),
        )
        .map_err(|error| format!("accept after the fault: {error}"))?;
    let final_session = run.open_vault("2030-02-07T09:01:00Z", &test)?;
    let final_balance =
        run.whole_trial_balance("2030-02-07T09:01:00Z", &final_session.session_id)?;
    run.close_vault("2030-02-07T09:02:00Z", &final_session.session_id)?;
    actual.insert(
        "recovery".to_owned(),
        json!({
            "replaced": recovered.replaced_path,
            "trial_balance_equal": final_balance == before,
        }),
    );
    // The viewer case comes last, at the latest instant.
    // The viewer case: a restored copy whose user is a Viewer cannot accept it.
    let viewer_dest = root.join("Viewer.aurion");
    let viewer_copy = run
        .restore("2030-02-08T09:00:00Z", &b1_path, &viewer_dest)
        .map_err(|error| format!("restore for the viewer case: {error}"))?;
    let viewer_staging = std::path::PathBuf::from(&viewer_copy.staging_path);
    run.fresh
        .commands
        .session(&viewer_copy.session.session_id)
        .ok_or("the copy's session is not live")?
        .connection()
        .sqlite()
        .execute(
            "INSERT INTO l4_user_version (user_id, version, name, role, state, audit_seq) \
             SELECT v.user_id, v.version + 1, v.name, 'viewer', v.state, NULL \
             FROM l4_user_version v \
             WHERE v.version = (SELECT MAX(version) FROM l4_user_version WHERE user_id = v.user_id)",
            [],
        )
        .map_err(|error| format!("making the copy's user a Viewer: {error}"))?;
    run.close_vault("2030-02-08T09:00:10Z", &viewer_copy.session.session_id)?;
    let viewer = run.open_vault("2030-02-08T09:00:20Z", &viewer_staging)?;
    let viewer_refusal = run.refused::<Value>(
        "2030-02-08T09:00:30Z",
        Some(&viewer.session_id),
        CommandName::AcceptRestore,
        json!({}),
    )?;
    run.close_vault("2030-02-08T09:00:40Z", &viewer.session_id)?;
    actual.insert(
        "accept_refused".to_owned(),
        json!({
            "no_session": no_session,
            "not_a_restored_copy": not_a_copy,
            "viewer": viewer_refusal,
            "viewer_role_seen": viewer.role == Role::Viewer,
        }),
    );

    actual.insert("directory".to_owned(), json!(directory_names(&root)?));
    Ok(())
}

/// The scenario of `s03-crash`: a commit of J2 killed at the fault point
/// `commit.before_audit` in a second process, then the reopen and the
/// recommit with the same key.
fn s03_crash(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s03-crash"));
    let mut run = S01 {
        fresh: FreshLedger::new(utc("2030-01-01T09:00:00Z")?)?,
        accounts: BTreeMap::new(),
        receipts: BTreeMap::new(),
    };
    for entry in CH {
        run.save_account("2030-01-01T09:00:00Z", entry.code, None, entry.name)?;
    }
    let me = run.fresh.session.session_id.clone();
    let test = run.fresh.vault_path();
    // J1 is posted; J2 waits as a draft.
    let j1_draft: ManualJournalDraftId = run.dispatch(
        "2030-01-05T09:00:00Z",
        CommandName::SaveManualJournalDraft,
        &run.draft_args(&J1)?,
    )?;
    let _: CommitReceipt = run.dispatch(
        "2030-01-05T09:00:00Z",
        CommandName::PostManualJournal,
        &PostManualJournalArgs {
            draft_id: j1_draft,
            idempotency_key: key("crash-J1")?,
        },
    )?;
    let j2_draft: ManualJournalDraftId = run.dispatch(
        "2030-01-15T09:00:00Z",
        CommandName::SaveManualJournalDraft,
        &run.draft_args(&J2)?,
    )?;
    let t1 = run.whole_trial_balance("2030-01-15T09:00:00Z", &me)?;
    let documents_before = run.documents("2030-01-15T09:00:00Z")?.len();
    actual.insert(
        "before".to_owned(),
        json!({"documents": documents_before, "audit_rows": run.rows_of(&me)?.len(), "trial_balance": t1.clone()}),
    );
    run.close_vault("2030-01-16T09:00:00Z", &me)?;

    // The second process commits J2 with K1 and dies at the fault point.
    let child = crate::vault_child::run_child(&[
        "crash-commit",
        &test.display().to_string(),
        &j2_draft.to_string(),
        "K1",
    ])?;
    actual.insert(
        "child".to_owned(),
        json!({"killed": child.killed, "exited_zero": child.exited_zero, "printed": child.printed}),
    );

    // The open sequence passes; J2 is absent; the chain verifies.
    let reopened = run.open_vault("2030-01-17T09:00:00Z", &test)?;
    let me = reopened.session_id.clone();
    let documents = run.refused_free_documents("2030-01-17T09:00:00Z", &me)?;
    let rows = run.rows_of(&me)?;
    run.tail_of(&me)?;
    actual.insert(
        "after_reopen".to_owned(),
        json!({
            "opened": true,
            "documents": documents,
            "trial_balance_equal": run.whole_trial_balance("2030-01-17T09:00:00Z", &me)? == t1,
            "chain_verifies": true,
            "audit_actions_tail": action_names(&rows[rows.len() - 3..]),
            "audit_rows": rows.len(),
            "names_the_crashed_document": rows.iter().any(|row| row.object_ref == "document:2"),
        }),
    );

    // The recommit with K1 yields one document with the next number.
    let receipt: CommitReceipt = run
        .dispatch_in(
            "2030-01-18T09:00:00Z",
            &me,
            CommandName::PostManualJournal,
            &PostManualJournalArgs {
                draft_id: j2_draft,
                idempotency_key: key("K1")?,
            },
        )
        .map_err(|error| format!("the recommit: {error}"))?;
    let documents_after = run.refused_free_documents("2030-01-18T09:00:00Z", &me)?;
    actual.insert(
        "recommit".to_owned(),
        json!({
            "journal_code": receipt.journal_code,
            "number": receipt.number,
            "replayed": receipt.replayed,
            "documents": documents_after,
            "trial_balance_total": run.whole_trial_balance("2030-01-18T09:00:00Z", &me)?["total"].clone(),
        }),
    );
    run.close_vault("2030-01-19T09:00:00Z", &me)?;
    Ok(())
}

impl S01 {
    /// How many documents the session's ledger lists.
    fn refused_free_documents(&mut self, at: &str, session: &str) -> Result<usize, String> {
        let documents: Vec<DocumentView> = self
            .dispatch_in(
                at,
                session,
                CommandName::ListDocuments,
                &ListDocumentsArgs::default(),
            )
            .map_err(|error| format!("listing documents: {error}"))?;
        Ok(documents.len())
    }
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
        assert_eq!(golden["audit"].as_array().map(Vec::len), Some(17));
        assert_eq!(golden["account_saves"].as_array().map(Vec::len), Some(12));
    }

    #[test]
    fn an_unknown_script_is_none() {
        assert_eq!(run("s99-nothing"), None);
        assert_eq!(
            SCRIPTS,
            [
                "s01-golden-tb",
                "s02-drill",
                "s03-vault-roundtrip",
                "s03-crash",
                "s04-sales",
                "s05-bills",
                "s06-settle",
                "s07-bank",
                "s08-toy-year",
                "s08-strict-policy",
                "s09-tampered-pack",
                "s09-configuration",
                "s10-uk-rounding-examples",
                "s10-uk-credit-notes",
                "s11-tax-release",
                "s11-uk-return-standard",
                "s11-uk-return-cash",
                "s11-late-document",
                "s11-prepare-return",
                "s12-opening-tb-import",
                "s12-batch-coding-200",
                "s13-two-vault-isolation",
                "s13-attachment-verify",
                "s13-missing-blob",
                "s14-toy-month-close",
                "s14-trail-verify",
                "conformance-uk",
                "s15-ae-dated-rules", "s16-ae-treatments", "s16-ae-recompute", "s17-ae-vat201", "s17-ae-late-document", "s17-other-vaults-unmoved", "s18-de-dated-rules", "s18-de-fiscal-year", "s19-de-treatments", "s19-de-recompute", "s21-fr-dated-rules", "s21-fr-ledger-policy", "s22-fr-treatments", "s22-fr-recompute", "s24-eu-dated-rules", "s24-eu-pack-refusals", "s24-eu-vat-prefix", "s25-eu-facts", "s25-eu-recompute", "s26-eu-recap", "s26-other-vaults-unmoved", "conformance-eu", "s27-us-dated-rules", "s30-in-dated-rules", "s30-in-hsn-rule", "s31-in-treatments", "s31-in-numbering", "s31-in-recompute", "s32-in-gstr3b", "s32-in-finalised", "s32-other-vaults-unmoved", "conformance-in", "s33-bd-dated-rules", "s33-bd-calendar", "s33-bd-creation-guard", "s34-bd-treatments", "s34-bd-recompute", "s28-us-treatments", "s28-us-recompute", "s29-us-01114", "s29-us-late-document", "s29-other-vaults-unmoved", "conformance-us", "conformance-us-sales-tx", "s20-de-ustva", "s20-de-finalised-refused", "s20-other-vaults-unmoved", "conformance-de", "conformance-ae", "s23-fr-ca3", "s23-fr-finalised", "s23-other-vaults-unmoved", "conformance-fr",
                "s36-queue-colours",
                "s37-blue-guardrail",
                "s37-narrative-key",
                "s37-batch-approve-reverse",
                "s37-match-proposal",
                "s37-index-rebuild",
                "s38-air-gap",
                "s38-redaction",
                "s39-closed-set",
                "s39-switch-off",
                "s39-loopback",
                "s39-model-absent-close",
                "s39-model-killed-close",
                "s40-activity",
                "s40-ratios-all-cartridges",
                "s40-ratio-refusals",
                "s41-chart-equals-statements",
                "uk-01",
                "uk-02",
                "uk-03",
                "uk-04",
                "uk-05",
                "uk-01b",
                "uk-handoff",
                "practice-acceptance",
                "practice-registers",
                "independent-numbers",
                "accountant-checklist",
            ]
        );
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
    fn s03_vault_roundtrip_matches_its_golden_file() {
        let _serial = crate::vault_child::one_at_a_time();
        assert_eq!(run("s03-vault-roundtrip"), Some(Vec::new()));
    }

    #[test]
    fn s03_crash_matches_its_golden_file() {
        let _serial = crate::vault_child::one_at_a_time();
        assert_eq!(run("s03-crash"), Some(Vec::new()));
    }

    #[test]
    fn the_s03_golden_files_parse_and_name_their_scripts() {
        for (golden, name) in [
            (GOLDEN_S03_ROUNDTRIP, "s03-vault-roundtrip"),
            (GOLDEN_S03_CRASH, "s03-crash"),
        ] {
            let parsed: Value = serde_json::from_str(golden).expect("parses");
            assert_eq!(parsed["script"], name);
        }
    }

    #[test]
    fn s04_sales_matches_its_golden_file() {
        assert_eq!(run("s04-sales"), Some(Vec::new()));
    }

    #[test]
    fn s05_bills_matches_its_golden_file() {
        assert_eq!(run("s05-bills"), Some(Vec::new()));
    }

    #[test]
    fn s06_settle_matches_its_golden_file() {
        assert_eq!(run("s06-settle"), Some(Vec::new()));
    }

    #[test]
    fn s12_opening_tb_import_matches_its_golden_file() {
        assert_eq!(run("s12-opening-tb-import"), Some(Vec::new()));
    }

    #[test]
    fn s12_batch_coding_200_matches_its_golden_file() {
        assert_eq!(run("s12-batch-coding-200"), Some(Vec::new()));
    }

    #[test]
    fn the_s13_scripts_match_their_golden_files() {
        let _one_at_a_time = crate::vault_child::one_at_a_time();
        for name in ["s13-two-vault-isolation", "s13-attachment-verify", "s13-missing-blob"] {
            assert_eq!(run(name), Some(Vec::new()), "{name}");
        }
    }

    #[test]
    fn the_s36_script_matches_its_golden_file() {
        let _one_at_a_time = crate::vault_child::one_at_a_time();
        assert_eq!(run("s36-queue-colours"), Some(Vec::new()));
    }

    #[test]
    fn the_s14_scripts_match_their_golden_files() {
        let _one_at_a_time = crate::vault_child::one_at_a_time();
        for name in ["s14-toy-month-close", "s14-trail-verify", "conformance-uk"] {
            assert_eq!(run(name), Some(Vec::new()), "{name}");
        }
    }

    #[test]
    fn s07_bank_matches_its_golden_file() {
        assert_eq!(run("s07-bank"), Some(Vec::new()));
    }

    #[test]
    fn s08_toy_year_matches_its_golden_file() {
        assert_eq!(run("s08-toy-year"), Some(Vec::new()));
    }

    #[cfg(feature = "test-fixtures")]
    #[test]
    fn s08_strict_policy_matches_its_golden_file() {
        assert_eq!(run("s08-strict-policy"), Some(Vec::new()));
    }

    #[cfg(feature = "test-fixtures")]
    #[test]
    fn the_s09_scripts_match_their_golden_files() {
        assert_eq!(run("s09-tampered-pack"), Some(Vec::new()));
        assert_eq!(run("s09-configuration"), Some(Vec::new()));
    }

    #[cfg(feature = "test-fixtures")]
    #[test]
    fn the_s10_scripts_match_their_golden_files() {
        assert_eq!(run("s10-uk-rounding-examples"), Some(Vec::new()));
        assert_eq!(run("s10-uk-credit-notes"), Some(Vec::new()));
    }

    #[test]
    fn a_changed_s04_figure_is_reported() {
        let changed = GOLDEN_S04.replacen(r#""6478""#, r#""6479""#, 1);
        let lines = compare(&changed, s04::s04_sales);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("open_items_total_minor")),
            "{lines:?}"
        );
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
