//! `l4.exchange`: the one-way OmniFinance import (Master Plan v0.7 section 35, C4).
//!
//! An `aurion.v1` batch is checked as a whole before anything is written: its schema,
//! record count, records hash, the organisation the person mapped once, a sequence of
//! exactly the last plus one, and a previous hash equal to the last batch's hash. Each
//! bank transaction it carries becomes a draft keyed by source, external id and bank
//! account; a person takes drafts into the bank statement, nothing posts here, and
//! AURION sends nothing back. Only the fields read below are kept, so confidence
//! values, the category's source, flags, evidence and proposed coding are dropped.
//!
//! The file, as AURION reads OmniFinance's own plan (its section 4.2): the first line
//! is the manifest and each further line one record. `records_hash` is the SHA-256 of
//! every byte after the manifest's line; a batch's own hash, which the next batch names
//! as `previous_hash`, is the SHA-256 of the whole file.
//! shortcut: this byte form is AURION's reading, not a frozen contract; change
//! `read_file` when OmniFinance freezes its JSON Schema (its plan 4.5, item 1).
//! shortcut: proposed coding is not read; add a person-set category map when the
//! proposal should be shown beside a draft.

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::chart::{self, AccountFlag, AccountId, ChartFilter};
use aurion_l1_ledger::period::lock_date;
use aurion_l1_ledger::{Date, LedgerError, UtcTimestamp};
use aurion_l2_subledger::matching::{self, StatementLineBatch, StatementLineInput};
use aurion_money::MoneyText;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Digest;
use ts_rs::TS;

use crate::commands::CommandError;
use crate::import::other;
use crate::permissions::{Session, record};

/// The schema this import reads.
const SCHEMA: &str = "aurion.v1";

#[derive(Deserialize)]
struct Manifest {
    schema: String,
    organisation_id: String,
    batch_id: String,
    sequence: u32,
    count: u32,
    records_hash: String,
    #[serde(default)]
    previous_hash: Option<String>,
}

#[derive(Deserialize)]
struct ExternalRef {
    source: String,
    id: String,
}

#[derive(Deserialize)]
struct Amount {
    amount: String,
    currency: String,
}

/// One bank transaction. Every field not named here is not read.
#[derive(Deserialize)]
struct Record {
    organisation_id: String,
    external_ref: ExternalRef,
    version: u32,
    bank_account_id: String,
    date: String,
    amount: Amount,
    bank_description: String,
    #[serde(default)]
    reference: Option<String>,
    #[serde(default)]
    status: Option<String>,
}

/// An OmniFinance bank account and the bank account of this book it stands for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BankAccountLink {
    /// OmniFinance's id of the bank account.
    pub external: String,
    /// This book's bank account.
    pub bank_account: String,
}

/// The arguments of `import_exchange_batch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct ImportExchangeArgs {
    /// The batch file.
    pub file_path: String,
    /// The OmniFinance organisation this book is, named once; afterwards it must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub organisation: Option<String>,
    /// Bank accounts mapped by this import; an existing mapping is never changed.
    #[serde(default)]
    pub bank_accounts: Vec<BankAccountLink>,
}

/// A record the import did not take as it stands, with the code saying why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RecordNote {
    /// The record's line in the batch, from 1.
    pub row: u32,
    /// `source:id`.
    pub external_ref: String,
    /// `DateUnparseable`, `AmountUnparseable`, `CurrencyMismatch` or `DateLocked` (not
    /// stored); `DraftVoid` or `DraftTaken` (a later version, not applied); `ReverseIfPosted`
    /// (voided at source after it was taken into the bank statement).
    pub code: String,
}

/// What one batch did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExchangeReceipt {
    pub sequence: u32,
    pub batch_id: String,
    /// The batch was imported before; nothing changed.
    pub already_imported: bool,
    pub new: u32,
    pub updated: u32,
    pub voided: u32,
    pub duplicates: u32,
    pub stale: u32,
    pub notes: Vec<RecordNote>,
}

/// The arguments of `exchange_drafts`: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExchangeDraftsArgs {}

/// An open draft, or a taken one voided at source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExchangeDraft {
    pub draft_id: u32,
    pub source: String,
    pub external_id: String,
    pub version: u32,
    pub bank_account: String,
    pub date: String,
    pub amount: String,
    pub currency: String,
    pub description: String,
    pub reference: String,
    /// `draft` or `taken`.
    pub state: String,
    /// Voided at source after it was taken: reverse its posting if it was coded.
    pub review: bool,
}

