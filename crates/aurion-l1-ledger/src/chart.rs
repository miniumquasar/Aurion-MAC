//! L1 `chart`: the book and its accounts, each account with its version
//! history (D-102).
//!
//! An account is never deleted: it is deactivated. Every save inserts a new
//! version row and writes one `MASTER_DATA_CHANGED` audit row that binds the
//! digests of the version before and the version after (INV-L16).

use std::collections::BTreeSet;

use aurion_money::CurrencyCode;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::audit::{self, AuditAction, AuditEventDraft, HumanActor, MasterDataReceipt};
use crate::canonical::{Canonical, ObjectBuilder};
use crate::ids::opaque_id;
use crate::journal::{
    BANK_JOURNAL_PREFIX, CLOSING_JOURNAL, GENERAL_JOURNAL, OPENING_JOURNAL, PURCHASE_JOURNAL,
    SALES_JOURNAL,
};
use crate::period::LedgerPolicy;
use crate::posting::BookId;
use crate::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};

mod tracking;
pub use tracking::{
    TrackingCategory, TrackingCategoryId, TrackingInput, TrackingValue, TrackingValueId,
    list_tracking, save_tracking,
};

opaque_id!(
    /// The id of an account.
    AccountId
);

/// The input of `create_book`: the entity's name and the base currency,
/// which is fixed for the book's life.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookSpec {
    /// The name of the one entity.
    pub entity_name: String,
    /// The base currency of the one book.
    pub base_currency: CurrencyCode,
}

/// The one book of a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    /// The book's id.
    pub book_id: BookId,
    /// The name of the entity the book belongs to.
    pub entity_name: String,
    /// The base currency, fixed for the book's life.
    pub base_currency: CurrencyCode,
}

/// The five account types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountType {
    /// An asset.
    Asset,
    /// A liability.
    Liability,
    /// Equity.
    Equity,
    /// Income.
    Income,
    /// An expense.
    Expense,
}

/// A flag of an account. An account carries at most one of the four control
/// kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountFlag {
    /// The receivables control account; one active per book.
    ControlAr,
    /// The payables control account; one active per book.
    ControlAp,
    /// A tax control account.
    ControlTax,
    /// A bank account. It creates no journal before S06.
    ControlBank,
    /// A suspense account.
    Suspense,
    /// The retained-earnings account; Equity only.
    RetainedEarnings,
    /// Restricted equity; Equity only.
    RestrictedEquity,
}

/// The neutral analysis class of an account (D-125). Read only by L6, from
/// S40.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisClass {
    /// `cash`
    Cash,
    /// `trade_receivables`
    TradeReceivables,
    /// `inventory`
    Inventory,
    /// `other_current_assets`
    OtherCurrentAssets,
    /// `non_current_assets`
    NonCurrentAssets,
    /// `trade_payables`
    TradePayables,
    /// `other_current_liabilities`
    OtherCurrentLiabilities,
    /// `non_current_liabilities`
    NonCurrentLiabilities,
    /// `equity`
    Equity,
    /// `revenue`
    Revenue,
    /// `cost_of_sales`
    CostOfSales,
    /// `operating_expenses`
    OperatingExpenses,
    /// `finance_costs`
    FinanceCosts,
    /// `tax_expense`
    TaxExpense,
    /// `other_income`
    OtherIncome,
}

/// The input of `save_account`. Without an `account_id` the save creates an
/// account; with one it adds a version to that account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountInput {
    /// The account to change; absent to create one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<AccountId>,
    /// The account code, unique in the book.
    pub code: String,
    /// The account name.
    pub name: String,
    /// The name in an alternate language (metadata).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_name: Option<String>,
    /// The account type.
    #[serde(rename = "type")]
    pub account_type: AccountType,
    /// The flags.
    #[serde(default)]
    pub flags: BTreeSet<AccountFlag>,
    /// The neutral analysis class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis_class: Option<AnalysisClass>,
    /// Whether the account accepts postings.
    pub active: bool,
}

