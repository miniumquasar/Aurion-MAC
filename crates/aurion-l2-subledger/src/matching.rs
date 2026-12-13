//! L2 `matching`: statement lines, matches and reconciliations (S07, D-59).
//!
//! A statement line is an immutable fact read from a bank file. A match links
//! statement lines to ledger postings on the bank account; it is created only by
//! a human command and an un-match is a new row. A reconciliation is a Draft
//! until a human finalises it, and the equation of D-59 is checked here, in the
//! kernel: ledger balance at the statement date, minus the ledger items that no
//! live match covers, equals the typed statement balance.

mod reconcile;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{self, AccountFlag, ChartFilter};
use aurion_l1_ledger::posting::{
    DocumentFilter, DocumentId, LayerTag, PostingRef, UnitHandle, list_documents, with_unit,
};
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_money::MoneyText;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub use self::reconcile::{
    ReconciliationInput, ReconciliationState, ReconciliationStatus, finalise_reconciliation,
    finalise_reconciliation_in, list_reconciliations, reopen_reconciliation,
    reopen_reconciliation_in, save_reconciliation,
};
use crate::DocumentError;
use crate::documents::{digest_of, money_text};
use crate::ids::{ImportBatchId, MatchId, StatementLineId};

/// One line of a bank file, as the import hands it over: the amount is text for
/// the kernel to parse, negative for money out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatementLineInput {
    /// The date on the statement.
    pub date: Date,
    /// The amount, signed: money in is positive, money out is negative.
    pub amount: MoneyText,
    /// The description.
    pub description: String,
    /// The bank's reference, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// A whole file of statement lines for one bank account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatementLineBatch {
    /// The bank account the lines belong to.
    pub bank_account: AccountId,
    /// Where the file came from (its name).
    pub source: String,
    /// The lines, in file order.
    pub lines: Vec<StatementLineInput>,
}

/// A row that could not be read, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowError {
    /// The row number in the file, from 1 (the header is row 0 when there is one).
    pub row: u64,
    /// The error code.
    pub error: String,
}

/// What an import returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportBatchResult {
    /// The batch that was written; absent when no line was new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<ImportBatchId>,
    /// How many lines were new.
    pub new: u64,
    /// How many lines were already stored.
    pub duplicates: u64,
    /// The rows that could not be read (filled by L4).
    #[serde(default)]
    pub errors: Vec<RowError>,
    /// What the file was checked against: each difference from the declared row count and
    /// totals, or a note that completeness is unverified (AC15; filled by L4).
    #[serde(default)]
    pub controls: Vec<String>,
    /// The digest of exactly what the import would store; a Commit may name it to be sure it
    /// stores what its preview showed (C3; filled by L4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// Which statement lines a listing returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchState {
    /// Lines in no live match.
    Unmatched,
    /// Lines in a live match.
    Matched,
    /// Every line.
    All,
}

/// What `list_statement_lines` takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatementLineFilter {
    /// The bank account.
    pub bank_account: AccountId,
    /// Which lines.
    pub state: MatchState,
}

/// A stored statement line with its match state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatementLineView {
    /// The line.
    pub line_id: StatementLineId,
    /// Its date.
    pub date: Date,
    /// Its signed amount.
    pub amount: MoneyText,
    /// The description.
    pub description: String,
    /// The reference, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The rank among lines with an equal content key within its file, from 0.
    pub occurrence: u32,
    /// Whether a live match covers it.
    pub matched: bool,
    /// The live match that covers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_id: Option<MatchId>,
}

/// The days either side of a statement line date in which a candidate may lie
/// (the vault setting `match_window`, D-179).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MatchWindow(pub u32);

impl Default for MatchWindow {
    fn default() -> Self {
        MatchWindow(5)
    }
}

impl MatchWindow {
    /// Reads the stored text form: a whole number of days. Anything else is
    /// refused.
    pub fn from_setting(text: &str) -> Option<MatchWindow> {
        let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let canonical = text == "0" || !text.starts_with('0');
        if digits && canonical {
            text.parse::<u32>().ok().map(MatchWindow)
        } else {
            None
        }
    }

