//! The scenarios of S12: `s12-opening-tb-import` (an opening trial balance file read, refused
//! when it cannot be posted, posted as an OpeningBalance, and the control accounts compared
//! with the opening open items) and `s12-batch-coding-200` (the key commands of a 200-line
//! bank fixture, each coded through `code_statement_line`). Both go through
//! `l4.commands.dispatch`. The fixtures are built in this repository and the golden files are
//! worked by hand (never from the program's output).

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::{
    AccountId, TrackingCategory, TrackingCategoryId, TrackingInput, TrackingValueId,
};
use aurion_l1_ledger::posting::{CommitReceipt, DateRange, PeriodSelector, TrialBalance};
use aurion_l2_subledger::documents::{
    CodingReceipt, ContactInput, ContactState, ContactView, LineCoding, RoundingLevel,
    RoundingModeName, TaxCodeInput, TaxCodeState, TaxCodeView,
};
use aurion_l2_subledger::ids::{ContactId, TaxCodeId};
use aurion_l2_subledger::matching::{
    ImportBatchResult, MatchState, StatementLineFilter, StatementLineView,
};
use aurion_l2_subledger::open_items::{OpenItem, OpenItemQuery, OpenItemSide};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{
    CodeStatementLineArgs, ImportBankCsvArgs, ListContactsArgs, ListStatementLinesArgs,
    ListTaxCodesArgs, ListOpenItemsArgs, ListTrackingArgs, SaveAccountArgs, SaveContactArgs,
    SaveTaxCodeArgs, SaveTrackingArgs, TrialBalanceArgs,
};
use aurion_l4_practice::import::{
    AmountColumns, BankCsvImport, CsvMapping, DateFormat, DecimalSeparator, ImportMode,
    SignConvention,
};
use aurion_l4_practice::import_opening::{
    BalanceColumns, ImportOpeningBalancesArgs, OpeningImportResult, TrialBalanceCsvImport,
    TrialBalanceMapping,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::{date, key, utc};
use crate::compose::FreshLedger;
use crate::test_data::CH;

const OPENING_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/opening-s12.csv");
const BANK_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/bank-s12-200.csv");
/// The key commands of the batch script, one per bank line, in line order.
const KEYS: &str = include_str!("../../fixtures/keys-s12-200.txt");

/// A fresh ledger with CH saved and the clock at `start`.
struct World {
    fresh: FreshLedger,
    accounts: BTreeMap<String, AccountId>,
}

impl World {
    fn new(start: &str) -> Result<World, String> {
        let mut world = World {
            fresh: FreshLedger::new(utc(start)?)?,
            accounts: BTreeMap::new(),
        };
        for entry in CH {
            let receipt: MasterDataReceipt = world.send(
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
            world.accounts.insert(entry.code.to_owned(), id);
        }
        Ok(world)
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

    /// Saves the contacts and returns them by name.
    fn contacts(&mut self, names: &[&str]) -> Result<BTreeMap<String, ContactId>, String> {
        for name in names {
            let _: MasterDataReceipt = self.send(
                CommandName::SaveContact,
                &SaveContactArgs {
                    contact: ContactInput {
                        country: Some("GB".to_owned()),
                        tax_identifier: None,
                        tax_identifier_state: Default::default(),
                        party_kind: Default::default(),
                        contact_id: None,
                        name: (*name).to_owned(),
                        state: ContactState::Active,
                    },
                },
            )?;
        }
        let listed: Vec<ContactView> = self.send(CommandName::ListContacts, &ListContactsArgs {})?;
        Ok(listed
            .into_iter()
            .map(|contact| (contact.name, contact.contact_id))
            .collect())
    }

    /// The trial balance over all time as (account code, minor units) and its total.
    fn balances(&mut self) -> Result<(BTreeMap<String, i64>, i64), String> {
        let selector = PeriodSelector::Range(DateRange {
            start: date("0001-01-01")?,
            end: date("9999-12-31")?,
        });
        let balance: TrialBalance =
            self.send(CommandName::TrialBalance, &TrialBalanceArgs { selector })?;
        let mut shown = BTreeMap::new();
        for row in &balance.rows {
            let code = self
                .accounts
                .iter()
                .find(|(_, id)| **id == row.account_id)
                .map(|(code, _)| code.clone())
                .ok_or_else(|| "a trial balance row of an unknown account".to_owned())?;
            shown.insert(code, row.balance.minor);
        }
        Ok((shown, balance.total.minor))
    }

    fn documents(&mut self) -> Result<i64, String> {
        self.count("SELECT COUNT(*) FROM l1_document")
    }
}

/// Minor units of a money text such as `-250.00`.
fn minor_of(text: &str) -> Result<i64, String> {
    text.replace('.', "")
        .parse()
        .map_err(|_| format!("{text} is not a money text"))
}

fn balances_json(balances: &BTreeMap<String, i64>) -> Value {
    Value::Object(
        balances
            .iter()
            .map(|(code, minor)| (code.clone(), json!(minor.to_string())))
            .collect(),
    )
}

// ---- s12-opening-tb-import ----------------------------------------------------------------

fn opening_args(path: &str, mode: ImportMode, key_text: &str) -> Result<ImportOpeningBalancesArgs, String> {
    Ok(ImportOpeningBalancesArgs {
        import: TrialBalanceCsvImport {
            preview_digest: None,
            file_path: path.to_owned(),
            mapping: TrialBalanceMapping {
                has_header: true,
                account_column: 0,
                amount: BalanceColumns::DebitCredit { debit: 2, credit: 3 },
                description_column: Some(1),
                contact_column: Some(4),
                reference_column: Some(5),
                due_date_column: Some(6),
                date_format: DateFormat::Iso,
                decimal_separator: DecimalSeparator::Point,
            },
            date: date("2030-01-01")?,
            narrative: None,
            mode,
        },
        idempotency_key: key(key_text)?,
    })
}

const OPENING_HEADER: &str = "Account,Name,Debit,Credit,Contact,Reference,Due\n";

/// A small trial balance file in a folder of its own.
fn small_file(directory: &tempfile::TempDir, name: &str, body: &str) -> Result<String, String> {
    let path = directory.path().join(name);
    std::fs::write(&path, format!("{OPENING_HEADER}{body}"))
        .map_err(|error| format!("a fixture file: {error}"))?;
    Ok(path.to_string_lossy().into_owned())
}

fn errors_of(result: &OpeningImportResult) -> Value {
    Value::Array(
        result
            .errors
            .iter()
            .map(|error| json!([error.row, error.error]))
            .collect(),
    )
}

fn items_json(
    items: &mut [OpenItem],
    names: &BTreeMap<ContactId, String>,
) -> Result<Value, String> {
    items.sort_by(|a, b| a.reference.cmp(&b.reference));
    items
        .iter()
        .map(|item| {
            Ok(json!({
                "reference": item.reference.clone().unwrap_or_default(),
                "contact": names.get(&item.contact_id).cloned().ok_or("an item of an unknown contact")?,
                "due": item.due_date.map_or_else(|| "none".to_owned(), |due| due.to_string()),
                "original": item.original.text,
                "open": item.open.text,
            }))
        })
        .collect::<Result<Vec<_>, String>>()
        .map(Value::Array)
}

pub(super) fn s12_opening_tb_import(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s12-opening-tb-import"));
    let mut world = World::new("2030-01-01T09:00:00Z")?;
    let by_name = world.contacts(&["Acme Ltd", "Beta Ltd", "Birch Supplies", "Cobalt Parts"])?;
    let names: BTreeMap<ContactId, String> = by_name
        .iter()
        .map(|(name, id)| (*id, name.clone()))
        .collect();
    let folder = tempfile::tempdir().map_err(|error| format!("no fixture folder: {error}"))?;

    // The balanced fixture, previewed: nothing is stored.
    let preview: OpeningImportResult = world.send(
        CommandName::ImportOpeningBalances,
        &opening_args(OPENING_FILE, ImportMode::Preview, "ob-preview")?,
    )?;
    actual.insert(
        "preview".to_owned(),
        json!({
            "lines": preview.lines,
            "skipped_zero": preview.skipped_zero,
            "debit_total": preview.debit_total.as_ref().map(|total| total.text.clone()),
            "credit_total": preview.credit_total.as_ref().map(|total| total.text.clone()),
            "balanced": preview.balanced,
            "errors": errors_of(&preview),
            "documents_after": world.documents()?,
        }),
    );

    // A file that does not balance previews its totals and is refused on commit.
    let unbalanced = small_file(
        &folder,
        "unbalanced.csv",
        "1000,Bank,100.00,,,,\n3000,Capital,,99.00,,,\n",
    )?;
    let shown: OpeningImportResult = world.send(
        CommandName::ImportOpeningBalances,
        &opening_args(&unbalanced, ImportMode::Preview, "ob-unbalanced")?,
    )?;
    let refused = world.refused(
        CommandName::ImportOpeningBalances,
        &opening_args(&unbalanced, ImportMode::Commit, "ob-unbalanced")?,
    )?;
    actual.insert(
        "unbalanced".to_owned(),
        json!({
            "preview_balanced": shown.balanced,
            "debit_total": shown.debit_total.as_ref().map(|total| total.text.clone()),
            "credit_total": shown.credit_total.as_ref().map(|total| total.text.clone()),
            "commit": refused,
            "documents_after": world.documents()?,
        }),
    );

    // A line on a control account that needs a contact, a line on an account that is not
    // there: each is listed with its row and nothing is posted.
    for (name, file, body) in [
        (
            "no_contact_on_receivable",
            "no-contact-ar.csv",
            "1100,Receivables,10.00,,,,\n3000,Capital,,10.00,,,\n",
        ),
        (
            "no_contact_on_payable",
            "no-contact-ap.csv",
            "2000,Payables,,10.00,,,\n1000,Bank,10.00,,,,\n",
        ),
        (
            "unknown_account",
            "unknown-account.csv",
            "9999,Nowhere,10.00,,,,\n3000,Capital,,10.00,,,\n",
        ),
    ] {
        let path = small_file(&folder, file, body)?;
        let result: OpeningImportResult = world.send(
            CommandName::ImportOpeningBalances,
            &opening_args(&path, ImportMode::Commit, &format!("ob-{name}"))?,
        )?;
        actual.insert(
            name.to_owned(),
            json!({
                "errors": errors_of(&result),
                "document_posted": result.document.is_some(),
                "documents_after": world.documents()?,
            }),
        );
    }

    // C3: a Commit naming another preview's digest, as if the file changed after its
    // preview, is refused and posts nothing; one naming its own preview's digest posts.
    let mut stale = opening_args(OPENING_FILE, ImportMode::Commit, "ob-stale")?;
    stale.import.preview_digest = shown.digest.clone();
    let stale_preview = world.refused(CommandName::ImportOpeningBalances, &stale)?;
    let documents_after_stale = world.documents()?;

    // The balanced fixture committed, then the same key again.
    let mut first = opening_args(OPENING_FILE, ImportMode::Commit, "ob-1")?;
    first.import.preview_digest = preview.digest.clone();
    let committed: OpeningImportResult = world.send(CommandName::ImportOpeningBalances, &first)?;
    let receipt: CommitReceipt = committed
        .document
        .ok_or_else(|| "the balanced file was not posted".to_owned())?;
    let again: OpeningImportResult = world.send(
        CommandName::ImportOpeningBalances,
        &opening_args(OPENING_FILE, ImportMode::Commit, "ob-1")?,
    )?;
    actual.insert(
        "commit".to_owned(),
        json!({
            "journal_code": receipt.journal_code,
            "number": receipt.number,
            "replayed": receipt.replayed,
            "replayed_again": again.document.is_some_and(|document| document.replayed),
            "stale_preview": stale_preview,
            "documents_after_stale": documents_after_stale,
            "documents_after": world.documents()?,
        }),
    );

    // Every imported balance equals the file; the books balance.
    let (balances, total) = world.balances()?;
    actual.insert("balances_minor".to_owned(), balances_json(&balances));
    actual.insert("trial_balance_total".to_owned(), json!(total.to_string()));

    // The opening open items, and the control accounts against them.
    let mut query = |side| -> Result<Vec<OpenItem>, String> {
        world.send(
            CommandName::ListOpenItems,
            &ListOpenItemsArgs {
                query: OpenItemQuery {
                    as_of: None,
                    side,
                    contact_id: None,
                },
            },
        )
    };
    let mut receivable = query(OpenItemSide::Receivable)?;
    let mut payable = query(OpenItemSide::Payable)?;
    let owed_by_customers: i64 = receivable
        .iter()
        .map(|item| minor_of(&item.open.text))
        .sum::<Result<_, _>>()?;
    let owed_to_suppliers: i64 = payable
        .iter()
        .map(|item| minor_of(&item.open.text))
        .sum::<Result<_, _>>()?;
    actual.insert("receivable_items".to_owned(), items_json(&mut receivable, &names)?);
    actual.insert("payable_items".to_owned(), items_json(&mut payable, &names)?);
    actual.insert(
        "receivable_open_total_minor".to_owned(),
        json!(owed_by_customers.to_string()),
    );
    actual.insert(
        "payable_open_total_minor".to_owned(),
        json!(owed_to_suppliers.to_string()),
    );
    actual.insert(
        "ar_control_equals_open_items".to_owned(),
        json!(balances.get("1100") == Some(&owed_by_customers)),
    );
    actual.insert(
        "ap_control_equals_open_items".to_owned(),
        json!(balances.get("2000") == Some(&-owed_to_suppliers)),
    );
    Ok(())
}

// ---- s12-batch-coding-200 -----------------------------------------------------------------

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

/// What a coded line carries from one key command to the next: the account, tax code,
/// contact and tracking values. `repeat` is this copied to the next line.
#[derive(Clone)]
struct Coding {
    account: AccountId,
    tax_code: TaxCodeId,
    contact: Option<ContactId>,
    tracking: Vec<TrackingValueId>,
}

/// The tracking categories and values of the script: Region (North, South, and Old, which
/// is archived) and Project (P1, P2). Returns the value ids by name.
fn tracking_setup(world: &mut World) -> Result<BTreeMap<String, TrackingValueId>, String> {
    for name in ["Region", "Project"] {
        let _: MasterDataReceipt = world.send(
            CommandName::SaveTracking,
            &SaveTrackingArgs {
                tracking: TrackingInput::Category {
                    category_id: None,
                    name: name.to_owned(),
                    active: true,
                },
            },
        )?;
    }
    let listed: Vec<TrackingCategory> = world.send(CommandName::ListTracking, &ListTrackingArgs {})?;
    let category = |name: &str| -> Result<TrackingCategoryId, String> {
        listed
            .iter()
            .find(|category| category.name == name)
            .map(|category| category.category_id)
            .ok_or_else(|| format!("no category {name}"))
    };
    for (category_name, value, active) in [
        ("Region", "North", true),
        ("Region", "South", true),
        ("Region", "Old", false),
        ("Project", "P1", true),
        ("Project", "P2", true),
    ] {
        let _: MasterDataReceipt = world.send(
            CommandName::SaveTracking,
            &SaveTrackingArgs {
                tracking: TrackingInput::Value {
                    value_id: None,
                    category_id: category(category_name)?,
                    name: value.to_owned(),
                    active,
                },
            },
        )?;
    }
    let listed: Vec<TrackingCategory> = world.send(CommandName::ListTracking, &ListTrackingArgs {})?;
    Ok(listed
        .into_iter()
        .flat_map(|category| category.values)
        .map(|value| (value.name, value.value_id))
        .collect())
}

/// The coded lines of a tracking value: (rows, the sum of the amounts of the lines).
fn tracking_of(world: &mut World, name: &str) -> Result<(i64, i64), String> {
    let sql = format!(
        "SELECT COUNT(*), COALESCE(SUM(line.amount_minor), 0) \
         FROM l1_line_tracking AS held \
         JOIN l1_line AS line ON line.document_id = held.document_id AND line.line_index = held.line_index \
         JOIN l1_tracking_value_version AS version ON version.value_id = held.value_id \
         WHERE version.name = '{name}'"
    );
    world
        .fresh
        .raw()?
        .query_row(&sql, [], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|error| format!("the tracking of {name}: {error}"))
}

/// The postings of the document numbered `number` in the bank journal, as sorted
/// (account code, minor units) pairs.
fn postings_of(world: &mut World, number: i64) -> Result<Value, String> {
    let raw = world.fresh.raw()?;
    let mut statement = raw
        .prepare(
            "SELECT version.code, posting.amount_minor FROM l1_posting AS posting \
             JOIN l1_document AS document ON document.document_id = posting.document_id \
             JOIN l1_account_version AS version ON version.account_id = posting.account_id \
             WHERE document.number = ?1 ORDER BY version.code, posting.posting_index",
        )
        .map_err(|error| format!("the postings: {error}"))?;
    let rows = statement
        .query_map([number], |row| {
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

/// The tracking values held by the lines of document `number`, as sorted
/// `account:value` texts.
fn tracking_texts(world: &mut World, number: i64) -> Result<Value, String> {
    let raw = world.fresh.raw()?;
    let mut statement = raw
        .prepare(
            "SELECT DISTINCT account.code || ':' || value.name \
             FROM l1_line_tracking AS held \
             JOIN l1_document AS document ON document.document_id = held.document_id \
             JOIN l1_line AS line ON line.document_id = held.document_id AND line.line_index = held.line_index \
             JOIN l1_account_version AS account ON account.account_id = line.account_id \
             JOIN l1_tracking_value_version AS value ON value.value_id = held.value_id \
             WHERE document.number = ?1 ORDER BY 1",
        )
        .map_err(|error| format!("the tracking: {error}"))?;
    let rows = statement
        .query_map([number], |row| row.get::<_, String>(0))
        .map_err(|error| format!("the tracking: {error}"))?;
    let mut shown = Vec::new();
    for row in rows {
        shown.push(json!(row.map_err(|error| format!("a tracking row: {error}"))?));
    }
    Ok(Value::Array(shown))
}

pub(super) fn s12_batch_coding_200(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s12-batch-coding-200"));
    let mut world = World::new("2030-01-01T09:00:00Z")?;
    let contacts = world.contacts(&["Acme Ltd", "Beta Ltd", "Birch Supplies", "Cobalt Parts"])?;
    let tax = world.account("2200")?;
    for (name, rate) in [("T0", "0"), ("T20", "0.20")] {
        let _: MasterDataReceipt = world.send(
            CommandName::SaveTaxCode,
            &SaveTaxCodeArgs {
                tax_code: TaxCodeInput {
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
                },
            },
        )?;
    }
    let listed: Vec<TaxCodeView> = world.send(CommandName::ListTaxCodes, &ListTaxCodesArgs {})?;
    let tax_codes: BTreeMap<String, TaxCodeId> = listed
        .into_iter()
        .map(|view| (view.name, view.tax_code_id))
        .collect();
    let values = tracking_setup(&mut world)?;

    // The 200 lines are imported.
    let bank = world.account("1000")?;
    world.at("2030-02-01T09:00:00Z")?;
    let imported: ImportBatchResult = world.send(
        CommandName::ImportBankCsv,
        &ImportBankCsvArgs {
            import: BankCsvImport {
                preview_digest: None,
                file_path: BANK_FILE.to_owned(),
                mapping: bank_mapping(),
                bank_account: bank,
                mode: ImportMode::Commit,
                format: aurion_l4_practice::import::FileFormat::Csv,
                declared: None,
            },
        },
    )?;
    actual.insert(
        "import".to_owned(),
        json!({"new": imported.new, "duplicates": imported.duplicates}),
    );
    let lines: Vec<StatementLineView> = world.send(
        CommandName::ListStatementLines,
        &ListStatementLinesArgs {
            filter: StatementLineFilter {
                bank_account: bank,
                state: MatchState::All,
            },
        },
    )?;
    let statement_total: i64 = lines
        .iter()
        .map(|line| minor_of(&line.amount.text))
        .sum::<Result<_, _>>()?;
    let by_description: BTreeMap<String, StatementLineView> = lines
        .into_iter()
        .map(|line| (line.description.clone(), line))
        .collect();
    let line_of = |number: usize| -> Result<&StatementLineView, String> {
        by_description
            .get(&format!("LINE {number:03}"))
            .ok_or_else(|| format!("no statement line LINE {number:03}"))
    };

    world.at("2030-03-01T09:00:00Z")?;
    let code = |world: &mut World,
                number: usize,
                coding: &Coding,
                key_text: &str|
     -> Result<CodingReceipt, String> {
        world.send(
            CommandName::CodeStatementLine,
            &CodeStatementLineArgs {
                coding: LineCoding {
                    line: line_of(number)?.line_id,
                    account_id: coding.account,
                    tax_code_id: Some(coding.tax_code),
                    contact_id: coding.contact,
                    narrative: format!("LINE {number:03}"),
                    tracking: coding.tracking.clone(),
                },
                idempotency_key: key(key_text)?,
            },
        )
    };

    // A coding that names an archived tracking value is refused and writes nothing.
    let archived = Coding {
        account: world.account("6000")?,
        tax_code: *tax_codes.get("T20").ok_or("no tax code T20")?,
        contact: None,
        tracking: vec![*values.get("Old").ok_or("no value Old")?],
    };
    let refused = world.refused(
        CommandName::CodeStatementLine,
        &CodeStatementLineArgs {
            coding: LineCoding {
                line: line_of(1)?.line_id,
                account_id: archived.account,
                tax_code_id: Some(archived.tax_code),
                contact_id: None,
                narrative: "LINE 001".to_owned(),
                tracking: archived.tracking.clone(),
            },
            idempotency_key: key("s12-archived")?,
        },
    )?;
    actual.insert(
        "refused_before".to_owned(),
        json!({
            "archived_tracking_value": refused,
            "documents_after": world.documents()?,
            "matches_after": world.count("SELECT COUNT(*) FROM l2_match")?,
        }),
    );

    // The key commands, one per line: `code|account|tax|contact|tracking` codes the line,
    // `repeat` codes it as the line above was coded.
    let commands: Vec<&str> = KEYS.lines().collect();
    let mut current: Option<Coding> = None;
    let mut receipts: Vec<CommitReceipt> = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        let number = index + 1;
        let coding = if *command == "repeat" {
            current
                .clone()
                .ok_or_else(|| format!("line {number}: repeat with no line above"))?
        } else {
            let fields: Vec<&str> = command.split('|').collect();
            let [verb, account, tax_name, contact, tracking] = fields.as_slice() else {
                return Err(format!("line {number}: the key command {command:?} is not understood"));
            };
            if *verb != "code" {
                return Err(format!("line {number}: the key command {command:?} is not understood"));
            }
            let ids = if *tracking == "-" {
                Vec::new()
            } else {
                tracking
                    .split('+')
                    .map(|name| {
                        values
                            .get(name)
                            .copied()
                            .ok_or_else(|| format!("line {number}: no tracking value {name}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?
            };
            Coding {
                account: world.account(account)?,
                tax_code: *tax_codes
                    .get(*tax_name)
                    .ok_or_else(|| format!("line {number}: no tax code {tax_name}"))?,
                contact: if *contact == "-" {
                    None
                } else {
                    Some(
                        *contacts
                            .get(*contact)
                            .ok_or_else(|| format!("line {number}: no contact {contact}"))?,
                    )
                },
                tracking: ids,
            }
        };
        let coded = code(&mut world, number, &coding, &format!("s12-{number:03}"))?;
        receipts.push(coded.commit);
        current = Some(coding);
    }

    let unmatched = {
        let all: Vec<StatementLineView> = world.send(
            CommandName::ListStatementLines,
            &ListStatementLinesArgs {
                filter: StatementLineFilter {
                    bank_account: bank,
                    state: MatchState::All,
                },
            },
        )?;
        all.iter().filter(|line| !line.matched).count()
    };
    let journal = receipts
        .first()
        .map(|receipt| receipt.journal_code.clone())
        .unwrap_or_default();
    let one_journal = receipts.iter().all(|receipt| receipt.journal_code == journal);
    actual.insert(
        "coded".to_owned(),
        json!({
            "key_commands": commands.len(),
            "documents": world.documents()?,
            "bank_spends": world.count("SELECT COUNT(*) FROM l1_document WHERE document_type = 'bank_spend'")?,
            "bank_receives": world.count("SELECT COUNT(*) FROM l1_document WHERE document_type = 'bank_receive'")?,
            "matches": world.count("SELECT COUNT(*) FROM l2_match")?,
            "unmatched_lines": unmatched,
            "first_number": receipts.first().map_or(0, |receipt| receipt.number),
            "last_number": receipts.last().map_or(0, |receipt| receipt.number),
            "journal": if one_journal { journal } else { "mixed".to_owned() },
        }),
    );

    // A line that is already coded is refused.
    let again = world.refused(
        CommandName::CodeStatementLine,
        &CodeStatementLineArgs {
            coding: LineCoding {
                line: line_of(1)?.line_id,
                account_id: world.account("6000")?,
                tax_code_id: Some(*tax_codes.get("T0").ok_or("no tax code T0")?),
                contact_id: None,
                narrative: "again".to_owned(),
                tracking: Vec::new(),
            },
            idempotency_key: key("s12-again")?,
        },
    )?;
    actual.insert(
        "refused_after".to_owned(),
        json!({
            "second_coding_of_line_1": again,
            "documents_after": world.documents()?,
        }),
    );

    // The books after 200 postings.
    let (balances, total) = world.balances()?;
    actual.insert("balances_minor".to_owned(), balances_json(&balances));
    actual.insert("trial_balance_total".to_owned(), json!(total.to_string()));
    actual.insert(
        "statement_total_minor".to_owned(),
        json!(statement_total.to_string()),
    );
    actual.insert(
        "bank_equals_statement_total".to_owned(),
        json!(balances.get("1000") == Some(&statement_total)),
    );

    // Tracking: how many lines each value is on, and what those lines add up to.
    let mut rows = Map::new();
    let mut sums = Map::new();
    for name in ["North", "South", "P1", "P2"] {
        let (count, sum) = tracking_of(&mut world, name)?;
        rows.insert(name.to_owned(), json!(count));
        sums.insert(name.to_owned(), json!(sum.to_string()));
    }
    rows.insert(
        "all".to_owned(),
        json!(world.count("SELECT COUNT(*) FROM l1_line_tracking")?),
    );
    actual.insert("tracking_rows".to_owned(), Value::Object(rows));
    actual.insert("tracking_balance_minor".to_owned(), Value::Object(sums));
    actual.insert(
        "tracking_on_bank_or_tax_lines".to_owned(),
        json!(world.count(
            "SELECT COUNT(*) FROM l1_line_tracking AS held \
             JOIN l1_line AS line ON line.document_id = held.document_id AND line.line_index = held.line_index \
             JOIN l1_account_version AS account ON account.account_id = line.account_id \
             WHERE account.code IN ('1000', '2200')"
        )?),
    );

    let mut spot_postings = Map::new();
    for number in [1, 2, 3, 5, 7, 8, 10, 195, 200] {
        spot_postings.insert(number.to_string(), postings_of(&mut world, number)?);
    }
    actual.insert("spot_postings".to_owned(), Value::Object(spot_postings));
    let mut spot_tracking = Map::new();
    for number in [1, 2, 3, 5, 7, 9] {
        spot_tracking.insert(number.to_string(), tracking_texts(&mut world, number)?);
    }
    actual.insert("spot_tracking".to_owned(), Value::Object(spot_tracking));
    Ok(())
}