/// The exchange's state and the person's work in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExchangeDrafts {
    pub organisation: Option<String>,
    pub bank_accounts: Vec<BankAccountLink>,
    /// The last batch imported, 0 before the first.
    pub last_sequence: u32,
    pub drafts: Vec<ExchangeDraft>,
}

/// The arguments of `take_exchange_drafts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct TakeExchangeDraftsArgs {
    pub draft_ids: Vec<u32>,
}

/// What taking drafts stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TakenReceipt {
    pub taken: u32,
    /// Statement lines stored.
    pub new_lines: u32,
    /// Drafts the bank statement already held.
    pub duplicates: u32,
}

fn sql(error: rusqlite::Error) -> CommandError {
    LedgerError::from(error).into()
}

fn refused(code: &str, detail: String) -> CommandError {
    CommandError::Vault { code: code.to_owned(), detail }
}

fn sha256(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn organisation_of(connection: &Connection) -> Result<Option<String>, CommandError> {
    connection
        .query_row("SELECT external FROM l4_exchange_map WHERE kind = 'organisation'", [], |row| row.get(0))
        .optional()
        .map_err(sql)
}

fn bank_links(connection: &Connection) -> Result<BTreeMap<String, String>, CommandError> {
    let mut statement = connection
        .prepare("SELECT external, bank_account_id FROM l4_exchange_map WHERE kind = 'bank_account'")
        .map_err(sql)?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?.to_string())))
        .map_err(sql)?;
    rows.collect::<Result<_, _>>().map_err(sql)
}

fn is_bank(session: &Session, account: &str) -> Result<bool, CommandError> {
    let Ok(id) = account.parse::<AccountId>() else {
        return Ok(false);
    };
    Ok(chart::list_accounts(session.connection(), &ChartFilter::default())?
        .iter()
        .any(|candidate| candidate.account_id == id && candidate.active && candidate.flags.contains(&AccountFlag::ControlBank)))
}

/// The manifest, the records' lines and the file's own hash, after the whole-file checks.
fn read_file(path: &str) -> Result<(Manifest, Vec<String>, String), CommandError> {
    let bytes = std::fs::read(path).map_err(|_| other("ExchangeUnreadable"))?;
    let text = String::from_utf8(bytes).map_err(|_| other("ExchangeUnreadable"))?;
    let (head, body) = text.split_once('\n').unwrap_or((text.as_str(), ""));
    let manifest: Manifest = serde_json::from_str(head.trim_end_matches('\r')).map_err(|_| other("ExchangeUnreadable"))?;
    if manifest.schema != SCHEMA {
        return Err(refused("ExchangeSchemaUnknown", format!("the file's schema is {}, not {SCHEMA}", manifest.schema)));
    }
    let lines: Vec<String> = body.lines().filter(|line| !line.trim().is_empty()).map(str::to_owned).collect();
    if count(lines.len()) != manifest.count {
        return Err(refused(
            "ExchangeCountDiffers",
            format!("the manifest counts {} records and the file holds {}", manifest.count, lines.len()),
        ));
    }
    if sha256(body.as_bytes()) != manifest.records_hash.to_ascii_lowercase() {
        return Err(other("ExchangeHashDiffers"));
    }
    Ok((manifest, lines, sha256(text.as_bytes())))
}