/// An account as it is now: its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    /// The account's id.
    pub account_id: AccountId,
    /// The account code, unique in the book.
    pub code: String,
    /// The account name.
    pub name: String,
    /// The name in an alternate language (metadata).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_name: Option<String>,
    /// The account type.
    #[serde(rename = "type")]
    pub account_type: AccountType,
    /// The flags.
    #[serde(default)]
    pub flags: BTreeSet<AccountFlag>,
    /// The neutral analysis class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis_class: Option<AnalysisClass>,
    /// Whether the account accepts postings.
    pub active: bool,
}

/// Which accounts `list_accounts` returns: every account when all three
/// fields are absent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartFilter {
    /// Only accounts of this type.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub account_type: Option<AccountType>,
    /// Only accounts that carry every one of these flags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<BTreeSet<AccountFlag>>,
    /// Only active accounts, or only inactive ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

impl AccountType {
    /// The stored and canonical name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            AccountType::Asset => "asset",
            AccountType::Liability => "liability",
            AccountType::Equity => "equity",
            AccountType::Income => "income",
            AccountType::Expense => "expense",
        }
    }

    fn from_stored(text: &str) -> Option<AccountType> {
        [
            AccountType::Asset,
            AccountType::Liability,
            AccountType::Equity,
            AccountType::Income,
            AccountType::Expense,
        ]
        .into_iter()
        .find(|account_type| account_type.as_str() == text)
    }
}

/// The four control kinds, with the name each is stored under.
const CONTROL_KINDS: [(AccountFlag, &str); 4] = [
    (AccountFlag::ControlAr, "ar"),
    (AccountFlag::ControlAp, "ap"),
    (AccountFlag::ControlTax, "tax"),
    (AccountFlag::ControlBank, "bank"),
];

/// The control kinds of which a book holds one active account.
const SINGLE_CONTROL_KINDS: [&str; 2] = ["ar", "ap"];

const ANALYSIS_CLASSES: [(AnalysisClass, &str); 15] = [
    (AnalysisClass::Cash, "cash"),
    (AnalysisClass::TradeReceivables, "trade_receivables"),
    (AnalysisClass::Inventory, "inventory"),
    (AnalysisClass::OtherCurrentAssets, "other_current_assets"),
    (AnalysisClass::NonCurrentAssets, "non_current_assets"),
    (AnalysisClass::TradePayables, "trade_payables"),
    (
        AnalysisClass::OtherCurrentLiabilities,
        "other_current_liabilities",
    ),
    (
        AnalysisClass::NonCurrentLiabilities,
        "non_current_liabilities",
    ),
    (AnalysisClass::Equity, "equity"),
    (AnalysisClass::Revenue, "revenue"),
    (AnalysisClass::CostOfSales, "cost_of_sales"),
    (AnalysisClass::OperatingExpenses, "operating_expenses"),
    (AnalysisClass::FinanceCosts, "finance_costs"),
    (AnalysisClass::TaxExpense, "tax_expense"),
    (AnalysisClass::OtherIncome, "other_income"),
];

impl AnalysisClass {
    fn as_str(self) -> &'static str {
        ANALYSIS_CLASSES
            .iter()
            .find(|(class, _)| *class == self)
            .map_or("", |(_, name)| name)
    }

    fn from_stored(text: &str) -> Option<AnalysisClass> {
        ANALYSIS_CLASSES
            .iter()
            .find(|(_, name)| *name == text)
            .map(|(class, _)| *class)
    }
}

/// One row of `l1_account_version`: the record whose canonical JSON the
/// before and after digests are taken over.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VersionRow {
    account_id: i64,
    version: i64,
    code: String,
    name: String,
    alt_name: Option<String>,
    account_type: AccountType,
    control_kind: Option<&'static str>,
    suspense: bool,
    retained_earnings: bool,
    restricted_equity: bool,
    analysis_class: Option<AnalysisClass>,
    active: bool,
}

