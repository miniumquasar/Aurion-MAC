//! Continuous audit (v1): eight fixed tests run over the posted journals of a range of dates. A
//! journal that fails one is held until a person marks it reviewed, with a reason held beside
//! the books. Nothing here posts, drafts or changes a document. A review adds a version; none is
//! edited.

use std::collections::{BTreeMap, BTreeSet};

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{AccountFlag, AccountId, ChartFilter, book, list_accounts};
use aurion_l1_ledger::journal::CLOSING_JOURNAL;
use aurion_l1_ledger::posting::{
    DateRange, DocumentFilter, DocumentId, DocumentType, DocumentView, LayerTag, PostingLine,
    list_documents, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session, list_users};
use aurion_money::{CurrencyCode, Money};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::money;
use crate::proposal::{ProposalError, add, digest_of, refused};

/// The most journals one run tests.
const MAX_TESTED: usize = 2000;

/// The tests: id, name and what each looks for.
const TESTS: [(&str, &str, &str); 8] = [
    (
        "weekend",
        "Recorded on a weekend",
        "The journal was posted on a Saturday or a Sunday.",
    ),
    (
        "after_lock",
        "Posted behind a lock",
        "The journal is dated in a period that was already locked or closed when it was posted.",
    ),
    (
        "round_thousand",
        "Round thousands",
        "The amount of the journal is a whole number of thousands.",
    ),
    (
        "manual_control",
        "Manual journal on a tax or control account",
        "A manual journal posts to the receivables, payables or tax control account.",
    ),
    (
        "duplicate",
        "Possible duplicate",
        "Another journal within three days has the same accounts and amounts.",
    ),
    (
        "self_reversed",
        "Posted and reversed by the same person",
        "The person who posted the journal also reversed it.",
    ),
    (
        "thin_narrative",
        "Narrative missing or short",
        "The narrative is missing or shorter than four characters.",
    ),
    (
        "back_dated",
        "Back-dated over thirty days",
        "The journal is dated more than thirty days before the day it was posted.",
    ),
];

/// `journal_audit`: the range of dates, each `YYYY-MM-DD`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct JournalAuditArgs {
    /// The first date; absent, with `to`, means the month of today.
    #[serde(default)]
    pub from: Option<String>,
    /// The last date.
    #[serde(default)]
    pub to: Option<String>,
}

/// One test and how many journals it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditTestView {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// What it looks for, one sentence.
    pub sentence: String,
    /// The journals that fail it.
    pub held: u32,
}

/// The current review of a held journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditReview {
    /// Its version, from 1.
    pub version: u32,
    /// The reason.
    pub reason: String,
    /// The name of the user who reviewed it.
    pub reviewed_by: String,
    /// When it was reviewed.
    pub reviewed_at: String,
}

/// One journal that fails at least one test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HeldEntry {
    /// The posted document, decimal text.
    pub document_id: String,
    /// Its journal code and number.
    pub reference: String,
    /// Its accounting date.
    pub date: String,
    /// The sum of its debits.
    pub amount: String,
    /// The name of the user who posted it.
    pub posted_by: String,
    /// The ids of the tests it fails, in the order of the tests.
    pub tests: Vec<String>,
    /// The current review, when there is one.
    pub review: Option<AuditReview>,
}

/// The answer of `journal_audit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct JournalAuditView {
    /// The first date tested.
    pub from: String,
    /// The last date tested.
    pub to: String,
    /// The eight tests, each with its count.
    pub tests: Vec<AuditTestView>,
    /// The held journals, by date and then document.
    pub entries: Vec<HeldEntry>,
    /// The journals tested.
    pub tested: u32,
    /// Those held.
    pub held: u32,
    /// The held journals with a review.
    pub reviewed: u32,
    /// The held journals without one.
    pub open: u32,
    /// Whether the range held more journals than one run tests.
    pub truncated: bool,
}