/// `l4.exchange.import_exchange_batch`: checks the batch, then stores each record as a draft.
pub fn import_batch(session: &mut Session, args: &ImportExchangeArgs, utc: UtcTimestamp) -> Result<ExchangeReceipt, CommandError> {
    let (manifest, lines, file_hash) = read_file(&args.file_path)?;
    let connection = session.connection().sqlite();
    let organisation = match (organisation_of(connection)?, args.organisation.as_deref()) {
        (Some(stored), Some(named)) if stored != named => {
            return Err(refused("ExchangeOrganisationSet", format!("this book is OmniFinance organisation {stored}")));
        }
        (Some(stored), _) => stored,
        (None, Some(named)) if !named.trim().is_empty() => named.trim().to_owned(),
        (None, _) => return Err(other("ExchangeOrganisationUnmapped")),
    };
    let mut receipt = ExchangeReceipt {
        sequence: manifest.sequence,
        batch_id: manifest.batch_id.clone(),
        already_imported: false,
        new: 0,
        updated: 0,
        voided: 0,
        duplicates: 0,
        stale: 0,
        notes: Vec::new(),
    };
    if manifest.organisation_id != organisation {
        return Err(refused("ExchangeOtherOrganisation", format!("the batch is organisation {}", manifest.organisation_id)));
    }
    let seen: Option<u32> = connection
        .query_row("SELECT sequence FROM l4_exchange_batch WHERE batch_id = ?1", [&manifest.batch_id], |row| row.get(0))
        .optional()
        .map_err(sql)?;
    if let Some(sequence) = seen {
        receipt.sequence = sequence;
        receipt.already_imported = true;
        return Ok(receipt);
    }
    let last: Option<(u32, String)> = connection
        .query_row("SELECT sequence, file_hash FROM l4_exchange_batch ORDER BY sequence DESC LIMIT 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()
        .map_err(sql)?;
    let expected = last.as_ref().map_or(1, |(sequence, _)| sequence + 1);
    if manifest.sequence != expected {
        return Err(refused(
            "ExchangeSequenceGap",
            format!("batch {expected} comes next; this file is batch {}", manifest.sequence),
        ));
    }
    let previous = manifest.previous_hash.as_deref().map(str::to_ascii_lowercase).filter(|hash| !hash.is_empty());
    if previous != last.map(|(_, hash)| hash) {
        return Err(other("ExchangePreviousHashDiffers"));
    }
    let mut banks = bank_links(connection)?;
    let mut new_links = Vec::new();
    for link in &args.bank_accounts {
        match banks.get(&link.external) {
            Some(existing) if *existing != link.bank_account => {
                return Err(refused("ExchangeBankMapped", format!("{} is already mapped to account {existing}", link.external)));
            }
            Some(_) => {}
            None if !is_bank(session, &link.bank_account)? => return Err(other("AccountNotBank")),
            None => {
                banks.insert(link.external.clone(), link.bank_account.clone());
                new_links.push(link.clone());
            }
        }
    }
    let mut records = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let record: Record = serde_json::from_str(line)
            .map_err(|_| refused("ExchangeRecordInvalid", format!("record {} is not a bank transaction", index + 1)))?;
        if record.organisation_id != organisation {
            return Err(refused("ExchangeOtherOrganisation", format!("record {} is organisation {}", index + 1, record.organisation_id)));
        }
        records.push(record);
    }
    let unmapped: BTreeSet<&str> = records
        .iter()
        .map(|record| record.bank_account_id.as_str())
        .filter(|external| !banks.contains_key(*external))
        .collect();
    if !unmapped.is_empty() {
        let names: Vec<&str> = unmapped.into_iter().collect();
        return Err(refused("ExchangeBankUnmapped", format!("map OmniFinance bank accounts {}", names.join(", "))));
    }
    let lock = lock_date(session.connection(), session.book_id())?;
    let base = chart::book(session.connection())?.base_currency;
    let new_organisation = args.organisation.is_some() && organisation_of(connection)?.is_none();
    let (ledger, _) = session.parts();
    ledger.write_unit::<(), CommandError>(|unit| {
        let sql_of = unit.sql();
        if new_organisation {
            sql_of
                .execute("INSERT INTO l4_exchange_map (kind, external) VALUES ('organisation', ?1)", [&organisation])
                .map_err(sql)?;
        }
        for link in &new_links {
            sql_of
                .execute(
                    "INSERT INTO l4_exchange_map (kind, external, bank_account_id) VALUES ('bank_account', ?1, ?2)",
                    params![link.external, link.bank_account.parse::<i64>().map_err(|_| other("AccountNotBank"))?],
                )
                .map_err(sql)?;
        }
        for (index, record) in records.iter().enumerate() {
            store(sql_of, index, record, &banks, lock, base.alpha3(), &mut receipt)?;
        }
        sql_of
            .execute(
                "INSERT INTO l4_exchange_batch (sequence, batch_id, file_hash, records) VALUES (?1, ?2, ?3, ?4)",
                params![manifest.sequence, manifest.batch_id, file_hash, count(records.len())],
            )
            .map_err(sql)?;
        Ok(())
    })?;
    let payload = json!({
        "batch_id": receipt.batch_id, "file_hash": file_hash, "new": receipt.new, "updated": receipt.updated,
        "voided": receipt.voided, "duplicates": receipt.duplicates, "stale": receipt.stale, "notes": receipt.notes.len(),
    });
    record(session, "IMPORT_COMMITTED", format!("exchange_batch:{}", manifest.sequence), &payload, utc)?;
    Ok(receipt)
}