    /// The stored text form.
    pub fn to_setting(self) -> String {
        self.0.to_string()
    }
}

/// A criterion a candidate meets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Criterion {
    /// The amount equals the statement line's.
    Amount,
    /// The date lies within the window.
    Date,
    /// A line narrative of the document contains the reference (D-155).
    Reference,
}

/// A ledger posting on the bank account that may match a statement line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchCandidate {
    /// The posting.
    pub posting: PostingRef,
    /// The journal code of its document.
    pub journal_code: String,
    /// Its number in that journal.
    pub number: i64,
    /// The document's accounting date.
    pub date: Date,
    /// The posting's signed amount.
    pub amount: MoneyText,
    /// The criteria it meets.
    pub criteria: Vec<Criterion>,
}

/// What a person confirms: statement lines and ledger postings that belong
/// together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchInput {
    /// The statement lines.
    pub lines: Vec<StatementLineId>,
    /// The ledger postings.
    pub postings: Vec<PostingRef>,
}

/// A posting on the bank account, with what a candidate shows.
pub(crate) struct LedgerItem {
    pub(crate) reference: PostingRef,
    pub(crate) journal_code: String,
    pub(crate) number: i64,
    pub(crate) date: Date,
    pub(crate) amount_minor: i64,
    pub(crate) narratives: Vec<String>,
}

/// The ledger items of a bank account: its postings, reversals included.
pub(crate) fn bank_items(
    ledger: &(impl LedgerRead + ?Sized),
    bank: AccountId,
) -> Result<Vec<LedgerItem>, DocumentError> {
    let book = chart::book(ledger)?;
    let documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )?;
    let mut items = Vec::new();
    for document in documents {
        let narratives: Vec<String> = document
            .intent
            .lines
            .iter()
            .filter_map(|line| line.narrative.clone())
            .collect();
        for (index, posting) in document.intent.postings.iter().enumerate() {
            if posting.account_id != bank {
                continue;
            }
            let posting_index = u32::try_from(index).map_err(|_| LedgerError::ShapeInvalid)?;
            items.push(LedgerItem {
                reference: PostingRef {
                    document_id: document.document_id,
                    posting_index,
                },
                journal_code: document.journal_code.clone(),
                number: document.number,
                date: document.intent.header.dates.date,
                amount_minor: posting.amount_minor,
                narratives: narratives.clone(),
            });
        }
    }
    Ok(items)
}

/// The stored integer of an account id.
pub(crate) fn raw_account(id: AccountId) -> Result<i64, LedgerError> {
    id.to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)
}

/// The account id of a stored integer.
pub(crate) fn account_from_row(raw: i64) -> Result<AccountId, LedgerError> {
    raw.to_string().parse()
}

fn raw_document(id: DocumentId) -> Result<i64, LedgerError> {
    id.to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)
}

/// A match that no un-match row cancels.
pub(crate) struct LiveMatch {
    pub(crate) match_id: i64,
    pub(crate) lines: Vec<i64>,
    pub(crate) postings: Vec<(i64, i64)>,
}

pub(crate) fn live_matches(connection: &Connection) -> Result<Vec<LiveMatch>, DocumentError> {
    let mut statement = connection.prepare(
        "SELECT match_id FROM l2_match AS made WHERE made.cancels_match_id IS NULL \
         AND NOT EXISTS (SELECT 1 FROM l2_match AS gone WHERE gone.cancels_match_id = made.match_id) \
         ORDER BY match_id",
    )?;
    let ids: Vec<i64> = statement
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut lines: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut statement =
        connection.prepare("SELECT match_id, line_id FROM l2_match_line ORDER BY line_id")?;
    for row in statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))? {
        let (match_id, line_id) = row?;
        lines.entry(match_id).or_default().push(line_id);
    }
    let mut postings: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
    let mut statement = connection.prepare(
        "SELECT match_id, document_id, posting_index FROM l2_match_posting ORDER BY document_id, posting_index",
    )?;
    for row in statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })? {
        let (match_id, document, index) = row?;
        postings.entry(match_id).or_default().push((document, index));
    }
    Ok(ids
        .into_iter()
        .map(|match_id| LiveMatch {
            match_id,
            lines: lines.remove(&match_id).unwrap_or_default(),
            postings: postings.remove(&match_id).unwrap_or_default(),
        })
        .collect())
}