/// `review_audit_entry`: why a held journal is in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ReviewAuditEntryArgs {
    /// The posted document, decimal text.
    pub document_id: String,
    /// The reason; it may not be blank.
    pub reason: String,
}

/// The answer of `review_audit_entry`: the version that is now current.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditEntryReviewedView {
    /// The posted document, decimal text.
    pub document_id: String,
    /// The current version, from 1.
    pub version: u32,
    /// When that version was saved.
    pub reviewed_at: String,
}

/// The postings of a document summed per account, zeros dropped, in account order.
type Legs = Vec<(AccountId, i64)>;

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

fn count(size: usize) -> u32 {
    u32::try_from(size).unwrap_or(u32::MAX)
}

/// Whether a UTC date is a Saturday or a Sunday. 2001-01-01 was a Monday.
fn weekend(recorded: Date) -> bool {
    Date::from_ymd(2001, 1, 1)
        .is_some_and(|monday| recorded.days_since(monday).rem_euclid(7) >= 5)
}

/// Whether a journal dated `date` was recorded after a lock or a close that covers that date.
fn after_lock(date: Date, recorded: UtcTimestamp, cutoffs: &[(Date, UtcTimestamp)]) -> bool {
    cutoffs
        .iter()
        .any(|(through, at)| date <= *through && *at < recorded)
}

/// Whether an amount is a positive whole number of thousands of the currency's unit.
fn round_thousand(amount_minor: i64, exponent: u8) -> bool {
    amount_minor > 0
        && 10_i128
            .checked_pow(u32::from(exponent))
            .is_some_and(|unit| i128::from(amount_minor) % (1000 * unit) == 0)
}

/// Whether a narrative is missing or under four characters.
fn thin_narrative(text: &str) -> bool {
    text.trim().chars().count() < 4
}

/// Whether a journal is dated more than thirty days before the day it was recorded.
fn back_dated(date: Date, recorded: Date) -> bool {
    recorded.days_since(date) > 30
}

/// For each document, whether another has the same legs and a date at most three days away.
/// Empty legs match nothing: the caller passes them for a document that is out of the test.
fn duplicates(documents: &[(Date, Legs)]) -> Vec<bool> {
    let mut groups: BTreeMap<&Legs, Vec<(Date, usize)>> = BTreeMap::new();
    for (at, (date, legs)) in documents.iter().enumerate() {
        if !legs.is_empty() {
            groups.entry(legs).or_default().push((*date, at));
        }
    }
    let mut found = vec![false; documents.len()];
    for mut group in groups.into_values() {
        group.sort_unstable();
        // In date order, a pair within three days is next to a pair within three days.
        for pair in group.windows(2) {
            if let [(earlier, first), (later, second)] = pair
                && later.days_since(*earlier) <= 3
            {
                for at in [*first, *second] {
                    if let Some(flag) = found.get_mut(at) {
                        *flag = true;
                    }
                }
            }
        }
    }
    found
}

fn legs_of(postings: &[PostingLine], currency: CurrencyCode) -> Result<Legs, ProposalError> {
    let mut sums: BTreeMap<AccountId, Money> = BTreeMap::new();
    for posting in postings {
        let amount = Money {
            minor: posting.amount_minor,
            currency,
        };
        let sum = match sums.get(&posting.account_id) {
            Some(sum) => aurion_money::add(*sum, amount).map_err(money)?,
            None => amount,
        };
        sums.insert(posting.account_id, sum);
    }
    Ok(sums
        .into_iter()
        .filter(|(_, sum)| sum.minor != 0)
        .map(|(account, sum)| (account, sum.minor))
        .collect())
}

/// A posted document's reference: its journal code, its fiscal-year prefix when it has one and
/// its number, as `SJ-12` or `SJ-FY30-12`.
pub(super) fn reference(document: &DocumentView) -> String {
    let prefix = document
        .number_prefix
        .as_ref()
        .map(|prefix| format!("{prefix}-"))
        .unwrap_or_default();
    format!("{}-{prefix}{}", document.journal_code, document.number)
}