/// Stores one record by its key: new, a later version of an open draft, a void, or a note.
fn store(
    connection: &Connection,
    index: usize,
    record: &Record,
    banks: &BTreeMap<String, String>,
    lock: Option<Date>,
    base: &str,
    receipt: &mut ExchangeReceipt,
) -> Result<(), CommandError> {
    let reference = format!("{}:{}", record.external_ref.source, record.external_ref.id);
    let mut note = |code: &str| {
        receipt.notes.push(RecordNote { row: count(index + 1), external_ref: reference.clone(), code: code.to_owned() });
    };
    let Ok(date) = record.date.parse::<Date>() else {
        note("DateUnparseable");
        return Ok(());
    };
    let money = MoneyText { text: record.amount.amount.clone(), currency: record.amount.currency.clone() };
    if aurion_money::parse(&money).is_err() {
        note("AmountUnparseable");
        return Ok(());
    }
    if record.amount.currency != base {
        note("CurrencyMismatch");
        return Ok(());
    }
    if lock.is_some_and(|locked| date <= locked) {
        note("DateLocked");
        return Ok(());
    }
    let bank: i64 = banks[&record.bank_account_id].parse().map_err(|_| other("AccountNotBank"))?;
    let voided = record.status.as_deref() == Some("voided");
    let key = params![record.external_ref.source, record.external_ref.id, bank];
    let stored: Option<(i64, u32, String, bool)> = connection
        .query_row(
            "SELECT draft_id, version, state, review FROM l4_exchange_draft \
             WHERE source = ?1 AND external_id = ?2 AND bank_account_id = ?3",
            key,
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(sql)?;
    let reference_text = record.reference.clone().filter(|text| !text.trim().is_empty()).unwrap_or_else(|| record.external_ref.id.clone());
    match stored {
        None => {
            connection
                .execute(
                    "INSERT INTO l4_exchange_draft (source, external_id, bank_account_id, version, date, amount, currency, \
                     bank_description, reference, state) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        record.external_ref.source,
                        record.external_ref.id,
                        bank,
                        record.version,
                        date.to_string(),
                        record.amount.amount,
                        record.amount.currency,
                        record.bank_description,
                        reference_text,
                        if voided { "void" } else { "draft" },
                    ],
                )
                .map_err(sql)?;
            if voided { receipt.voided += 1 } else { receipt.new += 1 }
        }
        Some((_, version, _, _)) if record.version == version => receipt.duplicates += 1,
        Some((_, version, _, _)) if record.version < version => receipt.stale += 1,
        Some((draft, _, state, review)) => match (state.as_str(), voided) {
            ("draft", false) => {
                connection
                    .execute(
                        "UPDATE l4_exchange_draft SET version = ?2, date = ?3, amount = ?4, currency = ?5, \
                         bank_description = ?6, reference = ?7 WHERE draft_id = ?1",
                        params![
                            draft,
                            record.version,
                            date.to_string(),
                            record.amount.amount,
                            record.amount.currency,
                            record.bank_description,
                            reference_text
                        ],
                    )
                    .map_err(sql)?;
                receipt.updated += 1;
            }
            ("draft", true) => {
                connection
                    .execute("UPDATE l4_exchange_draft SET version = ?2, state = 'void' WHERE draft_id = ?1", params![draft, record.version])
                    .map_err(sql)?;
                receipt.voided += 1;
            }
            ("taken", true) => {
                if !review {
                    connection
                        .execute("UPDATE l4_exchange_draft SET review = 1 WHERE draft_id = ?1", [draft])
                        .map_err(sql)?;
                }
                note("ReverseIfPosted");
            }
            ("taken", false) => note("DraftTaken"),
            _ => note("DraftVoid"),
        },
    }
    Ok(())
}