fn ensure_bank_account(
    ledger: &(impl LedgerRead + ?Sized),
    account: AccountId,
) -> Result<(), DocumentError> {
    let accounts = chart::list_accounts(ledger, &ChartFilter::default())?;
    let ok = accounts.iter().any(|candidate| {
        candidate.account_id == account
            && candidate.active
            && candidate.flags.contains(&AccountFlag::ControlBank)
    });
    if ok {
        Ok(())
    } else {
        Err(DocumentError::AccountNotBank)
    }
}

/// The content key of D-155: date, minor units, trimmed description and
/// reference (empty when absent) for one bank account.
type ContentKey = (String, i64, String, String);

/// Splits a file's lines into the new ones, with their occurrence index, and the
/// count of duplicates (D-155). Writes nothing.
fn classify(
    connection: &Connection,
    base: aurion_money::CurrencyCode,
    batch: &StatementLineBatch,
) -> Result<(Vec<(ContentKey, u32)>, u64), DocumentError> {
    let bank = raw_account(batch.bank_account)?;
    let mut seen: BTreeMap<ContentKey, u32> = BTreeMap::new();
    let mut fresh = Vec::new();
    let mut duplicates = 0_u64;
    for line in &batch.lines {
        if line.amount.currency != base.alpha3() {
            return Err(DocumentError::CurrencyMismatch);
        }
        let minor = aurion_money::parse(&line.amount)?.minor;
        let description = line.description.trim().to_owned();
        let reference = line.reference.as_deref().unwrap_or("").trim().to_owned();
        let key: ContentKey = (line.date.to_string(), minor, description, reference);
        let occurrence = {
            let count = seen.entry(key.clone()).or_insert(0);
            let rank = *count;
            *count += 1;
            rank
        };
        let exists: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM l2_statement_line WHERE bank_account_id = ?1 AND date = ?2 \
             AND amount_minor = ?3 AND description = ?4 AND reference = ?5 AND occurrence = ?6)",
            params![bank, key.0, key.1, key.2, key.3, occurrence],
            |row| row.get(0),
        )?;
        if exists {
            duplicates += 1;
        } else {
            fresh.push((key, occurrence));
        }
    }
    Ok((fresh, duplicates))
}

/// `l2.matching.preview_statement_lines`: how many of the file's lines would be
/// new and how many are stored already. Writes nothing.
///
/// Errors: `AccountNotBank`; `CurrencyMismatch`; the errors of parsing an amount.
pub fn preview_statement_lines(
    ledger: &(impl LedgerRead + ?Sized),
    batch: &StatementLineBatch,
) -> Result<ImportBatchResult, DocumentError> {
    ensure_bank_account(ledger, batch.bank_account)?;
    let base = chart::book(ledger)?.base_currency;
    let (fresh, duplicates) = classify(ledger.read_sql(), base, batch)?;
    Ok(ImportBatchResult {
        digest: None,
        batch_id: None,
        new: u64::try_from(fresh.len()).map_err(|_| LedgerError::ShapeInvalid)?,
        duplicates,
        errors: Vec::new(),
        controls: Vec::new(),
    })
}