const VERSION_COLUMNS: &str = "account_id, version, code, name, alt_name, account_type, \
     control_kind, suspense, retained_earnings, restricted_equity, analysis_class, active";

/// The newest version of every account.
const CURRENT_VERSIONS: &str = "SELECT account_id, version, code, name, alt_name, account_type, \
     control_kind, suspense, retained_earnings, restricted_equity, analysis_class, active \
     FROM l1_account_version AS newest \
     WHERE version = (SELECT MAX(version) FROM l1_account_version \
                      WHERE account_id = newest.account_id)";

/// A stored value outside its closed list: the file is not one this kernel
/// wrote.
fn corrupt(what: &str) -> LedgerError {
    LedgerError::StorageFailed(format!("l1_account_version holds an unknown {what}"))
}

impl VersionRow {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<VersionRow, LedgerError>> {
        let account_type: String = row.get(5)?;
        let control_kind: Option<String> = row.get(6)?;
        let analysis_class: Option<String> = row.get(10)?;
        let Some(account_type) = AccountType::from_stored(&account_type) else {
            return Ok(Err(corrupt("account type")));
        };
        let control_kind = match control_kind {
            None => None,
            Some(stored) => match CONTROL_KINDS.iter().find(|(_, name)| *name == stored) {
                Some((_, name)) => Some(*name),
                None => return Ok(Err(corrupt("control kind"))),
            },
        };
        let analysis_class = match analysis_class {
            None => None,
            Some(stored) => match AnalysisClass::from_stored(&stored) {
                Some(class) => Some(class),
                None => return Ok(Err(corrupt("analysis class"))),
            },
        };
        Ok(Ok(VersionRow {
            account_id: row.get(0)?,
            version: row.get(1)?,
            code: row.get(2)?,
            name: row.get(3)?,
            alt_name: row.get(4)?,
            account_type,
            control_kind,
            suspense: row.get(7)?,
            retained_earnings: row.get(8)?,
            restricted_equity: row.get(9)?,
            analysis_class,
            active: row.get(11)?,
        }))
    }

    /// The canonical JSON of the row; NULL columns are left out.
    fn canonical(&self) -> Canonical {
        ObjectBuilder::new()
            .text("account_id", self.account_id.to_string())
            .integer("version", self.version)
            .text("code", self.code.clone())
            .text("name", self.name.clone())
            .optional_text("alt_name", self.alt_name.clone())
            .text("type", self.account_type.as_str())
            .optional_text("control_kind", self.control_kind)
            .flag("suspense", self.suspense)
            .flag("retained_earnings", self.retained_earnings)
            .flag("restricted_equity", self.restricted_equity)
            .optional_text(
                "analysis_class",
                self.analysis_class.map(AnalysisClass::as_str),
            )
            .flag("active", self.active)
            .build()
    }

    fn flags(&self) -> BTreeSet<AccountFlag> {
        let mut flags = BTreeSet::new();
        if let Some(kind) = self.control_kind {
            flags.extend(
                CONTROL_KINDS
                    .iter()
                    .filter(|(_, name)| *name == kind)
                    .map(|(flag, _)| *flag),
            );
        }
        if self.suspense {
            flags.insert(AccountFlag::Suspense);
        }
        if self.retained_earnings {
            flags.insert(AccountFlag::RetainedEarnings);
        }
        if self.restricted_equity {
            flags.insert(AccountFlag::RestrictedEquity);
        }
        flags
    }

    fn into_account(self) -> Account {
        let flags = self.flags();
        Account {
            account_id: AccountId(self.account_id),
            code: self.code,
            name: self.name,
            alt_name: self.alt_name,
            account_type: self.account_type,
            flags,
            analysis_class: self.analysis_class,
            active: self.active,
        }
    }
}

/// The newest version of one account, when the account exists.
fn current_version(
    connection: &Connection,
    account_id: AccountId,
) -> Result<Option<VersionRow>, LedgerError> {
    connection
        .query_row(
            &format!(
                "SELECT {VERSION_COLUMNS} FROM l1_account_version \
                 WHERE account_id = ?1 ORDER BY version DESC LIMIT 1"
            ),
            [account_id.0],
            VersionRow::read,
        )
        .optional()?
        .transpose()
}