pub(super) fn name_of(names: &BTreeMap<String, String>, user: &str) -> String {
    names
        .get(user)
        .cloned()
        .unwrap_or_else(|| format!("User {user}"))
}

/// `journal_audit`: the journals of a range of dates that fail one of the eight tests, each with
/// its current review. `names` is the name of each user by id. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for one date without the other, a date that does not read, dates out of order
/// or more than 365 days apart; kernel errors.
pub fn journal_audit(
    ledger: &LedgerConnection,
    input: &JournalAuditArgs,
    today: Date,
    names: &BTreeMap<String, String>,
) -> Result<JournalAuditView, ProposalError> {
    let (from, to) = match (&input.from, &input.to) {
        (None, None) => (today.month_start(), today.month_end()),
        (Some(from), Some(to)) => (
            from.parse::<Date>().map_err(shape)?,
            to.parse::<Date>().map_err(shape)?,
        ),
        _ => return Err(LedgerError::ShapeInvalid.into()),
    };
    if from > to || to.days_since(from) > 365 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let book = book(ledger)?;
    let book_key = book.book_id.to_string().parse::<i64>().map_err(shape)?;
    let (from_text, to_text) = (from.to_string(), to.to_string());

    // Three days more each way, so a duplicate across the edge of the range is seen.
    // shortcut: the read is bounded only by the range; give list_documents a LIMIT if needed.
    let mut documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: Some(DateRange {
                start: from.add_days(-3).unwrap_or(from),
                end: to.add_days(3).unwrap_or(to),
            }),
        },
    )?;
    documents.sort_by_key(|document| (document.intent.header.dates.date, document.document_id));

    let controls: BTreeSet<AccountId> = list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .filter(|account| {
            [
                AccountFlag::ControlAr,
                AccountFlag::ControlAp,
                AccountFlag::ControlTax,
            ]
            .iter()
            .any(|flag| account.flags.contains(flag))
        })
        .map(|account| account.account_id)
        .collect();

    let connection = ledger.read_sql();
    let cutoffs: Vec<(Date, UtcTimestamp)> = {
        let mut statement = connection.prepare(
            "SELECT lock.lock_date, event.utc FROM l1_lock_date_version lock \
             JOIN l1_audit_event event ON event.seq = lock.audit_seq WHERE lock.book_id = ?1 \
             UNION ALL \
             SELECT year.end_date, event.utc FROM l1_year_close closed \
             JOIN l1_fiscal_year year ON year.fiscal_year_id = closed.fiscal_year_id \
             JOIN l1_audit_event event ON event.seq = closed.audit_seq \
             WHERE closed.kind = 'close' AND year.book_id = ?1",
        )?;
        let rows = statement
            .query_map([book_key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.iter()
            .map(|(through, at)| Ok((through.parse()?, at.parse()?)))
            .collect::<Result<_, LedgerError>>()?
    };
    let self_reversed: BTreeSet<String> = {
        let mut statement = connection.prepare(
            "SELECT o.document_id FROM l1_document o \
             JOIN l1_document r ON r.reverses_document_id = o.document_id \
             WHERE r.approved_by = o.approved_by AND o.book_id = ?1 \
             AND o.date >= ?2 AND o.date <= ?3",
        )?;
        statement
            .query_map(params![book_key, from_text, to_text], |row| {
                Ok(row.get::<_, i64>(0)?.to_string())
            })?
            .collect::<Result<_, _>>()?
    };
    // One read; a later version of a document overwrites the earlier one.
    let mut reviews: BTreeMap<String, AuditReview> = BTreeMap::new();
    {
        let mut statement = connection.prepare(
            "SELECT document_id, version, reason, reviewed_by, reviewed_at FROM l5_audit_review \
             ORDER BY document_id, version",
        )?;
        let found = statement.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?.to_string(),
                AuditReview {
                    version: row.get(1)?,
                    reason: row.get(2)?,
                    reviewed_by: row.get(3)?,
                    reviewed_at: row.get(4)?,
                },
            ))
        })?;
        for row in found {
            let (document_id, review) = row?;
            reviews.insert(document_id, review);
        }
    }

    // A reversal and a reversed document carry no legs, so neither is a duplicate.
    let legs = documents
        .iter()
        .map(|document| {
            let header = &document.intent.header;
            let legs = if header.reversal || document.reversed_by.is_some() {
                Vec::new()
            } else {
                legs_of(&document.intent.postings, book.base_currency)?
            };
            Ok((header.dates.date, legs))
        })
        .collect::<Result<Vec<_>, ProposalError>>()?;
    let duplicate = duplicates(&legs);

    let exponent = book.base_currency.exponent();
    let inside = |date: Date| from <= date && date <= to;
    let in_range = documents
        .iter()
        .filter(|document| inside(document.intent.header.dates.date))
        .count();
    let mut held_by_test = [0_u32; TESTS.len()];
    let mut entries = Vec::new();
    let tested = documents
        .iter()
        .zip(&duplicate)
        .filter(|(document, _)| inside(document.intent.header.dates.date))
        .take(MAX_TESTED);
    for (document, duplicate) in tested {
        let header = &document.intent.header;
        let date = header.dates.date;
        let recorded = document.provenance.approved_at;
        let document_id = document.document_id.to_string();
        let mut amount = Money {
            minor: 0,
            currency: book.base_currency,
        };
        for posting in &document.intent.postings {
            if posting.amount_minor > 0 {
                let debit = Money {
                    minor: posting.amount_minor,
                    currency: book.base_currency,
                };
                amount = aurion_money::add(amount, debit).map_err(money)?;
            }
        }
        // In the order of TESTS. The year-end close is posted as its own lock is made.
        let failed = [
            weekend(recorded.date()),
            document.journal_code != CLOSING_JOURNAL && after_lock(date, recorded, &cutoffs),
            round_thousand(amount.minor, exponent),
            header.document_type == DocumentType::ManualJournal
                && document
                    .intent
                    .postings
                    .iter()
                    .any(|posting| controls.contains(&posting.account_id)),
            *duplicate,
            self_reversed.contains(&document_id),
            thin_narrative(&header.narrative),
            back_dated(date, recorded.date()),
        ];
        let mut tests = Vec::new();
        for ((id, _, _), (failed, held)) in
            TESTS.iter().zip(failed.iter().zip(held_by_test.iter_mut()))
        {
            if *failed {
                *held += 1;
                tests.push((*id).to_owned());
            }
        }
        if tests.is_empty() {
            continue;
        }
        entries.push(HeldEntry {
            reference: reference(document),
            date: date.to_string(),
            amount: money_text(amount).text,
            posted_by: name_of(names, &document.provenance.approved_by.to_string()),
            tests,
            review: reviews.remove(&document_id).map(|review| AuditReview {
                reviewed_by: name_of(names, &review.reviewed_by),
                ..review
            }),
            document_id,
        });
    }
    let reviewed = entries
        .iter()
        .filter(|entry| entry.review.is_some())
        .count();
    Ok(JournalAuditView {
        from: from_text,
        to: to_text,
        tests: TESTS
            .iter()
            .zip(held_by_test)
            .map(|((id, name, sentence), held)| AuditTestView {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
                sentence: (*sentence).to_owned(),
                held,
            })
            .collect(),
        tested: count(in_range.min(MAX_TESTED)),
        held: count(entries.len()),
        reviewed: count(reviewed),
        open: count(entries.len() - reviewed),
        truncated: in_range > MAX_TESTED,
        entries,
    })
}