/// `l2.matching.store_statement_lines` inside the caller's unit: de-duplicates
/// by content key plus occurrence index and stores the new lines as one import
/// batch with `IMPORT_COMMITTED`. A batch with no new line writes nothing.
///
/// Errors: `AccountNotBank`; `CurrencyMismatch`; the errors of parsing an amount.
pub fn store_statement_lines_in(
    unit: &mut UnitHandle<'_, '_>,
    batch: &StatementLineBatch,
    utc: UtcTimestamp,
) -> Result<ImportBatchResult, DocumentError> {
    ensure_bank_account(unit, batch.bank_account)?;
    let base = chart::book(unit)?.base_currency;
    let bank = raw_account(batch.bank_account)?;
    let (fresh, duplicates) = classify(unit.sql(), base, batch)?;
    if fresh.is_empty() {
        return Ok(ImportBatchResult {
            digest: None,
            batch_id: None,
            new: 0,
            duplicates,
            errors: Vec::new(),
            controls: Vec::new(),
        });
    }
    let new = u64::try_from(fresh.len()).map_err(|_| LedgerError::ShapeInvalid)?;
    unit.sql().execute(
        "INSERT INTO l2_import_batch (bank_account_id, source, new_lines) VALUES (?1, ?2, ?3)",
        params![
            bank,
            batch.source,
            i64::try_from(new).map_err(|_| LedgerError::ShapeInvalid)?
        ],
    )?;
    let batch_id = unit.sql().last_insert_rowid();
    for (key, occurrence) in &fresh {
        unit.sql().execute(
            "INSERT INTO l2_statement_line (batch_id, bank_account_id, date, amount_minor, description, \
             reference, occurrence) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![batch_id, bank, key.0, key.1, key.2, key.3, occurrence],
        )?;
    }
    let payload = json!({
        "batch": batch_id, "bank_account": bank, "source": batch.source, "new": new, "duplicates": duplicates,
    });
    unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("IMPORT_COMMITTED")?,
        object_ref: format!("import_batch:{batch_id}"),
        payload_digest: digest_of(&payload),
        utc,
    })?;
    Ok(ImportBatchResult {
        digest: None,
        batch_id: Some(ImportBatchId::from_row(batch_id)),
        new,
        duplicates,
        errors: Vec::new(),
        controls: Vec::new(),
    })
}

/// `l2.matching.store_statement_lines`: [`store_statement_lines_in`] in a unit of
/// its own.
pub fn store_statement_lines(
    ledger: &mut LedgerConnection,
    batch: &StatementLineBatch,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<ImportBatchResult, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        store_statement_lines_in(unit, batch, utc)
    })
}

struct StoredLine {
    line_id: i64,
    bank: i64,
    date: Date,
    amount_minor: i64,
    description: String,
    reference: String,
    occurrence: u32,
}

fn read_line(connection: &Connection, id: i64) -> Result<Option<StoredLine>, DocumentError> {
    let row = connection
        .query_row(
            "SELECT line_id, bank_account_id, date, amount_minor, description, reference, occurrence \
             FROM l2_statement_line WHERE line_id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, u32>(6)?,
                ))
            },
        )
        .optional()?;
    row.map(|(line_id, bank, date, amount_minor, description, reference, occurrence)| {
        Ok(StoredLine {
            line_id,
            bank,
            date: date.parse::<Date>().map_err(|_| {
                LedgerError::StorageFailed("an l2_ table holds an unreadable date".to_owned())
            })?,
            amount_minor,
            description,
            reference,
            occurrence,
        })
    })
    .transpose()
}