/// What the posting pipeline needs to know of an account: its code and
/// whether it is active. `None` when the account does not exist.
pub(crate) fn account_state(
    connection: &Connection,
    account_id: AccountId,
) -> Result<Option<(String, bool)>, LedgerError> {
    Ok(current_version(connection, account_id)?.map(|row| (row.code, row.active)))
}

/// The one book of the connection, when there is one.
pub(crate) fn book_in(connection: &Connection) -> Result<Option<Book>, LedgerError> {
    let found: Option<(i64, String, String)> = connection
        .query_row(
            "SELECT book.book_id, entity.name, book.base_currency \
             FROM l1_book AS book JOIN l1_entity AS entity USING (entity_id) \
             ORDER BY book.book_id LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((book_id, entity_name, currency)) = found else {
        return Ok(None);
    };
    let base_currency = aurion_money::currency(&currency).map_err(|_| {
        LedgerError::StorageFailed("l1_book holds a currency outside the compiled table".to_owned())
    })?;
    Ok(Some(Book {
        book_id: BookId(book_id),
        entity_name,
        base_currency,
    }))
}

/// `l1.chart.create_book`: creates the one entity and its one book with the
/// base currency of `spec`, fixed for the book's life, and seeds journal GJ.
/// It writes no audit row of its own (D-151).
///
/// Errors: `BookExists` when the connection already holds a book;
/// `ShapeInvalid` for an empty entity name. Nothing is created on an error.
pub fn create_book(
    ledger: &mut LedgerConnection,
    spec: &BookSpec,
    actor: &HumanActor,
) -> Result<BookId, LedgerError> {
    create_book_with_policy(
        ledger,
        spec,
        actor,
        &LedgerPolicy::default_policy(),
        "default",
    )
}

/// `l1.chart.create_book` with the first ledger-policy version named: the policy
/// is written inside the creation act, with no audit row of its own (D-151).
pub fn create_book_with_policy(
    ledger: &mut LedgerConnection,
    spec: &BookSpec,
    actor: &HumanActor,
    policy: &LedgerPolicy,
    source: &str,
) -> Result<BookId, LedgerError> {
    // The actor is not recorded: the act writes no audit row (D-151). The
    // parameter makes the caller prove that a human is acting.
    let _ = actor;
    if spec.entity_name.trim().is_empty() {
        return Err(LedgerError::ShapeInvalid);
    }
    let transaction = ledger.connection.transaction()?;
    if book_in(&transaction)?.is_some() {
        return Err(LedgerError::BookExists);
    }
    transaction.execute(
        "INSERT INTO l1_entity (name) VALUES (?1)",
        [&spec.entity_name],
    )?;
    let entity_id = transaction.last_insert_rowid();
    transaction.execute(
        "INSERT INTO l1_book (entity_id, base_currency) VALUES (?1, ?2)",
        params![entity_id, spec.base_currency.alpha3()],
    )?;
    let book_id = transaction.last_insert_rowid();
    transaction.execute(
        "INSERT INTO l1_journal (book_id, code, name) VALUES (?1, ?2, 'General')",
        params![book_id, GENERAL_JOURNAL],
    )?;
    transaction.execute(
        "INSERT INTO l1_journal (book_id, code, name) VALUES (?1, ?2, 'Sales')",
        params![book_id, SALES_JOURNAL],
    )?;
    transaction.execute(
        "INSERT INTO l1_journal (book_id, code, name) VALUES (?1, ?2, 'Purchases')",
        params![book_id, PURCHASE_JOURNAL],
    )?;
    transaction.execute(
        "INSERT INTO l1_journal (book_id, code, name) VALUES (?1, ?2, 'Closing')",
        params![book_id, CLOSING_JOURNAL],
    )?;
    transaction.execute(
        "INSERT INTO l1_journal (book_id, code, name) VALUES (?1, ?2, 'Opening balances')",
        params![book_id, OPENING_JOURNAL],
    )?;
    crate::period::seed_policy(&transaction, BookId(book_id), policy, source)?;
    transaction.commit()?;
    Ok(BookId(book_id))
}