/// `review_audit_entry`: a person's reason why a journal is in order, as a new version.
/// `MASTER_DATA_CHANGED`. The journal itself is not touched.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number; `NotFound` for a document the book does not
/// hold; `ReasonRequired` for a blank reason. Nothing is written on a refusal.
pub fn review_audit_entry(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &ReviewAuditEntryArgs,
    utc: UtcTimestamp,
) -> Result<AuditEntryReviewedView, ProposalError> {
    let document = input
        .document_id
        .parse::<DocumentId>()
        .map_err(shape)?
        .to_string();
    let document_key = document.parse::<i64>().map_err(shape)?;
    let book_key = book(&*ledger)?
        .book_id
        .to_string()
        .parse::<i64>()
        .map_err(shape)?;
    // shortcut: a document that is not held may be reviewed too; rerun its tests here if needed.
    let known = ledger
        .read_sql()
        .query_row(
            "SELECT 1 FROM l1_document WHERE document_id = ?1 AND book_id = ?2",
            params![document_key, book_key],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    if known.is_none() {
        return Err(ProposalError::NotFound);
    }
    let reason = input.reason.trim();
    if reason.is_empty() {
        return Err(ProposalError::ReasonRequired);
    }
    let reviewed_at = utc.to_string();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let version: u32 = unit.sql().query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM l5_audit_review WHERE document_id = ?1",
            [document_key],
            |row| row.get(0),
        )?;
        unit.sql().execute(
            "INSERT INTO l5_audit_review (document_id, version, reason, reviewed_by, reviewed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                document_key,
                version,
                reason,
                actor.user_id().to_string(),
                reviewed_at
            ],
        )?;
        let payload = json!({ "version": version, "reason": digest_of(&json!(reason)) });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("audit_review:{document}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(AuditEntryReviewedView {
            document_id: document.clone(),
            version,
            reviewed_at: reviewed_at.clone(),
        })
    })
}