/// `l2.matching.list_statement_lines`: a bank account's lines with their match
/// state, in date and id order. Writes nothing.
pub fn list_statement_lines(
    ledger: &(impl LedgerRead + ?Sized),
    filter: &StatementLineFilter,
) -> Result<Vec<StatementLineView>, DocumentError> {
    let connection = ledger.read_sql();
    let base = chart::book(ledger)?.base_currency;
    let live = live_matches(connection)?;
    let mut matched: BTreeMap<i64, i64> = BTreeMap::new();
    for entry in &live {
        for line in &entry.lines {
            matched.insert(*line, entry.match_id);
        }
    }
    let mut statement = connection.prepare(
        "SELECT line_id FROM l2_statement_line WHERE bank_account_id = ?1 ORDER BY date, line_id",
    )?;
    let ids: Vec<i64> = statement
        .query_map([raw_account(filter.bank_account)?], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut views = Vec::new();
    for id in ids {
        let Some(line) = read_line(connection, id)? else {
            continue;
        };
        let live_match = matched.get(&line.line_id).copied();
        let keep = match filter.state {
            MatchState::All => true,
            MatchState::Matched => live_match.is_some(),
            MatchState::Unmatched => live_match.is_none(),
        };
        if !keep {
            continue;
        }
        views.push(StatementLineView {
            line_id: StatementLineId::from_row(line.line_id),
            date: line.date,
            amount: money_text(aurion_money::Money {
                minor: line.amount_minor,
                currency: base,
            }),
            description: line.description,
            reference: (!line.reference.is_empty()).then_some(line.reference),
            occurrence: line.occurrence,
            matched: live_match.is_some(),
            match_id: live_match.map(MatchId::from_row),
        });
    }
    Ok(views)
}

/// `l2.matching.statement_line`: one statement line with its match state (S36: the source record
/// of a proposal). Writes nothing.
///
/// Errors: `NotFound` for an unknown line.
pub fn statement_line(
    ledger: &(impl LedgerRead + ?Sized),
    line: StatementLineId,
) -> Result<StatementLineView, DocumentError> {
    let bank: Option<i64> = ledger
        .read_sql()
        .query_row(
            "SELECT bank_account_id FROM l2_statement_line WHERE line_id = ?1",
            [line.raw()],
            |row| row.get(0),
        )
        .optional()?;
    let bank = bank.ok_or(LedgerError::NotFound)?;
    let bank_account: AccountId = bank
        .to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)?;
    list_statement_lines(
        ledger,
        &StatementLineFilter {
            bank_account,
            state: MatchState::All,
        },
    )?
    .into_iter()
    .find(|view| view.line_id == line)
    .ok_or_else(|| LedgerError::NotFound.into())
}

/// `l2.matching.find_candidates`: the unmatched ledger postings on the line's
/// bank account whose amount equals the line's and whose date lies within the
/// window either side of the line's date, with the criteria each meets; the
/// reference criterion is met when a line narrative of the posting's document
/// contains the line's reference, both trimmed and upper-cased (D-155). The
/// result is an on-screen suggestion and writes nothing.
///
/// Errors: `NotFound` for an unknown line.
pub fn find_candidates(
    ledger: &(impl LedgerRead + ?Sized),
    line: StatementLineId,
    window: MatchWindow,
) -> Result<Vec<MatchCandidate>, DocumentError> {
    let connection = ledger.read_sql();
    let stored = read_line(connection, line.raw())?.ok_or(LedgerError::NotFound)?;
    let base = chart::book(ledger)?.base_currency;
    let taken: BTreeSet<(i64, i64)> = live_matches(connection)?
        .into_iter()
        .flat_map(|entry| entry.postings)
        .collect();
    let reference = stored.reference.trim().to_uppercase();
    let mut candidates = Vec::new();
    for item in bank_items(ledger, account_from_row(stored.bank)?)? {
        let key = (
            raw_document(item.reference.document_id)?,
            i64::from(item.reference.posting_index),
        );
        if taken.contains(&key) || item.amount_minor != stored.amount_minor {
            continue;
        }
        let apart = item.date.days_since(stored.date).abs();
        if apart > i64::from(window.0) {
            continue;
        }
        let mut criteria = vec![Criterion::Amount, Criterion::Date];
        if !reference.is_empty()
            && item
                .narratives
                .iter()
                .any(|narrative| narrative.trim().to_uppercase().contains(&reference))
        {
            criteria.push(Criterion::Reference);
        }
        candidates.push(MatchCandidate {
            posting: item.reference,
            journal_code: item.journal_code,
            number: item.number,
            date: item.date,
            amount: money_text(aurion_money::Money {
                minor: item.amount_minor,
                currency: base,
            }),
            criteria,
        });
    }
    Ok(candidates)
}