/// The one book of the connection, which `l4.permissions.authenticate`
/// reads to set the session's book (D-184).
///
/// Errors: `NotFound` when the connection holds no book.
pub fn book(ledger: &(impl LedgerRead + ?Sized)) -> Result<Book, LedgerError> {
    book_in(ledger.read_sql())?.ok_or(LedgerError::NotFound)
}

/// `l1.chart.save_account`: inserts a new version row of an account,
/// creating the account when the input names none, and writes one
/// `MASTER_DATA_CHANGED` audit row with the before and after digests, in one
/// transaction. `utc` is the time injected by the L4 handler (D-182).
///
/// The digests are SHA-256 of the canonical JSON of the version rows; the
/// audit row's payload is the canonical JSON object of `after_digest` and,
/// from version 2, `before_digest`.
///
/// Errors: `CodeTaken` when another account of the book has the code;
/// `InvalidFlags` for two control kinds on one account, for retained
/// earnings or restricted equity on an account that is not Equity, and for
/// a second active account of control kind AR or of control kind AP;
/// `ShapeInvalid` for a code or a name that is empty or has white space
/// around it; `NotFound` for an unknown account id or a connection without
/// a book. Nothing is saved on an error: no version row and no audit row.
pub fn save_account(
    ledger: &mut LedgerConnection,
    input: &AccountInput,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, LedgerError> {
    // A code or a name is text with something in it and no white space
    // around it: ' 6000' beside '6000' would be two accounts that look like
    // one. It is refused, not trimmed, so nothing is saved that was not
    // typed.
    let tidy = |text: &str| !text.is_empty() && text.trim() == text;
    if !tidy(&input.code) || !tidy(&input.name) {
        return Err(LedgerError::ShapeInvalid);
    }
    let mut control_kinds = CONTROL_KINDS
        .iter()
        .filter(|(flag, _)| input.flags.contains(flag))
        .map(|(_, name)| *name);
    let control_kind = control_kinds.next();
    if control_kinds.next().is_some() {
        return Err(LedgerError::InvalidFlags);
    }
    let retained_earnings = input.flags.contains(&AccountFlag::RetainedEarnings);
    let restricted_equity = input.flags.contains(&AccountFlag::RestrictedEquity);
    if (retained_earnings || restricted_equity) && input.account_type != AccountType::Equity {
        return Err(LedgerError::InvalidFlags);
    }

    let transaction = ledger.connection.transaction()?;
    let book = book_in(&transaction)?.ok_or(LedgerError::NotFound)?;
    let before = match input.account_id {
        None => None,
        Some(account_id) => {
            Some(current_version(&transaction, account_id)?.ok_or(LedgerError::NotFound)?)
        }
    };
    // An id that no stored account has: the save is of no other account.
    let own_id = before.as_ref().map_or(0, |row| row.account_id);

    let code_taken: bool = transaction.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM ({CURRENT_VERSIONS}) \
             WHERE code = ?1 AND account_id <> ?2)"
        ),
        params![input.code, own_id],
        |row| row.get(0),
    )?;
    if code_taken {
        return Err(LedgerError::CodeTaken);
    }
    if let Some(kind) =
        control_kind.filter(|kind| input.active && SINGLE_CONTROL_KINDS.contains(kind))
    {
        let second: bool = transaction.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM ({CURRENT_VERSIONS}) \
                 WHERE control_kind = ?1 AND active = 1 AND account_id <> ?2)"
            ),
            params![kind, own_id],
            |row| row.get(0),
        )?;
        if second {
            return Err(LedgerError::InvalidFlags);
        }
    }

    let (account_id, version) = match &before {
        Some(row) => (row.account_id, row.version + 1),
        None => {
            transaction.execute(
                "INSERT INTO l1_account (book_id) VALUES (?1)",
                [book.book_id.0],
            )?;
            (transaction.last_insert_rowid(), 1)
        }
    };
    let after = VersionRow {
        account_id,
        version,
        code: input.code.clone(),
        name: input.name.clone(),
        alt_name: input.alt_name.clone(),
        account_type: input.account_type,
        control_kind,
        suspense: input.flags.contains(&AccountFlag::Suspense),
        retained_earnings,
        restricted_equity,
        analysis_class: input.analysis_class,
        active: input.active,
    };
    transaction.execute(
        &format!(
            "INSERT INTO l1_account_version ({VERSION_COLUMNS}) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
        ),
        params![
            after.account_id,
            after.version,
            after.code,
            after.name,
            after.alt_name,
            after.account_type.as_str(),
            after.control_kind,
            after.suspense,
            after.retained_earnings,
            after.restricted_equity,
            after.analysis_class.map(AnalysisClass::as_str),
            after.active,
        ],
    )?;

    // A bank account has its own journal, BK-<code>, made with the account.
    if input.flags.contains(&AccountFlag::ControlBank) {
        transaction.execute(
            "INSERT INTO l1_journal (book_id, code, name) SELECT ?1, ?2, ?3 WHERE NOT EXISTS (SELECT 1 FROM l1_journal WHERE book_id = ?1 AND code = ?2)",
            params![
                book.book_id.0,
                format!("{BANK_JOURNAL_PREFIX}{}", input.code),
                format!("Bank {}", input.code)
            ],
        )?;
    }

    let before_digest = before.map(|row| row.canonical().digest());
    let after_digest = after.canonical().digest();
    let object_ref = format!("account:{account_id}");
    let payload_digest = ObjectBuilder::new()
        .text("after_digest", after_digest.clone())
        .optional_text("before_digest", before_digest.clone())
        .build()
        .digest();
    let appended = audit::append_in(
        &transaction,
        &ledger.registry,
        &AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: object_ref.clone(),
            payload_digest,
            utc,
        },
        &actor.actor_ref(),
    )?;
    transaction.commit()?;
    Ok(MasterDataReceipt {
        object_ref,
        version,
        before_digest,
        after_digest,
        audit_seq: appended.seq,
    })
}