/// `l4.exchange.exchange_drafts`: the mappings, the last batch, the open drafts and the taken
/// drafts voided at source.
pub fn drafts(session: &Session) -> Result<ExchangeDrafts, CommandError> {
    let connection = session.connection().sqlite();
    let last_sequence: u32 = connection
        .query_row("SELECT COALESCE(MAX(sequence), 0) FROM l4_exchange_batch", [], |row| row.get(0))
        .map_err(sql)?;
    let mut statement = connection
        .prepare(
            "SELECT draft_id, source, external_id, version, bank_account_id, date, amount, currency, bank_description, \
             reference, state, review FROM l4_exchange_draft WHERE state = 'draft' OR review = 1 ORDER BY date, draft_id",
        )
        .map_err(sql)?;
    let rows = statement
        .query_map([], |row| {
            Ok(ExchangeDraft {
                draft_id: row.get(0)?,
                source: row.get(1)?,
                external_id: row.get(2)?,
                version: row.get(3)?,
                bank_account: row.get::<_, i64>(4)?.to_string(),
                date: row.get(5)?,
                amount: row.get(6)?,
                currency: row.get(7)?,
                description: row.get(8)?,
                reference: row.get(9)?,
                state: row.get(10)?,
                review: row.get(11)?,
            })
        })
        .map_err(sql)?;
    Ok(ExchangeDrafts {
        organisation: organisation_of(connection)?,
        bank_accounts: bank_links(connection)?
            .into_iter()
            .map(|(external, bank_account)| BankAccountLink { external, bank_account })
            .collect(),
        last_sequence,
        drafts: rows.collect::<Result<_, _>>().map_err(sql)?,
    })
}

/// `l4.exchange.take_exchange_drafts`: stores open drafts as lines of their bank statement,
/// where a person codes and matches them; nothing posts here.
pub fn take(session: &mut Session, args: &TakeExchangeDraftsArgs, utc: UtcTimestamp) -> Result<TakenReceipt, CommandError> {
    let open: BTreeMap<u32, ExchangeDraft> = drafts(session)?
        .drafts
        .into_iter()
        .filter(|draft| draft.state == "draft")
        .map(|draft| (draft.draft_id, draft))
        .collect();
    let lock = lock_date(session.connection(), session.book_id())?;
    let ids: BTreeSet<u32> = args.draft_ids.iter().copied().collect();
    let mut by_bank: BTreeMap<String, Vec<StatementLineInput>> = BTreeMap::new();
    for id in &ids {
        let draft = open
            .get(id)
            .ok_or_else(|| refused("ExchangeDraftNotOpen", format!("draft {id} is not an open draft")))?;
        let date = draft.date.parse::<Date>().map_err(|_| other("DateUnparseable"))?;
        if lock.is_some_and(|locked| date <= locked) {
            return Err(other("DateLocked"));
        }
        by_bank.entry(draft.bank_account.clone()).or_default().push(StatementLineInput {
            date,
            amount: MoneyText { text: draft.amount.clone(), currency: draft.currency.clone() },
            description: draft.description.clone(),
            reference: Some(draft.reference.clone()),
        });
    }
    let mut receipt = TakenReceipt { taken: 0, new_lines: 0, duplicates: 0 };
    for (bank, lines) in by_bank {
        let batch = StatementLineBatch {
            bank_account: bank.parse::<AccountId>().map_err(|_| other("AccountNotBank"))?,
            source: "omnifinance".to_owned(),
            lines,
        };
        let (ledger, actor) = session.parts();
        let stored = matching::store_statement_lines(ledger, &batch, actor, utc)?;
        receipt.new_lines += u32::try_from(stored.new).unwrap_or(u32::MAX);
        receipt.duplicates += u32::try_from(stored.duplicates).unwrap_or(u32::MAX);
    }
    let (ledger, _) = session.parts();
    ledger.write_unit::<(), CommandError>(|unit| {
        for id in &ids {
            unit.sql()
                .execute("UPDATE l4_exchange_draft SET state = 'taken' WHERE draft_id = ?1", [id])
                .map_err(sql)?;
        }
        Ok(())
    })?;
    receipt.taken = count(ids.len());
    record(session, "IMPORT_COMMITTED", "exchange_take".to_owned(), &json!({"drafts": ids}), utc)?;
    Ok(receipt)
}