/// `l2.matching.confirm_match` inside the caller's unit: one insert-only match
/// row linking the lines to the postings, and `MATCH_MADE`. Only a human
/// command calls it.
///
/// Errors: `ShapeInvalid` for no line, no posting or lines of different bank
/// accounts; `NotFound` for an unknown line or a posting that is not on the
/// lines' bank account; `AlreadyMatched` when a line or posting is in a live
/// match; `AmountMismatch` when the lines and postings do not add up to the
/// same amount.
pub fn confirm_match_in(
    unit: &mut UnitHandle<'_, '_>,
    input: &MatchInput,
    utc: UtcTimestamp,
) -> Result<MatchId, DocumentError> {
    if input.lines.is_empty() || input.postings.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let mut lines = Vec::new();
    for id in &input.lines {
        if lines.iter().any(|line: &StoredLine| line.line_id == id.raw()) {
            return Err(LedgerError::ShapeInvalid.into());
        }
        lines.push(read_line(unit.sql(), id.raw())?.ok_or(LedgerError::NotFound)?);
    }
    let bank = lines[0].bank;
    if lines.iter().any(|line| line.bank != bank) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let items = bank_items(unit, account_from_row(bank)?)?;
    let mut posting_sum: i64 = 0;
    let mut keys = Vec::new();
    for reference in &input.postings {
        let key = (
            raw_document(reference.document_id)?,
            i64::from(reference.posting_index),
        );
        if keys.contains(&key) {
            return Err(LedgerError::ShapeInvalid.into());
        }
        let item = items
            .iter()
            .find(|item| item.reference == *reference)
            .ok_or(LedgerError::NotFound)?;
        posting_sum = posting_sum
            .checked_add(item.amount_minor)
            .ok_or(LedgerError::ShapeInvalid)?;
        keys.push(key);
    }
    let line_sum = lines.iter().try_fold(0_i64, |sum, line| {
        sum.checked_add(line.amount_minor)
    });
    let line_sum = line_sum.ok_or(LedgerError::ShapeInvalid)?;
    for entry in live_matches(unit.sql())? {
        let line_taken = lines.iter().any(|line| entry.lines.contains(&line.line_id));
        let posting_taken = keys.iter().any(|key| entry.postings.contains(key));
        if line_taken || posting_taken {
            return Err(DocumentError::AlreadyMatched);
        }
    }
    if line_sum != posting_sum {
        return Err(DocumentError::AmountMismatch);
    }
    let id: i64 = unit.sql().query_row(
        "SELECT COALESCE(MAX(match_id), 0) + 1 FROM l2_match",
        [],
        |row| row.get(0),
    )?;
    let payload = json!({
        "match": id,
        "lines": lines.iter().map(|line| line.line_id).collect::<Vec<_>>(),
        "postings": keys,
        "amount_minor": line_sum,
    });
    let appended = unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("MATCH_MADE")?,
        object_ref: format!("match:{id}"),
        payload_digest: digest_of(&payload),
        utc,
    })?;
    unit.sql().execute(
        "INSERT INTO l2_match (match_id, cancels_match_id, audit_seq) VALUES (?1, NULL, ?2)",
        params![id, appended.seq],
    )?;
    for line in &lines {
        unit.sql().execute(
            "INSERT INTO l2_match_line (match_id, line_id) VALUES (?1, ?2)",
            params![id, line.line_id],
        )?;
    }
    for (document, index) in &keys {
        unit.sql().execute(
            "INSERT INTO l2_match_posting (match_id, document_id, posting_index) VALUES (?1, ?2, ?3)",
            params![id, document, index],
        )?;
    }
    Ok(MatchId::from_row(id))
}