/// `l1.chart.list_accounts`: the accounts of the book that match `filter`,
/// each as its newest version, in code order.
pub fn list_accounts(
    ledger: &(impl LedgerRead + ?Sized),
    filter: &ChartFilter,
) -> Result<Vec<Account>, LedgerError> {
    let mut statement = ledger
        .read_sql()
        .prepare(&format!("{CURRENT_VERSIONS} ORDER BY code, account_id"))?;
    let rows = statement.query_map([], VersionRow::read)?;
    let mut accounts = Vec::new();
    for row in rows {
        let account = row??.into_account();
        let wanted = filter
            .account_type
            .is_none_or(|account_type| account.account_type == account_type)
            && filter.active.is_none_or(|active| account.active == active)
            && filter
                .flags
                .as_ref()
                .is_none_or(|flags| flags.is_subset(&account.flags));
        if wanted {
            accounts.push(account);
        }
    }
    Ok(accounts)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tracking_tests;

/// `l1.chart.apply_template`: saves every account of a chart template, in
/// order, as the acting human (S09). L1 reads no pack: L3 hands the template
/// over as account inputs. Each account is saved as `save_account` saves it,
/// with its own version row and audit row.
///
/// Errors: those of `save_account`, `CodeTaken` included. The accounts saved
/// before an error stay; the one caller, vault creation, removes the vault
/// when any step fails.
pub fn apply_template(
    ledger: &mut LedgerConnection,
    accounts: &[AccountInput],
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<Vec<MasterDataReceipt>, LedgerError> {
    accounts
        .iter()
        .map(|account| save_account(ledger, account, actor, utc))
        .collect()
}