/// The name of each user by id.
pub(super) fn user_names(session: &Session) -> Result<BTreeMap<String, String>, CommandError> {
    Ok(list_users(session)?
        .into_iter()
        .map(|user| (user.user_id.to_string(), user.name))
        .collect())
}

fn audit_command(
    session: &mut Session,
    arguments: JournalAuditArgs,
    clock: &dyn Clock,
) -> Result<JournalAuditView, CommandError> {
    let names = user_names(session)?;
    journal_audit(session.connection(), &arguments, clock.now().date(), &names).map_err(refused)
}

fn review_command(
    session: &mut Session,
    arguments: ReviewAuditEntryArgs,
    clock: &dyn Clock,
) -> Result<AuditEntryReviewedView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    review_audit_entry(ledger, actor, &arguments, utc).map_err(refused)
}

/// Registers the two continuous audit commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_journal_audit(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::JournalAudit,
        &[Role::Owner, Role::Reviewer],
        audit_command,
    )?;
    add(
        commands,
        CommandName::ReviewAuditEntry,
        &[Role::Owner, Role::Reviewer],
        review_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().expect("a date")
    }

    fn at(text: &str) -> UtcTimestamp {
        text.parse().expect("an instant")
    }

    #[test]
    fn journal_audit_tests_hold() {
        assert!(weekend(day("2026-12-12")));
        assert!(!weekend(day("2026-12-11")));

        let cutoffs = [(day("2026-03-31"), at("2026-05-01T09:00:00Z"))];
        let recorded = at("2026-05-02T09:00:00Z");
        assert!(after_lock(day("2026-03-31"), recorded, &cutoffs));
        assert!(!after_lock(day("2026-04-01"), recorded, &cutoffs));

        assert!(round_thousand(300_000, 2));
        assert!(!round_thousand(300_001, 2));
        assert!(!round_thousand(0, 2));

        assert!(!back_dated(day("2026-01-01"), day("2026-01-31")));
        assert!(back_dated(day("2026-01-01"), day("2026-02-01")));

        let account = |text: &str| text.parse::<AccountId>().expect("an account");
        let legs: Legs = vec![(account("1"), 500), (account("2"), -500)];
        let documents = [
            (day("2026-01-01"), legs.clone()),
            (day("2026-01-04"), legs.clone()),
            (day("2026-01-08"), legs),
        ];
        assert_eq!(duplicates(&documents), [true, true, false]);
    }
}