/// `l2.matching.confirm_match`: [`confirm_match_in`] in a unit of its own.
pub fn confirm_match(
    ledger: &mut LedgerConnection,
    input: &MatchInput,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MatchId, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        confirm_match_in(unit, input, utc)
    })
}

/// `l2.matching.unmatch` inside the caller's unit: a new row that cancels the
/// match, and `MATCH_REMOVED`; the lines and postings are free again. No row is
/// ever edited or deleted.
///
/// Errors: `NotMatched` for an unknown match, one that is itself an un-match, or
/// one already cancelled; `ReconciliationFinalised` when a finalised
/// reconciliation recorded the match.
pub fn unmatch_in(
    unit: &mut UnitHandle<'_, '_>,
    target: MatchId,
    utc: UtcTimestamp,
) -> Result<MatchId, DocumentError> {
    let row: Option<Option<i64>> = unit
        .sql()
        .query_row(
            "SELECT cancels_match_id FROM l2_match WHERE match_id = ?1",
            [target.raw()],
            |row| row.get(0),
        )
        .optional()?;
    if row != Some(None) {
        return Err(DocumentError::NotMatched);
    }
    let cancelled: bool = unit.sql().query_row(
        "SELECT EXISTS (SELECT 1 FROM l2_match WHERE cancels_match_id = ?1)",
        [target.raw()],
        |row| row.get(0),
    )?;
    if cancelled {
        return Err(DocumentError::NotMatched);
    }
    let finalised: bool = unit.sql().query_row(
        "SELECT EXISTS (SELECT 1 FROM l2_reconciliation_match AS recorded \
         JOIN l2_reconciliation AS reconciliation USING (reconciliation_id) \
         WHERE recorded.match_id = ?1 AND reconciliation.state = 'finalised' \
         AND NOT EXISTS (SELECT 1 FROM l2_reconciliation_supersession AS link \
         WHERE link.earlier_id = reconciliation.reconciliation_id))",
        [target.raw()],
        |row| row.get(0),
    )?;
    if finalised {
        return Err(DocumentError::ReconciliationFinalised);
    }
    let id: i64 = unit.sql().query_row(
        "SELECT COALESCE(MAX(match_id), 0) + 1 FROM l2_match",
        [],
        |row| row.get(0),
    )?;
    let payload = json!({ "match": id, "cancels": target.raw() });
    let appended = unit.append_audit(&AuditEventDraft {
        action: AuditAction::new("MATCH_REMOVED")?,
        object_ref: format!("match:{id}"),
        payload_digest: digest_of(&payload),
        utc,
    })?;
    unit.sql().execute(
        "INSERT INTO l2_match (match_id, cancels_match_id, audit_seq) VALUES (?1, ?2, ?3)",
        params![id, target.raw(), appended.seq],
    )?;
    Ok(MatchId::from_row(id))
}

/// `l2.matching.unmatch`: [`unmatch_in`] in a unit of its own.
pub fn unmatch(
    ledger: &mut LedgerConnection,
    target: MatchId,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MatchId, DocumentError> {
    with_unit(ledger, actor, LayerTag::L2, |unit| {
        unmatch_in(unit, target, utc)
    })
}

/// A statement line read for coding: its bank account, date and signed amount.
pub(crate) struct LineFacts {
    pub(crate) bank: AccountId,
    pub(crate) date: Date,
    pub(crate) amount_minor: i64,
    pub(crate) description: String,
    pub(crate) matched: bool,
}

pub(crate) fn line_facts(
    ledger: &(impl LedgerRead + ?Sized),
    line: StatementLineId,
) -> Result<LineFacts, DocumentError> {
    let connection = ledger.read_sql();
    let stored = read_line(connection, line.raw())?.ok_or(LedgerError::NotFound)?;
    let matched = live_matches(connection)?
        .iter()
        .any(|entry| entry.lines.contains(&stored.line_id));
    Ok(LineFacts {
        bank: account_from_row(stored.bank)?,
        date: stored.date,
        amount_minor: stored.amount_minor,
        description: stored.description,
        matched,
    })
}
